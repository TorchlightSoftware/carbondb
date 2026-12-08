//! Cutoffs on a replica: a removal, a leave or a revocation refuses the ops
//! of the devices it cuts off past the seq it names, whatever order they
//! arrive in, until the identity is welcomed back; and a removal refused on
//! its merits cuts off nothing.

use super::*;
use crate::channels::service::Runs;
use crate::ops::effects::Made;
use crate::ops::op::stamp;
use crate::ops::oplog::LogRow;
use crate::testing::until;
use crate::{Call, Carbon};

const ROOM: &str = "room";
const NOTES: &str = "notes-in-room";

// An op in a scenario: when it was made, by which identity's device, at
// which seq of that device's log, its call, and the effects its first run made.
struct Sent {
  time: u64,
  identity: &'static str,
  device: &'static str,
  seq: u64,
  key: &'static str,
  input: Value,
  effects: Option<Vec<Made>>,
}

fn sent(time: u64, (identity, device, seq): (&'static str, &'static str, u64), key: &'static str, input: Value) -> Sent {
  Sent { time, identity, device, seq, key, input, effects: None }
}

// A `[notes]` op inserting a note.
fn note(time: u64, by: (&'static str, &'static str, u64), text: &str) -> Sent {
  sent(time, by, "POST [notes]/run", json!({"do": [{"insert": text}]}))
}

// An op whose first run made one effect, answering this.
fn making(sent: Sent, name: &str, input: Value, output: Value) -> Sent {
  Sent { effects: Some(vec![Made { name: name.into(), input, output: Ok(output) }]), ..sent }
}

// The room's origin, managed by alice and bob.
fn origin() -> Sent {
  managed_by(&["alice", "bob"])
}

// The room's origin, managed by these identities.
fn managed_by(manage: &[&str]) -> Sent {
  sent(1, ("alice", "a1", 0), "POST [channel]/origin", json!({"kind": "team", "name": "Room", "manage": manage}))
}

// Alice welcomes bob into the room.
fn welcome(time: u64, seq: u64) -> Sent {
  making(sent(time, ("alice", "a1", seq), "POST [channel]/welcome", json!({"code": "scanned", "access": "write"})), "welcome", json!({"code": "scanned"}), json!({"identity": "bob"}))
}

// Someone removes bob, having seen his device b1 up to a seq.
fn removal(time: u64, by: (&'static str, &'static str, u64), seen: u64) -> Sent {
  removing(time, by, ("bob", "b1"), seen)
}

// Someone removes a member, having seen its device up to a seq.
fn removing(time: u64, by: (&'static str, &'static str, u64), (member, device): (&'static str, &'static str), seen: u64) -> Sent {
  let cut = json!({"identity": member, "kind": "removed", "devices": {device: seen}});
  let key = if member == "bob" { "DELETE [channel]/members/bob" } else { "DELETE [channel]/members/alice" };
  making(sent(time, by, key, Value::Null), "cutoff", json!({"identity": member, "kind": "removed"}), cut)
}

// A ref a manager adds to the room.
fn reference(time: u64, by: (&'static str, &'static str, u64), name: &str) -> Sent {
  sent(time, by, "POST [channel]/ref", json!({"channel": name, "kind": "team", "name": name}))
}

// The row an op travels as, with its seq, stamped with the version of its service this replica runs.
fn row(carbon: &Carbon, sent: &Sent) -> LogRow {
  let call = Call::from_key(sent.key).unwrap();
  let actor = Actor { identity: Some(sent.identity.into()), device: Some(sent.device.into()) };
  let package = if sent.key.contains("[channel]") { "channel" } else { "notes" };
  let op = stamp(&actor, &call, &sent.input, &carbon.services().version(package), sent.time);
  LogRow { effects: sent.effects.clone(), seq: Some(sent.seq), ..LogRow::new(op) }
}

// A fresh replica of the room, with a `[notes]` service the room names, as `[@carbon]` would have it.
fn device() -> (tempfile::TempDir, Rc<Carbon>) {
  let (directory, carbon) = carbon();
  let room = carbon.create_channel(ROOM, "alice").unwrap();
  carbon.create_service(&room, NOTES, Runs { package: "notes".into(), name: "notes".into() }).unwrap();
  let channel = carbon.opened(ROOM).unwrap();
  until(|| channel.store().reader().unwrap().get("SELECT 1 AS present FROM sqlite_master WHERE name = 'service'", &[]).is_ok_and(|row| !row.is_null()));
  let version = carbon.services().version("notes");
  channel.store().write(|db| db.run("INSERT INTO service (name, space, package, version, calls) VALUES ('notes', ?, 'notes', ?, '[]')", &[json!(NOTES), json!(version)])).unwrap();
  (directory, carbon)
}

// Whether a store has settled every op it points to.
fn settled(space: &crate::ServiceStore) -> bool {
  crate::ops::pointers::next_pending(space.store()).unwrap().is_none()
}

// A replica that received these rows in this order.
fn replica(rows: &[&LogRow]) -> (tempfile::TempDir, Rc<Carbon>) {
  let (directory, carbon) = device();
  for row in rows {
    let store = if row.op.key.contains("[channel]") { ROOM } else { NOTES };
    carbon.receive_in(&carbon.opened(store).unwrap(), (*row).clone()).unwrap();
  }
  (directory, carbon)
}

// What a replica holds once it has settled every op: its notes, refs and managers, and what became of each op.
fn state(carbon: &Rc<Carbon>) -> Value {
  let (room, notes) = (carbon.opened(ROOM).unwrap(), carbon.opened(NOTES).unwrap());
  until(|| settled(&room) && settled(&notes));
  let read = |db: &dyn Db, sql: &str| db.all(sql, &[]).unwrap();
  let settled = |space: &crate::ServiceStore| -> Vec<Value> { entries(space).iter().map(|op| json!([op.key, op.device, match results::of(space.store(), &op.hash).unwrap() { Some(Outcome::Applied { .. }) => json!("applied"), Some(Outcome::Refused { error, .. }) => json!(error.code), None => json!("pending") }])).collect() };
  json!({
    "notes": texts(&notes.store().reader().unwrap()).unwrap(),
    "refs": read(&room.store().reader().unwrap(), "SELECT channel FROM ref ORDER BY channel"),
    "members": read(&room.store().reader().unwrap(), "SELECT identity FROM member ORDER BY identity"),
    "manage": read(&room.store().reader().unwrap(), "SELECT manage FROM origin"),
    "settled": [settled(&room), settled(&notes)],
  })
}

// Deliver a scenario's ops in the shared order, and in each rotation of it
// and of its reverse, checking every replica settles the same, holding the
// notes and refs expected.
fn settles(name: &str, sent: &[Sent], notes: Value, refs: Value) {
  let (_directory, author) = device();
  let rows: Vec<LogRow> = sent.iter().map(|sent| row(&author, sent)).collect();
  let (_in_order, in_order) = replica(&rows.iter().collect::<Vec<_>>());
  let expected = state(&in_order);
  assert_eq!((&expected["notes"], &expected["refs"]), (&notes, &refs), "{name}: in order");
  let n = rows.len();
  let forward: Vec<usize> = (0..n).collect();
  let backward: Vec<usize> = (0..n).rev().collect();
  for order in [forward, backward].iter().flat_map(|order| (0..n).map(move |at| [&order[at..], &order[..at]].concat())) {
    let (_directory, carbon) = replica(&order.iter().map(|at| &rows[*at]).collect::<Vec<_>>());
    assert_eq!(state(&carbon), expected, "{name}: delivered in order {order:?}");
  }
}

#[test]
fn a_removal_refuses_the_ops_of_the_member_past_what_the_remover_had_seen_whatever_order_they_arrive_in() {
  let bob = |seq| ("bob", "b1", seq);
  settles(
    "removed",
    &[origin(), note(10, bob(0), "seen"), reference(11, bob(1), "seen-ref"), note(15, bob(2), "unseen"), reference(16, bob(3), "unseen-ref"), removal(20, ("alice", "a1", 1), 1), note(30, bob(4), "after")],
    json!(["seen"]),
    json!([{"channel": "seen-ref"}]),
  );
}

// Two managers removing each other concurrently each cut off the other's
// removal: the later in the shared order wins on every replica, since the
// earlier is decided while the later is still undecided, and counts.
#[test]
fn of_two_managers_removing_each_other_the_later_removal_wins_whatever_order_they_arrive_in() {
  settles(
    "removing each other",
    &[origin(), note(10, ("bob", "b1", 0), "seen"), removing(16, ("bob", "b1", 1), ("alice", "a1"), 0), removal(20, ("alice", "a1", 1), 0), note(30, ("bob", "b1", 2), "after")],
    json!(["seen"]),
    json!([]),
  );
}

// Two managers removing the same member concurrently, each having seen
// its log up to a different op: the earlier in the shared order sets the
// cutoff, and the later finds it no longer a member and cuts off nothing.
#[test]
fn of_two_managers_removing_the_same_member_the_earlier_removal_decides_which_of_its_ops_stay_whatever_order_they_arrive_in() {
  let bob = |seq| ("bob", "b1", seq);
  let ops = |alice_at, dave_at| [managed_by(&["alice", "bob", "dave"]), note(10, bob(0), "seen"), note(12, bob(1), "seen by dave"), removal(alice_at, ("alice", "a1", 1), 0), removal(dave_at, ("dave", "d1", 0), 1), note(30, bob(2), "after")];
  settles("alice removes bob first", &ops(20, 21), json!(["seen"]), json!([]));
  settles("dave removes bob first", &ops(21, 20), json!(["seen", "seen by dave"]), json!([]));
}

#[test]
fn a_removal_refused_on_its_merits_cuts_off_nothing() {
  let bob = |seq| ("bob", "b1", seq);
  settles(
    "refused",
    &[origin(), note(10, bob(0), "seen"), reference(15, bob(1), "unseen-ref"), removal(20, ("carol", "c1", 0), 0), note(30, bob(2), "after")],
    json!(["after", "seen"]),
    json!([{"channel": "unseen-ref"}]),
  );
}

#[test]
fn an_identity_welcomed_back_writes_again_from_its_welcome_on() {
  let bob = |seq| ("bob", "b1", seq);
  settles(
    "welcomed back",
    &[origin(), note(10, bob(0), "seen"), removal(20, ("alice", "a1", 1), 0), note(30, bob(1), "while out"), welcome(40, 2), note(50, bob(2), "back")],
    json!(["back", "seen"]),
    json!([]),
  );
}

#[test]
fn a_revoked_device_is_cut_off_past_what_the_revoker_had_seen_and_the_identity_writes_on() {
  let revoke = making(sent(20, ("bob", "b1", 1), "POST [channel]/revoke", json!({"device": "b2"})), "cutoff", json!({"identity": "bob", "kind": "revoked", "device": "b2"}), json!({"identity": "bob", "kind": "revoked", "devices": {"b2": 0}}));
  settles(
    "revoked",
    &[origin(), note(10, ("bob", "b2", 0), "seen"), note(15, ("bob", "b2", 1), "stolen"), note(12, ("bob", "b1", 0), "phone"), revoke, note(30, ("bob", "b1", 2), "phone later"), welcome(40, 1), note(50, ("bob", "b2", 2), "stolen later")],
    json!(["phone", "phone later", "seen"]),
    json!([]),
  );
}

#[test]
fn a_removed_member_is_no_longer_a_member_or_a_manager() {
  let (_directory, author) = device();
  let rows: Vec<LogRow> = [origin(), removal(20, ("alice", "a1", 1), 0)].iter().map(|sent| row(&author, sent)).collect();
  let (_directory, carbon) = replica(&rows.iter().collect::<Vec<_>>());
  let held = state(&carbon);
  assert_eq!((&held["members"], &held["manage"]), (&json!([{"identity": "alice"}]), &json!([{"manage": "[\"alice\"]"}])));
}

#[test]
fn a_device_whose_identity_left_drops_its_copy_of_the_channel_and_each_of_its_services() {
  let (_directory, author) = device();
  let leave = making(sent(20, ("alice", "a1", 1), "POST [channel]/leave", Value::Null), "cutoff", json!({"identity": "alice", "kind": "removed"}), json!({"identity": "alice", "kind": "removed", "devices": {"a1": 0}}));
  let rows: Vec<LogRow> = [origin(), leave].iter().map(|sent| row(&author, sent)).collect();
  let (directory, carbon) = replica(&rows.iter().collect::<Vec<_>>());
  until(|| carbon.opened(ROOM).is_none());
  assert!(carbon.named(ROOM, "notes").is_err());
  let left: Vec<String> = std::fs::read_dir(carbon.directory_of(Some("alice"))).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).filter(|file| file.contains(ROOM)).collect();
  assert_eq!(left, Vec::<String>::new());
  drop(directory);
}
