//! The voting round on one horizon, as a device follows it: single-decree
//! Paxos, one round after each decided horizon, among the electorate the
//! chain fixes (`carbondb_svc_channel::horizons::electorate`). Pure: what
//! goes over the network, what is kept, and when, is `crate::nodes::horizons`.
//!
//! An initiator proposes what it holds behind the window and asks the
//! electorate to endorse it. A voter endorses only a proposal that matches
//! what it holds itself, and only one after each horizon: its promise, kept
//! before it is sent, which it hands to any later initiator instead. An
//! initiator that hears an endorsement of another proposal adopts the one
//! endorsed most (ties to the lowest hash), as a Paxos proposer adopts the
//! value already accepted, so every initiator converges on one. Whoever
//! gathers a majority mints it as a horizon op carrying every endorsement,
//! which every replica checks alone. A device heard endorsing two proposals
//! is evidence for the next horizon, and votes no more.
//!
//! Devices start in the order a hash of the last horizon and their keys
//! gives (`rank`), each waiting its turn; one that hears an initiator joins it.

use std::collections::{BTreeMap, BTreeSet};

use carbondb_svc_channel::horizons::{Evidence, Head, Horizon, Proposal, Signed, endorsing};
use carbondb_service_bindings::signature::CheckBatch;
use serde::{Deserialize, Serialize};

// What devices say in a voting round, on the channel's ephemeral topic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "vote", rename_all = "lowercase")]
pub enum Vote {
  // An initiator asks for endorsements of a proposal, showing those it holds.
  Propose { proposal: Proposal, endorsements: Vec<Signed> },
  // A voter endorses a proposal: the one asked, or the one it promised before.
  Endorse { proposal: Proposal, endorsement: Signed },
  // A voter whose own holdings differ from a proposal's, and why.
  Differs { last_horizon: String, proposal: String, why: String },
}

// What a device holds behind a horizon's `as_of`, as a proposal states it.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
  pub cutline: BTreeMap<String, u64>,
  pub heads: BTreeMap<String, Head>,
  pub stores: BTreeMap<String, String>,
  pub managers: Vec<String>,
}

impl View {
  // The proposal this view makes after a horizon, as of a time, with the evidence held.
  pub fn proposal(self, last_horizon: &str, as_of: u64, evidence: Vec<Evidence>) -> Proposal {
    Proposal { last_horizon: last_horizon.to_string(), as_of, cutline: self.cutline, heads: self.heads, stores: self.stores, managers: self.managers, evidence }
  }

  // Why a proposal differs from what this device holds as of its `as_of`, if it does.
  pub fn differs(&self, asked: &Proposal) -> Option<String> {
    let differing = [("cutline", self.cutline == asked.cutline), ("stores", self.stores == asked.stores), ("managers", self.managers == asked.managers)];
    differing.iter().find(|(_, same)| !same).map(|(what, _)| format!("Its {what} differs from what this device holds before {}", asked.as_of))
  }
}

// How a voter answers an initiator: with the proposal it promised after the
// same horizon, if it did; else endorsing the one asked, unless what it
// holds differs.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
  Endorse(Proposal),
  Differs(String),
}

pub fn answer(promised: Option<Proposal>, asked: &Proposal, differs: Option<String>) -> Answer {
  match (promised, differs) {
    (Some(promised), _) => Answer::Endorse(promised),
    (None, Some(why)) => Answer::Differs(why),
    (None, None) => Answer::Endorse(asked.clone()),
  }
}

// The order devices start a round in: by the hash of the last horizon and their key.
pub fn rank<'a>(last_horizon: &str, devices: impl IntoIterator<Item = &'a String>) -> Vec<String> {
  let mut ranked: Vec<(String, String)> = devices.into_iter().map(|device| (blake3::hash(format!("{last_horizon}{device}").as_bytes()).to_hex().to_string(), device.clone())).collect();
  ranked.sort();
  ranked.into_iter().map(|(_, device)| device).collect()
}

// How long after an ask an initiator counts as live, in turns.
const LIVE_TURNS: u64 = 2;

// What a device does next in a round: nothing, with no horizon due; wait a
// turn; ask again for the proposal it gathers for; or propose, as of a time.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
  Idle,
  Wait,
  Ask(String),
  Propose(u64),
}

// A round as one device follows it: what it heard, and what it does.
#[derive(Debug, Clone)]
pub struct Round {
  pub last_horizon: String,
  pub electorate: BTreeSet<String>,
  // Each proposal heard, and its endorsements by device, by its hash.
  heard: BTreeMap<String, (Proposal, BTreeMap<String, String>)>,
  // The proposal this device gathers for, once it initiates.
  pub proposing: Option<String>,
  // Whether this device minted the proposal it gathered for.
  pub minted: bool,
  // When this device first found a horizon due, and last heard an initiator ask, by the wall clock.
  pub due_since: Option<u64>,
  pub asked_at: Option<u64>,
}

impl Round {
  pub fn new(last_horizon: &str, electorate: BTreeSet<String>) -> Round {
    Round { last_horizon: last_horizon.to_string(), electorate, heard: BTreeMap::new(), proposing: None, minted: false, due_since: None, asked_at: None }
  }

  // Take in a proposal heard and the endorsements shown for it: each by a
  // voter, whose signature verifies, given a batch check. A proposal after
  // another horizon is not this round's.
  pub fn gather(&mut self, proposal: &Proposal, signed: &[Signed], verify: &CheckBatch) {
    if proposal.last_horizon != self.last_horizon {
      return;
    }
    let hash = proposal.hash();
    let message = endorsing(&self.last_horizon, &hash);
    let voters: Vec<&Signed> = signed.iter().filter(|one| self.electorate.contains(&one.device)).collect();
    let valid = voters.into_iter().filter(|one| verify(&[(one.device.as_str(), one.signature.as_str(), message.clone())]));
    let endorsements: Vec<(String, String)> = valid.map(|one| (one.device.clone(), one.signature.clone())).collect();
    let (_, gathered) = self.heard.entry(hash).or_insert_with(|| (proposal.clone(), BTreeMap::new()));
    gathered.extend(endorsements);
  }

  // The voters heard endorsing two proposals, with both signatures.
  pub fn evidence(&self) -> Vec<Evidence> {
    let mut signed: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (hash, (_, gathered)) in &self.heard {
      for (device, signature) in gathered {
        signed.entry(device).or_default().push((hash, signature));
      }
    }
    let twice = signed.into_iter().filter(|(_, signed)| signed.len() > 1);
    twice.map(|(device, signed)| Evidence { device: device.to_string(), last_horizon: self.last_horizon.clone(), proposals: [signed[0].0.into(), signed[1].0.into()], signatures: [signed[0].1.into(), signed[1].1.into()] }).collect()
  }

  // The proposal to gather for: the one endorsed most, ties to the lowest
  // hash, counting no double signer; none until one is endorsed.
  pub fn adopted(&self) -> Option<&Proposal> {
    let double: BTreeSet<String> = self.evidence().into_iter().map(|found| found.device).collect();
    let counted = self.heard.iter().map(|(hash, (proposal, gathered))| (gathered.keys().filter(|device| !double.contains(*device)).count(), hash, proposal));
    let endorsed = counted.filter(|(count, _, _)| *count > 0);
    endorsed.max_by(|(one, one_hash, _), (other, other_hash, _)| one.cmp(other).then(other_hash.cmp(one_hash))).map(|(_, _, proposal)| proposal)
  }

  // What a device does next, at a time, when a horizon is due as of another,
  // or none is, with turns of a length: an initiator asks again until it
  // mints; a voter proposes once its turn comes, unless an initiator asked
  // within the last turns.
  pub fn step(&mut self, device: &str, now: u64, due: Option<u64>, turn_ms: u64) -> Step {
    if self.minted {
      return Step::Wait;
    }
    if let Some(proposing) = &self.proposing {
      return Step::Ask(proposing.clone());
    }
    let Some(as_of) = due else {
      self.due_since = None;
      return Step::Idle;
    };
    if !self.electorate.contains(device) || self.asked_at.is_some_and(|asked| now < asked + LIVE_TURNS * turn_ms) {
      return Step::Wait;
    }
    let since = *self.due_since.get_or_insert(now);
    let place = rank(&self.last_horizon, &self.electorate).iter().position(|voter| voter == device).unwrap_or_default() as u64;
    match now < since + place * turn_ms {
      true => Step::Wait,
      false => Step::Propose(as_of),
    }
  }

  // A proposal heard, by its hash.
  pub fn proposal(&self, hash: &str) -> Option<&Proposal> {
    self.heard.get(hash).map(|(proposal, _)| proposal)
  }

  // The endorsements gathered for a proposal.
  pub fn endorsements(&self, hash: &str) -> Vec<Signed> {
    let gathered = self.heard.get(hash).map(|(_, gathered)| gathered.clone()).unwrap_or_default();
    gathered.into_iter().map(|(device, signature)| Signed { device, signature }).collect()
  }

  // The horizon op's input once a majority of the electorate endorsed a proposal.
  pub fn decided(&self, hash: &str) -> Option<Horizon> {
    let endorsements = self.endorsements(hash);
    let majority = endorsements.len() * 2 > self.electorate.len();
    majority.then(|| Horizon { proposal: self.proposal(hash).cloned().unwrap(), endorsements })
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::keys::{self, KeyPair};
  use carbondb_service_bindings::signature::all_verify;

  fn proposal(last_horizon: &str, as_of: u64) -> Proposal {
    let view = View { cutline: BTreeMap::new(), heads: BTreeMap::new(), stores: BTreeMap::new(), managers: vec!["alice".into()] };
    view.proposal(last_horizon, as_of, vec![])
  }

  fn signed(key: &KeyPair, proposal: &Proposal) -> Signed {
    let credentials = keys::credentials(&key.secret).unwrap();
    Signed { device: key.public.clone(), signature: keys::sign(&credentials, &endorsing(&proposal.last_horizon, &proposal.hash())) }
  }

  fn voters(n: usize) -> (Vec<KeyPair>, BTreeSet<String>) {
    let keys: Vec<KeyPair> = (0..n).map(|_| keys::generate().unwrap()).collect();
    let electorate = keys.iter().map(|key| key.public.clone()).collect();
    (keys, electorate)
  }

  #[test]
  fn a_voter_endorses_what_it_holds_and_after_a_promise_only_the_proposal_it_promised() {
    let (asked, other) = (proposal("h0", 50), proposal("h0", 60));
    let cases = [
      ("nothing promised, nothing differs", None, None, Answer::Endorse(asked.clone())),
      ("nothing promised, its holdings differ", None, Some("stores".to_string()), Answer::Differs("stores".into())),
      ("another promised", Some(other.clone()), None, Answer::Endorse(other.clone())),
      ("another promised, though its holdings differ", Some(other.clone()), Some("stores".to_string()), Answer::Endorse(other.clone())),
    ];
    for (name, promised, differs, expected) in cases {
      assert_eq!(answer(promised, &asked, differs), expected, "{name}");
    }
  }

  #[test]
  fn a_majority_of_the_electorate_decides_counting_only_voters_whose_signatures_verify() {
    let (keys, electorate) = voters(4);
    let stranger = keys::generate().unwrap();
    let asked = proposal("h0", 50);
    let forged = Signed { device: keys[2].public.clone(), signature: signed(&keys[3], &asked).signature };
    let cases: [(&str, Vec<Signed>, bool); 4] = [
      ("two of four is no majority", vec![signed(&keys[0], &asked), signed(&keys[1], &asked)], false),
      ("three of four is", vec![signed(&keys[0], &asked), signed(&keys[1], &asked), signed(&keys[2], &asked)], true),
      ("a stranger does not count", vec![signed(&keys[0], &asked), signed(&keys[1], &asked), signed(&stranger, &asked)], false),
      ("a forged signature does not count", vec![signed(&keys[0], &asked), signed(&keys[1], &asked), forged], false),
    ];
    for (name, endorsements, decides) in cases {
      let mut round = Round::new("h0", electorate.clone());
      round.gather(&asked, &endorsements, &all_verify);
      assert_eq!(round.decided(&asked.hash()).is_some(), decides, "{name}");
    }
  }

  #[test]
  fn an_initiator_adopts_the_proposal_endorsed_most_and_ties_go_to_the_lowest_hash() {
    let (keys, electorate) = voters(5);
    let (one, other) = (proposal("h0", 50), proposal("h0", 60));
    let lowest = if one.hash() < other.hash() { &one } else { &other };
    let mut round = Round::new("h0", electorate);
    assert_eq!(round.adopted(), None, "nothing endorsed yet");
    round.gather(&one, &[signed(&keys[0], &one)], &all_verify);
    round.gather(&other, &[signed(&keys[1], &other)], &all_verify);
    assert_eq!(round.adopted(), Some(lowest), "a tie");
    round.gather(&other, &[signed(&keys[2], &other)], &all_verify);
    assert_eq!(round.adopted(), Some(&other), "endorsed most");
  }

  #[test]
  fn a_voter_heard_endorsing_two_proposals_is_evidence_and_counts_for_neither() {
    let (keys, electorate) = voters(3);
    let (one, other) = (proposal("h0", 50), proposal("h0", 60));
    let mut round = Round::new("h0", electorate);
    round.gather(&one, &[signed(&keys[0], &one), signed(&keys[1], &one)], &all_verify);
    round.gather(&other, &[signed(&keys[0], &other)], &all_verify);
    let evidence = round.evidence();
    assert_eq!(evidence.iter().map(|found| found.device.clone()).collect::<Vec<_>>(), vec![keys[0].public.clone()]);
    assert_eq!(carbondb_svc_channel::horizons::double_signers(&evidence, &all_verify).unwrap().len(), 1, "the evidence verifies as [channel] checks it");
    assert_eq!(round.adopted(), Some(&one), "the double signer counts for neither");
  }

  #[test]
  fn each_voter_proposes_at_its_turn_unless_an_initiator_asked_lately() {
    let (_, electorate) = voters(3);
    let order = rank("h0", &electorate);
    let turn = 100;
    let at = |device: &str, asked_at: Option<u64>, times: &[u64]| {
      let mut round = Round::new("h0", electorate.clone());
      round.asked_at = asked_at;
      times.iter().map(|now| round.step(device, *now, Some(50), turn)).collect::<Vec<_>>()
    };
    assert_eq!(at(&order[0], None, &[1000]), vec![Step::Propose(50)], "the first proposes at once");
    assert_eq!(at(&order[2], None, &[1000, 1150, 1200]), vec![Step::Wait, Step::Wait, Step::Propose(50)], "the third after two turns");
    assert_eq!(at(&order[0], Some(950), &[1000, 1150]), vec![Step::Wait, Step::Propose(50)], "an initiator heard keeps it waiting two turns");
    assert_eq!(at("stranger", None, &[1000]), vec![Step::Wait], "a device outside the electorate proposes nothing");
    let mut round = Round::new("h0", electorate.clone());
    assert_eq!(round.step(&order[0], 1000, None, turn), Step::Idle, "no horizon due");
    round.proposing = Some("p".into());
    assert_eq!(round.step(&order[0], 1000, Some(50), turn), Step::Ask("p".into()), "an initiator asks again");
    round.minted = true;
    assert_eq!(round.step(&order[0], 1000, Some(50), turn), Step::Wait, "until it mints");
  }

  #[test]
  fn a_proposal_after_another_horizon_is_not_this_rounds() {
    let (keys, electorate) = voters(1);
    let elsewhere = proposal("h1", 50);
    let mut round = Round::new("h0", electorate);
    round.gather(&elsewhere, &[signed(&keys[0], &elsewhere)], &all_verify);
    assert_eq!(round.adopted(), None);
  }

  #[test]
  fn devices_start_in_an_order_each_horizon_draws_anew() {
    let devices: Vec<String> = (0..8).map(|n| format!("device-{n}")).collect();
    let first = rank("h0", &devices);
    assert_eq!(first, rank("h0", devices.iter().rev()), "the same whatever order they are listed in");
    assert_ne!(first, rank("h1", &devices), "another horizon, another order");
  }

  #[test]
  fn a_view_differs_from_a_proposal_by_its_cutline_stores_or_managers_not_its_heads() {
    let view = View { cutline: BTreeMap::from([("a".into(), 3)]), heads: BTreeMap::new(), stores: BTreeMap::from([("channel".into(), "c1".into())]), managers: vec!["alice".into()] };
    let asked = view.clone().proposal("h0", 50, vec![]);
    let with = |change: &dyn Fn(&mut Proposal)| {
      let mut changed = asked.clone();
      change(&mut changed);
      view.differs(&changed).map(|why| why.split(' ').nth(1).unwrap().to_string())
    };
    assert_eq!(with(&|_| {}), None);
    assert_eq!(with(&|asked| asked.heads = BTreeMap::from([("a".into(), Head { identity: "alice".into(), seq: 9 })])), None);
    assert_eq!(with(&|asked| { asked.cutline.insert("a".into(), 4); }), Some("cutline".into()));
    assert_eq!(with(&|asked| { asked.stores.insert("notes".into(), "n1".into()); }), Some("stores".into()));
    assert_eq!(with(&|asked| asked.managers.push("bob".into())), Some("managers".into()));
  }
}
