//! Shrinking: a failing scenario cut down to the smallest that still fails,
//! so the regression kept is one a person can read. Replicas are dropped
//! while more than two remain, then ops, in halves and then one at a time;
//! dropping an op drops the ops that name it too.

use std::collections::{BTreeMap, BTreeSet};

use super::scenario::{Delivery, Made, Scenario};

// The smallest scenario found that still fails.
pub fn shrink(scenario: Scenario, fails: impl Fn(&Scenario) -> bool) -> Scenario {
  let mut smallest = scenario;
  loop {
    let smaller = candidates(&smallest).into_iter().find(|candidate| fails(candidate));
    match smaller {
      Some(smaller) => smallest = smaller,
      None => return smallest,
    }
  }
}

// The scenarios one step smaller: without one replica, or without a run of ops.
fn candidates(scenario: &Scenario) -> Vec<Scenario> {
  let replicas = (2..scenario.replicas.len()).rev().map(|replica| without_replica(scenario, replica));
  let runs = runs(scenario.ops.len()).into_iter().map(|run| without_ops(scenario, &run));
  replicas.chain(runs).filter(|candidate| !candidate.ops.is_empty()).collect()
}

// Runs of op indices to try dropping, longest first: halves, quarters, and so on down to single ops.
fn runs(ops: usize) -> Vec<BTreeSet<usize>> {
  let lengths = std::iter::successors(Some(ops / 2), |length| (*length > 1).then_some(length / 2)).filter(|length| *length > 0);
  lengths.flat_map(|length| (0..ops).step_by(length).map(move |start| (start..(start + length).min(ops)).collect())).collect()
}

pub fn without_replica(scenario: &Scenario, replica: usize) -> Scenario {
  let replicas = scenario.replicas.iter().enumerate().filter(|(at, _)| *at != replica).map(|(_, delivery)| delivery.clone()).collect();
  Scenario { replicas, ..scenario.clone() }
}

// The scenario without these ops and every op that names one of them, the
// rest renumbered, and frames left empty dropped.
pub fn without_ops(scenario: &Scenario, dropped: &BTreeSet<usize>) -> Scenario {
  let mut gone = dropped.clone();
  for (at, made) in scenario.ops.iter().enumerate() {
    if made.path.values().any(|named| gone.contains(named)) {
      gone.insert(at);
    }
  }
  let kept: Vec<usize> = (0..scenario.ops.len()).filter(|at| !gone.contains(at)).collect();
  let renumbered: BTreeMap<usize, usize> = kept.iter().enumerate().map(|(new, old)| (*old, new)).collect();
  let ops = kept.iter().map(|at| {
    let made = &scenario.ops[*at];
    let path = made.path.iter().map(|(name, named)| (name.clone(), renumbered[named])).collect();
    Made { path, ..made.clone() }
  });
  let replicas = scenario.replicas.iter().map(|delivery| {
    let frames = delivery.frames.iter().map(|frame| frame.iter().filter_map(|op| renumbered.get(op).copied()).collect::<Vec<usize>>()).filter(|frame| !frame.is_empty()).collect();
    Delivery { frames }
  });
  Scenario { services: scenario.services.clone(), ops: ops.collect(), replicas: replicas.collect() }
}
