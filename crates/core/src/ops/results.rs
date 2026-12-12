//! Results: what this device did with each op in its op log, keyed by the op's
//! hash. An op applied commits its result with its writes; one that did not
//! apply rolls its writes back and keeps only its result, why being
//! `[@error]`'s to keep (`crate::services::error`). Each result also
//! keeps the op's read set and changeset, which rewind works from; the rows
//! its changeset wrote are indexed beside it by the op's place
//! (`carbon_write`), so a read as of a place finds the ops after it that wrote
//! a row, and undoes their changes to it (`ops::reads`). Results are this
//! device's own record and never leave it; a rewind forgets those of the ops
//! it undoes, which leaves them pending to run again.

use serde::Serialize;
use serde_json::{Value, json};

use rusqlite::types::Value as Sql;

use crate::sql::authorizer::Read;
use crate::error::Result;
use crate::ops::oplog::Outcome;
use crate::store::changeset::rows;
use crate::store::{Store, to_sql};
use crate::Db;

// An op's result in its store: what became of it, its output when it
// applied, null otherwise, and the calls it made.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OpResult {
  pub outcome: Outcome,
  pub output: Value,
  pub calls: Value,
}

// Record what became of an op, with the tables and rows it read and the
// changeset it committed, kept as bytes; and index the rows its changeset
// wrote at the op's place, which its pointer holds.
pub fn record(store: &Store, hash: &str, result: &OpResult, read_set: &[Read], changeset: &[u8]) -> Result<()> {
  let output = result.outcome.applied().then(|| result.output.to_string());
  let columns = [json!(hash), json!(result.outcome.name()), json!(output), json!(result.calls.to_string()), json!(json!(read_set).to_string())];
  let params: Vec<Sql> = columns.iter().map(to_sql).chain([Sql::Blob(changeset.to_vec())]).collect();
  store.run_typed("INSERT INTO carbon_result (hash, outcome, output, calls, read_set, changeset) VALUES (?, ?, ?, ?, ?, ?)", &params)?;
  let written = "INSERT INTO carbon_write (tbl, key, time, device, hash) SELECT ?, ?, time, COALESCE(device, ''), hash FROM carbon_pointer WHERE hash = ?";
  rows(changeset)?.iter().try_for_each(|row| store.run(written, &[json!(row.table), json!(row.key), json!(hash)]).map(|_| ()))
}

// Forget the results of ops a rewind undid, and the rows they wrote, leaving them pending.
pub fn forget(db: &dyn Db, hashes: &[String]) -> Result<()> {
  hashes.iter().try_for_each(|hash| {
    db.run("DELETE FROM carbon_result WHERE hash = ?", &[json!(hash)])?;
    db.run("DELETE FROM carbon_write WHERE hash = ?", &[json!(hash)]).map(|_| ())
  })
}

// The result of an op, if it has one.
pub fn of(db: &dyn Db, hash: &str) -> Result<Option<OpResult>> {
  let row = db.get("SELECT outcome, output, calls FROM carbon_result WHERE hash = ?", &[json!(hash)])?;
  if row.is_null() {
    return Ok(None);
  }
  let parse = |column: &str| -> Result<Value> { Ok(serde_json::from_str(row[column].as_str().unwrap_or("null"))?) };
  Ok(Some(OpResult { outcome: serde_json::from_value(row["outcome"].clone())?, output: parse("output")?, calls: parse("calls")? }))
}
