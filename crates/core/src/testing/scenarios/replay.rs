//! Replay: a scenario's ops delivered to fresh replicas of its channel, all
//! in this process and with no network. Each replica is a single-node
//! CarbonDB holding the channel and its services; each of its frames is
//! opened as a sync catching up would open it, its ops logged through
//! `Carbon::receive_in` as they arrive, and closed, so the stores apply them
//! together in the shared order, as on a device that syncs
//! (`crate::nodes::frames`).
//!
//! Once every op has arrived, every replica must hold the same ops, with the
//! same outcome for each, and each store the same cell hash.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::scenario::{Delivery, Made, Scenario};
use crate::channels::service::{RunState, Runs, ServiceStore};
use crate::nodes::spaces::{Stage, SyncSession};
use crate::ops::oplog::{self, LogRow};
use crate::ops::{pointers, results};
use crate::testing::{CHAT, Timers, add, timed, until};
use crate::{Actor, Call, Carbon, Op, Routing};

// The channel every replica holds.
pub const CHANNEL: &str = "scenario";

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

// Deliver a scenario to a replica for each of its deliveries.
pub fn replay(scenario: &Scenario) -> Vec<Replica> {
  assert!(scenario.is_whole(), "a scenario delivers every op to every replica, each naming only ops made before it");
  scenario.replicas.iter().map(|delivery| receive(scenario, delivery)).collect()
}

// A fresh replica that received a scenario's ops as its delivery says.
fn receive(scenario: &Scenario, delivery: &Delivery) -> Replica {
  let mut replica = holding(&scenario.services);
  let rows = rows(&replica.carbon, &scenario.ops);
  for (session, frame) in delivery.frames.iter().enumerate() {
    replica.synced(session as u64, Stage::Started);
    frame.iter().for_each(|op| replica.arrives(rows[*op].clone()));
    let began = Instant::now();
    replica.synced(session as u64, Stage::Ended);
    until(|| replica.settled());
    replica.applying += began.elapsed();
  }
  replica
}

// A fresh single-node CarbonDB holding the channel, running the services named, once each is ready.
fn holding(services: &[String]) -> Replica {
  let (directory, carbon, timers) = timed();
  let channel = carbon.create_channel(CHANNEL, "replica").unwrap();
  let stores = services
    .iter()
    .map(|name| {
      add(&carbon, name, package(name)).unwrap();
      carbon.create_service(&channel, &format!("{name}-in-{CHANNEL}"), Runs { package: name.clone(), name: name.clone() }).unwrap()
    })
    .collect();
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

// The rows the ops travel as, each stamped with the version of its service
// this replica runs, its path naming the ids the ops it names drew.
fn rows(carbon: &Carbon, ops: &[Made]) -> Vec<LogRow> {
  let mut stamped: Vec<Op> = Vec::with_capacity(ops.len());
  for made in ops {
    let key = made.path.iter().fold(made.key.clone(), |key, (name, named)| key.replace(&format!(":{name}"), &first_id(&stamped[*named])));
    let call = Call::from_key(&key).unwrap();
    let actor = Actor { identity: Some(made.author.clone()), device: Some(made.device.clone()) };
    let version = carbon.services().version(&crate::calls::call::address(&call));
    stamped.push(crate::ops::op::stamp(&actor, &call, &made.input, &version, made.time));
  }
  stamped.into_iter().map(LogRow::new).collect()
}

// The first id an op's handler draws, drawn here from a copy of it whose draws are its own.
fn first_id(op: &Op) -> String {
  Op::new(op.key.clone(), op.input.clone(), op.author.clone(), op.device.clone(), op.version.clone(), op.time, op.hash.clone()).id()
}

impl Replica {
  // A sync of the channel, as the frame it opens or closes sees it.
  fn synced(&self, session: u64, stage: Stage) {
    self.carbon.frame_synced(&SyncSession { space: CHANNEL.into(), remote: "replay".into(), session, stage });
  }

  // A row arrives from the device that made it, for the store its call addresses.
  fn arrives(&self, row: LogRow) {
    let service = row.service().unwrap();
    let store = self.stores.iter().find(|store| store.runs.name == service).unwrap_or_else(|| panic!("the channel runs no [{service}]"));
    self.carbon.receive_in(store, row).unwrap();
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
