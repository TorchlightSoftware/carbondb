//! A channel's horizons as `[channel]` decides them: the policy its origin
//! sets, the chain of decided horizons, who votes on the next, and whether a
//! horizon op or an exclusion op holds. Everything here but reading the
//! chain and the policy from `[channel]`'s tables (`chain`, `policy`) is
//! pure, so every replica decides alike from the same chain; the core refuses the ops a
//! horizon covers (`carbondb::ops::horizons`) and runs the vote that mints
//! the next one (`carbondb::nodes::horizons`).
//!
//! The chain starts at the origin, which acts as its first link: the
//! managers, and the origin's device as the only head, so the first
//! horizon's voters are the managers' devices. Each later horizon names its
//! predecessor and carries its proposal, fixed before anyone votes:
//!
//! - `as_of`: the time behind which every outcome is final, on the shared op clock.
//! - `cutline`: per device, the seq of the last op before `as_of` the initiator held.
//! - `heads`: per device, the latest seq the initiator held and the identity its ops carry.
//! - `stores`: per service, the cell hash of its store at the cutline.
//! - `managers`: the channel's managers as of `as_of`.
//! - `evidence`: devices found signing two proposals after one predecessor.
//!
//! and the endorsements gathered for it, each a device's signature over the
//! proposal's hash and its predecessor. A horizon holds when a majority of
//! its electorate endorsed it. The electorate is fixed by the chain before
//! the vote: the devices whose heads advanced in at least `vote_min_intervals`
//! of the horizons decided within `vote_period` of the predecessor, or, when
//! fewer than `vote_min_writers` did, the managers' devices among the
//! predecessor's heads; never a device an exclusion naming the predecessor
//! excludes, nor one found signing twice.
//!
//! An exclusion names a decided horizon and devices, signed by two thirds of
//! that horizon's managers, each by any device its heads in the chain show
//! as theirs. It takes the devices out of the next horizon's electorate, and
//! a horizon already decided after it whose electorate held one of them, and
//! every horizon after that, no longer holds.

use std::collections::{BTreeMap, BTreeSet};

use carbondb_service_bindings::Db;
use carbondb_service_bindings::error::{Result, ServiceError, bad_request, conflict, forbidden};
use carbondb_service_bindings::hash::{canonical, hash};
use carbondb_service_bindings::signature::CheckBatch;
use serde::{Deserialize, Serialize};
use serde_json::json;

const HOUR_MS: u64 = 60 * 60 * 1000;

// When a channel's devices agree on horizons, and who votes; none when it mints none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
  // How far behind now a horizon's `as_of` sits: how long ops stay live.
  pub window_ms: u64,
  // How often a horizon is proposed.
  pub interval_ms: u64,
  // How many ops a horizon must cover that its predecessor did not.
  pub min_ops: u64,
  // How far back from the predecessor the horizons counted for the electorate reach.
  pub vote_period_ms: u64,
  // In how many of those horizons a device's head must have advanced to vote.
  pub vote_min_intervals: u64,
  // How many voters there must be before the managers' devices vote instead.
  pub vote_min_writers: u64,
  // How many identities, by their devices' answers, must agree on a horizon
  // before a device catching up trusts it, capped at the member identities
  // it could hear from.
  pub verify_min: u64,
}

impl Default for Policy {
  fn default() -> Policy {
    Policy { window_ms: 48 * HOUR_MS, interval_ms: HOUR_MS, min_ops: 1000, vote_period_ms: 7 * 24 * HOUR_MS, vote_min_intervals: 1, vote_min_writers: 3, verify_min: 3 }
  }
}

impl Policy {
  // A policy a channel may set: every setting above zero, and horizons
  // proposed more often than the window they keep.
  pub fn checked(self) -> Result<Policy> {
    let settings = [self.window_ms, self.interval_ms, self.min_ops, self.vote_period_ms, self.vote_min_intervals, self.vote_min_writers, self.verify_min];
    if settings.contains(&0) {
      return Err(bad_request("Every horizon setting is above zero"));
    }
    if self.interval_ms >= self.window_ms {
      return Err(bad_request(format!("Horizons come more often than their window: an interval of {} ms is not under a window of {} ms", self.interval_ms, self.window_ms)));
    }
    Ok(self)
  }
}

// A device's head: the latest seq of its log held, and the identity its ops carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
  pub identity: String,
  pub seq: u64,
}

// Two signatures by one device for two proposals after one predecessor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
  pub device: String,
  pub last_horizon: String,
  pub proposals: [String; 2],
  pub signatures: [String; 2],
}

// What a horizon covers, fixed before anyone votes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
  pub last_horizon: String,
  pub as_of: u64,
  pub cutline: BTreeMap<String, u64>,
  pub heads: BTreeMap<String, Head>,
  pub stores: BTreeMap<String, String>,
  pub managers: Vec<String>,
  #[serde(default)]
  pub evidence: Vec<Evidence>,
}

impl Proposal {
  // Its hash, which names the horizon it becomes.
  pub fn hash(&self) -> String {
    hash(&json!(self))
  }
}

// A device's signature, in hex, over what it endorses or excludes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
  pub device: String,
  pub signature: String,
}

// A horizon op's input: its proposal and the endorsements gathered for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Horizon {
  #[serde(flatten)]
  pub proposal: Proposal,
  pub endorsements: Vec<Signed>,
}

// An exclusion op's input: the decided horizon it names, the devices it takes out, and the managers' signatures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Exclusion {
  pub last_horizon: String,
  pub devices: BTreeSet<String>,
  pub signatures: Vec<Signed>,
}

// A link of the chain as `[channel]` keeps it: a decided horizon, or the origin that starts it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decided {
  pub hash: String,
  pub last_horizon: Option<String>,
  pub as_of: u64,
  pub cutline: BTreeMap<String, u64>,
  pub heads: BTreeMap<String, Head>,
  pub stores: BTreeMap<String, String>,
  pub managers: Vec<String>,
  pub electorate: BTreeSet<String>,
}

// The links of the chain that hold, from the origin on.
pub fn chain(db: &dyn Db) -> Result<Vec<Decided>> {
  let rows = db.all("SELECT hash, last_horizon, as_of, cutline, heads, stores, managers, electorate FROM horizon WHERE holds = 1", &[])?;
  let mut after: BTreeMap<Option<String>, Decided> = BTreeMap::new();
  for row in rows {
    let parsed = |column: &str| serde_json::from_str::<serde_json::Value>(row[column].as_str().unwrap_or("null"));
    let decided = Decided {
      hash: row["hash"].as_str().unwrap_or_default().to_string(),
      last_horizon: row["last_horizon"].as_str().map(str::to_string),
      as_of: row["as_of"].as_u64().unwrap_or_default(),
      cutline: serde_json::from_value(parsed("cutline")?)?,
      heads: serde_json::from_value(parsed("heads")?)?,
      stores: serde_json::from_value(parsed("stores")?)?,
      managers: serde_json::from_value(parsed("managers")?)?,
      electorate: serde_json::from_value(parsed("electorate")?)?,
    };
    after.insert(decided.last_horizon.clone(), decided);
  }
  let mut chain: Vec<Decided> = Vec::new();
  while let Some(next) = after.remove(&chain.last().map(|link| link.hash.clone())) {
    chain.push(next);
  }
  Ok(chain)
}

// The channel's horizon policy, none when it mints no horizons.
pub fn policy(db: &dyn Db) -> Result<Option<Policy>> {
  let row = db.get("SELECT horizons FROM origin WHERE one = 1", &[])?;
  Ok(row["horizons"].as_str().map(serde_json::from_str).transpose()?)
}

// Who `[channel]`'s tables leave out of the vote after a horizon: the
// devices an exclusion naming it excludes, and every device found signing twice.
pub fn left_out(db: &dyn Db, last_horizon: &str) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
  let excluded = devices(db, "SELECT device FROM exclusion WHERE last_horizon = ?", &[json!(last_horizon)])?;
  Ok((excluded, devices(db, "SELECT device FROM double_signer", &[])?))
}

// The devices a query's `device` column lists.
pub fn devices(db: &dyn Db, sql: &str, params: &[serde_json::Value]) -> Result<BTreeSet<String>> {
  Ok(db.all(sql, params)?.iter().filter_map(|row| row["device"].as_str().map(str::to_string)).collect())
}

// What an endorsement signs: the proposal's hash and the predecessor it follows.
pub fn endorsing(last_horizon: &str, proposal: &str) -> Vec<u8> {
  canonical(&json!({"endorse": {"last_horizon": last_horizon, "proposal": proposal}})).into_bytes()
}

// What a manager's device signs to exclude devices after a horizon.
pub fn excluding(last_horizon: &str, devices: &BTreeSet<String>) -> Vec<u8> {
  canonical(&json!({"exclude": {"last_horizon": last_horizon, "devices": devices}})).into_bytes()
}

// The electorate of the horizon after the last link of a chain, oldest
// first: the devices whose heads advanced in enough of the horizons decided
// within the vote period, else the managers' devices among its heads; never
// one excluded after it, nor a double signer.
pub fn electorate(chain: &[Decided], policy: &Policy, excluded: &BTreeSet<String>, double_signers: &BTreeSet<String>) -> BTreeSet<String> {
  let Some(last) = chain.last() else { return BTreeSet::new() };
  let since = last.as_of.saturating_sub(policy.vote_period_ms);
  let mut advanced: BTreeMap<&str, u64> = BTreeMap::new();
  for (at, link) in chain.iter().enumerate().filter(|(_, link)| link.as_of >= since) {
    let before = at.checked_sub(1).map(|before| &chain[before].heads);
    for (device, head) in &link.heads {
      if before.and_then(|heads| heads.get(device)).is_none_or(|earlier| head.seq > earlier.seq) {
        *advanced.entry(device).or_default() += 1;
      }
    }
  }
  let eligible = |device: &&str| !excluded.contains(*device) && !double_signers.contains(*device);
  let writers: BTreeSet<String> = advanced.into_iter().filter(|(_, intervals)| *intervals >= policy.vote_min_intervals).map(|(device, _)| device).filter(eligible).map(str::to_string).collect();
  if writers.len() as u64 >= policy.vote_min_writers {
    return writers;
  }
  last.heads.iter().filter(|(_, head)| last.managers.contains(&head.identity)).map(|(device, _)| device.as_str()).filter(eligible).map(str::to_string).collect()
}

// The devices among signatures that verify, given a batch check, or none when one does not.
fn verified<'a>(signed: &'a [Signed], message: impl Fn(&Signed) -> Vec<u8>, verify: &CheckBatch) -> Option<BTreeSet<&'a str>> {
  let batch: Vec<(&str, &str, Vec<u8>)> = signed.iter().map(|one| (one.device.as_str(), one.signature.as_str(), message(one))).collect();
  verify(&batch).then(|| signed.iter().map(|one| one.device.as_str()).collect())
}

// The devices found signing twice that the evidence given shows, or why it shows nothing.
pub fn double_signers(evidence: &[Evidence], verify: &CheckBatch) -> Result<BTreeSet<String>> {
  let batch: Vec<(&str, &str, Vec<u8>)> = evidence.iter().flat_map(|found| (0..2).map(move |at| (found.device.as_str(), found.signatures[at].as_str(), endorsing(&found.last_horizon, &found.proposals[at])))).collect();
  if evidence.iter().any(|found| found.proposals[0] == found.proposals[1]) || !verify(&batch) {
    return Err(bad_request("A horizon's evidence holds two signatures by one device for two proposals after one predecessor"));
  }
  Ok(evidence.iter().map(|found| found.device.clone()).collect())
}

// Whether a horizon holds after the chain: it follows its last link, moves
// forward from it, and a majority of its electorate endorsed it. Answers its
// electorate.
pub fn check_horizon(horizon: &Horizon, chain: &[Decided], policy: &Policy, excluded: &BTreeSet<String>, double_signed: &BTreeSet<String>, verify: &CheckBatch) -> Result<BTreeSet<String>> {
  let proposal = &horizon.proposal;
  let last = chain.last().ok_or_else(|| conflict("A horizon follows the channel's origin, which it has not got yet"))?;
  if proposal.last_horizon != last.hash {
    return Err(conflict(format!("A horizon follows the channel's last one, {}, not {}", last.hash, proposal.last_horizon)));
  }
  if proposal.as_of <= last.as_of || last.cutline.iter().any(|(device, seq)| proposal.cutline.get(device).is_none_or(|cut| cut < seq)) {
    return Err(bad_request("A horizon moves forward from the last: a later as_of, and no device's cutline op earlier in its log than its last one"));
  }
  let electorate = electorate(chain, policy, excluded, double_signed);
  let hash = proposal.hash();
  let endorsed = verified(&horizon.endorsements, |_| endorsing(&last.hash, &hash), verify).ok_or_else(|| forbidden("A horizon's endorsements must each be its device's signature over the proposal"))?;
  let voted = endorsed.iter().filter(|device| electorate.contains(**device)).count();
  if voted * 2 <= electorate.len() {
    return Err(ServiceError::new(403, "NO_MAJORITY", format!("A horizon holds once a majority of its {} voters endorse it, and {voted} did", electorate.len())));
  }
  Ok(electorate)
}

// Whether a horizon holds after the chain `[channel]`'s tables keep, as
// recording it checks: answers its electorate, and the double signers its
// evidence shows.
pub fn holds_after_tables(db: &dyn Db, horizon: &Horizon, verify: &CheckBatch) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
  let policy = policy(db)?.ok_or_else(|| conflict("This channel mints no horizons"))?;
  let chain = chain(db)?;
  let last = chain.last().map(|link| link.hash.clone()).unwrap_or_default();
  let (excluded, known) = left_out(db, &last)?;
  let found = double_signers(&horizon.proposal.evidence, verify)?;
  let double_signed = known.into_iter().chain(found.iter().cloned()).collect();
  Ok((check_horizon(horizon, &chain, &policy, &excluded, &double_signed, verify)?, found))
}

// Whether an exclusion holds: two thirds of the named horizon's managers
// signed it, each through a device the chain's heads show as theirs.
pub fn check_exclusion(exclusion: &Exclusion, chain: &[Decided], verify: &CheckBatch) -> Result<()> {
  let named = chain.iter().find(|link| link.hash == exclusion.last_horizon).ok_or_else(|| conflict(format!("An exclusion names a decided horizon, and {} is not one", exclusion.last_horizon)))?;
  let identities: BTreeMap<&str, &str> = chain.iter().flat_map(|link| link.heads.iter().map(|(device, head)| (device.as_str(), head.identity.as_str()))).collect();
  let signers = verified(&exclusion.signatures, |_| excluding(&exclusion.last_horizon, &exclusion.devices), verify).ok_or_else(|| forbidden("An exclusion's signatures must each be its device's over it"))?;
  let managers: BTreeSet<&str> = signers.iter().filter_map(|device| identities.get(device).copied()).filter(|identity| named.managers.iter().any(|manager| manager == identity)).collect();
  let needed = (named.managers.len() * 2).div_ceil(3);
  match managers.len() >= needed {
    true => Ok(()),
    false => Err(ServiceError::new(403, "NO_MAJORITY", format!("An exclusion needs {needed} of the {} managers' signatures, and has {}", named.managers.len(), managers.len()))),
  }
}

// The horizons an exclusion undoes: the one decided after the horizon it
// names, when its electorate held a device it excludes, and every one after that.
pub fn undone_by(exclusion: &Exclusion, chain: &[Decided]) -> Vec<String> {
  let Some(after) = chain.iter().position(|link| link.last_horizon.as_deref() == Some(exclusion.last_horizon.as_str())) else { return vec![] };
  match chain[after].electorate.is_disjoint(&exclusion.devices) {
    true => vec![],
    false => chain[after..].iter().map(|link| link.hash.clone()).collect(),
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  // A link of a chain: its time, and each device's head as (device, identity, seq).
  fn link(hash: &str, as_of: u64, heads: &[(&str, &str, u64)], managers: &[&str]) -> Decided {
    Decided {
      hash: hash.into(),
      last_horizon: None,
      as_of,
      cutline: BTreeMap::new(),
      heads: heads.iter().map(|(device, identity, seq)| (device.to_string(), Head { identity: identity.to_string(), seq: *seq })).collect(),
      stores: BTreeMap::new(),
      managers: managers.iter().map(|manager| manager.to_string()).collect(),
      electorate: BTreeSet::new(),
    }
  }

  fn set(devices: &[&str]) -> BTreeSet<String> {
    devices.iter().map(|device| device.to_string()).collect()
  }

  fn policy(vote_min_intervals: u64, vote_min_writers: u64) -> Policy {
    Policy { vote_period_ms: 100, vote_min_intervals, vote_min_writers, ..Policy::default() }
  }

  #[test]
  fn the_electorate_is_the_devices_whose_heads_advanced_within_the_vote_period_else_the_managers_devices() {
    let origin = link("o", 0, &[("a1", "ann", 0)], &["ann"]);
    let busy = [
      origin.clone(),
      link("h1", 50, &[("a1", "ann", 3), ("b1", "bob", 2), ("c1", "cy", 1)], &["ann"]),
      link("h2", 160, &[("a1", "ann", 3), ("b1", "bob", 5), ("c1", "cy", 4), ("d1", "di", 1)], &["ann"]),
      link("h3", 200, &[("a1", "ann", 3), ("b1", "bob", 9), ("c1", "cy", 4), ("d1", "di", 2)], &["ann"]),
    ];
    type Case<'a> = (&'a str, &'a [Decided], Policy, &'a [&'a str], &'a [&'a str], &'a [&'a str]);
    let cases: [Case; 7] = [
      ("the origin alone: the managers' devices", &busy[..1], policy(1, 3), &[], &[], &["a1"]),
      ("every device that advanced within the period", &busy, policy(1, 3), &[], &[], &["b1", "c1", "d1"]),
      ("in at least two intervals", &busy, policy(2, 1), &[], &[], &["b1", "d1"]),
      ("too few writers: the managers' devices", &busy, policy(2, 3), &[], &[], &["a1"]),
      ("never one excluded", &busy, policy(1, 2), &["c1"], &[], &["b1", "d1"]),
      ("nor a double signer", &busy, policy(1, 2), &[], &["d1"], &["b1", "c1"]),
      ("excluded below the minimum: the managers' devices but those excluded", &busy, policy(1, 3), &["c1", "a1"], &[], &[]),
    ];
    for (why, chain, policy, excluded, double_signed, voters) in cases {
      assert_eq!(electorate(chain, &policy, &set(excluded), &set(double_signed)), set(voters), "{why}");
    }
  }

  // A verifier that takes a signature as valid when it spells its device and message.
  fn spelled(batch: &[(&str, &str, Vec<u8>)]) -> bool {
    batch.iter().all(|(device, signature, message)| *signature == format!("{device}:{}", String::from_utf8_lossy(message)))
  }

  fn sign(device: &str, message: &[u8]) -> Signed {
    Signed { device: device.into(), signature: format!("{device}:{}", String::from_utf8_lossy(message)) }
  }

  fn proposal(last_horizon: &str, as_of: u64, cutline: &[(&str, u64)]) -> Proposal {
    Proposal { last_horizon: last_horizon.into(), as_of, cutline: cutline.iter().map(|(device, seq)| (device.to_string(), *seq)).collect(), heads: BTreeMap::new(), stores: BTreeMap::new(), managers: vec!["ann".into()], evidence: vec![] }
  }

  fn endorsed(proposal: Proposal, by: &[&str]) -> Horizon {
    let message = endorsing(&proposal.last_horizon, &proposal.hash());
    Horizon { endorsements: by.iter().map(|device| sign(device, &message)).collect(), proposal }
  }

  #[test]
  fn a_horizon_holds_when_it_follows_the_last_moves_forward_and_a_majority_of_its_electorate_endorsed_it() {
    let last = Decided { cutline: [("b1".to_string(), 4)].into(), ..link("h1", 100, &[("a1", "ann", 1), ("b1", "bob", 4), ("c1", "cy", 2)], &["ann"]) };
    let chain = [link("o", 0, &[("a1", "ann", 0)], &["ann"]), last];
    let next = || proposal("h1", 200, &[("b1", 6)]);
    let forged = Horizon { endorsements: vec![Signed { device: "b1".into(), signature: "forged".into() }], ..endorsed(next(), &["a1"]) };
    let cases: [(&str, Horizon, std::result::Result<usize, u16>); 7] = [
      ("two of three voters", endorsed(next(), &["a1", "b1"]), Ok(3)),
      ("one of three", endorsed(next(), &["a1"]), Err(403)),
      ("two, one of them no voter", endorsed(next(), &["a1", "z9"]), Err(403)),
      ("a forged endorsement", forged, Err(403)),
      ("after another horizon", endorsed(proposal("o", 200, &[("b1", 6)]), &["a1", "b1", "c1"]), Err(409)),
      ("not after the last's as_of", endorsed(proposal("h1", 100, &[("b1", 6)]), &["a1", "b1", "c1"]), Err(400)),
      ("a cutline op earlier than the last's", endorsed(proposal("h1", 200, &[("b1", 3)]), &["a1", "b1", "c1"]), Err(400)),
    ];
    for (why, horizon, expected) in cases {
      let checked = check_horizon(&horizon, &chain, &policy(1, 3), &BTreeSet::new(), &BTreeSet::new(), &spelled);
      assert_eq!(checked.map(|electorate| electorate.len()).map_err(|error| error.status), expected, "{why}");
    }
  }

  #[test]
  fn evidence_shows_a_double_signer_only_when_one_device_signed_two_proposals_after_one_predecessor() {
    let found = |second: &str, by: &str| Evidence {
      device: "b1".into(),
      last_horizon: "h1".into(),
      proposals: ["p1".into(), second.into()],
      signatures: [sign(by, &endorsing("h1", "p1")).signature, sign(by, &endorsing("h1", second)).signature],
    };
    assert_eq!(double_signers(&[found("p2", "b1")], &spelled).unwrap(), set(&["b1"]));
    assert!(double_signers(&[found("p1", "b1")], &spelled).is_err(), "one proposal twice");
    assert!(double_signers(&[found("p2", "c1")], &spelled).is_err(), "signed by another device");
  }

  #[test]
  fn an_exclusion_holds_with_two_thirds_of_the_named_horizons_managers_each_through_a_device_the_chain_shows_as_theirs() {
    let chain = [link("o", 0, &[("a1", "ann", 0)], &["ann", "bob", "cy"]), link("h1", 100, &[("a1", "ann", 1), ("b1", "bob", 2), ("c1", "cy", 1), ("d1", "di", 1)], &["ann", "bob", "cy"])];
    let exclusion = |by: &[&str]| {
      let devices = set(&["d1"]);
      let message = excluding("h1", &devices);
      Exclusion { last_horizon: "h1".into(), devices, signatures: by.iter().map(|device| sign(device, &message)).collect() }
    };
    let cases: [(&str, Exclusion, std::result::Result<(), u16>); 4] = [
      ("two of three managers", exclusion(&["a1", "b1"]), Ok(())),
      ("one manager", exclusion(&["a1"]), Err(403)),
      ("one manager and a member who is not one", exclusion(&["a1", "d1"]), Err(403)),
      ("naming no decided horizon", Exclusion { last_horizon: "h9".into(), ..exclusion(&["a1", "b1"]) }, Err(409)),
    ];
    for (why, exclusion, expected) in cases {
      assert_eq!(check_exclusion(&exclusion, &chain, &spelled).map_err(|error| error.status), expected, "{why}");
    }
  }

  #[test]
  fn an_exclusion_undoes_the_horizon_after_the_one_it_names_when_its_electorate_held_an_excluded_device_and_every_one_after() {
    let decided = |hash: &str, last: &str, electorate: &[&str]| Decided { last_horizon: Some(last.into()), electorate: set(electorate), ..link(hash, 0, &[], &[]) };
    let chain = [link("o", 0, &[], &[]), decided("h1", "o", &["a1"]), decided("h2", "h1", &["a1", "d1"]), decided("h3", "h2", &["a1"])];
    let excluding = |named: &str| Exclusion { last_horizon: named.into(), devices: set(&["d1"]), signatures: vec![] };
    assert_eq!(undone_by(&excluding("h1"), &chain), vec!["h2", "h3"]);
    assert_eq!(undone_by(&excluding("o"), &chain), Vec::<String>::new(), "the next electorate did not hold it");
    assert_eq!(undone_by(&excluding("h3"), &chain), Vec::<String>::new(), "none decided after it yet");
  }

  #[test]
  fn a_policy_keeps_every_setting_above_zero_and_its_interval_under_its_window() {
    assert!(Policy::default().checked().is_ok());
    assert!(Policy { min_ops: 0, ..Policy::default() }.checked().is_err());
    assert!(Policy { interval_ms: 48 * HOUR_MS, ..Policy::default() }.checked().is_err());
    assert!(Policy { verify_min: 0, ..Policy::default() }.checked().is_err());
  }
}
