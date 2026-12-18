//! Joining a channel, as a device that does not hold it yet does: the channel
//! is created here (`Carbon::create_channel`), every row arrives through
//! `Carbon::receive`, which logs it for the store its channel names for it,
//! and each service the channel names is opened by that name, as a node
//! loading a channel opens it (`crate::nodes::load`).
//!
//! A channel a test founds is founded by its founder's device: its origin,
//! then a `POST [channel]/services` row for each service, as `[@carbon]` on
//! that device made and signed it (`founding`). The `[@carbon]` op whose call
//! made that row is left out: on another replica it only replays, creating
//! nothing (`tests::replicas`), and what the channel names follows from the
//! `[channel]` row alone.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::OnceLock;

use carbondb_svc_channel::horizons::{Head, Horizon, Policy, Proposal, Signed, endorsing};
use carbondb_svc_channel::{Named, signed};
use serde_json::{Value, json};

use super::until;
use crate::channels::channel::Channel;
use crate::keys::{self, KeyPair};
use crate::ops::oplog::LogRow;
use crate::{Actor, Call, Carbon, Routing, ServiceStore};

// The identity that founds a test's channels, and manages them.
pub const FOUNDER: &str = "founder";

// The device a test's managers make `[channel]` ops from, one for the whole
// test run, so every replica receives the same rows from it.
fn managers_device() -> &'static KeyPair {
  static DEVICE: OnceLock<KeyPair> = OnceLock::new();
  DEVICE.get_or_init(|| keys::generate().unwrap())
}

// The rows founding a channel from its first time on: its origin, managed by
// the founder and minting horizons when a policy is given, then the
// founder's naming of each service given, running the package of its name;
// published by the managers' device in that order, from seq 0.
pub fn founding(carbon: &Carbon, channel: &str, services: &[&str], time: u64, horizons: Option<&Policy>) -> Vec<LogRow> {
  let origin = managers(carbon, FOUNDER, "POST [channel]/origin", json!({"kind": "team", "name": "Founded", "manage": [FOUNDER], "horizons": horizons}), time);
  let named = services.iter().enumerate().map(|(at, name)| naming(carbon, FOUNDER, name, &store_in(name, channel), time + 1 + at as u64));
  std::iter::once(origin).chain(named).enumerate().map(|(seq, row)| LogRow { seq: Some(seq as u64), ..row }).collect()
}

// The id of a service's store in a channel a test founds.
pub fn store_in(name: &str, channel: &str) -> String {
  format!("{name}-in-{channel}")
}

// The row naming a service in a channel, placed at a time, as `[@carbon]` on
// a manager's device makes and signs it: the store's id, the package of its
// name it runs and that package's version here.
pub fn naming(carbon: &Carbon, manager: &str, name: &str, store: &str, time: u64) -> LogRow {
  let named = Named { name: name.into(), service: store.into(), package: name.into(), version: carbon.services().version(name), calls: vec![] };
  let claim = carbondb_service_bindings::signature::claim("POST [channel]/services", &signed(&named));
  let signature = keys::sign(&keys::credentials(&managers_device().secret).unwrap(), &claim);
  let input = json!({"name": named.name, "space": named.service, "package": named.package, "version": named.version, "calls": named.calls, "signature": signature});
  managers(carbon, manager, "POST [channel]/services", input, time)
}

// A horizon decided by the managers' device alone, as it published it, and
// the hash the next one follows: after the link `last`, as of a time,
// cutting each device's log at the seq given, with each device's latest op
// the heads give, recorded at a time as the managers' device's next op after
// its head. The managers' device is the whole electorate while fewer devices
// write than the channel's policy asks to vote instead
// (`carbondb_svc_channel::horizons::electorate`), so it is a head here.
pub fn deciding(carbon: &Carbon, last: &str, as_of: u64, (cutline, heads): (BTreeMap<String, u64>, BTreeMap<String, Head>), time: u64) -> (LogRow, String) {
  let device = managers_device();
  let seq = heads[&device.public].seq + 1;
  let proposal = Proposal { last_horizon: last.into(), as_of, cutline, heads, stores: BTreeMap::new(), managers: vec![FOUNDER.into()], evidence: vec![] };
  let hash = proposal.hash();
  let signature = keys::sign(&keys::credentials(&device.secret).unwrap(), &endorsing(last, &hash));
  let horizon = Horizon { proposal, endorsements: vec![Signed { device: device.public.clone(), signature }] };
  (LogRow { seq: Some(seq), ..managers(carbon, FOUNDER, "POST [channel]/horizon", json!(horizon), time) }, hash)
}

// A `[channel]` op a manager made from the managers' device, as it published it.
fn managers(carbon: &Carbon, manager: &str, key: &str, input: Value, time: u64) -> LogRow {
  let actor = Actor { identity: Some(manager.into()), device: Some(managers_device().public.clone()) };
  let call = Call::from_key(key).unwrap();
  published(crate::ops::op::stamp(&actor, &call, &input, &carbon.services().version("channel"), time))
}

// An op's row as its device publishes it, once its first run there recorded
// the effects it made: none, for every op a test makes this way.
pub fn published(op: crate::Op) -> LogRow {
  LogRow { effects: Some(vec![]), ..LogRow::new(op) }
}

// Join a channel by id, as an identity's device, receiving the rows given.
pub fn joined(carbon: &Rc<Carbon>, channel: &str, identity: &str, rows: &[LogRow]) -> Rc<Channel> {
  let joined = carbon.create_channel(channel, identity).unwrap();
  rows.iter().for_each(|row| received(carbon, channel, row.clone()));
  joined
}

// A row arrives on a channel, as from the device that made it.
pub fn received(carbon: &Rc<Carbon>, channel: &str, row: LogRow) {
  carbon.receive(channel, row, Box::new(|logged| logged.unwrap()));
}

// The store of a service a channel names, opened once the channel names it.
pub fn opened(carbon: &Rc<Carbon>, channel: &Rc<Channel>, name: &str) -> Rc<ServiceStore> {
  until(|| carbon.named(&channel.id, name).is_ok());
  carbon.named_store(channel, name).unwrap()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::carbon;

  #[test]
  fn a_device_joining_a_channel_opens_each_service_its_founding_rows_name_whatever_order_they_arrive_in() {
    for reversed in [false, true] {
      let (_directory, carbon) = carbon();
      let mut rows = founding(&carbon, "room", &["notes"], 1, None);
      if reversed {
        rows.reverse();
      }
      let room = joined(&carbon, "room", "alice", &rows);
      assert_eq!(opened(&carbon, &room, "notes").id, "notes-in-room", "reversed: {reversed}");
    }
  }
}
