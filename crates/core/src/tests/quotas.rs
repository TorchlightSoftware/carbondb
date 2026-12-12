//! A service's quota: the work each call may do, its statements' VM steps
//! among it, counted the same on every device, so an op that does too much is
//! refused alike wherever it runs. A service's statements make and read no
//! value longer than 2 MB; the core's own record of an op may be longer.

use super::*;
use crate::testing::personal_notes;

// A statement counting to `n`, a step or so for each number.
fn count_to(n: u64) -> Value {
  json!({"query": format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {n}) SELECT count(*) AS counted FROM n")})
}

// A statement counting forever.
fn count_forever() -> Value {
  json!({"query": "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT count(*) FROM n"})
}

#[test]
fn an_op_whose_statements_do_more_work_than_its_quota_is_refused_with_nothing_it_wrote() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let notes = personal_notes(&carbon, &identity);
  let error = call_now(&carbon, &notes, &actor(&identity), "POST [notes]/run", json!({"do": [{"insert": "a"}, count_forever()]})).unwrap_err();
  assert_eq!((error.status, error.code.as_str()), (422, "QUOTA_EXCEEDED"));
  assert_eq!(texts(notes.store()).unwrap(), json!([]));
  assert_eq!(outcomes(&notes), vec![Err(422)]);
}

// The same op from another device is refused the same way here: the count
// does not depend on the device.
#[test]
fn an_op_over_its_quota_is_refused_alike_when_it_arrives_from_another_device() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let notes = personal_notes(&carbon, &identity);
  arrives(&carbon, &notes, json!([{"insert": "a"}, count_forever()]), 1);
  arrives(&carbon, &notes, json!([{"insert": "b"}, count_to(1000)]), 2);
  assert_eq!(outcomes(&notes), vec![Err(422), Ok(())]);
  assert_eq!(texts(notes.store()).unwrap(), json!(["b"]));
}

// One count fits the quota and two do not: an op and the calls it makes
// inside it, here to its own service, share one quota.
#[test]
fn an_op_and_the_calls_it_makes_inside_it_share_its_quota() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let notes = personal_notes(&carbon, &identity);
  let once = json!({"do": [count_to(100_000)]});
  assert_eq!(call_now(&carbon, &notes, &actor(&identity), "POST [notes]/run", once.clone()).unwrap().value, json!([[{"counted": 100_000}]]));
  let twice = json!({"do": [count_to(100_000), {"call": "POST [notes]/run", "input": once}]});
  assert_eq!(call_now(&carbon, &notes, &actor(&identity), "POST [notes]/run", twice).unwrap_err().code, "QUOTA_EXCEEDED");
}

#[test]
fn a_service_makes_no_value_longer_than_2_mb_though_the_core_records_longer_ops() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let notes = personal_notes(&carbon, &identity);
  let run = |script: Value| call_now(&carbon, &notes, &actor(&identity), "POST [notes]/run", json!({"do": [script]}));
  assert_eq!(run(json!({"query": "SELECT length(zeroblob(2000000)) AS bytes"})).unwrap().value, json!([[{"bytes": 2_000_000}]]));
  let refused = run(json!({"query": "SELECT length(zeroblob(2000001)) AS bytes"})).unwrap_err();
  assert!(refused.message.contains("too big"), "{refused:?}");
  run(json!({"query": "INSERT INTO note (id, text) SELECT 'n' || value, hex(zeroblob(900000)) FROM json_each('[1, 2, 3]')"})).unwrap();
  let op = entries(&notes).pop().unwrap();
  let Some(OpResult { outcome: Outcome::Applied, .. }) = results::of(notes.store(), &op.hash).unwrap() else { panic!("applied") };
  let changeset = notes.store().get("SELECT length(changeset) AS bytes FROM carbon_result WHERE hash = ?", &[json!(op.hash)]).unwrap();
  assert!(changeset["bytes"].as_u64().unwrap() > 5_000_000, "the op's changeset, kept by the core: {changeset}");
  assert_eq!(notes.store().reader().unwrap().all("SELECT id FROM note ORDER BY id", &[]).unwrap().len(), 3);
}
