//! Revocations on this device: the effect that records one, and what this
//! device does once a channel's access changes (`crate::ops::access`). The
//! `revoke` effect names the highest op this device holds from each device a
//! revocation covers. Once a channel's access changes, a device of a manager
//! of it takes the devices it revoked out of its p2panda space (`members`),
//! and a device whose identity left the channel stops following it and
//! deletes its copy, and the refs to it its identity's channels hold here,
//! once its leaving is in p2panda for the others. Which channels revoke a
//! device an identity's list revokes is `revocations`'.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::pairing::acting;
use crate::Reply;
use crate::calls::service_call::ServiceCall;
use crate::carbon::Carbon;
use crate::channels::channel::{Channel, held_in};
use crate::error::{Result, bad_request, forbidden};
use crate::ops::access::{Kind, Recorded};
use crate::ops::oplog;

// What `[channel]` asks a revocation of: the identity, what it covers, and for a device the device.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
  identity: String,
  kind: Kind,
  device: Option<String>,
}

// The `revoke` effect: the devices of a member removed from the channel or
// leaving it, or one device its identity revokes, each with the highest seq
// this device holds from it in the channel.
pub(crate) fn revoke_effect(caller: Rc<ServiceCall>, input: Value, _timeout: Duration, reply: Reply) {
  reply(revocation(&caller, input).map(|recorded| json!(recorded)))
}

fn revocation(caller: &ServiceCall, input: Value) -> Result<Recorded> {
  let actor = acting(caller, "Revoking access")?;
  let Asked { identity, kind, device } = serde_json::from_value(input)?;
  let (carbon, log) = (caller.carbon(), caller.space().channel.log());
  let devices: BTreeSet<String> = match (kind, device) {
    (Kind::Member, _) => carbon.authors(&identity).into_keys().chain(oplog::devices_of(log, &identity)?).collect(),
    (Kind::Device, Some(device)) if identity == actor && carbon.lists(&identity, &device) => [device].into(),
    (Kind::Device, Some(device)) => return Err(forbidden(format!("{device} is not a device of {actor}'s, which alone revokes it"))),
    (Kind::Device, None) => return Err(bad_request("Revoking a device needs the device")),
  };
  let devices = devices.into_iter().map(|device| Ok((device.clone(), oplog::highest_seq(log, &device)?))).collect::<Result<_>>()?;
  Ok(Recorded { identity, kind, devices })
}

impl Carbon {
  // Follow a channel's access on this device: in p2panda, and on its own
  // copy once its identity has left.
  pub(crate) fn follow_access(self: &Rc<Self>, channel: &Rc<Channel>) {
    self.converge_members(&channel.id);
    let left = channel.identity.as_deref().is_some_and(|identity| self.access(channel).is_ok_and(|access| access.left(identity)));
    if left {
      let (carbon, channel) = (Rc::downgrade(self), Rc::clone(channel));
      let _ = self.spawn(Box::pin(async move { carbon.upgrade().into_iter().for_each(|carbon| carbon.leave_copy(&channel)) }));
    }
  }

  // Delete this device's copy of a channel its identity left, and drop the
  // refs to it its identity's other channels hold here.
  fn leave_copy(self: &Rc<Self>, channel: &Channel) {
    let Some(identity) = channel.identity.clone() else { return };
    for holder in held_in(&self.directory_of(Some(&identity))).into_iter().filter(|holder| *holder != channel.id) {
      match self.read_tables(&holder, |db| Ok(!db.get("SELECT 1 AS present FROM ref WHERE channel = ?", &[json!(channel.id)])?.is_null())) {
        Ok(true) => self.record(Some(&holder), Some(&identity), &format!("DELETE [channel]/refs/{}", channel.id), Value::Null),
        Ok(false) => {}
        Err(error) => eprintln!("[carbondb] {holder}'s refs to {}, which was left, are not dropped: {}", channel.id, error.message),
      }
    }
    if let Err(error) = self.forget_channel(&channel.id) {
      eprintln!("[carbondb] {} was left, but its copy here stays: {}", channel.id, error.message);
    }
  }

}
