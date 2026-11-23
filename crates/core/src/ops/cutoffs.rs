//! Cutoffs: the ops a channel refuses from devices it no longer takes ops
//! from. Removing a member, a member leaving, and revoking a device each make
//! a `cutoff` effect in `[channel]`, whose output names the identity, whether
//! it was removed or one of its devices revoked, and the highest seq the
//! device making it had seen from each of its devices: their positions in
//! their p2panda logs for the channel, which no device can backdate below, as
//! it could an op's time. The output travels on the op's row, so every
//! replica reads the same cutoff from its log.
//!
//! An op is refused when a cutoff cuts off its device, above the seq it
//! names, or at any seq for a device a removal does not name, and no welcome
//! of its identity back into the channel sits between the cutoff and the op.
//! A revoked device is never welcomed back: it joins again under a new key.
//! A cutoff or a welcome counts until its op is refused here, so one not yet
//! decided counts too: every replica refuses what a removal cuts off as
//! though it were not there, whichever arrived first, and a removal refused
//! keeps its outcome through a rewind (`oplog::outcome`), so it stops
//! counting for good. An op of this device not yet published has no seq, and
//! is above every cutoff. A cutoff never cuts off the op that made it, as a
//! member's leaving would its own.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Db;
use crate::error::{Result, ServiceError};
use crate::ops::effects::Made;
use crate::ops::oplog::LogRow;
use crate::ops::pointers::Pointer;

// The effect that makes a cutoff.
pub const EFFECT: &str = "cutoff";

// The code of the refusal an op a cutoff cuts off gets.
pub const CUT_OFF: &str = "CUT_OFF";

// Why a channel stops taking a device's ops: its identity was removed or left, or the device was revoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
  Removed,
  Revoked,
}

// What a cutoff effect answers: the identity, why, and the highest seq seen
// from each of its devices it names, none for one never seen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cut {
  pub identity: String,
  pub kind: Kind,
  pub devices: BTreeMap<String, Option<u64>>,
}

// A cutoff at the place of the op that made it, with the identity that made
// it, whether that op applied here, rather than being still undecided, and
// its seq, once it is in p2panda.
#[derive(Debug, Clone, PartialEq)]
pub struct Cutoff {
  pub place: Pointer,
  pub author: Option<String>,
  pub applied: bool,
  pub seq: Option<u64>,
  pub cut: Cut,
}

// A welcome of an identity into the channel, at the place of its op.
#[derive(Debug, Clone, PartialEq)]
pub struct Welcome {
  pub place: Pointer,
  pub identity: String,
}

// A channel's cutoffs and welcomes, as its log holds them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cutoffs {
  pub cutoffs: Vec<Cutoff>,
  pub welcomes: Vec<Welcome>,
}

impl Cutoffs {
  // Read them from a channel's log: the `[channel]` ops carrying a cutoff
  // or a welcome of an identity, but those refused here.
  pub fn read(log: &dyn Db) -> Result<Cutoffs> {
    let sql = "SELECT o.hash, o.time, o.device, o.author, o.seq, c.outcome, json_extract(e.value, '$.name') AS name, json_extract(e.value, '$.output') AS output
      FROM carbon_oplog o JOIN json_each(o.effects) e LEFT JOIN carbon_outcome c ON c.hash = o.hash
      WHERE o.service = 'channel' AND json_extract(e.value, '$.name') IN ('cutoff', 'welcome') AND json_extract(e.value, '$.output.identity') IS NOT NULL AND c.outcome IS NOT 'refused'";
    let rows = log.all(sql, &[])?;
    rows.iter().try_fold(Cutoffs::default(), |mut read, row| {
      let output: Value = serde_json::from_str(row["output"].as_str().unwrap_or("null"))?;
      let place = Pointer::of(row);
      match row["name"].as_str() {
        Some(EFFECT) => {
          let (author, applied) = (row["author"].as_str().map(str::to_string), row["outcome"].as_str() == Some("applied"));
          read.cutoffs.push(Cutoff { place, author, applied, seq: row["seq"].as_u64(), cut: serde_json::from_value(output)? })
        }
        _ => read.welcomes.push(Welcome { place, identity: output["identity"].as_str().unwrap_or_default().to_string() }),
      }
      Ok(read)
    })
  }

  // The cutoff that refuses an op, if one does.
  pub fn refusing(&self, row: &LogRow) -> Option<&Cutoff> {
    let (Some(identity), Some(device)) = (row.op.author.as_deref(), row.op.device.as_deref()) else { return None };
    let place = Pointer { hash: row.op.hash.clone(), time: row.op.time, device: row.op.device.clone() };
    self.cutoffs.iter().find(|cutoff| cutoff.cut.identity == identity && cutoff.place != place && cuts(&cutoff.cut, device, row.seq) && !self.welcomed_between(cutoff, &place))
  }

  // Why an op is refused, if a cutoff refuses it.
  pub fn refuses(&self, row: &LogRow) -> Option<ServiceError> {
    self.refusing(row).map(|cutoff| cut_off(&cutoff.cut))
  }

  // The identities a cutoff names.
  pub fn identities(&self) -> BTreeSet<String> {
    self.cutoffs.iter().map(|cutoff| cutoff.cut.identity.clone()).collect()
  }

  // Whether an identity is out of the channel: removed, or it left, and not welcomed back since.
  pub fn removed(&self, identity: &str) -> bool {
    self.in_force().any(|cutoff| cutoff.cut.identity == identity && cutoff.cut.kind == Kind::Removed)
  }

  // Whether an identity left the channel itself, by an op that applied here
  // and is in p2panda, and was not welcomed back since.
  pub fn left(&self, identity: &str) -> bool {
    self.in_force().any(|cutoff| cutoff.cut.identity == identity && cutoff.cut.kind == Kind::Removed && cutoff.author.as_deref() == Some(identity) && cutoff.applied && cutoff.seq.is_some())
  }

  // The devices the channel takes no more ops from: those a cutoff in force
  // whose op applied here names. One still undecided cuts off ops, but takes
  // no device out of the channel's p2panda space until it applies.
  pub fn cut_devices(&self) -> BTreeSet<String> {
    self.in_force().filter(|cutoff| cutoff.applied).flat_map(|cutoff| cutoff.cut.devices.keys().cloned()).collect()
  }

  // The cutoffs no welcome has ended since.
  fn in_force(&self) -> impl Iterator<Item = &Cutoff> {
    self.cutoffs.iter().filter(|cutoff| cutoff.cut.kind == Kind::Revoked || !self.welcomes.iter().any(|welcome| welcome.identity == cutoff.cut.identity && cutoff.place.before(&welcome.place)))
  }

  // Whether a welcome of the cutoff's identity sits between it and a place, ending it there.
  fn welcomed_between(&self, cutoff: &Cutoff, place: &Pointer) -> bool {
    cutoff.cut.kind == Kind::Removed && self.welcomes.iter().any(|welcome| welcome.identity == cutoff.cut.identity && cutoff.place.before(&welcome.place) && welcome.place.before(place))
  }
}

// Whether a cut takes no more of a device's ops past a seq: above the seq it
// names for it, any of them for one never seen or one a removal does not name.
fn cuts(cut: &Cut, device: &str, seq: Option<u64>) -> bool {
  match cut.devices.get(device) {
    Some(Some(highest)) => seq.is_none_or(|seq| seq > *highest),
    Some(None) => true,
    None => cut.kind == Kind::Removed,
  }
}

// Whether an op's effects carry a cutoff, or a welcome of an identity, which a channel's cutoffs are read from.
pub fn carried(effects: &[Made]) -> bool {
  effects.iter().any(|made| made.name == EFFECT || (made.name == "welcome" && made.output.as_ref().is_ok_and(|output| output.get("identity").is_some())))
}

// Why a channel refuses an op a cutoff cuts off.
pub fn cut_off(cut: &Cut) -> ServiceError {
  let why = match cut.kind {
    Kind::Removed => format!("its identity {} is no longer a member of this channel", cut.identity),
    Kind::Revoked => "its device was revoked".to_string(),
  };
  ServiceError::new(403, CUT_OFF, format!("This channel takes no more of this op's device's ops: {why}"))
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

  fn cutoff(time: u64, identity: &str, kind: Kind, devices: &[(&str, Option<u64>)]) -> Cutoff {
    Cutoff { place: place(time), author: Some("ann".into()), applied: true, seq: Some(1), cut: Cut { identity: identity.into(), kind, devices: devices.iter().map(|(device, seq)| (device.to_string(), *seq)).collect() } }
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
  fn refuses_a_device_ops_above_its_cutoff_until_its_identity_is_welcomed_back() {
    let removed = Cutoffs { cutoffs: vec![cutoff(50, "bob", Kind::Removed, &[("b1", Some(3)), ("b2", None)])], welcomes: vec![] };
    let back = Cutoffs { welcomes: vec![welcome(80, "bob")], ..removed.clone() };
    let revoked = Cutoffs { cutoffs: vec![cutoff(50, "bob", Kind::Revoked, &[("b1", Some(3))])], welcomes: vec![welcome(80, "bob")] };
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
      ("a revoked device's op above its cutoff, after a welcome", &revoked, op("bob", "b1", 90, Some(4)), true),
      ("its op the revoker had seen", &revoked, op("bob", "b1", 90, Some(3)), false),
      ("another device of the identity a revocation leaves", &revoked, op("bob", "b2", 90, Some(9)), false),
    ];
    for (why, cutoffs, row, refused) in cases {
      assert_eq!(cutoffs.refuses(&row).is_some(), refused, "{why}");
    }
  }

  #[test]
  fn a_cutoff_never_cuts_off_the_op_that_made_it() {
    let leaving = op("bob", "b1", 50, Some(9));
    let place = Pointer { hash: leaving.op.hash.clone(), time: 50, device: Some("b1".into()) };
    let cut = Cut { identity: "bob".into(), kind: Kind::Removed, devices: [("b1".to_string(), Some(8))].into() };
    let cutoffs = Cutoffs { cutoffs: vec![Cutoff { place, author: Some("bob".into()), applied: true, seq: Some(9), cut }], welcomes: vec![] };
    assert!(cutoffs.refuses(&leaving).is_none());
    assert!(cutoffs.refuses(&op("bob", "b1", 40, Some(10))).is_some(), "but every other op of its devices past it");
  }

  #[test]
  fn a_welcome_before_a_removal_does_not_end_it() {
    let cutoffs = Cutoffs { cutoffs: vec![cutoff(50, "bob", Kind::Removed, &[("b1", Some(3))])], welcomes: vec![welcome(20, "bob")] };
    assert!(cutoffs.refuses(&op("bob", "b1", 60, Some(4))).is_some());
    assert!(cutoffs.removed("bob"));
    assert_eq!(cutoffs.cut_devices(), ["b1".to_string()].into());
  }

  #[test]
  fn an_identity_welcomed_back_is_a_member_again_but_a_revoked_device_stays_cut_off() {
    let cutoffs = Cutoffs {
      cutoffs: vec![cutoff(50, "bob", Kind::Removed, &[("b1", Some(3))]), cutoff(55, "bob", Kind::Revoked, &[("b2", Some(1))])],
      welcomes: vec![welcome(80, "bob")],
    };
    assert!(!cutoffs.removed("bob"));
    assert_eq!(cutoffs.cut_devices(), ["b2".to_string()].into());
    assert_eq!(cutoffs.identities(), ["bob".to_string()].into());
  }

  #[test]
  fn an_undecided_cutoff_refuses_ops_but_takes_no_device_out_and_only_an_identity_leaves_itself() {
    let undecided = Cutoff { applied: false, ..cutoff(50, "bob", Kind::Removed, &[("b1", Some(3))]) };
    let cutoffs = Cutoffs { cutoffs: vec![undecided], welcomes: vec![] };
    assert!(cutoffs.refuses(&op("bob", "b1", 60, Some(4))).is_some());
    assert_eq!(cutoffs.cut_devices(), BTreeSet::new());
    assert!(!cutoffs.left("bob"), "ann removed bob");
    let leaving = Cutoff { author: Some("bob".into()), seq: None, ..cutoff(50, "bob", Kind::Removed, &[]) };
    assert!(!Cutoffs { cutoffs: vec![leaving.clone()], welcomes: vec![] }.left("bob"), "its leaving is not yet in p2panda");
    assert!(!Cutoffs { cutoffs: vec![Cutoff { seq: Some(7), applied: false, ..leaving.clone() }], welcomes: vec![] }.left("bob"), "its leaving is not yet decided here");
    assert!(Cutoffs { cutoffs: vec![Cutoff { seq: Some(7), ..leaving }], welcomes: vec![] }.left("bob"));
  }
}
