//! Replay: a scenario's ops delivered to fresh replicas of its channel, all
//! in this process and with no network. Each replica is a single-node
//! CarbonDB that joined the channel as a device does, receiving the rows
//! founding it and naming its services (`crate::testing::joining`); each of
//! its frames is opened as a sync catching up would open it, its ops logged through
//! `Carbon::receive` as they arrive, as their authors published them, and
//! closed, so the stores apply them together in the shared order, as on a
//! device that syncs (`crate::nodes::frames`).
//!
//! Once every op has arrived, every replica must hold the same ops, with the
//! same outcome for each, and each store the same cell hash; and so must a
//! replica that lost power once they had, and received them all again
//! (`after_power_loss`).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use carbondb_svc_channel::horizons::{self as chain, Policy};
use serde_json::{Value, json};

use super::generate::{DAY_MS, HOUR_MS, Settings, Steady};
use super::probes::Kept;
use super::scenario::{Delivery, Made, Scenario};
use crate::channels::service::{RunState, ServiceStore};
use crate::config::Sqlite;
use crate::nodes::spaces::{Stage, SyncSession};
use crate::ops::oplog::{self, LogRow};
use crate::ops::{horizons, pointers, prune, results};
use crate::store::tuning;
use crate::testing::{CHAT, FileCopy, Timers, add, deciding, found, founding, joined, opened, published, received, tasks, timed_on, turn_off, until};
use crate::{Actor, Call, Carbon, Op, Routing};

// The channel every replica holds.
pub const CHANNEL: &str = "scenario";

// When the channel was founded: before any op a scenario makes.
const FOUNDED: u64 = 1;

// A replica of the channel, once its delivery has arrived, with how long its
// stores spent applying what each frame brought.
pub struct Replica {
  pub carbon: Rc<Carbon>,
  // Its services' stores, as the scenario names them.
  pub stores: Vec<Rc<ServiceStore>>,
  pub applying: Duration,
  _timers: Timers,
  _directory: tempfile::TempDir,
}

// Deliver a scenario to a replica for each of its deliveries, on devices set up so.
pub fn replay(scenario: &Scenario, settings: &Settings) -> Vec<Replica> {
  assert!(scenario.is_whole(), "a scenario delivers every op to every replica, each naming only ops made before it");
  tuning::with_page_size(settings.page_size, || scenario.replicas.iter().map(|delivery| receive(scenario, delivery, &settings.sqlite)).collect())
}

// A fresh replica that received a scenario's ops as its delivery says.
fn receive(scenario: &Scenario, delivery: &Delivery, sqlite: &Sqlite) -> Replica {
  deliver(holding(&scenario.services, sqlite, None), scenario, delivery, |_, _| ())
}

// What a replica online throughout keeps of a steady chat at the end of
// each day measured, on a device set up so. Its channel mints horizons: every
// hour of the ops' time the managers' device decides one as of the window
// before, proposing what the replica's log holds before then, as a proposer
// does, and the replica prunes behind it once it arrives.
pub fn kept_over_time(scenario: &Scenario, steady: &Steady, settings: &Settings) -> Vec<Kept> {
  tuning::with_page_size(settings.page_size, || {
    let window = steady.window_hours * HOUR_MS;
    let replica = holding(&scenario.services, &settings.sqlite, Some(&decided_by_managers(window)));
    let start = scenario.ops.first().map_or(0, |made| made.time);
    let mut horizons = Deciding { due: start + HOUR_MS, window };
    let mut days = steady.measured_on.iter().copied().peekable();
    let mut kept = vec![];
    for (at, row) in rows(&replica.carbon, &scenario.ops).into_iter().enumerate() {
      while let Some(day) = days.next_if(|day| row.op.time >= start + day * DAY_MS) {
        kept.push(Kept::of(&replica, day, at));
      }
      while row.op.time >= horizons.due {
        horizons.decide(&replica);
      }
      replica.frame(0, vec![row]);
    }
    kept.extend(days.map(|day| Kept::of(&replica, day, scenario.ops.len())));
    kept
  })
}

// A policy under which the managers' device alone decides each horizon, as
// of the window given before it: more devices must write before they vote
// than any scenario has.
fn decided_by_managers(window_ms: u64) -> Policy {
  Policy { window_ms, interval_ms: HOUR_MS, min_ops: 1, vote_min_writers: 1_000_000, ..Policy::default() }
}

// When a steady replay's next horizon is due, and its window.
struct Deciding {
  due: u64,
  window: u64,
}

impl Deciding {
  // Decide the horizon due, as of the window before it, once an op falls
  // between the chain's last link's `as_of` and its own, as the policy's
  // `min_ops` asks, and prune behind it on the replica; the next is due an
  // hour on.
  fn decide(&mut self, replica: &Replica) {
    let (as_of, channel) = (self.due.saturating_sub(self.window), replica.carbon.channel(CHANNEL).unwrap());
    let last = replica.carbon.read_tables(CHANNEL, |db| Ok(chain::chain(db)?.pop())).unwrap().expect("the origin starts the chain");
    if as_of > last.as_of && horizons::ops_between(channel.log(), last.as_of, as_of).unwrap() > 0 {
      let (row, hash) = deciding(&replica.carbon, &last.hash, as_of, horizons::held_after(channel.log(), Some(&last), as_of).unwrap(), self.due);
      replica.frame(0, vec![row]);
      until(|| {
        replica.carbon.prune(&channel).unwrap();
        prune::behind(channel.log()).unwrap().is_some_and(|pruned| pruned.horizon == hash)
      });
    }
    self.due += HOUR_MS;
  }
}

// Deliver a scenario's ops to a replica frame by frame, each settled before
// the next, handing the replica on after each.
fn deliver(mut replica: Replica, scenario: &Scenario, delivery: &Delivery, after_frame: impl Fn(&Replica, usize)) -> Replica {
  let rows = rows(&replica.carbon, &scenario.ops);
  for (session, frame) in delivery.frames.iter().enumerate() {
    replica.applying += replica.frame(session as u64, frame.iter().map(|op| rows[*op].clone()).collect());
    after_frame(&replica, session);
  }
  replica
}

// A power loss on a replica once every op has arrived: each file named
// loses every commit made after the frame given, as a file committing
// without syncing may, each file on its own.
#[derive(Debug, Clone)]
pub struct PowerLoss {
  pub files: Vec<(File, usize)>,
}

// A file of a replica: its channel's log, or a store by its service's name.
#[derive(Debug, Clone, PartialEq)]
pub enum File {
  Log,
  Store(String),
}

// A fresh replica that received a scenario's ops as its delivery says, lost
// power, started again on what its files held, and received every op again,
// as p2panda offers again each message its log had not acknowledged.
pub fn after_power_loss(scenario: &Scenario, delivery: &Delivery, loss: &PowerLoss) -> Replica {
  let copies: std::cell::RefCell<Vec<FileCopy>> = Default::default();
  let replica = deliver(holding(&scenario.services, &Sqlite::default(), None), scenario, delivery, |replica, frame| {
    let lost_now = loss.files.iter().filter(|(_, after)| *after == frame);
    copies.borrow_mut().extend(lost_now.map(|(file, _)| FileCopy::of(&replica.path_of(file))));
  });
  let restarted = replica.restart(|| copies.borrow().iter().for_each(FileCopy::restore));
  let every = Delivery { frames: vec![(0..scenario.ops.len()).collect()] };
  deliver(restarted, scenario, &every, |_, _| ())
}

// A fresh single-node CarbonDB whose identity joined the channel, which
// names the services given, each running the package of its name, once each
// is ready; its logs and stores committing as `[sqlite]` says, and its
// channel minting horizons when a policy is given.
fn holding(services: &[String], sqlite: &Sqlite, horizons: Option<&Policy>) -> Replica {
  let (directory, carbon, timers) = timed_on(sqlite);
  services.iter().for_each(|name| add(&carbon, name, package(name)).unwrap());
  let named: Vec<&str> = services.iter().map(String::as_str).collect();
  let identity = found(&carbon, "replica", &[]);
  let channel = joined(&carbon, CHANNEL, &identity.id, &founding(&carbon, CHANNEL, &named, FOUNDED, horizons));
  let stores = services.iter().map(|name| opened(&carbon, &channel, name)).collect();
  let replica = Replica { carbon, stores, applying: Duration::ZERO, _timers: timers, _directory: directory };
  until(|| replica.settled());
  replica
}

// A package a scenario's channel may run, by name.
fn package(name: &str) -> &'static [u8] {
  match name {
    "chat" => CHAT,
    other => panic!("no package named {other} for a scenario to run"),
  }
}

// The rows the ops travel as, as their authors published them, each stamped
// with the version of its service this replica runs, its path naming the ids
// the ops it names drew, and its seq in its device's log, counted from zero
// in the order the device made them.
fn rows(carbon: &Carbon, ops: &[Made]) -> Vec<LogRow> {
  let mut stamped: Vec<Op> = Vec::with_capacity(ops.len());
  for made in ops {
    let key = made.path.iter().fold(made.key.clone(), |key, (name, named)| key.replace(&format!(":{name}"), &first_id(&stamped[*named])));
    let call = Call::from_key(&key).unwrap();
    let actor = Actor { identity: Some(made.author.clone()), device: Some(made.device.clone()) };
    let version = carbon.services().version(&crate::calls::call::address(&call));
    stamped.push(crate::ops::op::stamp(&actor, &call, &made.input, &version, made.time));
  }
  let mut seqs: BTreeMap<String, u64> = BTreeMap::new();
  let mut next = |device: &str| {
    let seq = seqs.entry(device.to_string()).or_default();
    *seq += 1;
    *seq - 1
  };
  stamped.into_iter().map(|op| LogRow { seq: Some(next(op.device.as_deref().unwrap_or_default())), ..published(op) }).collect()
}

// The first id an op's handler draws, drawn here from a copy of it whose draws are its own.
fn first_id(op: &Op) -> String {
  Op::new(op.key.clone(), op.input.clone(), op.author.clone(), op.device.clone(), op.version.clone(), op.time, op.hash.clone()).id()
}

impl Replica {
  // A frame of rows arriving in a sync session, applied once it ends: how
  // long its stores took to apply them.
  fn frame(&self, session: u64, rows: Vec<LogRow>) -> Duration {
    self.synced(session, Stage::Started);
    rows.into_iter().for_each(|row| self.arrives(row));
    let began = Instant::now();
    self.synced(session, Stage::Ended);
    until(|| self.settled());
    began.elapsed()
  }

  // A sync of the channel, as the frame it opens or closes sees it.
  fn synced(&self, session: u64, stage: Stage) {
    self.carbon.frame_synced(&SyncSession { space: CHANNEL.into(), remote: "replay".into(), session, stage });
  }

  // A row arrives from the device that made it.
  fn arrives(&self, row: LogRow) {
    received(&self.carbon, CHANNEL, row);
  }

  // Where a file of the replica sits.
  fn path_of(&self, file: &File) -> std::path::PathBuf {
    match file {
      File::Log => self.carbon.channel(CHANNEL).unwrap().log().path().to_path_buf(),
      File::Store(name) => self.stores.iter().find(|store| &store.runs.name == name).unwrap_or_else(|| panic!("the channel runs no [{name}]")).store().path().to_path_buf(),
    }
  }

  // Stop the replica, change its files as the device is off, and start it
  // again on them, its packages added again and its services opened by name,
  // once its stores are ready.
  fn restart(self, while_off: impl FnOnce()) -> Replica {
    let Replica { carbon, stores, _timers, _directory: directory, .. } = self;
    let held: Vec<String> = stores.iter().map(|store| store.runs.name.clone()).collect();
    drop((stores, _timers));
    turn_off(carbon);
    while_off();
    let timers = Timers::default();
    let carbon = Carbon::open(&directory.path().join("carbondb.toml"), timers.schedule(), tasks()).unwrap();
    held.iter().for_each(|name| add(&carbon, name, package(name)).unwrap());
    let channel = carbon.channel(CHANNEL).unwrap();
    let stores = held.iter().map(|name| opened(&carbon, &channel, name)).collect();
    let replica = Replica { carbon, stores, applying: Duration::ZERO, _timers: timers, _directory: directory };
    until(|| replica.settled());
    replica
  }

  // Whether every store is idle with nothing pending.
  fn settled(&self) -> bool {
    self.stores.iter().all(|store| store.run_state() == RunState::Idle && pointers::next_pending(store.store()).unwrap().is_none())
  }

  // What it holds: for each store, every op addressed to it in the shared
  // order with what became of it, and its cell hash.
  pub fn held(&self) -> Value {
    let held: BTreeMap<String, Value> = self.stores.iter().map(|store| (store.runs.name.clone(), held_in(store))).collect();
    json!(held)
  }
}

fn held_in(store: &ServiceStore) -> Value {
  let ops = oplog::addressed(store.channel.log(), &store.runs.name).unwrap();
  let outcomes: Vec<Value> = ops.iter().map(|op| json!([op.hash, results::of(store.store(), &op.hash).unwrap().map(|result| format!("{:?}", result.outcome))])).collect();
  json!({"ops": outcomes, "cells": store.store().cell_hash().unwrap().to_hex()})
}

// The first replica that holds something other than the first does, if any.
pub fn diverging(replicas: &[Replica]) -> Option<usize> {
  let first = replicas.first()?.held();
  replicas.iter().position(|replica| replica.held() != first)
}
