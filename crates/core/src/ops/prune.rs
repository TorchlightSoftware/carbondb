//! Pruning a channel's history behind a decided horizon (`horizons`): its
//! op log rows up to each device's cutline, and in each store their rows,
//! with their results, the changesets a rewind would undo, and the rows they
//! wrote and read, each result's change to the store's cell hash folded into
//! what it starts from (`results::prune`). Tables stay: pruning removes
//! history, not data. The log is pruned first, on disk before any store
//! prunes, and a store holding ops placed before the horizon's `as_of` that
//! the log no longer holds prunes them as it opens, so a prune a crash or a
//! power loss cut short ends then (`crate::calls::recovery`).
//! Nothing behind a horizon runs or is undone again, since every op behind
//! it settled alike everywhere and any op arriving late behind it is refused.
//!
//! Of the ops there that did not apply, this device keeps its own, with
//! their `[@error]` entries, for its app to drop or make again; the other
//! devices' go with theirs. A device prunes behind a horizon only once it
//! holds each device's log up to the horizon's cutline for it, and every op
//! there has settled here; never by its clock. Which horizon it last pruned
//! behind is kept (`carbon_pruned`), so a horizon an exclusion undoes after
//! stops the channel here (`crate::calls::horizons`).
//!
//! The node's p2panda store keeps each device's log from its cutline op on
//! (`crate::nodes::store`). A device that took a log from a peer pruned
//! that far checks no log there starts later than a horizon's cutlines
//! leave out (`withheld`): a later start means a peer withheld the ops
//! between, which neither a snapshot nor any log here holds.

use std::collections::BTreeMap;

use serde_json::json;

use crate::Db;
use crate::error::Result;
use crate::ops::oplog::{self, COLUMNS, LogRow};
use crate::ops::results::Outcomes;

// The horizon this device last pruned behind, the op that recorded it, and its `as_of`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pruned {
  pub horizon: String,
  pub op: String,
  pub as_of: u64,
}

// The horizon a channel's log was last pruned behind, if any.
pub fn behind(log: &dyn Db) -> Result<Option<Pruned>> {
  let row = log.get("SELECT horizon, op, as_of FROM carbon_pruned", &[])?;
  Ok((!row.is_null()).then(|| Pruned { horizon: text(&row, "horizon"), op: text(&row, "op"), as_of: row["as_of"].as_u64().unwrap_or_default() }))
}

// Whether a log holds each device's ops up to its cutline: p2panda hands
// each device's log over in order, so holding the op at a seq holds every
// one before it.
pub fn holds_to(log: &dyn Db, cutline: &BTreeMap<String, u64>) -> Result<bool> {
  let held = log.all("SELECT device, MAX(seq) AS seq FROM carbon_oplog WHERE seq IS NOT NULL GROUP BY device", &[])?;
  let held: BTreeMap<String, u64> = held.iter().filter_map(|row| Some((text(row, "device"), row["seq"].as_u64()?))).collect();
  Ok(cutline.iter().all(|(device, cut)| held.get(device).is_some_and(|seq| seq >= cut)))
}

// The ops a horizon's cutlines cover in a log: each device's up to its cutline.
pub fn covered(log: &dyn Db, cutline: &BTreeMap<String, u64>) -> Result<Vec<LogRow>> {
  let sql = format!("SELECT {} FROM carbon_oplog o JOIN json_each(?) cut ON cut.key = o.device WHERE o.seq <= cut.value", qualified());
  log.all(&sql, &[json!(json!(cutline).to_string())])?.into_iter().map(oplog::to_row).collect()
}

// The log's columns, read from its rows as `o`.
fn qualified() -> String {
  COLUMNS.split(", ").map(|column| format!("o.{column}")).collect::<Vec<_>>().join(", ")
}

// The ops a horizon's cutlines let this device prune, of those they cover:
// every device's, but this device's own that did not apply. None when one
// of them has not settled here yet.
pub fn prunable(covered: &[LogRow], outcomes: &Outcomes, own: Option<&str>) -> Option<Vec<String>> {
  if covered.iter().any(|row| !outcomes.contains_key(&row.op.hash)) {
    return None;
  }
  let kept = |row: &&LogRow| row.op.device.as_deref() == own && outcomes.get(&row.op.hash).is_some_and(|outcome| !outcome.applied());
  Some(covered.iter().filter(|row| !kept(row)).map(|row| row.op.hash.clone()).collect())
}

// Drop pruned ops from a channel's log, and record the horizon pruned behind; written in one transaction.
pub fn drop_from_log(log: &dyn Db, hashes: &[String], pruned: &Pruned) -> Result<()> {
  let hashes = json!(json!(hashes).to_string());
  log.run("DELETE FROM carbon_oplog WHERE hash IN (SELECT value FROM json_each(?))", std::slice::from_ref(&hashes))?;
  log.run("INSERT OR REPLACE INTO carbon_pruned (one, horizon, op, as_of) VALUES (1, ?, ?, ?)", &[json!(pruned.horizon), json!(pruned.op), json!(pruned.as_of)])?;
  Ok(())
}

// The devices whose log in a node's store starts past where a horizon's
// cutlines leave off: a device's log may start at or before the op after
// its cutline, and a device the cutlines do not name, at its first op.
pub fn withheld(starts: &BTreeMap<String, u64>, cutline: &BTreeMap<String, u64>) -> Vec<String> {
  let first_after = |device: &str| cutline.get(device).map_or(0, |seq| seq + 1);
  starts.iter().filter(|(device, start)| **start > first_after(device)).map(|(device, _)| device.clone()).collect()
}

fn text(row: &serde_json::Value, column: &str) -> String {
  row[column].as_str().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_log_starting_past_where_the_cutlines_leave_off_was_withheld() {
    let cutline: BTreeMap<String, u64> = [("phone".to_string(), 4)].into();
    let cases = [("at its cutline op", "phone", 4, false), ("right after it", "phone", 5, false), ("before it, not yet pruned", "phone", 0, false), ("past the op after it", "phone", 6, true), ("a device the cutlines do not name, from its first op", "tablet", 0, false), ("one the cutlines do not name, past its first op", "tablet", 1, true)];
    for (why, device, start, withholds) in cases {
      let starts: BTreeMap<String, u64> = [(device.to_string(), start)].into();
      assert_eq!(withheld(&starts, &cutline) == vec![device.to_string()], withholds, "{why}");
    }
  }

  fn covered_by(hash: &str, device: &str) -> LogRow {
    LogRow::new(crate::Op::new("POST [notes]/run".into(), serde_json::Value::Null, None, Some(device.into()), String::new(), 1, hash.into()))
  }

  // Every op covered prunes once each has an outcome here, but this
  // device's own that did not apply, which it keeps for its app.
  #[test]
  fn covered_ops_prune_once_each_has_settled_but_this_devices_own_that_did_not_apply() {
    use crate::ops::oplog::Outcome::{Applied, Error};
    let covered = [covered_by("mine applied", "me"), covered_by("mine failed", "me"), covered_by("theirs failed", "them")];
    let outcomes = |settled: &[(&str, crate::ops::oplog::Outcome)]| settled.iter().map(|(hash, outcome)| (hash.to_string(), *outcome)).collect::<Outcomes>();
    let all = outcomes(&[("mine applied", Applied), ("mine failed", Error), ("theirs failed", Error)]);
    assert_eq!(prunable(&covered, &all, Some("me")), Some(vec!["mine applied".to_string(), "theirs failed".to_string()]));
    assert_eq!(prunable(&covered, &outcomes(&[("mine applied", Applied), ("mine failed", Error)]), Some("me")), None, "one still to settle");
  }
}
