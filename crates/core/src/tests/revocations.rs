//! Revocations follow the list (`crate::nodes::revocations`): a device whose
//! identity's list revokes another, by a third device, waits for a sync of
//! each channel with that third device, or for `WAIT_FOR_REVOKER`, and records
//! the revocation itself only where the channel still lacks it.

use super::*;
use crate::nodes::revocations::WAIT_FOR_REVOKER;
use crate::nodes::spaces::{Stage, SyncSession};
use crate::testing::{Timers, until};
use carbondb_svc_list::facts::{Entry, Fact, Place, Signed};

// Alice on this device, with her list naming two more of her devices, the
// phone and the laptop, and then the phone revoking the laptop.
struct Revoked {
  carbon: Rc<crate::Carbon>,
  timers: Timers,
  identity: crate::Identity,
  phone: String,
  laptop: String,
  _directory: tempfile::TempDir,
}

fn revoked_by_the_phone() -> Revoked {
  revoked_by(|_, phone| phone.to_string())
}

// The same, revoked by the device the revoking one is, of this device and the phone.
fn revoked_by(revoker: impl Fn(&str, &str) -> String) -> Revoked {
  let (_directory, carbon, timers) = crate::testing::syncing_timed("mode = \"ref\"\nmdns = \"off\"");
  let identity = alice(&carbon);
  until(|| carbon.followed(&identity.personal).is_some());
  let (phone, laptop) = (crate::keys::generate().unwrap().public, crate::keys::generate().unwrap().public);
  let revoking = revoker(&identity.device, &phone);
  let entries = [
    (1, &identity.device, Fact::Origin { device: identity.device.clone(), bundle: None }),
    (2, &identity.device, Fact::Author { device: phone.clone(), bundle: None }),
    (3, &identity.device, Fact::Author { device: laptop.clone(), bundle: None }),
    (4, &revoking, Fact::Revoked { device: laptop.clone() }),
  ];
  for (time, signer, fact) in entries {
    let place = Place { time, device: signer.clone(), hash: format!("{time}") };
    carbon.list_arrived(&identity.id, Signed { signer: signer.clone(), entry: Entry { list: identity.id.clone(), place, fact } });
  }
  Revoked { carbon, timers, identity, phone, laptop, _directory }
}

impl Revoked {
  // The revocations of a device in alice's personal channel, by the device that recorded each.
  fn revocations(&self) -> Vec<String> {
    let personal = self.carbon.opened(&self.identity.personal).unwrap();
    let revoking = |op: &crate::Op| op.key == "POST [channel]/revoke" && op.input["device"] == json!(self.laptop);
    entries(&personal).iter().filter(|op| revoking(op)).map(|op| op.device.clone().unwrap_or_default()).collect()
  }

  fn revokes_the_laptop(&self) -> bool {
    self.carbon.channel(&self.identity.personal).and_then(|channel| channel.access()).is_ok_and(|access| access.revokes_device(&self.laptop))
  }

  // A sync of alice's personal channel with one of her devices.
  fn synced(&self, remote: &str, session: u64, stage: Stage) {
    self.carbon.sync_changed(SyncSession { space: self.identity.personal.clone(), remote: remote.to_string(), session, stage });
  }

  // The phone's own revocation of the laptop, as a sync with it brings it.
  fn phones_revocation_arrives(&self) {
    let actor = Actor { identity: Some(self.identity.id.clone()), device: Some(self.phone.clone()) };
    let call = <crate::Call as Routing>::from_key("POST [channel]/revoke").unwrap();
    let op = crate::ops::op::stamp(&actor, &call, &json!({"device": self.laptop}), &self.carbon.services().version("channel"), crate::ops::clock::wall());
    let recorded = json!({"identity": self.identity.id, "kind": "device", "devices": {self.laptop.clone(): null}});
    let made = crate::ops::effects::Made { name: "revoke".into(), input: json!({"identity": self.identity.id, "kind": "device", "device": self.laptop}), output: Ok(recorded) };
    let row = oplog::LogRow { effects: Some(vec![made]), ..oplog::LogRow::new(op) };
    self.carbon.receive_in(&self.carbon.opened(&self.identity.personal).unwrap(), row).unwrap();
  }
}

#[test]
fn a_device_records_a_revocation_once_a_sync_with_the_revoking_device_begun_since_ends() {
  let revoked = revoked_by_the_phone();
  revoked.synced(&revoked.phone, 1, Stage::Started);
  assert!(revoked.revocations().is_empty(), "it waits while the sync is under way");
  revoked.synced(&revoked.phone, 1, Stage::Ended);
  until(|| revoked.revokes_the_laptop());
  assert_eq!(revoked.revocations(), [revoked.identity.device.as_str()], "the phone did not hold the channel, so this device records it");
}

#[test]
fn a_device_records_no_revocation_the_revoking_device_brought_to_the_channel() {
  let revoked = revoked_by_the_phone();
  revoked.synced(&revoked.phone, 1, Stage::Started);
  revoked.phones_revocation_arrives();
  revoked.synced(&revoked.phone, 1, Stage::Ended);
  until(|| revoked.revokes_the_laptop());
  revoked.timers.pass(WAIT_FOR_REVOKER);
  assert_eq!(revoked.revocations(), [revoked.phone.as_str()], "only the phone's");
}

#[test]
fn a_device_records_a_revocation_itself_once_the_revoking_device_stays_away_past_the_wait() {
  let revoked = revoked_by_the_phone();
  assert!(revoked.timers.delays().contains(&WAIT_FOR_REVOKER) && revoked.revocations().is_empty(), "it waits for the phone");
  revoked.timers.pass(WAIT_FOR_REVOKER);
  until(|| revoked.revokes_the_laptop());
  revoked.synced(&revoked.phone, 1, Stage::Started);
  revoked.synced(&revoked.phone, 1, Stage::Ended);
  assert_eq!(revoked.revocations(), [revoked.identity.device.as_str()], "once, though the phone syncs later");
}

// This device's own entry, read back from its list as after a restart, with
// a channel that lacks the revocation: recorded at once, with no wait.
#[test]
fn a_device_records_its_own_revocation_in_a_channel_lacking_it_at_once() {
  let revoked = revoked_by(|this, _| this.to_string());
  until(|| revoked.revokes_the_laptop());
  assert!(!revoked.timers.delays().contains(&WAIT_FOR_REVOKER), "nothing waits");
  assert_eq!(revoked.revocations(), [revoked.identity.device.as_str()]);
}
