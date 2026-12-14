//! Snapshots: a channel's replicated stores as they stood at a decided
//! horizon's `as_of`, which a device catching up starts from instead of
//! replaying a history its peers pruned (`crate::nodes::snapshots`).
//!
//! A serving device builds one on request, store by store: a copy of the
//! store's committed state, with the changesets of the ops placed from
//! `as_of` on undone, newest first, and the core's record of results
//! dropped, so the copy holds the service's tables as they stood and starts
//! its cell hash from them (`build`). Its cell hash then equals the one the
//! horizon's endorsers signed for it, which the receiver checks before it
//! keeps the copy (`check`); a store a device cannot rebuild to that hash it
//! does not serve.
//!
//! A device catching up trusts no single device for which horizon to start
//! from: it asks member devices for the last horizons they hold, and takes
//! the newest one enough identities answered with (`agreed`). How many is
//! `needed`: the default policy's `verify_min` while it knows no policy, and
//! once a snapshot verified by those hashes restores the channel's policy,
//! that policy's when it asks for more, never fewer, since a snapshot that
//! lowered it would vouch for itself; at most the member identities it could
//! hear from, so a channel of one person's devices needs one of the others.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use carbondb_service_bindings::signature::CheckBatch;
use carbondb_svc_channel::horizons::{Horizon, Policy, endorsing};
use rusqlite::{Connection, OpenFlags};
use serde_json::json;

use crate::Db;
use crate::error::{Result, internal, sqlite};
use crate::ops::prune::{self, Pruned};
use crate::ops::rewind;
use crate::store::Store;

// Build a store's snapshot at a time into a new file: a copy of its
// committed state, with the ops placed from then on undone, newest first,
// and the core's record of results dropped, its tables' cell hash its base.
// Answers that hash.
pub fn build(store: &Path, into: &Path, as_of: u64) -> Result<String> {
  let source = Connection::open_with_flags(store, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sqlite)?;
  source.execute("VACUUM INTO ?1", [into.to_string_lossy()]).map_err(sqlite)?;
  drop(source);
  let copy = Store::open(into)?;
  let later = rewind::placed_from(&copy, as_of)?;
  copy.write(|copy| later.iter().rev().try_for_each(|op| copy.undo(&op.changeset)))?;
  ["carbon_result", "carbon_pointer", "carbon_write"].iter().try_for_each(|table| copy.run(&format!("DELETE FROM {table}"), &[]).map(|_| ()))?;
  let cells = copy.cell_hash()?.to_hex();
  copy.run("INSERT OR REPLACE INTO carbon_base (one, cells) VALUES (1, ?)", &[json!(cells)])?;
  copy.run_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE")?;
  Ok(cells)
}

// The ops a log holds that a horizon's cutlines cover, with their device:
// each device's up to its cutline, which a snapshot at the horizon holds.
pub fn covered(log: &dyn Db, cutline: &BTreeMap<String, u64>) -> Result<Vec<(String, Option<String>)>> {
  let rows = log.all("SELECT o.hash, o.device FROM carbon_oplog o JOIN json_each(?) cut ON cut.key = o.device WHERE o.seq <= cut.value", &[json!(json!(cutline).to_string())])?;
  Ok(rows.iter().map(|row| (row["hash"].as_str().unwrap_or_default().to_string(), row["device"].as_str().map(str::to_string))).collect())
}

// Start a channel's log from a snapshot at a horizon, in one transaction:
// drop the ops its cutlines cover, recording the horizon as pruned behind,
// and forget what became of the ops addressed to the stores replaced, which
// run again on them.
pub fn start_log(log: &dyn Db, covered: &[String], pruned: &Pruned, replaced: &[String]) -> Result<()> {
  prune::drop_from_log(log, covered, pruned)?;
  let rerun = "SELECT hash FROM carbon_oplog WHERE service IN (SELECT value FROM json_each(?))";
  let replaced = json!(json!(replaced).to_string());
  log.run(&format!("DELETE FROM carbon_read WHERE reader IN ({rerun})"), std::slice::from_ref(&replaced))?;
  log.run(&format!("DELETE FROM carbon_outcome WHERE hash IN ({rerun})"), std::slice::from_ref(&replaced)).map(|_| ())
}

// Check a snapshot of a store against the cell hash a horizon's endorsers signed for it.
pub fn check(snapshot: &Path, signed: &str) -> Result<()> {
  let held = Store::open(snapshot)?.cell_hash()?.to_hex();
  match held == signed {
    true => Ok(()),
    false => Err(internal(format!("A snapshot's cell hash is {held}, not the {signed} its horizon's endorsers signed"))),
  }
}

// How many identities must agree on a horizon before a device catching up
// trusts it: the default policy's `verify_min`, or the one of the policy a
// verified snapshot restored when it is higher; at most the member
// identities this device could hear from.
pub fn needed(restored: Option<u64>, members: usize) -> usize {
  let floor = Policy::default().verify_min;
  let verify_min = restored.map_or(floor, |restored| restored.max(floor));
  usize::try_from(verify_min).unwrap_or(usize::MAX).min(members)
}

// The newest horizon at least `needed` identities answered with, and how
// many did. A horizon whose endorsements do not all verify counts for none.
pub fn agreed(answers: &BTreeMap<String, Vec<Horizon>>, needed: usize, verify: &CheckBatch) -> Option<(Horizon, usize)> {
  let mut backing: BTreeMap<String, (&Horizon, BTreeSet<&str>)> = BTreeMap::new();
  for (identity, held) in answers {
    for horizon in held.iter().filter(|horizon| endorsed(horizon, verify)) {
      backing.entry(horizon.proposal.hash()).or_insert_with(|| (horizon, BTreeSet::new())).1.insert(identity);
    }
  }
  let enough = backing.into_values().filter(|(_, identities)| identities.len() >= needed);
  enough.max_by_key(|(horizon, _)| horizon.proposal.as_of).map(|(horizon, identities)| (horizon.clone(), identities.len()))
}

// Whether every endorsement of a horizon is its device's signature over it.
fn endorsed(horizon: &Horizon, verify: &CheckBatch) -> bool {
  let message = endorsing(&horizon.proposal.last_horizon, &horizon.proposal.hash());
  let batch: Vec<(&str, &str, Vec<u8>)> = horizon.endorsements.iter().map(|signed| (signed.device.as_str(), signed.signature.as_str(), message.clone())).collect();
  !batch.is_empty() && verify(&batch)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ops::reads::tests::{apply, place};
  use carbondb_svc_channel::horizons::{Proposal, Signed};

  const NOTE: &str = "CREATE TABLE note (id TEXT PRIMARY KEY, text TEXT) WITHOUT ROWID";

  // A snapshot of a store at a time holds its tables as they stood then,
  // whatever order its ops applied in, and the cell hash the ops before then
  // give, which is what an endorser signs.
  #[test]
  fn a_snapshot_holds_a_stores_tables_as_they_stood_at_a_time_and_the_cell_hash_its_endorsers_signed() {
    let (directory, store) = crate::ops::reads::tests::store(NOTE);
    apply(&store, &place("first", 10), "INSERT INTO note VALUES ('a', 'one')");
    apply(&store, &place("third", 30), "UPDATE note SET text = 'three' WHERE id = 'a'");
    apply(&store, &place("second", 20), "INSERT INTO note VALUES ('b', 'two')");
    apply(&store, &place("fourth", 40), "DELETE FROM note WHERE id = 'b'");
    let signed = crate::ops::results::cells_as_of(&store, Some(&crate::ops::pointers::Pointer { hash: String::new(), time: 25, device: None })).unwrap().to_hex();
    let into = directory.path().join("snapshot.db");
    assert_eq!(build(store.path(), &into, 25).unwrap(), signed, "the hash as of 25");
    let snapshot = Store::open(&into).unwrap();
    assert_eq!(snapshot.all("SELECT id, text FROM note ORDER BY id", &[]).unwrap(), vec![json!({"id": "a", "text": "one"}), json!({"id": "b", "text": "two"})]);
    assert_eq!(snapshot.all("SELECT hash FROM carbon_result UNION ALL SELECT hash FROM carbon_pointer", &[]).unwrap(), Vec::<serde_json::Value>::new(), "no record of results");
    assert_eq!(crate::ops::results::cells_as_of(&snapshot, None).unwrap().to_hex(), signed, "its cell hash starts from its tables");
    assert!(check(&into, &signed).is_ok());
    assert!(check(&into, &crate::store::cells::CellHash::empty().to_hex()).is_err(), "another hash");
    assert_eq!(store.all("SELECT id, text FROM note ORDER BY id", &[]).unwrap(), vec![json!({"id": "a", "text": "three"})], "the store itself is untouched");
  }

  // A verifier that takes a signature as valid when it spells its device and message.
  fn spelled(batch: &[(&str, &str, Vec<u8>)]) -> bool {
    batch.iter().all(|(device, signature, message)| *signature == format!("{device}:{}", String::from_utf8_lossy(message)))
  }

  // A horizon as of a time, endorsed by the devices given.
  fn horizon(as_of: u64, endorsers: &[&str]) -> Horizon {
    let proposal = Proposal { last_horizon: "o".into(), as_of, cutline: BTreeMap::new(), heads: BTreeMap::new(), stores: BTreeMap::new(), managers: vec!["ann".into()], evidence: vec![] };
    let message = endorsing("o", &proposal.hash());
    let endorsements = endorsers.iter().map(|device| Signed { device: device.to_string(), signature: format!("{device}:{}", String::from_utf8_lossy(&message)) }).collect();
    Horizon { proposal, endorsements }
  }

  #[test]
  fn a_device_catching_up_takes_the_newest_horizon_enough_identities_agree_on() {
    let (older, newer) = (horizon(100, &["a1"]), horizon(200, &["a1"]));
    let forged = Horizon { endorsements: vec![Signed { device: "a1".into(), signature: "forged".into() }], ..newer.clone() };
    type Case<'a> = (&'a str, Vec<(&'a str, Vec<Horizon>)>, usize, Option<(u64, usize)>);
    let cases: [Case; 5] = [
      ("two identities hold both: the newer", vec![("ann", vec![older.clone(), newer.clone()]), ("bob", vec![older.clone(), newer.clone()])], 2, Some((200, 2))),
      ("only one holds the newer: the older", vec![("ann", vec![older.clone(), newer.clone()]), ("bob", vec![older.clone()])], 2, Some((100, 2))),
      ("one identity, two needed: none", vec![("ann", vec![older.clone(), newer.clone()])], 2, None),
      ("one identity, one needed", vec![("ann", vec![older.clone(), newer.clone()])], 1, Some((200, 1))),
      ("a forged endorsement counts for none", vec![("ann", vec![older.clone(), forged.clone()]), ("bob", vec![older.clone(), forged])], 2, Some((100, 2))),
    ];
    for (why, answers, needed, expected) in cases {
      let answers = answers.into_iter().map(|(identity, held)| (identity.to_string(), held)).collect();
      assert_eq!(agreed(&answers, needed, &spelled).map(|(horizon, identities)| (horizon.proposal.as_of, identities)), expected, "{why}");
    }
  }

  // The default verify_min (3) holds until a snapshot restores a policy,
  // which may raise it, never lower it; at most the member identities.
  #[test]
  fn a_restored_policy_raises_the_identities_needed_and_never_lowers_them() {
    let cases = [("no policy yet", None, 10, 3), ("a policy asking for more", Some(5), 10, 5), ("a policy asking for fewer", Some(1), 10, 3), ("fewer member identities than asked", Some(5), 2, 2), ("fewer than the default", None, 1, 1)];
    for (why, restored, members, expected) in cases {
      assert_eq!(needed(restored, members), expected, "{why}");
    }
  }
}
