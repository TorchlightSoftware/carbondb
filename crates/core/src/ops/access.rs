//! Access: whose ops a channel takes, as its log says. Access is granted and
//! revoked: removing a member, a member leaving, and revoking one device each
//! make a `revoke` effect in `[channel]`, whose output, the revocation, names
//! the identity, whether it covers the member or one of its devices, and the
//! highest seq the device making it had seen from each device it covers: their
//! positions in their p2panda logs for the channel, which no device can
//! backdate below, as it could an op's time. The output travels on the op's
//! row, so every replica reads the same revocations from its log.
//!
//! An op is denied when a revocation covers its device, above the seq it
//! names, or at any seq for a device a member's revocation does not name, and
//! no welcome of its identity back into the channel sits between the
//! revocation and the op. A revoked device is never welcomed back: it joins
//! again under a new key. A revocation or a welcome counts until its op fails
//! to apply here, so one not yet decided counts too: every replica denies what
//! a removal covers as though it were there, whichever arrived first. A late
//! op's rewind forgets the outcomes of the ops it takes back, so a removal it
//! takes back counts again until it settles again. An op of this device not
//! yet published has no seq, and is above every revocation. A revocation
//! never denies the op that made it, as a member's leaving would its own.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Db;
use crate::error::{DENIED, Result, ServiceError};
use crate::ops::effects::Made;
use crate::ops::oplog::{LogRow, Outcome};
use crate::ops::pointers::Pointer;
use crate::ops::results;

// The effect that makes a revocation.
pub const EFFECT: &str = "revoke";

// What a revocation covers: a member, removed or leaving, with every device
// of it, or one device its identity revoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
  Member,
  Device,
}

// What the `revoke` effect records: the identity, what it covers, and the
// highest seq seen from each of its devices it names, none for one never seen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recorded {
  pub identity: String,
  pub kind: Kind,
  pub devices: BTreeMap<String, Option<u64>>,
}

// A revocation at the place of the op that made it, with the identity that
// made it, whether that op applied here, rather than being still undecided,
// its seq, once it is in p2panda, and what it recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct Revocation {
  pub place: Pointer,
  pub author: Option<String>,
  pub applied: bool,
  pub seq: Option<u64>,
  pub recorded: Recorded,
}

// A welcome of an identity into the channel, at the place of its op.
#[derive(Debug, Clone, PartialEq)]
pub struct Welcome {
  pub place: Pointer,
  pub identity: String,
}

// A channel's revocations and welcomes, as its log holds them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Access {
  pub revocations: Vec<Revocation>,
  pub welcomes: Vec<Welcome>,
}

impl Access {
  // Read it from a channel's log and its `[channel]`'s store, which keeps
  // what became of each: the `[channel]` ops carrying a revocation or a
  // welcome of an identity, but those that did not apply here.
  pub fn read(log: &dyn Db, channel_store: &dyn Db) -> Result<Access> {
    let sql = "SELECT o.hash, o.time, o.device, o.author, o.seq, json_extract(e.value, '$.name') AS name, json_extract(e.value, '$.output') AS output
      FROM carbon_oplog o JOIN json_each(o.effects) e
      WHERE o.service = 'channel' AND json_extract(e.value, '$.name') IN ('revoke', 'welcome') AND json_extract(e.value, '$.output.identity') IS NOT NULL";
    let rows = log.all(sql, &[])?;
    let hashes: Vec<String> = rows.iter().filter_map(|row| row["hash"].as_str().map(str::to_string)).collect();
    let outcomes = results::outcomes(channel_store, &hashes)?;
    let outcome = |row: &Value| outcomes.get(row["hash"].as_str().unwrap_or_default()).copied();
    let counted = rows.iter().filter(|row| outcome(row).is_none_or(Outcome::applied));
    counted.into_iter().try_fold(Access::default(), |mut read, row| {
      let output: Value = serde_json::from_str(row["output"].as_str().unwrap_or("null"))?;
      let place = Pointer::of(row);
      match row["name"].as_str() {
        Some(EFFECT) => {
          let (author, applied) = (row["author"].as_str().map(str::to_string), outcome(row) == Some(Outcome::Applied));
          read.revocations.push(Revocation { place, author, applied, seq: row["seq"].as_u64(), recorded: serde_json::from_value(output)? })
        }
        _ => read.welcomes.push(Welcome { place, identity: output["identity"].as_str().unwrap_or_default().to_string() }),
      }
      Ok(read)
    })
  }

  // The revocation that denies an op, if one does.
  pub fn denying(&self, row: &LogRow) -> Option<&Revocation> {
    let (Some(identity), Some(device)) = (row.op.author.as_deref(), row.op.device.as_deref()) else { return None };
    let place = Pointer { hash: row.op.hash.clone(), time: row.op.time, device: row.op.device.clone() };
    self.revocations.iter().find(|revocation| revocation.recorded.identity == identity && revocation.place != place && covers(&revocation.recorded, device, row.seq) && !self.welcomed_between(revocation, &place))
  }

  // Why access denies an op, if it does.
  pub fn denies(&self, row: &LogRow) -> Option<ServiceError> {
    self.denying(row).map(|revocation| denial(&revocation.recorded))
  }

  // The identities a revocation names.
  pub fn identities(&self) -> BTreeSet<String> {
    self.revocations.iter().map(|revocation| revocation.recorded.identity.clone()).collect()
  }

  // Whether a revocation of the device itself is in the channel's log, decided or not.
  pub fn revokes_device(&self, device: &str) -> bool {
    self.revocations.iter().any(|revocation| revocation.recorded.kind == Kind::Device && revocation.recorded.devices.contains_key(device))
  }

  // Whether an identity is out of the channel: removed, or it left, and not welcomed back since.
  pub fn removed(&self, identity: &str) -> bool {
    self.in_force().any(|revocation| revocation.recorded.identity == identity && revocation.recorded.kind == Kind::Member)
  }

  // Whether an identity left the channel itself, by an op that applied here
  // and is in p2panda, and was not welcomed back since.
  pub fn left(&self, identity: &str) -> bool {
    self.in_force().any(|revocation| revocation.recorded.identity == identity && revocation.recorded.kind == Kind::Member && revocation.author.as_deref() == Some(identity) && revocation.applied && revocation.seq.is_some())
  }

  // The devices the channel takes no more ops from: those a revocation in
  // force whose op applied here names. One still undecided denies ops, but
  // takes no device out of the channel's p2panda space until it applies.
  pub fn revoked_devices(&self) -> BTreeSet<String> {
    self.in_force().filter(|revocation| revocation.applied).flat_map(|revocation| revocation.recorded.devices.keys().cloned()).collect()
  }

  // The revocations no welcome has ended since.
  fn in_force(&self) -> impl Iterator<Item = &Revocation> {
    self.revocations.iter().filter(|revocation| revocation.recorded.kind == Kind::Device || !self.welcomes.iter().any(|welcome| welcome.identity == revocation.recorded.identity && revocation.place.before(&welcome.place)))
  }

  // Whether a welcome of the revocation's identity sits between it and a place, ending it there.
  fn welcomed_between(&self, revocation: &Revocation, place: &Pointer) -> bool {
    revocation.recorded.kind == Kind::Member && self.welcomes.iter().any(|welcome| welcome.identity == revocation.recorded.identity && revocation.place.before(&welcome.place) && welcome.place.before(place))
  }
}

// Whether a revocation covers a device's ops past a seq: above the seq it
// names for it, any of them for one never seen or one a member's revocation
// does not name.
fn covers(recorded: &Recorded, device: &str, seq: Option<u64>) -> bool {
  match recorded.devices.get(device) {
    Some(Some(highest)) => seq.is_none_or(|seq| seq > *highest),
    Some(None) => true,
    None => recorded.kind == Kind::Member,
  }
}

// Whether an op's effects carry a revocation, or a welcome of an identity, which a channel's access is read from.
pub fn carried(effects: &[Made]) -> bool {
  effects.iter().any(|made| made.name == EFFECT || (made.name == "welcome" && made.output.as_ref().is_ok_and(|output| output.get("identity").is_some())))
}

// Why a channel denies an op a revocation covers.
pub fn denial(recorded: &Recorded) -> ServiceError {
  let why = match recorded.kind {
    Kind::Member => format!("its identity {} is no longer a member of this channel", recorded.identity),
    Kind::Device => "its device was revoked".to_string(),
  };
  ServiceError::new(403, DENIED, format!("This channel takes no more of this op's device's ops: {why}"))
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ops::op::stamp;
  use crate::{Actor, Call, Routing};
  use serde_json::json;

  fn place(time: u64) -> Pointer {
    Pointer { hash: format!("op{time}"), time, device: Some("m1".into()) }
  }

  fn revocation(time: u64, identity: &str, kind: Kind, devices: &[(&str, Option<u64>)]) -> Revocation {
    Revocation { place: place(time), author: Some("ann".into()), applied: true, seq: Some(1), recorded: Recorded { identity: identity.into(), kind, devices: devices.iter().map(|(device, seq)| (device.to_string(), *seq)).collect() } }
  }

  fn welcome(time: u64, identity: &str) -> Welcome {
    Welcome { place: place(time), identity: identity.into() }
  }

  // An op of an identity's device at a time, with its seq.
  fn op(identity: &str, device: &str, time: u64, seq: Option<u64>) -> LogRow {
    let actor = Actor { identity: Some(identity.into()), device: Some(device.into()) };
    LogRow { seq, ..LogRow::new(stamp(&actor, &Call::from_key("POST [notes]/run").unwrap(), &json!({}), "v1", time)) }
  }

  #[test]
  fn denies_a_device_ops_above_its_revocation_until_its_identity_is_welcomed_back() {
    let removed = Access { revocations: vec![revocation(50, "bob", Kind::Member, &[("b1", Some(3)), ("b2", None)])], welcomes: vec![] };
    let back = Access { welcomes: vec![welcome(80, "bob")], ..removed.clone() };
    let revoked = Access { revocations: vec![revocation(50, "bob", Kind::Device, &[("b1", Some(3))])], welcomes: vec![welcome(80, "bob")] };
    let cases = [
      ("an op the remover had seen", &removed, op("bob", "b1", 60, Some(3)), false),
      ("one above it, placed before the removal", &removed, op("bob", "b1", 10, Some(4)), true),
      ("one above it, placed after", &removed, op("bob", "b1", 60, Some(4)), true),
      ("one this device has not published", &removed, op("bob", "b1", 10, None), true),
      ("any op of a device the remover never saw", &removed, op("bob", "b2", 10, Some(0)), true),
      ("any op of a device the removal does not name", &removed, op("bob", "b3", 10, Some(0)), true),
      ("another identity's op", &removed, op("carol", "c1", 60, Some(9)), false),
      ("an op placed before the identity is welcomed back", &back, op("bob", "b1", 70, Some(4)), true),
      ("an op placed after it is welcomed back", &back, op("bob", "b1", 90, Some(5)), false),
      ("a revoked device's op above its revocation, after a welcome", &revoked, op("bob", "b1", 90, Some(4)), true),
      ("its op the revoker had seen", &revoked, op("bob", "b1", 90, Some(3)), false),
      ("another device of the identity a revocation leaves", &revoked, op("bob", "b2", 90, Some(9)), false),
    ];
    for (why, access, row, denied) in cases {
      assert_eq!(access.denies(&row).is_some(), denied, "{why}");
    }
  }

  #[test]
  fn a_revocation_never_denies_the_op_that_made_it() {
    let leaving = op("bob", "b1", 50, Some(9));
    let place = Pointer { hash: leaving.op.hash.clone(), time: 50, device: Some("b1".into()) };
    let recorded = Recorded { identity: "bob".into(), kind: Kind::Member, devices: [("b1".to_string(), Some(8))].into() };
    let access = Access { revocations: vec![Revocation { place, author: Some("bob".into()), applied: true, seq: Some(9), recorded }], welcomes: vec![] };
    assert!(access.denies(&leaving).is_none());
    assert!(access.denies(&op("bob", "b1", 40, Some(10))).is_some(), "but every other op of its devices past it");
  }

  // Whether a channel already has a device's revocation, so its identity's other devices need not record one.
  #[test]
  fn revokes_a_device_only_by_a_revocation_of_that_device() {
    let access = Access { revocations: vec![revocation(50, "bob", Kind::Member, &[("b1", Some(3))]), revocation(55, "bob", Kind::Device, &[("b2", None)])], welcomes: vec![] };
    let cases = [("revoked as a device", "b2", true), ("only removed with its member", "b1", false), ("never revoked", "b3", false)];
    for (why, device, revoked) in cases {
      assert_eq!(access.revokes_device(device), revoked, "{why}");
    }
  }

  #[test]
  fn a_welcome_before_a_removal_does_not_end_it() {
    let access = Access { revocations: vec![revocation(50, "bob", Kind::Member, &[("b1", Some(3))])], welcomes: vec![welcome(20, "bob")] };
    assert!(access.denies(&op("bob", "b1", 60, Some(4))).is_some());
    assert!(access.removed("bob"));
    assert_eq!(access.revoked_devices(), ["b1".to_string()].into());
  }

  #[test]
  fn an_identity_welcomed_back_is_a_member_again_but_a_revoked_device_stays_revoked() {
    let access = Access {
      revocations: vec![revocation(50, "bob", Kind::Member, &[("b1", Some(3))]), revocation(55, "bob", Kind::Device, &[("b2", Some(1))])],
      welcomes: vec![welcome(80, "bob")],
    };
    assert!(!access.removed("bob"));
    assert_eq!(access.revoked_devices(), ["b2".to_string()].into());
    assert_eq!(access.identities(), ["bob".to_string()].into());
  }

  #[test]
  fn an_undecided_revocation_denies_ops_but_takes_no_device_out_and_only_an_identity_leaves_itself() {
    let undecided = Revocation { applied: false, ..revocation(50, "bob", Kind::Member, &[("b1", Some(3))]) };
    let access = Access { revocations: vec![undecided], welcomes: vec![] };
    assert!(access.denies(&op("bob", "b1", 60, Some(4))).is_some());
    assert_eq!(access.revoked_devices(), BTreeSet::new());
    assert!(!access.left("bob"), "ann removed bob");
    let leaving = Revocation { author: Some("bob".into()), seq: None, ..revocation(50, "bob", Kind::Member, &[]) };
    assert!(!Access { revocations: vec![leaving.clone()], welcomes: vec![] }.left("bob"), "its leaving is not yet in p2panda");
    assert!(!Access { revocations: vec![Revocation { seq: Some(7), applied: false, ..leaving.clone() }], welcomes: vec![] }.left("bob"), "its leaving is not yet decided here");
    assert!(Access { revocations: vec![Revocation { seq: Some(7), ..leaving }], welcomes: vec![] }.left("bob"));
  }
}
