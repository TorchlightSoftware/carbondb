//! Horizons as ops apply: the chain of horizons a channel decided
//! (`carbondb_svc_channel::horizons`), read from its `[channel]` store, and
//! the ops they refuse. A horizon refuses an op timed before its `as_of`
//! whose seq is above its device's cutline, or whose device it has none for:
//! an op written past the window, which every replica refuses alike, before
//! it runs (`crate::calls::dispatch`), as an error under a code only the core
//! gives. A horizon never changes back once it is decided, so neither does
//! such an error; one an exclusion undoes stops the channel on this device
//! (`crate::calls::horizons`). Only the device that made a refused op keeps
//! why in `[@error]`; its peers drop it.
//!
//! The chain is read from `[channel]`'s tables rather than the log, since a
//! horizon holds only by what `[channel]` decided at its place: which link it
//! follows, and which exclusions undid it. Ops with no device, the system's,
//! are never refused.

use std::collections::BTreeMap;

use carbondb_svc_channel::horizons::{self, Decided, Evidence, Head, Proposal};
use serde_json::json;

use crate::Db;
use crate::error::{BEHIND_HORIZON, Result, ServiceError};
use crate::ops::oplog::LogRow;

// The horizons a channel decided, after its origin, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Horizons {
  pub decided: Vec<Decided>,
}

impl Horizons {
  // Read them from a channel's `[channel]` store.
  pub fn read(channel: &dyn Db) -> Result<Horizons> {
    let chain = horizons::chain(channel)?;
    Ok(Horizons { decided: chain.into_iter().skip(1).collect() })
  }

  // The first horizon that refuses an op, if one does.
  pub fn refusing(&self, row: &LogRow) -> Option<&Decided> {
    let device = row.op.device.as_deref()?;
    self.decided.iter().find(|horizon| row.op.time < horizon.as_of && above(&horizon.cutline, device, row.seq))
  }

  // Why a horizon refuses an op, if one does.
  pub fn refuses(&self, row: &LogRow) -> Option<ServiceError> {
    self.refusing(row).map(behind)
  }

  // The latest `as_of` among them: no op from it on is ever refused.
  pub fn as_of(&self) -> Option<u64> {
    self.decided.last().map(|horizon| horizon.as_of)
  }

  // Whether one of them is the horizon named.
  pub fn holds(&self, hash: &str) -> bool {
    self.decided.iter().any(|horizon| horizon.hash == hash)
  }
}

// A channel's log as this device holds it before a time, as a proposal
// covers it: per device, the seq of its last op before then, and the
// latest it holds, with the identity its ops carry. Only published ops,
// which have seqs, count.
pub fn held_before(log: &dyn Db, as_of: u64) -> Result<(BTreeMap<String, u64>, BTreeMap<String, Head>)> {
  let cut = log.all("SELECT device, MAX(seq) AS seq FROM carbon_oplog WHERE seq IS NOT NULL AND time < ? GROUP BY device", &[json!(as_of)])?;
  let cutline = cut.iter().filter_map(|row| Some((row["device"].as_str()?.to_string(), row["seq"].as_u64()?))).collect();
  let latest = log.all("SELECT device, author, MAX(seq) AS seq FROM carbon_oplog WHERE seq IS NOT NULL GROUP BY device", &[])?;
  let heads = latest.iter().filter_map(|row| Some((row["device"].as_str()?.to_string(), Head { identity: row["author"].as_str()?.to_string(), seq: row["seq"].as_u64()? }))).collect();
  Ok((cutline, heads))
}

// How many ops a channel's log holds timed from one time and before another: those a horizon would cover that its predecessor did not.
pub fn ops_between(log: &dyn Db, from: u64, before: u64) -> Result<u64> {
  Ok(log.get("SELECT COUNT(*) AS n FROM carbon_oplog WHERE time >= ? AND time < ?", &[json!(from), json!(before)])?["n"].as_u64().unwrap_or_default())
}

// Whether a channel's log holds an op timed before a time that has not
// settled as the log alone can tell: this device's own not yet published,
// which a horizon would otherwise refuse, or one addressed to none of the
// services given, the channel's, which has no store to settle in yet. What
// became of the rest each op's store says (`crate::calls::outcomes`).
pub fn unsettled_in_log_before(log: &dyn Db, as_of: u64, services: &[String]) -> Result<bool> {
  let unsettled = "SELECT 1 AS unsettled FROM carbon_oplog WHERE time < ? AND ((seq IS NULL AND device IS NOT NULL) OR service NOT IN (SELECT value FROM json_each(?))) LIMIT 1";
  Ok(!log.get(unsettled, &[json!(as_of), json!(json!(services).to_string())])?.is_null())
}

// The proposal this device promised in the round after a horizon, if it promised one.
pub fn promised(log: &dyn Db, last_horizon: &str) -> Result<Option<Proposal>> {
  let row = log.get("SELECT proposal FROM carbon_promise WHERE last_horizon = ?", &[json!(last_horizon)])?;
  Ok(row["proposal"].as_str().map(serde_json::from_str).transpose()?)
}

// Keep this device's promise, before its endorsement goes out.
pub fn promise(log: &dyn Db, proposal: &Proposal) -> Result<()> {
  log.run("INSERT INTO carbon_promise (last_horizon, proposal) VALUES (?, ?)", &[json!(proposal.last_horizon), json!(json!(proposal).to_string())]).map(|_| ())
}

// Keep evidence of a device found signing twice.
pub fn keep_evidence(log: &dyn Db, evidence: &Evidence) -> Result<()> {
  log.run("INSERT OR IGNORE INTO carbon_evidence (device, last_horizon, evidence) VALUES (?, ?, ?)", &[json!(evidence.device), json!(evidence.last_horizon), json!(json!(evidence).to_string())]).map(|_| ())
}

// The evidence this device holds of devices found signing twice.
pub fn evidence(log: &dyn Db) -> Result<Vec<Evidence>> {
  log.all("SELECT evidence FROM carbon_evidence ORDER BY device, last_horizon", &[])?.iter().map(|row| Ok(serde_json::from_str(row["evidence"].as_str().unwrap_or("null"))?)).collect()
}

// Whether an op of a device at a seq sits above a horizon's cutline for it:
// past its seq there, or of a device it has none for, or of this device and
// not yet published, so with no seq yet.
fn above(cutline: &BTreeMap<String, u64>, device: &str, seq: Option<u64>) -> bool {
  match (cutline.get(device), seq) {
    (Some(cut), Some(seq)) => seq > *cut,
    _ => true,
  }
}

// Why a horizon refuses an op.
fn behind(horizon: &Decided) -> ServiceError {
  ServiceError::new(410, BEHIND_HORIZON, format!("This op was made before horizon {}'s as_of, {}, and its device's log reached past what the horizon covers: it was written offline past the channel's window", horizon.hash, horizon.as_of))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ops::op::stamp;
  use crate::{Actor, Call, Routing};
  use serde_json::json;
  use std::collections::BTreeSet;

  fn horizon(as_of: u64, cutline: &[(&str, u64)]) -> Decided {
    Decided { hash: format!("h{as_of}"), last_horizon: None, as_of, cutline: cutline.iter().map(|(device, seq)| (device.to_string(), *seq)).collect(), heads: BTreeMap::new(), stores: BTreeMap::new(), managers: vec![], electorate: BTreeSet::new() }
  }

  fn op(device: Option<&str>, time: u64, seq: Option<u64>) -> LogRow {
    let actor = Actor { identity: Some("ann".into()), device: device.map(str::to_string) };
    LogRow { seq, ..LogRow::new(stamp(&actor, &Call::from_key("POST [notes]/run").unwrap(), &json!({}), "v1", time)) }
  }

  #[test]
  fn a_horizon_refuses_an_op_before_its_as_of_above_its_devices_cutline() {
    let horizons = Horizons { decided: vec![horizon(100, &[("a1", 5)]), horizon(200, &[("a1", 9), ("b1", 3)])] };
    let cases = [
      ("at the cutline, before as_of", op(Some("a1"), 50, Some(5)), None),
      ("above the cutline, before as_of", op(Some("a1"), 50, Some(6)), Some("h100")),
      ("above the first cutline, below the second", op(Some("a1"), 150, Some(8)), None),
      ("a device the horizon has no cutline for", op(Some("c1"), 150, Some(1)), Some("h200")),
      ("not yet published", op(Some("b1"), 150, None), Some("h200")),
      ("from the last as_of on", op(Some("c1"), 200, Some(1)), None),
      ("the system's, with no device", op(None, 10, None), None),
    ];
    for (why, row, refusing) in cases {
      assert_eq!(horizons.refusing(&row).map(|horizon| horizon.hash.as_str()), refusing, "{why}");
      assert_eq!(horizons.refuses(&row).map(|error| error.code), refusing.map(|_| BEHIND_HORIZON.to_string()), "{why}");
    }
  }
}
