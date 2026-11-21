//! Only side effects are timed. A call another service makes, its `call`
//! effect, must settle within the caller's timeout for `call`; no op or GET
//! has a deadline of its own, so how fast a device runs never decides an op.

use super::*;
use crate::testing::{NOTES_TIMEOUT, hung, later, personal_notes, register_script, timed};

// A personal channel running `[other]` beside `[notes]`, which calls it.
fn with_other() -> (tempfile::TempDir, Rc<crate::Carbon>, crate::testing::Timers, crate::Identity, Rc<crate::ServiceStore>, Rc<crate::ServiceStore>) {
  let (directory, carbon, timers) = timed();
  register_script(&carbon, "other", &[]);
  let identity = alice(&carbon);
  on(&carbon, &identity.personal, &identity, "POST [@carbon]/services", json!({"name": "other"})).unwrap();
  let (notes, other) = (personal_notes(&carbon, &identity), service(&carbon, &identity.personal, "other"));
  (directory, carbon, timers, identity, notes, other)
}

// `[notes]` calling `key` with `input`, catching what it fails with.
fn calling(key: &str, input: Value) -> Value {
  json!({"do": [{"call": key, "input": input, "catch": true}]})
}

#[test]
fn an_op_another_service_calls_that_outlives_the_callers_timeout_rolls_back_and_the_next_applies() {
  let (_directory, carbon, timers, identity, notes, other) = with_other();
  let hanging = calling("POST [other]/run", json!({"do": [{"insert": "b"}, {"hang": true}]}));
  let answer = later(|reply| carbon.submit(&notes, actor(&identity), crate::Call::from_key("POST [notes]/run").unwrap(), hanging, reply));
  assert!(answer.borrow().is_none());
  assert_eq!(timers.delays(), [NOTES_TIMEOUT], "the caller's timeout for call; no deadline on either op");
  timers.run();
  assert_eq!(answer.borrow_mut().take().unwrap().unwrap().value, json!([{"error": 504}]), "the call's timeout is what [notes] got");
  assert_eq!(texts(other.store()).unwrap(), json!([]));
  assert_eq!(outcomes(&other).last(), Some(&Err(504)));
  call_now(&carbon, &other, &actor(&identity), "POST [other]/run", json!({"do": [{"insert": "c"}]})).unwrap();
  assert_eq!(texts(other.store()).unwrap(), json!(["c"]));
}

#[test]
fn a_get_another_service_calls_that_outlives_the_callers_timeout_answers_it_and_a_late_answer_is_dropped() {
  let (_directory, carbon, timers, identity, notes, _other) = with_other();
  hung();
  let answer = later(|reply| carbon.submit(&notes, actor(&identity), crate::Call::from_key("POST [notes]/run").unwrap(), calling("GET [other]/hang", Value::Null), reply));
  timers.run();
  assert_eq!(answer.borrow_mut().take().unwrap().unwrap().value, json!([{"error": 504}]));
  let [late] = hung().try_into().ok().unwrap();
  assert!(late.settle(Ok(json!("late"))).is_ok());
  assert_eq!(late.all("SELECT text FROM note", &[]).unwrap_err().status, 500, "nothing runs inside an expired call");
}

#[test]
fn a_call_that_settles_cancels_its_deadline() {
  let (_directory, carbon, timers, identity, notes, other) = with_other();
  assert!(timers.delays().is_empty(), "creating an identity left no deadline behind");
  call_now(&carbon, &notes, &actor(&identity), "POST [notes]/run", calling("POST [other]/run", json!({"do": [{"insert": "a"}]}))).unwrap();
  assert!(timers.delays().is_empty());
  assert_eq!(texts(other.store()).unwrap(), json!(["a"]));
}

#[test]
fn a_get_reads_committed_state_while_a_write_is_still_running() {
  let (_directory, carbon, _timers) = timed();
  let identity = alice(&carbon);
  let personal = personal_notes(&carbon, &identity);
  hung();
  let write = later(|reply| carbon.submit(&personal, actor(&identity), crate::Call::from_key("POST [notes]/run").unwrap(), json!({"do": [{"insert": "a"}, {"hang": true}]}), reply));
  assert_eq!(call_now(&carbon, &personal, &actor(&identity), "GET [notes]/texts", Value::Null).unwrap().value, json!([]));
  let [writing] = hung().try_into().ok().unwrap();
  writing.settle(Ok(json!("done"))).unwrap();
  assert!(write.borrow_mut().take().unwrap().is_ok());
  assert_eq!(call_now(&carbon, &personal, &actor(&identity), "GET [notes]/texts", Value::Null).unwrap().value, json!(["a"]));
}

// An op made here or received from another device runs however long it takes
// this device: no deadline refuses it, so a slow device applies what a fast one did.
#[test]
fn no_op_has_a_deadline_so_a_slow_device_never_refuses_one() {
  let (_directory, carbon, timers) = timed();
  let identity = alice(&carbon);
  let personal = personal_notes(&carbon, &identity);
  hung();
  let made = later(|reply| carbon.submit(&personal, actor(&identity), crate::Call::from_key("POST [notes]/run").unwrap(), json!({"do": [{"insert": "here"}, {"hang": true}]}), reply));
  arrives(&carbon, &personal, json!([{"insert": "received"}, {"hang": true}]), crate::ops::clock::wall() + 1000);
  for _ in ["made here", "received"] {
    assert!(timers.delays().is_empty(), "no deadline");
    timers.pass(std::time::Duration::from_secs(60));
    let [running] = hung().try_into().ok().unwrap();
    running.settle(Ok(json!([]))).unwrap();
  }
  assert!(made.borrow_mut().take().unwrap().is_ok());
  assert_eq!(outcomes(&personal), vec![Ok(()), Ok(())]);
  assert_eq!(texts(personal.store()).unwrap(), json!(["here", "received"]));
}
