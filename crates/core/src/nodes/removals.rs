//! Removals on this device: the effects that cut a channel's devices off
//! (`crate::ops::cutoffs`), and what this device does once its cutoffs
//! change. The `cutoff` effect names the highest op this device holds from
//! each device it cuts off; the `revoke` effect has every channel the identity
//! holds here cut off one of its devices. Once a channel's cutoffs change, a
//! device of a manager of it takes the devices it cut off out of its p2panda
//! space (`members`), and a device whose identity left the channel stops
//! following it and deletes its copy, and the refs to it its identity's
//! channels hold here, once its leaving is in p2panda for the others.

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
use crate::ops::cutoffs::{Cut, Kind};
use crate::ops::oplog;

// What `[channel]` asks a cutoff of: the identity, why, and for a revocation the device.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
  identity: String,
  kind: Kind,
  device: Option<String>,
}

// The `cutoff` effect: the devices of an identity removed from the channel,
// or one of its own devices it revokes, each with the highest seq this
// device holds from it in the channel.
pub(crate) fn cutoff_effect(caller: Rc<ServiceCall>, input: Value, _timeout: Duration, reply: Reply) {
  reply(cut(&caller, input).map(|cut| json!(cut)))
}

fn cut(caller: &ServiceCall, input: Value) -> Result<Cut> {
  let actor = acting(caller, "Cutting off a device")?;
  let Asked { identity, kind, device } = serde_json::from_value(input)?;
  let (carbon, log) = (caller.carbon(), caller.space().channel.log());
  let devices: BTreeSet<String> = match (kind, device) {
    (Kind::Removed, _) => carbon.authors(&identity).into_keys().chain(oplog::devices_of(log, &identity)?).collect(),
    (Kind::Revoked, Some(device)) if identity == actor && carbon.lists(&identity, &device) => [device].into(),
    (Kind::Revoked, Some(device)) => return Err(forbidden(format!("{device} is not a device of {actor}'s, which alone revokes it"))),
    (Kind::Revoked, None) => return Err(bad_request("Revoking needs a device")),
  };
  let devices = devices.into_iter().map(|device| Ok((device.clone(), oplog::highest_seq(log, &device)?))).collect::<Result<_>>()?;
  Ok(Cut { identity, kind, devices })
}

// The `revoke` effect: every channel the identity holds on this device cuts
// off one of its devices, each by an op of its own; answers which channels.
pub(crate) fn revoke_effect(caller: Rc<ServiceCall>, input: Value, _timeout: Duration, reply: Reply) {
  let revoking = acting(&caller, "Revoking a device").and_then(|identity| input["device"].as_str().map(|device| (identity, device.to_string())).ok_or_else(|| bad_request("Revoking needs a device")));
  let (identity, device) = match revoking {
    Ok(revoking) => revoking,
    Err(error) => return reply(Err(error)),
  };
  let carbon = caller.carbon();
  let mut channels = held_in(&carbon.directory_of(Some(&identity)));
  channels.sort();
  for channel in &channels {
    carbon.record(Some(channel), Some(&identity), "POST [channel]/revoke", json!({"device": device}));
  }
  reply(Ok(json!({"channels": channels})))
}

impl Carbon {
  // Follow a channel's cutoffs on this device: in p2panda, and on its own
  // copy once its identity has left.
  pub(crate) fn follow_cutoffs(self: &Rc<Self>, channel: &Rc<Channel>) {
    self.converge_members(&channel.id);
    let left = channel.identity.as_deref().is_some_and(|identity| channel.cutoffs().is_ok_and(|cutoffs| cutoffs.left(identity)));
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
