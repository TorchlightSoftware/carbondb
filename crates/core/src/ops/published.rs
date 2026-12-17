//! What this device has to publish of its own ops: the log is the outbox. An
//! own op is published once it has a seq, the position p2panda gave it in this
//! device's log for the channel, which p2panda hands back as it publishes it
//! (`oplog::record_seq`). An op is publishable once its outcome here is
//! applied and so is its cause's, all the way up, so a cause's calls go out
//! only once the op that made them succeeded. A rewind can make an op
//! publishable late and out of log order, which its seq, given as p2panda
//! publishes it, follows. Outcomes are kept in each op's store, so they are
//! read for the ops to publish and their causes alone (`with_causes`).

use serde_json::json;

use crate::Db;
use crate::error::Result;
use crate::ops::oplog::{self, COLUMNS, LogRow, ORDER};
use crate::ops::results::Outcomes;

// This device's ops in a channel not yet published, in the shared order.
pub fn unpublished(log: &dyn Db, device: &str) -> Result<Vec<LogRow>> {
  let sql = format!("SELECT {COLUMNS} FROM carbon_oplog WHERE device = ? AND seq IS NULL {ORDER}");
  log.all(&sql, &[json!(device)])?.into_iter().map(oplog::to_row).collect()
}

// The rows given, and the rows of every cause above them: the ops whose
// outcomes decide whether they are publishable.
pub fn with_causes(log: &dyn Db, rows: &[LogRow]) -> Result<Vec<LogRow>> {
  let mut found = rows.to_vec();
  let mut next: Vec<String> = rows.iter().filter_map(|row| row.cause.clone()).collect();
  while let Some(hash) = next.pop() {
    if found.iter().any(|row| row.op.hash == hash) {
      continue;
    }
    if let Some(cause) = oplog::row(log, &hash)? {
      next.extend(cause.cause.clone());
      found.push(cause);
    }
  }
  Ok(found)
}

// The rows given that are publishable: each applied here, and so did each cause above it.
pub fn publishable(log: &dyn Db, rows: Vec<LogRow>, outcomes: &Outcomes) -> Vec<LogRow> {
  rows.into_iter().filter(|row| succeeded(log, outcomes, row)).collect()
}

// Whether an op applied here, and so did each cause above it.
fn succeeded(log: &dyn Db, outcomes: &Outcomes, row: &LogRow) -> bool {
  let mut cause = Some(row.op.hash.clone());
  while let Some(hash) = cause {
    if !outcomes.get(&hash).is_some_and(|outcome| outcome.applied()) {
      return false;
    }
    cause = oplog::row(log, &hash).ok().flatten().and_then(|row| row.cause);
  }
  true
}
