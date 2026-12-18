//! Catching up from a snapshot: a device that joins a channel after its
//! peers pruned their history, both CarbonDB's and p2panda's, behind a
//! horizon, starts from their stores as they stood at it, checked against
//! the cell hashes its endorsers signed, then syncs the ops after it.

use std::sync::Arc;
use std::time::Duration;

use p2panda::spaces::application_log_id;
use p2panda_store::logs::LogStore;
use tokio_stream::StreamExt;

use super::*;
use crate::Carbon;
use crate::nodes::runtime;
use crate::nodes::store::author;
use crate::testing::{Timers, awaited, found, on, on_awaited, relay, syncing_timed, until_within};

// How long two devices may take to find each other, sync and hand over a snapshot.
const NETWORK: Duration = Duration::from_secs(60);

// A channel's decided horizons, after its origin, on a device.
fn decided(carbon: &Rc<Carbon>, channel: &str) -> Vec<carbondb_svc_channel::horizons::Decided> {
  carbon.read_tables(channel, |db| crate::ops::horizons::Horizons::read(db)).unwrap().decided
}

// The horizon a device pruned a channel's log behind, if any.
fn pruned(carbon: &Rc<Carbon>, channel: &str) -> Option<String> {
  carbon.channel(channel).ok().and_then(|held| crate::ops::prune::behind(held.log()).unwrap()).map(|pruned| pruned.horizon)
}

// The seqs of a device's log of a channel's space the p2panda store of an identity's node holds.
fn node_holds(carbon: &Rc<Carbon>, identity: &str, channel: &str, device: &str) -> Vec<u32> {
  let node: Arc<p2panda::Node> = awaited(|answer| carbon.with_node(identity, Box::new(answer))).unwrap();
  let (log, device) = (application_log_id(carbon.followed(channel).unwrap().space.id()), author(device).unwrap());
  runtime().block_on(async {
    let entries = node.store().log_entries(&device, &log, None, None).unwrap();
    entries.map(|entry| entry.unwrap().entry.header.seq_num).collect().await
  })
}

// A note written in a channel, as an identity on a device.
fn write(carbon: &Rc<Carbon>, channel: &str, identity: &crate::Identity, text: &str) {
  on(carbon, channel, identity, "POST [notes]/run", json!({"do": [{"insert": text}]})).unwrap();
}

// Every timer a device set, run, as though an hour had passed.
fn an_hour_on(timers: &Timers) {
  timers.pass(Duration::from_secs(3600));
}

// Alice's phone decides a horizon alone and prunes its log and its p2panda
// store behind it, so its origin is gone everywhere; her laptop, joining
// after, holds nothing to replay from, and starts from the phone's stores
// as they stood at the horizon, then syncs the note written after it. The
// laptop prunes behind the next horizon too, and votes on the one after,
// once a horizon shows it writing: holding no results from before the
// first, it proposes what the phone does, each device's place carried from
// the chain.
#[test]
fn a_device_joining_after_its_peers_pruned_both_stores_catches_up_from_a_snapshot() {
  let (_relay, url) = relay();
  let sync = format!("mode = \"ref\"\nmdns = \"off\"\nrelays = [\"{url}\"]");
  let ((_phone_directory, phone, phone_timers), (_laptop_directory, laptop, laptop_timers)) = (syncing_timed(&sync), syncing_timed(&sync));
  let alice = found(&phone, "alice", &["notes"]);
  let policy = json!({"window_ms": 1500, "interval_ms": 400, "min_ops": 1, "vote_period_ms": 60000, "vote_min_intervals": 1, "vote_min_writers": 2, "verify_min": 3});
  on(&phone, &alice.personal, &alice, "PUT [channel]/horizons", policy).unwrap();
  write(&phone, &alice.personal, &alice, "before");
  std::thread::sleep(Duration::from_millis(1600));
  write(&phone, &alice.personal, &alice, "after");
  until_within(NETWORK, || {
    an_hour_on(&phone_timers);
    pruned(&phone, &alice.personal).is_some()
  });
  let horizon = decided(&phone, &alice.personal).pop().unwrap();
  let cutline = horizon.cutline[&alice.device] as u32;
  until_within(NETWORK, || node_holds(&phone, &alice.id, &alice.personal, &alice.device).first() == Some(&cutline));
  assert!(cutline > 0, "the phone's p2panda store no longer holds the origin");

  let shown = awaited(|answer| laptop.call(None, None, "POST [@carbon]/request", Value::Null, answer)).unwrap();
  on_awaited(&phone, &alice.channel, &alice, "POST [identity]/welcome", json!({"code": shown["code"], "name": "Laptop", "tags": []})).unwrap();
  let on_laptop = crate::Identity { device: shown["device"].as_str().unwrap().to_string(), ..alice.clone() };
  let notes = |carbon: &Rc<Carbon>, identity: &crate::Identity| on(carbon, &alice.personal, identity, "GET [notes]/texts", Value::Null).ok();
  until_within(NETWORK, || {
    an_hour_on(&laptop_timers);
    pruned(&laptop, &alice.personal) == Some(horizon.hash.clone()) && notes(&laptop, &on_laptop) == Some(json!(["after", "before"]))
  });
  let cells = |carbon: &Rc<Carbon>| service(carbon, &alice.personal, "notes").store().cell_hash().unwrap();
  assert_eq!(cells(&laptop), cells(&phone), "the laptop's notes hold what the phone's do");
  assert_eq!(decided(&laptop, &alice.personal), decided(&phone, &alice.personal), "the horizon's op synced after the snapshot");
  assert_eq!(node_holds(&laptop, &alice.id, &alice.personal, &alice.device).first(), Some(&cutline), "the laptop's p2panda store starts the phone's log at its cutline op");

  // The next horizon, once both wrote in a window and the phone after it,
  // decided and pruned behind on both devices.
  let next_horizon = |laptop_note: &str, phone_note: &str, texts: Value| {
    let links = decided(&phone, &alice.personal).len();
    write(&laptop, &alice.personal, &on_laptop, laptop_note);
    until_within(NETWORK, || notes(&phone, &alice) == Some(texts.clone()));
    std::thread::sleep(Duration::from_millis(1600));
    write(&phone, &alice.personal, &alice, phone_note);
    let pruned_behind_next = |carbon: &Rc<Carbon>| decided(carbon, &alice.personal).get(links).is_some_and(|next| pruned(carbon, &alice.personal) == Some(next.hash.clone()));
    until_within(NETWORK, || {
      an_hour_on(&phone_timers);
      an_hour_on(&laptop_timers);
      pruned_behind_next(&phone) && pruned_behind_next(&laptop)
    });
    decided(&laptop, &alice.personal)[links].clone()
  };
  let second = next_horizon("laptop 1", "phone 1", json!(["after", "before", "laptop 1"]));
  assert_eq!(second.electorate, [alice.device.clone()].into(), "the laptop wrote since the first horizon, which shows only the phone");
  let third = next_horizon("laptop 2", "phone 2", json!(["after", "before", "laptop 1", "laptop 2", "phone 1"]));
  assert_eq!(third.electorate, [alice.device.clone(), on_laptop.device.clone()].into(), "the second horizon shows both writing, so both voted, and a majority of two is both");
  assert_eq!(decided(&laptop, &alice.personal), decided(&phone, &alice.personal), "one chain on both");
  until_within(NETWORK, || notes(&laptop, &on_laptop) == Some(json!(["after", "before", "laptop 1", "laptop 2", "phone 1", "phone 2"])));
  assert_eq!(cells(&laptop), cells(&phone), "pruning behind each horizon left both stores alike");
}
