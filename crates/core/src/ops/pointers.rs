//! A service's pointers into its channel's log: one for each op addressed to
//! it, by hash, with what sorts it in the shared order. Each is its op's row
//! in the store (`carbon_result`), which holds what became of it once a run
//! settles it (`results`): pending until then, and pending again when it is
//! reconsidered or a rewind undoes it. The op itself is read from the
//! channel's log.

use serde_json::{Value, json};

use crate::Db;
use crate::error::Result;
use crate::ops::oplog::ORDER;

// Where an op addressed to a service sits in its shared order.
#[derive(Debug, Clone, PartialEq)]
pub struct Pointer {
  pub hash: String,
  pub time: u64,
  pub device: Option<String>,
}

impl Pointer {
  pub fn of(row: &Value) -> Pointer {
    Pointer { hash: row["hash"].as_str().unwrap_or_default().to_string(), time: row["time"].as_u64().unwrap_or_default(), device: row["device"].as_str().map(str::to_string) }
  }

  // Whether it sorts before another in the shared order.
  pub fn before(&self, other: &Pointer) -> bool {
    (self.time, self.device.as_deref().unwrap_or_default(), &self.hash) < (other.time, other.device.as_deref().unwrap_or_default(), &other.hash)
  }
}

// Point to an op, pending; a pointer already there is kept, with what became of its op.
pub fn write(db: &dyn Db, pointer: &Pointer) -> Result<()> {
  db.run("INSERT OR IGNORE INTO carbon_result (hash, time, device) VALUES (?, ?, ?)", &[json!(pointer.hash), json!(pointer.time), json!(pointer.device)])?;
  Ok(())
}

// A service's pointer to an op, if it has one.
pub fn get(db: &dyn Db, hash: &str) -> Result<Option<Pointer>> {
  let row = db.get("SELECT hash, time, device FROM carbon_result WHERE hash = ?", &[json!(hash)])?;
  Ok((!row.is_null()).then(|| Pointer::of(&row)))
}

// The first pending op, by hash, in the shared order: read from the index of
// pending ops, whose order is the shared order, since no device is '', and
// none sorts first as '' would.
pub fn next_pending(db: &dyn Db) -> Result<Option<String>> {
  let sql = "SELECT hash FROM carbon_result WHERE pending ORDER BY time, device, hash LIMIT 1";
  Ok(db.all(sql, &[])?.first().and_then(|row| row["hash"].as_str().map(str::to_string)))
}

// Whether an op placed before a place is pending.
pub fn pending_before(db: &dyn Db, place: &Pointer) -> Result<bool> {
  let sql = "SELECT 1 AS pending FROM carbon_result WHERE pending AND (time, COALESCE(device, ''), hash) < (?, ?, ?) LIMIT 1";
  Ok(!db.get(sql, &[json!(place.time), json!(place.device.as_deref().unwrap_or_default()), json!(place.hash)])?.is_null())
}

// The ops this service points to, by hash, in the shared order.
pub fn hashes(db: &dyn Db) -> Result<Vec<String>> {
  Ok(db.all(&format!("SELECT hash FROM carbon_result {ORDER}"), &[])?.iter().filter_map(|row| row["hash"].as_str().map(str::to_string)).collect())
}
