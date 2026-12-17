//! Tests across the core: how calls apply, nest and roll back; what the op log
//! and results record; what `[@carbon]` founds, through `[channel]` and
//! `[identity]`, as ops; how channels name and create services; how effects
//! are made once and replayed; and how replicas converge.

use std::rc::Rc;

use serde_json::{Value, json};

use crate::ops::results::{self, OpResult};
use crate::testing::{actor, alice, call_now, carbon, entries, error_of, now, on, room, room_channel, service, space_now, texts};
use crate::ops::oplog::{self, Outcome};
use crate::{Actor, Db, Routing};

// The keys of the ops addressed to a store, in order.
fn logged(space: &crate::ServiceStore) -> Vec<String> {
  entries(space).into_iter().map(|op| op.key).collect()
}

// What became of each op addressed to a store, in order: applied, or not,
// with the status `[@error]` keeps for it; 0 while it is pending.
fn outcomes(space: &crate::ServiceStore) -> Vec<Result<(), u16>> {
  let ops = entries(space);
  ops.iter().map(|op| match results::of(space.store(), &op.hash).unwrap().map(|result| result.outcome) {
    Some(Outcome::Applied) => Ok(()),
    Some(_) => Err(error_of(space, &op.hash).map_or(0, |(_, error)| error.status)),
    None => Err(0),
  }).collect()
}

// A row from alice's other device, at a time of its own, received here.
fn arrives(carbon: &Rc<crate::Carbon>, space: &crate::ServiceStore, script: Value, time: u64) {
  arrives_recording(carbon, space, script, time, None);
}

// The same row, carrying the outputs of the effects its first run made there,
// as its log row records them, true or forged.
fn arrives_recording(carbon: &Rc<crate::Carbon>, space: &crate::ServiceStore, script: Value, time: u64, effects: Option<Vec<crate::ops::effects::Made>>) {
  let call = crate::Call::from_key(&format!("POST [{}]/run", space.runs.name)).unwrap();
  let actor = Actor { identity: Some("alice".into()), device: Some("laptop".into()) };
  let op = crate::ops::op::stamp(&actor, &call, &json!({"do": script}), &carbon.services().version(&space.runs.package), time);
  crate::testing::received(carbon, &space.channel.id, oplog::LogRow { op, effects, cause: None, seq: None });
}

mod access;
mod horizons;
mod transactions;
mod oplog_entries;
mod run_states;
mod identities;
mod channels;
mod effects;
mod deadlines;
mod quotas;
mod components;
mod lifecycle;
mod fetch;
mod replicas;
mod nodes;
mod milestone;
mod pruning;
mod snapshots;
mod revocations;
mod frames;
mod refusals;
mod causes;
mod reads;
mod calls;
mod scenarios;
mod lazyfs;
