//! Horizons on a replica: a horizon its electorate decided refuses the ops
//! written past the channel's window, before its `as_of` and after their
//! device's cutline op, on every replica alike whatever order they arrive in,
//! undoing one that applied before the horizon arrived; one without a
//! majority refuses nothing. Only the device that made a refused op notes it
//! in `[@error]`. Behind a decided horizon each replica prunes its history,
//! keeping its tables, its cell hashes, and its own ops that did not apply.

use std::collections::{BTreeMap, BTreeSet};

use carbondb_svc_channel::horizons::{Head, Horizon, Policy, Proposal, Signed, endorsing};

use super::access::{ROOM, Sent, holding_room, note, replica_of, row, sent, settles_on, state};
use super::*;
use crate::keys::{self, KeyPair};
use crate::ops::oplog::LogRow;
use crate::testing::{Timers, awaited, carbon, found, later, on, on_awaited, opened, received, relay, syncing_timed, until, until_within};
use crate::Carbon;

// When alice, the room's one manager, names its `[notes]` from another of
// her devices: after every horizon a test makes, so none refuses it.
const NAMED: u64 = 1_000;

// A replica of the room held by an identity founded on it, as every device
// holds a channel, so it knows which ops are its own.
fn device() -> (tempfile::TempDir, Rc<Carbon>) {
  let (directory, carbon) = carbon();
  let bea = found(&carbon, "bea", &[]);
  holding_room((directory, carbon), &bea.id, ("alice", NAMED))
}

// Alice's phone: the room's origin device, and so the one voter on its first horizon.
struct Phone {
  key: KeyPair,
}

impl Phone {
  fn new() -> Phone {
    Phone { key: keys::generate().unwrap() }
  }

  fn at(&self, seq: u64) -> (&str, &str, u64) {
    ("alice", self.key.public.as_str(), seq)
  }

  // The room's origin, which turns horizons on.
  fn origin(&self) -> Sent {
    sent(1, self.at(0), "POST [channel]/origin", json!({"kind": "team", "name": "Room", "manage": ["alice"], "horizons": Policy::default()}))
  }

  // A horizon after the origin, as of a time, cutting each device's log at a
  // seq, recorded at a time from the phone at a seq, endorsed by the keys given.
  fn horizon(&self, origin: &str, as_of: u64, cutline: &[(&str, u64)], recorded: (u64, u64), endorsers: &[&KeyPair]) -> Sent {
    let cutline: BTreeMap<String, u64> = cutline.iter().map(|(device, seq)| (device.to_string(), *seq)).collect();
    let heads = cutline.iter().map(|(device, seq)| (device.clone(), Head { identity: "alice".into(), seq: *seq })).collect();
    self.stating(origin, as_of, (cutline, heads), recorded, endorsers)
  }

  // A horizon after a link, as of a time, stating the cutline and heads
  // given, recorded at a time from the phone at a seq, endorsed by the keys given.
  fn stating(&self, last: &str, as_of: u64, (cutline, heads): (BTreeMap<String, u64>, BTreeMap<String, Head>), (time, seq): (u64, u64), endorsers: &[&KeyPair]) -> Sent {
    let proposal = Proposal { last_horizon: last.into(), as_of, cutline, heads, stores: BTreeMap::new(), managers: vec!["alice".into()], evidence: vec![] };
    let signed = endorsing(last, &proposal.hash());
    let endorsements = endorsers.iter().map(|key| Signed { device: key.public.clone(), signature: keys::sign(&keys::credentials(&key.secret).unwrap(), &signed) }).collect();
    sent(time, self.at(seq), "POST [channel]/horizon", json!(Horizon { proposal, endorsements }))
  }
}

// The hash of the room's origin, which its first horizon follows.
fn origin_hash(origin: &Sent) -> String {
  let (_directory, author) = device();
  row(&author, origin).op.hash
}

// What became of each op addressed to the notes, in the shared order.
fn noted(settled: &Value) -> Vec<Value> {
  settled["settled"][1].as_array().unwrap().iter().map(|op| op[2].clone()).collect()
}

#[test]
fn a_decided_horizon_refuses_the_ops_written_past_the_window_whatever_order_they_arrive_in() {
  let phone = Phone::new();
  let origin = phone.origin();
  let hash = origin_hash(&origin);
  let horizon = phone.horizon(&hash, 50, &[(&phone.key.public, 1)], (100, 2), &[&phone.key]);
  let ops = [origin, note(10, phone.at(1), "before"), note(20, ("alice", "laptop", 0), "offline"), horizon, note(60, phone.at(3), "after")];
  let settled = settles_on(device, "refused", &ops, json!(["after", "before"]), json!([]));
  assert_eq!(noted(&settled), vec![json!("applied"), json!(["error", null]), json!("applied")], "the laptop's op is refused, and not noted on a peer");
}

#[test]
fn a_horizon_without_a_majority_refuses_nothing() {
  let phone = Phone::new();
  let origin = phone.origin();
  let hash = origin_hash(&origin);
  let stranger = keys::generate().unwrap();
  let horizon = phone.horizon(&hash, 50, &[(&phone.key.public, 1)], (100, 2), &[&stranger]);
  let ops = [origin, note(10, phone.at(1), "before"), note(20, ("alice", "laptop", 0), "offline"), horizon];
  let settled = settles_on(device, "no majority", &ops, json!(["before", "offline"]), json!([]));
  let horizon = settled["settled"][0].as_array().unwrap().iter().find(|op| op[0] == "POST [channel]/horizon").unwrap().clone();
  assert_eq!(horizon[2], json!(["error", ["service", "NO_MAJORITY"]]));
}

// The device whose op a horizon refused notes it in `[@error]`, under the core's code.
#[test]
fn the_device_whose_op_a_horizon_refused_notes_it() {
  let (_directory, carbon) = device();
  let own = carbon.identity("bea").unwrap();
  let phone = Phone::new();
  let origin = phone.origin();
  let hash = row(&carbon, &origin).op.hash;
  let rows: Vec<LogRow> = [origin, note(20, ("bea", &own.device, 0), "offline"), phone.horizon(&hash, 50, &[(&phone.key.public, 0)], (100, 1), &[&phone.key])].iter().map(|sent| row(&carbon, sent)).collect();
  rows.iter().for_each(|row| received(&carbon, ROOM, row.clone()));
  let settled = state(&carbon);
  assert_eq!(noted(&settled), vec![json!(["error", ["core", "BEHIND_HORIZON"]])]);
}

// Behind a decided horizon a replica prunes the ops up to each cutline,
// keeping its notes and each store's cell hash; ops after it stay.
#[test]
fn behind_a_decided_horizon_a_replica_prunes_its_history_and_keeps_its_tables_and_cell_hashes() {
  let phone = Phone::new();
  let origin = phone.origin();
  let hash = origin_hash(&origin);
  let horizon = phone.horizon(&hash, 50, &[(&phone.key.public, 1)], (100, 2), &[&phone.key]);
  let ops = [origin, note(10, phone.at(1), "before"), note(20, ("alice", "laptop", 0), "offline"), horizon, note(60, phone.at(3), "after")];
  let (_directory, author) = device();
  let rows: Vec<LogRow> = ops.iter().map(|sent| row(&author, sent)).collect();
  let (_replica, carbon) = replica_of(device, &rows.iter().collect::<Vec<_>>());
  let room = carbon.opened(ROOM).unwrap();
  let notes = opened(&carbon, &room.channel, "notes");
  until(|| crate::ops::pointers::next_pending(room.store()).unwrap().is_none() && crate::ops::pointers::next_pending(notes.store()).unwrap().is_none());
  // Each store's running cell hash, and the hash of its tables read whole.
  let hashes = || -> Vec<_> { [&room, &notes].iter().map(|store| (results::cells_as_of(store.store(), None).unwrap(), store.store().cell_hash().unwrap())).collect() };
  let before = hashes();
  carbon.prune(&room.channel).unwrap();
  let held: BTreeSet<String> = oplog::rows(room.channel.log()).unwrap().into_iter().map(|row| row.op.key).collect();
  assert_eq!(held, ["POST [channel]/horizon", "POST [channel]/services", "POST [notes]/run"].iter().map(|key| key.to_string()).collect(), "the origin and the note before the horizon are pruned; the refused note, the horizon, the note after and the naming of [notes] stay");
  assert_eq!(oplog::rows(room.channel.log()).unwrap().len(), 4);
  assert_eq!(texts(&notes.store().reader().unwrap()).unwrap(), json!(["after", "before"]), "pruning removes history, not data");
  assert_eq!(hashes(), before, "each store's running cell hash folds in what was pruned, and its tables are as they were");
  assert_eq!(before[1].0, before[1].1, "the notes' running hash is the hash of their tables");
  assert_eq!(crate::ops::prune::behind(room.channel.log()).unwrap().map(|pruned| pruned.horizon), crate::ops::horizons::Horizons::read(&room.store().reader().unwrap()).unwrap().decided.last().map(|horizon| horizon.hash.clone()));
}

// An op that comes at or before its device's cutline op in the horizon a
// replica pruned behind is already part of its state: one arriving again
// after the prune, as a peer that has not pruned yet may send it to a device
// that started from a snapshot, is dropped, never logged or run again.
#[test]
fn an_op_a_replica_pruned_behind_a_horizon_arriving_again_is_dropped() {
  let phone = Phone::new();
  let origin = phone.origin();
  let hash = origin_hash(&origin);
  let horizon = phone.horizon(&hash, 50, &[(&phone.key.public, 1)], (100, 2), &[&phone.key]);
  let ops = [origin, note(10, phone.at(1), "before"), horizon, note(60, phone.at(3), "after")];
  let (_directory, author) = device();
  let rows: Vec<LogRow> = ops.iter().map(|sent| row(&author, sent)).collect();
  let (_replica, carbon) = replica_of(device, &rows.iter().collect::<Vec<_>>());
  let room = carbon.opened(ROOM).unwrap();
  until(|| {
    carbon.prune(&room.channel).unwrap();
    crate::ops::prune::behind(room.channel.log()).unwrap().is_some()
  });
  let notes = opened(&carbon, &room.channel, "notes");
  let held = || oplog::rows(room.channel.log()).unwrap().into_iter().map(|row| row.op.hash).collect::<BTreeSet<_>>();
  let pruned = held();
  for again in [&rows[0], &rows[1]] {
    received(&carbon, ROOM, again.clone());
  }
  until(|| crate::ops::pointers::next_pending(room.store()).unwrap().is_none() && crate::ops::pointers::next_pending(notes.store()).unwrap().is_none());
  assert_eq!(held(), pruned, "the origin and the cutline op stay out of the log");
  assert_eq!(texts(&notes.store().reader().unwrap()).unwrap(), json!(["after", "before"]), "the note before the horizon ran once");
}

// A horizon that would refuse the channel's origin is refused itself, in
// every order its ops arrive in: the chain's first link covers the origin's
// device, and no horizon moves a device's cutline back. Were it decided, it
// would refuse the origin it follows, undoing itself, which would let the
// origin apply again, and so on without end.
#[test]
fn a_horizon_leaving_out_the_origins_device_is_refused_and_the_origin_stays() {
  let (phone, tablet) = (Phone::new(), Phone::new());
  let origin = phone.origin();
  let hash = origin_hash(&origin);
  let horizon = phone.horizon(&hash, 50, &[(&tablet.key.public, 0)], (100, 1), &[&phone.key]);
  let ops = [origin, note(20, tablet.at(0), "tablet"), horizon, note(60, phone.at(2), "after")];
  let settled = settles_on(device, "the origin left out", &ops, json!(["after", "tablet"]), json!([]));
  let horizon = settled["settled"][0].as_array().unwrap().iter().find(|op| op[0] == "POST [channel]/horizon").unwrap().clone();
  assert_eq!(horizon[2], json!(["error", ["service", "BAD_REQUEST"]]));
}

// A device that wrote before a horizon and nothing since keeps its place in
// the next: pruning dropped its ops, and what a device holds carries the
// last horizon's cutline and head for it, so the next horizon still names
// it, is decided, and this device prunes behind it too.
#[test]
fn a_horizon_after_a_prune_keeps_the_place_of_a_device_quiet_since_and_is_pruned_behind() {
  let (phone, tablet) = (Phone::new(), Phone::new());
  let origin = phone.origin();
  let hash = origin_hash(&origin);
  let first = phone.horizon(&hash, 50, &[(&phone.key.public, 1), (&tablet.key.public, 0)], (100, 2), &[&phone.key]);
  let ops = [origin, note(10, phone.at(1), "before"), note(20, tablet.at(0), "tablet"), first, note(60, phone.at(3), "after")];
  let (_directory, author) = device();
  let rows: Vec<LogRow> = ops.iter().map(|sent| row(&author, sent)).collect();
  let (_replica, carbon) = replica_of(device, &rows.iter().collect::<Vec<_>>());
  let room = carbon.opened(ROOM).unwrap();
  let pruned = || crate::ops::prune::behind(room.channel.log()).unwrap().map(|pruned| pruned.horizon);
  until(|| {
    carbon.prune(&room.channel).unwrap();
    pruned().is_some()
  });
  let chain = || carbon.read_tables(ROOM, carbondb_svc_channel::horizons::chain).unwrap();
  let held = crate::ops::horizons::held_after(room.channel.log(), chain().last(), 80).unwrap();
  assert_eq!(held.0, [(phone.key.public.clone(), 3), (tablet.key.public.clone(), 0)].into(), "the tablet's place carries over from the first horizon");
  let second = phone.stating(&chain().last().unwrap().hash, 80, held, (120, 4), &[&phone.key, &tablet.key]);
  received(&carbon, ROOM, row(&author, &second));
  let decided = || crate::ops::horizons::Horizons::read(&room.store().reader().unwrap()).unwrap().decided;
  until(|| decided().len() == 2);
  until(|| {
    carbon.prune(&room.channel).unwrap();
    pruned() == Some(decided()[1].hash.clone())
  });
  let notes = opened(&carbon, &room.channel, "notes");
  assert_eq!(texts(&notes.store().reader().unwrap()).unwrap(), json!(["after", "before", "tablet"]), "pruning removes history, not data");
}

// A channel's decided horizons, after its origin, on a device.
fn decided(carbon: &Rc<Carbon>, channel: &str) -> Vec<carbondb_svc_channel::horizons::Decided> {
  carbon.read_tables(channel, |db| crate::ops::horizons::Horizons::read(db)).unwrap().decided
}

// A device alone in its channels is the whole electorate of the first
// horizon: once one is due it mints it by itself, through its own topic,
// and prunes its history behind it.
#[test]
fn a_lone_device_mints_the_horizon_due_and_prunes_behind_it() {
  let (_directory, carbon, timers) = syncing_timed("mode = \"ref\"\nmdns = \"off\"");
  let founding = later(|answer| carbon.call(None, None, "POST [@carbon]/identity", json!({"slug": "alice", "device": "Pixel9", "services": ["notes"]}), answer));
  until(|| !timers.delays().is_empty());
  timers.pass(std::time::Duration::from_millis(500));
  until(|| founding.borrow().is_some());
  let alice: crate::Identity = serde_json::from_value(founding.borrow_mut().take().unwrap().unwrap()).unwrap();
  let policy = json!({"window_ms": 1500, "interval_ms": 400, "min_ops": 1, "vote_period_ms": 60000, "vote_min_intervals": 1, "vote_min_writers": 3, "verify_min": 3});
  on(&carbon, &alice.personal, &alice, "PUT [channel]/horizons", policy).unwrap();
  on(&carbon, &alice.personal, &alice, "POST [notes]/run", json!({"do": [{"insert": "before"}]})).unwrap();
  std::thread::sleep(std::time::Duration::from_millis(1600));
  on(&carbon, &alice.personal, &alice, "POST [notes]/run", json!({"do": [{"insert": "after"}]})).unwrap();
  let log = || oplog::rows(carbon.channel(&alice.personal).unwrap().log()).unwrap();
  let pruned = || crate::ops::prune::behind(carbon.channel(&alice.personal).unwrap().log()).unwrap();
  until(|| {
    timers.pass(std::time::Duration::from_secs(3600));
    pruned().is_some()
  });
  let horizons = decided(&carbon, &alice.personal);
  assert_eq!(horizons.len(), 1, "one horizon decided");
  assert_eq!(horizons[0].electorate, [alice.device.clone()].into(), "by this device alone");
  assert_eq!(pruned().unwrap().horizon, horizons[0].hash);
  let keys: Vec<String> = log().into_iter().map(|row| row.op.key).collect();
  assert!(keys.iter().all(|key| key != "POST [channel]/origin"), "the origin is pruned: {keys:?}");
  assert!(log().iter().all(|row| row.op.time >= horizons[0].as_of), "nothing before the horizon stays");
  let notes = on(&carbon, &alice.personal, &alice, "GET [notes]/texts", Value::Null).unwrap();
  assert_eq!(notes, json!(["after", "before"]), "pruning removes history, not data");
}

// Every timer two devices set, run, as though an hour had passed on each.
fn an_hour_on(devices: &[&Timers]) {
  devices.iter().for_each(|timers| timers.pass(std::time::Duration::from_secs(3600)));
}

// A note written in a channel, as an identity on a device.
fn write(carbon: &Rc<Carbon>, channel: &str, identity: &crate::Identity, text: &str) {
  on(carbon, channel, identity, "POST [notes]/run", json!({"do": [{"insert": text}]})).unwrap();
}

// Two devices of one identity, through a relay: the phone that founded it
// decides the first horizon alone, as its only manager device the origin
// shows; both wrote within it, so both vote on the second, over the
// channel's topic, and each prunes behind it.
#[test]
fn two_devices_vote_on_a_horizon_over_their_channels_topic_and_each_prunes_behind_it() {
  let (_relay, url) = relay();
  let sync = format!("mode = \"ref\"\nmdns = \"off\"\nrelays = [\"{url}\"]");
  let ((_phone_directory, phone, phone_timers), (_laptop_directory, laptop, laptop_timers)) = (syncing_timed(&sync), syncing_timed(&sync));
  let alice = found(&phone, "alice", &["notes"]);
  let shown = awaited(|answer| laptop.call(None, None, "POST [@carbon]/request", Value::Null, answer)).unwrap();
  on_awaited(&phone, &alice.channel, &alice, "POST [identity]/welcome", json!({"code": shown["code"], "name": "Laptop", "tags": []})).unwrap();
  let on_laptop = crate::Identity { device: shown["device"].as_str().unwrap().to_string(), ..alice.clone() };
  until_within(NETWORK, || laptop.channel(&alice.personal).is_ok_and(|channel| laptop.store(&channel.id).is_ok_and(|store| store.service().is_some())));
  let policy = json!({"window_ms": 1500, "interval_ms": 400, "min_ops": 1, "vote_period_ms": 60000, "vote_min_intervals": 1, "vote_min_writers": 2, "verify_min": 3});
  on(&phone, &alice.personal, &alice, "PUT [channel]/horizons", policy).unwrap();
  write(&phone, &alice.personal, &alice, "phone 1");
  until_within(NETWORK, || laptop.read_tables(&alice.personal, |db| Ok(carbondb_svc_channel::horizons::policy(db)?.is_some())).unwrap_or(false));
  write(&laptop, &alice.personal, &on_laptop, "laptop 1");
  let both_hold = |texts: Value| {
    let read = |carbon: &Rc<Carbon>, identity: &crate::Identity| on(carbon, &alice.personal, identity, "GET [notes]/texts", Value::Null).ok();
    read(&phone, &alice) == Some(texts.clone()) && read(&laptop, &on_laptop) == Some(texts.clone())
  };
  until_within(NETWORK, || both_hold(json!(["laptop 1", "phone 1"])));
  std::thread::sleep(std::time::Duration::from_millis(1600));

  write(&phone, &alice.personal, &alice, "phone 2");
  until_within(NETWORK, || {
    an_hour_on(&[&phone_timers, &laptop_timers]);
    decided(&phone, &alice.personal).len() == 1 && decided(&laptop, &alice.personal).len() == 1
  });
  let first = &decided(&phone, &alice.personal)[0];
  assert_eq!(first.electorate, [alice.device.clone()].into(), "the first horizon: the phone, the only manager device the origin shows");
  assert_eq!(first.heads.keys().cloned().collect::<BTreeSet<_>>(), [alice.device.clone(), on_laptop.device.clone()].into());

  write(&laptop, &alice.personal, &on_laptop, "laptop 2");
  until_within(NETWORK, || both_hold(json!(["laptop 1", "laptop 2", "phone 1", "phone 2"])));
  std::thread::sleep(std::time::Duration::from_millis(1600));
  write(&phone, &alice.personal, &alice, "phone 3");
  until_within(NETWORK, || {
    an_hour_on(&[&phone_timers, &laptop_timers]);
    [&phone, &laptop].iter().all(|device| decided(device, &alice.personal).len() == 2 && crate::ops::prune::behind(device.channel(&alice.personal).unwrap().log()).unwrap().is_some_and(|pruned| pruned.horizon == decided(device, &alice.personal)[1].hash))
  });
  let second = &decided(&laptop, &alice.personal)[1];
  assert_eq!(second.electorate, [alice.device.clone(), on_laptop.device.clone()].into(), "both wrote, so both voted");
  assert_eq!(decided(&phone, &alice.personal), decided(&laptop, &alice.personal), "one chain on both");
  until_within(NETWORK, || both_hold(json!(["laptop 1", "laptop 2", "phone 1", "phone 2", "phone 3"])));
}

// How long two devices may take to find each other and sync.
const NETWORK: std::time::Duration = std::time::Duration::from_secs(60);
