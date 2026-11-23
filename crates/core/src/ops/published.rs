//! What this device has to publish of its own ops: the log is the outbox. An
//! own op is published once it has a seq, the position p2panda gave it in this
//! device's log for the channel, which p2panda hands back as it publishes it
//! (`oplog::record_seq`). An op is publishable once its outcome here is
//! applied and so is its cause's, all the way up, so a cause's calls go out
//! only once the op that made them succeeded. A rewind can make an op
//! publishable late and out of log order, which its seq, given as p2panda
//! publishes it, follows.

use std::collections::BTreeSet;

use serde_json::json;

use crate::Db;
use crate::error::Result;
use crate::ops::oplog::{self, COLUMNS, LogRow, ORDER};

// This device's ops in a channel not yet published that are publishable, in the shared order.
pub fn unpublished(log: &dyn Db, device: &str) -> Result<Vec<LogRow>> {
  let sql = format!("SELECT {COLUMNS} FROM carbon_oplog WHERE device = ? AND seq IS NULL {ORDER}");
  let rows = log.all(&sql, &[json!(device)])?.into_iter().map(oplog::to_row).collect::<Result<Vec<LogRow>>>()?;
  let applied = oplog::applied(log)?;
  Ok(rows.into_iter().filter(|row| succeeded(log, &applied, row)).collect())
}

// Whether an op applied here, and so did each cause above it.
fn succeeded(log: &dyn Db, applied: &BTreeSet<String>, row: &LogRow) -> bool {
  let mut cause = Some(row.op.hash.clone());
  while let Some(hash) = cause {
    if !applied.contains(&hash) {
      return false;
    }
    cause = oplog::row(log, &hash).ok().flatten().and_then(|row| row.cause);
  }
  true
}
