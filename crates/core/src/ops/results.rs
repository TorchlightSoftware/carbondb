//! Results: what this device did with each op addressed to a service, on the
//! op's row in its store (`carbon_result`), which its pointer made pending
//! (`pointers`). An op applied commits its result with its writes; one that
//! did not apply rolls its writes back and keeps only its result, why being
//! `[@error]`'s to keep (`crate::services::error`). Either way the result
//! settles its op's outcome, and keeps the op's read set and changeset, which
//! rewind works from, and the rows it read in other stores through
//! `callsync` (`ops::reads`); the rows its changeset wrote are indexed beside
//! it by the op's place (`carbon_write`), so a read as of a place finds the
//! ops after it that wrote a row, and undoes their changes to it. Everything
//! a result depends on, but the effects its op's first run made, which travel
//! on the op's row in the log, commits with it in its store's file, so no
//! power loss keeps a result without them. Results are this device's own
//! record and never leave it; a rewind or a reconsidering forgets those of
//! the ops it undoes, which leaves them pending to run again.
//!
//! Each result also keeps the change its changeset made to the store's cell
//! hash (`crate::store::cells`), so the store's hash as of any place is what
//! its kept results start from, its service's setup and the ops pruned
//! behind a horizon (`prune`), plus the change of each op applied up to
//! there (`cells_as_of`). A late op applied in place changes no row a later op
//! touched, so its change is the same as at its place; a rewind forgets the
//! changes of the ops it undoes with their results, and records them again
//! as they run again.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

use rusqlite::types::Value as Sql;

use crate::sql::authorizer::Read;
use crate::error::Result;
use crate::ops::oplog::Outcome;
use crate::ops::pointers::{self, Pointer};
use crate::ops::reads::{self, ReadRecord};
use crate::store::cells::{CellHash, delta};
use crate::store::changeset::rows;
use crate::store::{Store, to_sql};
use crate::Db;

// An op's result in its store: what became of it, its output when it
// applied, null otherwise, the code of the error it failed with, and the
// calls it made.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OpResult {
  pub outcome: Outcome,
  pub output: Value,
  pub code: Option<String>,
  pub calls: Value,
}

impl OpResult {
  pub fn applied(output: Value, calls: Value) -> OpResult {
    OpResult { outcome: Outcome::Applied, output, code: None, calls }
  }

  // An op that did not apply: an error or a denial, and its error's code.
  pub fn failed(outcome: Outcome, code: &str, calls: Value) -> OpResult {
    OpResult { outcome, output: Value::Null, code: Some(code.to_string()), calls }
  }
}

// What last became of the ops of a channel, by hash.
pub type Outcomes = BTreeMap<String, Outcome>;

// Settle an op's row with its result: what became of it, the tables and rows
// it read, the changeset it committed, kept as bytes, and the rows it read in
// other stores; and index the rows its changeset wrote at the op's place.
// Answers what had become of it before.
pub fn record(store: &Store, hash: &str, result: &OpResult, read_set: &[Read], changeset: &[u8], read: &[ReadRecord]) -> Result<Option<Outcome>> {
  let before = outcome(store, hash)?;
  let output = result.outcome.applied().then(|| result.output.to_string());
  let columns = [json!(result.outcome.name()), json!(result.code), json!(output), json!(result.calls.to_string()), json!(json!(read_set).to_string())];
  let cells = Sql::Text(delta(changeset)?.to_hex());
  let params: Vec<Sql> = columns.iter().map(to_sql).chain([Sql::Blob(changeset.to_vec()), cells, Sql::Text(hash.to_string())]).collect();
  let settled = "UPDATE carbon_result SET pending = 0, outcome = ?, code = ?, output = ?, calls = ?, read_set = ?, changeset = ?, cells = ? WHERE hash = ?";
  if store.run_typed(settled, &params)? == 0 {
    return Err(crate::error::internal(format!("No pointer to op {hash} to settle")));
  }
  let place = pointers::get(store, hash)?.ok_or_else(|| crate::error::internal(format!("No pointer to op {hash}")))?;
  let written = "INSERT INTO carbon_write (tbl, key, time, device, hash) VALUES (?, ?, ?, ?, ?)";
  rows(changeset)?.iter().try_for_each(|row| store.run(written, &[json!(row.table), json!(row.key), json!(place.time), json!(place.device.as_deref().unwrap_or_default()), json!(hash)]).map(|_| ()))?;
  reads::record(store, &place, read)?;
  Ok(before)
}

// Add the change a setup's changeset made to the cell hash the store's kept results start from.
pub fn set_up(db: &dyn Db, changeset: &[u8]) -> Result<()> {
  add_to_base(db, delta(changeset)?)
}

// Prune the results of ops behind a horizon (`crate::ops::prune`): fold
// their changes into the cell hash the kept results start from, and drop
// their rows, with the rows they wrote and read.
pub fn prune(db: &dyn Db, hashes: &[String]) -> Result<()> {
  let listed = json!(json!(hashes).to_string());
  let changed = db.all("SELECT cells FROM carbon_result WHERE NOT pending AND hash IN (SELECT value FROM json_each(?))", std::slice::from_ref(&listed))?;
  add_to_base(db, changed.iter().map(|row| CellHash::from_hex(row["cells"].as_str().unwrap_or_default())).sum::<Result<CellHash>>()?)?;
  remove(db, hashes)
}

// Remove ops' rows, with the rows they wrote and read: their ops are no
// longer in the channel's log.
pub fn remove(db: &dyn Db, hashes: &[String]) -> Result<()> {
  let listed = json!(json!(hashes).to_string());
  ["carbon_result", "carbon_write"].iter().try_for_each(|table| db.run(&format!("DELETE FROM {table} WHERE hash IN (SELECT value FROM json_each(?))"), std::slice::from_ref(&listed)).map(|_| ()))?;
  reads::forget(db, hashes)
}

// The ops a store points to placed before a time, which pruning may have dropped from the log.
pub fn pointed_before(db: &dyn Db, time: u64) -> Result<Vec<String>> {
  Ok(db.all("SELECT hash FROM carbon_result WHERE time < ?", &[json!(time)])?.iter().filter_map(|row| row["hash"].as_str().map(str::to_string)).collect())
}

fn add_to_base(db: &dyn Db, changed: CellHash) -> Result<()> {
  let cells = base_cells(db)? + changed;
  db.run("INSERT OR REPLACE INTO carbon_base (one, cells) VALUES (1, ?)", &[json!(cells.to_hex())]).map(|_| ())
}

// A store's cell hash as of a place: what its kept results start from,
// plus the change of each op applied up to and including it; as of now,
// with no place. A place behind the horizon it was pruned behind has no hash here.
pub fn cells_as_of(db: &dyn Db, place: Option<&Pointer>) -> Result<CellHash> {
  let changed = match place {
    Some(place) => db.all(
      "SELECT cells FROM carbon_result WHERE NOT pending AND (time, COALESCE(device, ''), hash) <= (?, ?, ?)",
      &[json!(place.time), json!(place.device.as_deref().unwrap_or_default()), json!(place.hash)],
    )?,
    None => db.all("SELECT cells FROM carbon_result WHERE NOT pending", &[])?,
  };
  changed.iter().map(|row| CellHash::from_hex(row["cells"].as_str().unwrap_or_default())).chain([base_cells(db)]).sum()
}

// The cell hash the store's kept results start from.
fn base_cells(db: &dyn Db) -> Result<CellHash> {
  let row = db.get("SELECT cells FROM carbon_base", &[])?;
  row["cells"].as_str().map_or(Ok(CellHash::empty()), CellHash::from_hex)
}

// Forget the results of ops undone, with the rows they wrote and read,
// leaving them pending; what last became of each stays until its next run
// settles, as it does for an op reconsidered.
pub fn forget(db: &dyn Db, hashes: &[String]) -> Result<()> {
  let listed = json!(json!(hashes).to_string());
  let unsettled = "UPDATE carbon_result SET pending = 1, output = NULL, calls = '[]', read_set = '[]', changeset = x'', cells = NULL WHERE hash IN (SELECT value FROM json_each(?))";
  db.run(unsettled, std::slice::from_ref(&listed))?;
  db.run("DELETE FROM carbon_write WHERE hash IN (SELECT value FROM json_each(?))", std::slice::from_ref(&listed))?;
  reads::forget(db, hashes)
}

// Forget what became of ops a late op's rewind made pending again: they
// will see what it changed, so what became of them before no longer holds.
pub fn forget_outcomes(db: &dyn Db, hashes: &[String]) -> Result<()> {
  db.run("UPDATE carbon_result SET outcome = NULL, code = NULL WHERE hash IN (SELECT value FROM json_each(?))", &[json!(json!(hashes).to_string())]).map(|_| ())
}

// The result of a settled op, if it has one.
pub fn of(db: &dyn Db, hash: &str) -> Result<Option<OpResult>> {
  let row = db.get("SELECT outcome, code, output, calls FROM carbon_result WHERE hash = ? AND NOT pending", &[json!(hash)])?;
  if row.is_null() {
    return Ok(None);
  }
  let parse = |column: &str| -> Result<Value> { Ok(serde_json::from_str(row[column].as_str().unwrap_or("null"))?) };
  Ok(Some(OpResult { outcome: serde_json::from_value(row["outcome"].clone())?, output: parse("output")?, code: row["code"].as_str().map(str::to_string), calls: parse("calls")? }))
}

// What last became of an op here, or none yet: kept while it is
// reconsidered, until its next run settles; forgotten by a late op's rewind.
pub fn outcome(db: &dyn Db, hash: &str) -> Result<Option<Outcome>> {
  let row = db.get("SELECT outcome FROM carbon_result WHERE hash = ? AND outcome IS NOT NULL", &[json!(hash)])?;
  Ok(row.get("outcome").map(|outcome| serde_json::from_value(outcome.clone())).transpose()?)
}

// What last became of each of the ops given that has an outcome here.
pub fn outcomes(db: &dyn Db, hashes: &[String]) -> Result<Outcomes> {
  let rows = db.all("SELECT hash, outcome FROM carbon_result WHERE outcome IS NOT NULL AND hash IN (SELECT value FROM json_each(?))", &[json!(json!(hashes).to_string())])?;
  rows.iter().map(|row| Ok((row["hash"].as_str().unwrap_or_default().to_string(), serde_json::from_value(row["outcome"].clone())?))).collect()
}

// The ops denied here.
pub fn denied(db: &dyn Db) -> Result<Vec<String>> {
  Ok(db.all("SELECT hash FROM carbon_result WHERE outcome = 'denied'", &[])?.iter().filter_map(|row| row["hash"].as_str().map(str::to_string)).collect())
}

// Whether an op placed before a time has never settled here, or a rewind
// forgot what became of it: read from the index of pending ops.
pub fn unsettled_before(db: &dyn Db, time: u64) -> Result<bool> {
  Ok(!db.get("SELECT 1 AS unsettled FROM carbon_result WHERE pending AND outcome IS NULL AND time < ? LIMIT 1", &[json!(time)])?.is_null())
}

// The ops given that failed with an error of a code.
pub fn failed_with(db: &dyn Db, hashes: &[String], code: &str) -> Result<Vec<String>> {
  let rows = db.all("SELECT hash FROM carbon_result WHERE code = ? AND hash IN (SELECT value FROM json_each(?))", &[json!(code), json!(json!(hashes).to_string())])?;
  Ok(rows.iter().filter_map(|row| row["hash"].as_str().map(str::to_string)).collect())
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ops::reads::tests::{MEMBER, apply, place, store};
  use crate::store::changeset::Row;

  // What an op's row says of it: pending, and its outcome.
  fn state(db: &dyn Db, hash: &str) -> (bool, Option<Outcome>) {
    let row = db.get("SELECT pending FROM carbon_result WHERE hash = ?", &[json!(hash)]).unwrap();
    (row["pending"] == json!(1), outcome(db, hash).unwrap())
  }

  // An op's row is pending from its pointer, settled by its result, and
  // pending again as it is undone: reconsidered, it keeps its last outcome
  // until it settles again; a late op's rewind forgets that too.
  #[test]
  fn an_ops_row_is_pending_until_settled_and_keeps_its_last_outcome_until_a_rewind_forgets_it() {
    let (_directory, store) = store(MEMBER);
    pointers::write(&store, &place("join", 10)).unwrap();
    assert_eq!(state(&store, "join"), (true, None), "pointed to");
    store.begin_write().unwrap();
    store.run_batch("INSERT INTO member VALUES ('ann', NULL)").unwrap();
    let changeset = store.changeset().unwrap();
    let read = [ReadRecord { read_store: "roles".into(), row: Row { table: "role".into(), key: r#"["ann"]"#.into() }, row_hash: "h".into() }];
    assert_eq!(record(&store, "join", &OpResult::applied(json!(null), json!([])), &[], &changeset, &read).unwrap(), None, "nothing before");
    store.end_write(true).unwrap();
    assert_eq!(state(&store, "join"), (false, Some(Outcome::Applied)), "settled");
    assert_eq!(pointers::next_pending(&store).unwrap(), None);
    assert_eq!(reads::recorded(&store).unwrap().len(), 1, "with what it read");
    store.write(|db| forget(db, &["join".to_string()])).unwrap();
    assert_eq!(state(&store, "join"), (true, Some(Outcome::Applied)), "reconsidered, its last outcome kept");
    assert_eq!((of(&store, "join").unwrap(), reads::recorded(&store).unwrap().len()), (None, 0), "no result, nothing read");
    assert!(unsettled_before(&store, 20).is_ok_and(|unsettled| !unsettled), "it has an outcome still");
    store.write(|db| forget_outcomes(db, &["join".to_string()])).unwrap();
    assert_eq!(state(&store, "join"), (true, None), "rewound");
    assert!(unsettled_before(&store, 20).unwrap() && !unsettled_before(&store, 10).unwrap());
    assert_eq!(pointers::next_pending(&store).unwrap().as_deref(), Some("join"));
  }

  // A failure keeps its error's code, and settling again answers what became of the op before.
  #[test]
  fn a_failed_op_keeps_its_errors_code_and_settling_again_answers_its_last_outcome() {
    let (_directory, store) = store(MEMBER);
    pointers::write(&store, &place("join", 10)).unwrap();
    let failed = OpResult::failed(Outcome::Error, "CAUSE_FAILED", json!([]));
    store.write(|db| record(db, "join", &failed, &[], &[], &[])).unwrap();
    assert_eq!(failed_with(&store, &["join".to_string()], "CAUSE_FAILED").unwrap(), ["join"]);
    assert_eq!(of(&store, "join").unwrap(), Some(failed));
    store.write(|db| forget(db, &["join".to_string()])).unwrap();
    let before = store.write(|db| record(db, "join", &OpResult::applied(json!(1), json!([])), &[], &[], &[])).unwrap().0;
    assert_eq!((before, failed_with(&store, &["join".to_string()], "CAUSE_FAILED").unwrap()), (Some(Outcome::Error), vec![]));
  }

  // The next pending op is read from the index of pending ops, never by
  // reading every op's row, however many have settled.
  #[test]
  fn the_next_pending_op_is_read_from_the_index_of_pending_ops() {
    let (_directory, store) = store(MEMBER);
    apply(&store, &place("settled", 5), "INSERT INTO member VALUES ('ann', NULL)");
    let plan = store.all("EXPLAIN QUERY PLAN SELECT hash FROM carbon_result WHERE pending ORDER BY time, device, hash LIMIT 1", &[]).unwrap();
    let steps: Vec<&str> = plan.iter().filter_map(|step| step["detail"].as_str()).collect();
    assert_eq!(steps, ["SCAN carbon_result USING INDEX carbon_result_pending"]);
  }
}
