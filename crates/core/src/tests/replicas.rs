//! Replicas: the same ops delivered in different orders converge on the same
//! state, as though each had applied them in the shared order.

use super::*;
use crate::ops::op::stamp;
use crate::ops::oplog::LogRow;
use crate::channels::service::Runs;
use crate::testing::{now, register_script};
use crate::{Call, Carbon, ServiceStore};

const ROOM: &str = "room";
const NOTES: &str = "notes-in-room";

// An op in a scenario: when it was made, from which of alice's devices, and its call.
struct Made {
  time: u64,
  device: &'static str,
  key: &'static str,
  input: Value,
}

fn made(time: u64, device: &'static str, key: &'static str, input: Value) -> Made {
  Made { time, device, key, input }
}

// A `[notes]` script made at `time`.
fn script(time: u64, steps: Value) -> Made {
  made(time, if time.is_multiple_of(2) { "phone" } else { "laptop" }, "POST [notes]/run", json!({"do": steps}))
}

// The row an op travels as, stamped with the version of its service this replica runs.
fn row(carbon: &Carbon, made: &Made) -> LogRow {
  let call = Call::from_key(made.key).unwrap();
  let actor = Actor { identity: Some("alice".into()), device: Some(made.device.into()) };
  LogRow::new(stamp(&actor, &call, &made.input, &carbon.services().version("notes"), made.time))
}

// A fresh replica holding the room, a channel with a `[notes]` service.
fn device() -> (tempfile::TempDir, Rc<Carbon>) {
  let (directory, carbon) = carbon();
  let room = carbon.create_channel(ROOM, "alice").unwrap();
  carbon.create_service(&room, NOTES, Runs { package: "notes".into(), name: "notes".into() }).unwrap();
  (directory, carbon)
}

fn receive(carbon: &Rc<Carbon>, row: LogRow) {
  carbon.receive_in(&carbon.opened(NOTES).unwrap(), row).unwrap();
}

// A replica that received these rows in this order.
fn replica(rows: &[&LogRow]) -> (tempfile::TempDir, Rc<Carbon>, Rc<ServiceStore>) {
  let (directory, carbon) = device();
  rows.iter().for_each(|row| receive(&carbon, (*row).clone()));
  let space = carbon.opened(NOTES).unwrap();
  (directory, carbon, space)
}

// What a replica holds: its notes, what became of each op in the shared
// order, and its running cell hash, which must be the hash of its tables read whole.
fn state(space: &ServiceStore) -> Value {
  let ops = entries(space);
  let results: Vec<Value> = ops.iter().map(|op| json!([op.key, results::of(space.store(), &op.hash).unwrap()])).collect();
  let cells = results::cells_as_of(space.store(), None).unwrap();
  assert_eq!(cells, space.store().cell_hash().unwrap(), "the running cell hash is the hash of the tables");
  json!({"notes": texts(&space.store().reader().unwrap()).unwrap(), "results": results, "cells": cells.to_hex()})
}

// A replica's cell hash as of each op's place equals the hash of a replica
// that received only the ops up to it, so the hash at a place is read off
// the results with no rebuild.
fn hashes_as_of_each_place(name: &str, rows: &[LogRow], space: &ServiceStore) {
  for op in entries(space) {
    let place = crate::channels::pointer_to(&LogRow::new(op.clone()));
    let up_to: Vec<&LogRow> = rows.iter().filter(|row| !place.before(&crate::channels::pointer_to(row))).collect();
    let (_directory, _carbon, partial) = replica(&up_to);
    assert_eq!(results::cells_as_of(space.store(), Some(&place)).unwrap(), partial.store().cell_hash().unwrap(), "{name}: as of {}", op.time);
  }
}

// Every order of the indices 0..n.
fn orders(n: usize) -> Vec<Vec<usize>> {
  match n {
    0 => vec![vec![]],
    n => orders(n - 1).into_iter().flat_map(|order| (0..n).map(move |at| [&order[..at], &[n - 1], &order[at..]].concat())).collect(),
  }
}

// Deliver a scenario's ops to a replica in every order, and check each ends
// where the replica that received them in the shared order ends, holding
// the notes expected.
fn converges(name: &str, ops: &[Made], expected: Value) {
  let (_directory, author) = device();
  let rows: Vec<LogRow> = ops.iter().map(|made| row(&author, made)).collect();
  let (_in_order, _carbon, in_order) = replica(&rows.iter().collect::<Vec<_>>());
  let settled = state(&in_order);
  assert_eq!(settled["notes"], expected, "{name}: in order");
  hashes_as_of_each_place(name, &rows, &in_order);
  for order in orders(rows.len()) {
    let delivered: Vec<&LogRow> = order.iter().map(|at| &rows[*at]).collect();
    let (_directory, _carbon, space) = replica(&delivered);
    assert_eq!(state(&space), settled, "{name}: delivered in order {order:?}");
  }
}

#[test]
fn ops_delivered_in_any_order_converge_on_the_state_of_the_shared_order() {
  let scenarios = [
    (
      "an edit made after a concurrent delete is refused everywhere",
      vec![script(10, json!([{"insert": "a"}])), script(20, json!([{"delete": "a"}])), script(30, json!([{"replace": ["a", "b"]}]))],
      json!([]),
    ),
    (
      "an edit refused before the note arrived applies once it has",
      vec![script(10, json!([{"insert": "a"}])), script(20, json!([{"replace": ["a", "b"]}]))],
      json!(["b"]),
    ),
    (
      "a read sees every op before it, whenever they arrived",
      vec![script(10, json!([{"insert": "a"}])), script(20, json!([{"insert": "b"}, {"read": true}])), script(30, json!([{"read": true}]))],
      json!(["a", "b"]),
    ),
    (
      "a value kept unique by a query, never by a constraint, is inserted only by the first op",
      vec![script(10, json!([{"unless": "a", "do": [{"insert": "a"}]}])), script(20, json!([{"unless": "a", "do": [{"insert": "a"}]}]))],
      json!(["a"]),
    ),
    (
      "an insert before an edit of another row, which the edit looked up by its key",
      vec![
        script(5, json!([{"set": ["k", "first"]}])),
        script(10, json!([{"insert": "a"}])),
        script(20, json!([{"set": ["k", "second"]}])),
      ],
      json!(["a", "second"]),
    ),
    (
      "an edit of a row by its key before the insert of that row",
      vec![script(10, json!([{"set": ["k", "edited"]}])), script(20, json!([{"set": ["k", "inserted"]}]))],
      json!(["inserted"]),
    ),
    (
      "inserts of different rows into one table",
      vec![script(10, json!([{"insert": "a"}])), script(20, json!([{"insert": "b"}])), script(30, json!([{"insert": "c"}]))],
      json!(["a", "b", "c"]),
    ),
  ];
  for (name, ops, expected) in scenarios {
    converges(name, &ops, expected);
  }
}

#[test]
fn a_watch_shows_the_state_a_rewind_settles_on() {
  let (_directory, carbon) = device();
  let seen = Rc::new(std::cell::RefCell::new(vec![]));
  let seeing = Rc::clone(&seen);
  carbon.watch(NOTES, None, "GET [notes]/texts", Rc::new(move |texts| seeing.borrow_mut().push(texts.unwrap()))).unwrap();
  receive(&carbon, row(&carbon, &script(20, json!([{"replace": ["a", "b"]}]))));
  receive(&carbon, row(&carbon, &script(10, json!([{"insert": "a"}]))));
  assert_eq!(seen.borrow().last(), Some(&json!(["b"])));
}

#[test]
fn an_op_refused_until_a_late_op_lets_it_apply_has_its_error_reverted_and_a_watch_on_it_shows_each_change() {
  let (_directory, carbon) = device();
  let seen = Rc::new(std::cell::RefCell::new(vec![]));
  let seeing = Rc::clone(&seen);
  let listed = move |refusals: crate::error::Result<Value>| -> Vec<Value> { refusals.unwrap().as_array().unwrap().iter().map(|refusal| json!([refusal["input"], refusal["reverted"].is_u64()])).collect() };
  carbon.watch(ROOM, None, "GET [@error]/all", Rc::new(move |refusals| seeing.borrow_mut().push(listed(refusals)))).unwrap();
  let edit = script(20, json!([{"replace": ["a", "b"]}]));
  receive(&carbon, row(&carbon, &edit));
  receive(&carbon, row(&carbon, &script(10, json!([{"insert": "a"}]))));

  let mut changes = seen.borrow().clone();
  changes.dedup();
  assert_eq!(changes, vec![vec![], vec![json!([edit.input, false])], vec![json!([edit.input, true])]], "refused once the edit arrives, reverted once the note it edits arrives and it applies");
}

#[test]
fn a_late_insert_of_another_row_applies_in_place_and_nothing_re_runs() {
  let (_directory, carbon) = device();
  let seen = Rc::new(std::cell::RefCell::new(vec![]));
  let seeing = Rc::clone(&seen);
  carbon.watch(NOTES, None, "GET [notes]/texts", Rc::new(move |texts| seeing.borrow_mut().push(texts.unwrap()))).unwrap();
  receive(&carbon, row(&carbon, &script(20, json!([{"insert": "b"}]))));
  receive(&carbon, row(&carbon, &script(10, json!([{"insert": "a"}]))));
  // A rewind would have shown the later insert undone, then applied again.
  assert_eq!(*seen.borrow(), vec![json!([]), json!(["b"]), json!(["a", "b"])]);
}

#[test]
fn a_late_insert_applies_in_place_before_an_edit_that_looked_up_another_row_by_its_key() {
  let (_directory, carbon) = device();
  let seen = Rc::new(std::cell::RefCell::new(vec![]));
  let seeing = Rc::clone(&seen);
  carbon.watch(NOTES, None, "GET [notes]/texts", Rc::new(move |texts| seeing.borrow_mut().push(texts.unwrap()))).unwrap();
  receive(&carbon, row(&carbon, &script(5, json!([{"set": ["k", "first"]}]))));
  receive(&carbon, row(&carbon, &script(20, json!([{"set": ["k", "second"]}]))));
  receive(&carbon, row(&carbon, &script(10, json!([{"insert": "a"}]))));
  // A rewind would have shown the edit undone, then made again.
  assert_eq!(*seen.borrow(), vec![json!([]), json!(["first"]), json!(["second"]), json!(["a", "second"])]);
}

#[test]
fn a_call_made_after_receiving_an_op_sorts_after_it() {
  let (_directory, carbon) = device();
  // A minute ahead of this device's clock, within how far clocks drift.
  let future = crate::ops::clock::wall() + 60_000;
  receive(&carbon, row(&carbon, &script(future, json!([{"insert": "a"}]))));
  let space = carbon.opened(NOTES).unwrap();
  call_now(&carbon, &space, &Actor { identity: Some("alice".into()), device: Some("pixel".into()) }, "POST [notes]/run", json!({"do": [{"read": true}]})).unwrap();
  let ops = entries(&space);
  assert!(ops[1].time > future);
  assert_eq!(results::of(space.store(), &ops[1].hash).unwrap(), Some(OpResult { outcome: Outcome::Applied, output: json!([["a"]]), calls: json!([]) }));
}

#[test]
fn a_row_whose_time_is_too_far_ahead_or_impossible_is_refused_unlogged_and_leaves_the_clock_alone() {
  let (_directory, carbon) = device();
  let wall = crate::ops::clock::wall();
  let cases = [("too far ahead, for now", wall + 3_600_000, 425), ("never", crate::ops::clock::NEVER, 400)];
  for (name, time, status) in cases {
    let refused = now(|received| carbon.receive(ROOM, row(&carbon, &script(time, json!([{"insert": "a"}]))), received));
    assert_eq!(refused.unwrap_err().status, status, "{name}");
  }
  let space = carbon.opened(NOTES).unwrap();
  assert_eq!(entries(&space).len(), 0, "nothing was logged");
  let next = carbon.stamp(&Actor::default(), &Call::from_key("POST [notes]/run").unwrap(), &json!({}), "notes").time;
  assert!(next < wall + 60_000, "the clock never took in a refused time");
}

// A `[@carbon]` op replays on every replica of its channel like any op: its
// effects' recorded outputs stand in for making them, so another replica
// creates nothing; what it holds follows from what the channel names.
#[test]
fn a_carbon_op_replays_on_another_replica_without_making_its_effects_again() {
  let (_first, one) = carbon();
  register_script(&one, "jots", &[]);
  let identity = alice(&one);
  let room = crate::testing::room_channel(&one, &identity);
  on(&one, &room, &identity, "POST [@carbon]/services", json!({"name": "jots"})).unwrap();
  let added = one.named(&room, "jots").unwrap();

  let (_second, two) = carbon();
  register_script(&two, "jots", &[]);
  let replica = two.create_channel(&room, &identity.id).unwrap();
  for row in oplog::rows(one.channel(&room).unwrap().log()).unwrap() {
    now(|received| two.receive(&room, row, received)).unwrap();
  }
  let carbon_ops = two.local_store(&replica, "carbon").unwrap();
  assert_eq!((logged(&carbon_ops), outcomes(&carbon_ops)), (vec!["POST [@carbon]/services".to_string(); 2], vec![Ok(()); 2]), "each [@carbon] op applied, replaying its recorded effects");
  assert!(!replica.store_path(&added).exists(), "replaying `create` made no store");
  assert_eq!(two.named(&room, "jots").unwrap(), added, "[channel] names the service with the id its first run created");
  let jots = service(&two, &room, "jots");
  assert!(replica.store_path(&added).exists(), "its store is opened from what the channel names");
  assert_eq!(jots.runs.package, "jots");
}
