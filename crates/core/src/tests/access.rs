//! Access on a replica: a removal, a leave or a device's revocation denies
//! the ops of the devices it covers past the seq it names, whatever order
//! they arrive in, until the identity is welcomed back; a removal that fails
//! on its merits revokes nothing; and of two revocations of one device the
//! earlier decides.

use super::*;
use crate::ops::effects::Made;
use crate::ops::op::stamp;
use crate::ops::oplog::LogRow;
use crate::testing::{FOUNDER, joined, naming, opened, received, until};
use crate::{Call, Carbon};

pub(super) const ROOM: &str = "room";
pub(super) const NOTES: &str = "notes-in-room";

// An op in a scenario: when it was made, by which identity's device, at
// which seq of that device's log, its call, and the effects its first run made.
pub(super) struct Sent {
  time: u64,
  identity: String,
  device: String,
  seq: u64,
  key: &'static str,
  input: Value,
  effects: Option<Vec<Made>>,
}

pub(super) fn sent(time: u64, (identity, device, seq): (&str, &str, u64), key: &'static str, input: Value) -> Sent {
  Sent { time, identity: identity.into(), device: device.into(), seq, key, input, effects: None }
}

// A `[notes]` op inserting a note.
pub(super) fn note(time: u64, by: (&str, &str, u64), text: &str) -> Sent {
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

// The room's origin, managed by these identities, and by the founder, who
// names its `[notes]` and whom no test removes.
fn managed_by(manage: &[&str]) -> Sent {
  let manage: Vec<&str> = manage.iter().copied().chain([FOUNDER]).collect();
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
  let revocation = json!({"identity": member, "kind": "member", "devices": {device: seen}});
  let key = if member == "bob" { "DELETE [channel]/members/bob" } else { "DELETE [channel]/members/alice" };
  making(sent(time, by, key, Value::Null), "revoke", json!({"identity": member, "kind": "member"}), revocation)
}

// A ref a manager adds to the room.
fn reference(time: u64, by: (&'static str, &'static str, u64), name: &str) -> Sent {
  sent(time, by, "POST [channel]/ref", json!({"channel": name, "kind": "team", "name": name}))
}

// The row an op travels as, with its seq, stamped with the version of its service this replica runs.
pub(super) fn row(carbon: &Carbon, sent: &Sent) -> LogRow {
  let call = Call::from_key(sent.key).unwrap();
  let actor = Actor { identity: Some(sent.identity.clone()), device: Some(sent.device.clone()) };
  let package = if sent.key.contains("[channel]") { "channel" } else { "notes" };
  let op = stamp(&actor, &call, &sent.input, &carbon.services().version(package), sent.time);
  LogRow { effects: sent.effects.clone(), seq: Some(sent.seq), ..LogRow::new(op) }
}

// A fresh replica of the room, whose founder names its `[notes]` just after its origin.
fn device() -> (tempfile::TempDir, Rc<Carbon>) {
  holding_room(carbon(), "alice", (FOUNDER, 2))
}

// A device that joined the room for an identity, having received the row in
// which a manager, at a time, named its `[notes]`: it applies once the
// room's origin arrives.
pub(super) fn holding_room((directory, carbon): (tempfile::TempDir, Rc<Carbon>), identity: &str, (manager, time): (&str, u64)) -> (tempfile::TempDir, Rc<Carbon>) {
  joined(&carbon, ROOM, identity, &[naming(&carbon, manager, "notes", NOTES, time)]);
  (directory, carbon)
}

// Whether a store has settled every op it points to.
fn settled(space: &crate::ServiceStore) -> bool {
  crate::ops::pointers::next_pending(space.store()).unwrap().is_none()
}

// A replica that received these rows in this order.
fn replica(rows: &[&LogRow]) -> (tempfile::TempDir, Rc<Carbon>) {
  replica_of(device, rows)
}

// A replica a device made received these rows in this order.
pub(super) fn replica_of(device: fn() -> (tempfile::TempDir, Rc<Carbon>), rows: &[&LogRow]) -> (tempfile::TempDir, Rc<Carbon>) {
  let (directory, carbon) = device();
  rows.iter().for_each(|row| received(&carbon, ROOM, (*row).clone()));
  (directory, carbon)
}

// What a replica holds once it has settled every op: its notes, refs and managers, and what became of each op.
pub(super) fn state(carbon: &Rc<Carbon>) -> Value {
  let room = carbon.opened(ROOM).unwrap();
  let notes = opened(carbon, &room.channel, "notes");
  until(|| settled(&room) && settled(&notes));
  let read = |db: &dyn Db, sql: &str| db.all(sql, &[]).unwrap();
  let settled = |space: &crate::ServiceStore| -> Vec<Value> { entries(space).iter().map(|op| json!([op.key, op.device, match results::of(space.store(), &op.hash).unwrap().map(|result| result.outcome) { Some(Outcome::Applied) => json!("applied"), Some(outcome) => json!([outcome.name(), error_of(space, &op.hash).map(|(by, error)| (by, error.code))]), None => json!("pending") }])).collect() };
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
fn settles(name: &str, sent: &[Sent], notes: Value, refs: Value) -> Value {
  settles_on(device, name, sent, notes, refs)
}

// The same, each replica one a device made.
pub(super) fn settles_on(device: fn() -> (tempfile::TempDir, Rc<Carbon>), name: &str, sent: &[Sent], notes: Value, refs: Value) -> Value {
  let (_directory, author) = device();
  let rows: Vec<LogRow> = sent.iter().map(|sent| row(&author, sent)).collect();
  let (_in_order, in_order) = replica_of(device, &rows.iter().collect::<Vec<_>>());
  let expected = state(&in_order);
  assert_eq!((&expected["notes"], &expected["refs"]), (&notes, &refs), "{name}: in order");
  let n = rows.len();
  let forward: Vec<usize> = (0..n).collect();
  let backward: Vec<usize> = (0..n).rev().collect();
  for order in [forward, backward].iter().flat_map(|order| (0..n).map(move |at| [&order[at..], &order[..at]].concat())) {
    let (_directory, carbon) = replica_of(device, &order.iter().map(|at| &rows[*at]).collect::<Vec<_>>());
    assert_eq!(state(&carbon), expected, "{name}: delivered in order {order:?}");
  }
  expected
}

#[test]
fn a_removal_refuses_the_ops_of_the_member_past_what_the_remover_had_seen_whatever_order_they_arrive_in() {
  let bob = |seq| ("bob", "b1", seq);
  let settled = settles(
    "removed",
    &[origin(), note(10, bob(0), "seen"), reference(11, bob(1), "seen-ref"), note(15, bob(2), "unseen"), reference(16, bob(3), "unseen-ref"), removal(20, ("alice", "a1", 1), 1), note(30, bob(4), "after")],
    json!(["seen"]),
    json!([{"channel": "seen-ref"}]),
  );
  let notes: Vec<Value> = settled["settled"][1].as_array().unwrap().iter().map(|op| op[2].clone()).collect();
  assert_eq!(notes, vec![json!("applied"), json!(["denied", ["core", "DENIED"]]), json!(["denied", ["core", "DENIED"]])], "bob's notes past what alice had seen are denied by the core");
}

// Two managers removing each other concurrently each revoke the other's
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
// revocation, and the later finds it no longer a member and revokes nothing.
#[test]
fn of_two_managers_removing_the_same_member_the_earlier_removal_decides_which_of_its_ops_stay_whatever_order_they_arrive_in() {
  let bob = |seq| ("bob", "b1", seq);
  let ops = |alice_at, dave_at| [managed_by(&["alice", "bob", "dave"]), note(10, bob(0), "seen"), note(12, bob(1), "seen by dave"), removal(alice_at, ("alice", "a1", 1), 0), removal(dave_at, ("dave", "d1", 0), 1), note(30, bob(2), "after")];
  settles("alice removes bob first", &ops(20, 21), json!(["seen"]), json!([]));
  settles("dave removes bob first", &ops(21, 20), json!(["seen", "seen by dave"]), json!([]));
}

#[test]
fn a_removal_that_fails_on_its_merits_revokes_nothing() {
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

// A device of bob's revoking another, at a time, having seen it up to a seq.
fn revocation(time: u64, by: (&'static str, &'static str, u64), device: &str, seen: u64) -> Sent {
  let recorded = json!({"identity": "bob", "kind": "device", "devices": {device: seen}});
  making(sent(time, by, "POST [channel]/revoke", json!({"device": device})), "revoke", json!({"identity": "bob", "kind": "device", "device": device}), recorded)
}

#[test]
fn a_revoked_device_is_denied_past_what_the_revoker_had_seen_and_the_identity_writes_on() {
  settles(
    "revoked",
    &[origin(), note(10, ("bob", "b2", 0), "seen"), note(15, ("bob", "b2", 1), "stolen"), note(12, ("bob", "b1", 0), "phone"), revocation(20, ("bob", "b1", 1), "b2", 0), note(30, ("bob", "b1", 2), "phone later"), welcome(40, 1), note(50, ("bob", "b2", 2), "stolen later")],
    json!(["phone", "phone later", "seen"]),
    json!([]),
  );
}

// Two of bob's devices revoking a third, each having seen it up to a
// different op: the earlier in the shared order decides, and the later fails
// on its merits, so the ops only the earlier had seen stay.
#[test]
fn of_two_revocations_of_one_device_the_earlier_decides_which_of_its_ops_stay_whatever_order_they_arrive_in() {
  let ops = |laptop_at, tablet_at| [origin(), note(10, ("bob", "b2", 0), "seen"), note(12, ("bob", "b2", 1), "seen by the laptop"), revocation(laptop_at, ("bob", "b1", 0), "b2", 1), revocation(tablet_at, ("bob", "b3", 0), "b2", 0), note(30, ("bob", "b2", 2), "after")];
  settles("the laptop revokes it first", &ops(20, 21), json!(["seen", "seen by the laptop"]), json!([]));
  settles("the tablet revokes it first", &ops(21, 20), json!(["seen"]), json!([]));
}

#[test]
fn a_removed_member_is_no_longer_a_member_or_a_manager() {
  let (_directory, author) = device();
  let rows: Vec<LogRow> = [origin(), removal(20, ("alice", "a1", 1), 0)].iter().map(|sent| row(&author, sent)).collect();
  let (_directory, carbon) = replica(&rows.iter().collect::<Vec<_>>());
  let held = state(&carbon);
  assert_eq!((&held["members"], &held["manage"]), (&json!([{"identity": "alice"}, {"identity": FOUNDER}]), &json!([{"manage": "[\"alice\",\"founder\"]"}])));
}

#[test]
fn a_device_whose_identity_left_drops_its_copy_of_the_channel_and_each_of_its_services() {
  let (_directory, author) = device();
  let leave = making(sent(20, ("alice", "a1", 1), "POST [channel]/leave", Value::Null), "revoke", json!({"identity": "alice", "kind": "member"}), json!({"identity": "alice", "kind": "member", "devices": {"a1": 0}}));
  let rows: Vec<LogRow> = [origin(), leave].iter().map(|sent| row(&author, sent)).collect();
  let (directory, carbon) = replica(&rows.iter().collect::<Vec<_>>());
  until(|| carbon.opened(ROOM).is_none());
  assert!(carbon.named(ROOM, "notes").is_err());
  let left: Vec<String> = std::fs::read_dir(carbon.directory_of(Some("alice"))).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).filter(|file| file.contains(ROOM)).collect();
  assert_eq!(left, Vec::<String>::new());
  drop(directory);
}

// A device whose identity left closes the channel's stores for good as it
// drops them: an op still to run there, here the naming of `[notes]` by one
// who does not manage the room, placed after the leave, runs no more, and
// notes no refusal in `[@error]`, which would open that store again.
#[test]
fn a_device_whose_identity_left_runs_nothing_more_in_the_channel_it_dropped() {
  let (_directory, author) = device();
  let leave = making(sent(20, ("alice", "a1", 1), "POST [channel]/leave", Value::Null), "revoke", json!({"identity": "alice", "kind": "member"}), json!({"identity": "alice", "kind": "member", "devices": {"a1": 0}}));
  let rows: Vec<LogRow> = [origin(), leave].iter().map(|sent| row(&author, sent)).collect();
  let named_by_carol = || holding_room(carbon(), "alice", ("carol", 1_000));
  for order in [[0, 1], [1, 0]] {
    let (directory, carbon) = replica_of(named_by_carol, &order.iter().map(|at| &rows[*at]).collect::<Vec<_>>());
    until(|| carbon.opened(ROOM).is_none());
    let left: Vec<String> = std::fs::read_dir(carbon.directory_of(Some("alice"))).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).filter(|file| file.contains(ROOM)).collect();
    assert_eq!(left, Vec::<String>::new(), "delivered in order {order:?}");
    drop(directory);
  }
}
