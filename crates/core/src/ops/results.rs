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
//!
//! Each result also keeps the change its changeset made to the store's cell
//! hash (`crate::store::cells`), so the store's hash as of any place is what
//! its kept results start from, its service's setup and the ops pruned
//! behind a horizon (`prune`), plus the change of each op applied up to
//! there (`cells_as_of`). A late op applied in place changes no row a later op
//! touched, so its change is the same as at its place; a rewind forgets the
//! changes of the ops it undoes with their results, and records them again
//! as they run again.

use serde::Serialize;
use serde_json::{Value, json};

use rusqlite::types::Value as Sql;

use crate::sql::authorizer::Read;
use crate::error::Result;
use crate::ops::oplog::Outcome;
use crate::ops::pointers::Pointer;
use crate::store::cells::{CellHash, delta};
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
  let cells = Sql::Text(delta(changeset)?.to_hex());
  let params: Vec<Sql> = columns.iter().map(to_sql).chain([Sql::Blob(changeset.to_vec()), cells]).collect();
  store.run_typed("INSERT INTO carbon_result (hash, outcome, output, calls, read_set, changeset, cells) VALUES (?, ?, ?, ?, ?, ?, ?)", &params)?;
  let written = "INSERT INTO carbon_write (tbl, key, time, device, hash) SELECT ?, ?, time, COALESCE(device, ''), hash FROM carbon_pointer WHERE hash = ?";
  rows(changeset)?.iter().try_for_each(|row| store.run(written, &[json!(row.table), json!(row.key), json!(hash)]).map(|_| ()))
}

// Add the change a setup's changeset made to the cell hash the store's kept results start from.
pub fn set_up(db: &dyn Db, changeset: &[u8]) -> Result<()> {
  add_to_base(db, delta(changeset)?)
}

// Prune the results of ops behind a horizon (`crate::ops::prune`): fold
// their changes into the cell hash the kept results start from, and drop
// them, with their pointers and the rows they wrote.
pub fn prune(db: &dyn Db, hashes: &[String]) -> Result<()> {
  let hashes = json!(json!(hashes).to_string());
  let changed = db.all("SELECT cells FROM carbon_result WHERE hash IN (SELECT value FROM json_each(?))", std::slice::from_ref(&hashes))?;
  add_to_base(db, changed.iter().map(|row| CellHash::from_hex(row["cells"].as_str().unwrap_or_default())).sum::<Result<CellHash>>()?)?;
  ["carbon_result", "carbon_pointer", "carbon_write"].iter().try_for_each(|table| db.run(&format!("DELETE FROM {table} WHERE hash IN (SELECT value FROM json_each(?))"), std::slice::from_ref(&hashes)).map(|_| ()))
}

// The ops a store points to placed before a time, which pruning may have dropped from the log.
pub fn pointed_before(db: &dyn Db, time: u64) -> Result<Vec<String>> {
  Ok(db.all("SELECT hash FROM carbon_pointer WHERE time < ?", &[json!(time)])?.iter().filter_map(|row| row["hash"].as_str().map(str::to_string)).collect())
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
      "SELECT r.cells FROM carbon_result r JOIN carbon_pointer p ON p.hash = r.hash WHERE (p.time, COALESCE(p.device, ''), p.hash) <= (?, ?, ?)",
      &[json!(place.time), json!(place.device.as_deref().unwrap_or_default()), json!(place.hash)],
    )?,
    None => db.all("SELECT cells FROM carbon_result", &[])?,
  };
  changed.iter().map(|row| CellHash::from_hex(row["cells"].as_str().unwrap_or_default())).chain([base_cells(db)]).sum()
}

// The cell hash the store's kept results start from.
fn base_cells(db: &dyn Db) -> Result<CellHash> {
  let row = db.get("SELECT cells FROM carbon_base", &[])?;
  row["cells"].as_str().map_or(Ok(CellHash::empty()), CellHash::from_hex)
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
