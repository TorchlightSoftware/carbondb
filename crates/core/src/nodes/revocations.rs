//! Revocations follow the list. An identity's list revokes one of its devices
//! (`[list]`), but a channel denies that device's ops only once a revocation
//! of it is in the channel's own log, which is all the channel's peers read
//! (`crate::ops::access`). So every device of the identity records, in each
//! channel it holds here, the revocation the channel lacks, as
//! `POST [channel]/revoke`:
//!
//! - The revoking device, before the list's entry goes out (`publish_entry`),
//!   so that a sync of the channel beginning after another device read the
//!   entry carries it.
//! - Every other device once a sync of the channel with the revoking device,
//!   begun after it read the entry, has ended: that sync brings the revoking
//!   device's revocation whenever it holds the channel. Or once
//!   `WAIT_FOR_REVOKER` has passed without one, should it stay away.
//!
//! So a revocation is repeated only in a channel the revoking device does not
//! hold, or while it stays away. A repeat that crosses another still fails on
//! its merits, since a channel takes one revocation of a device, and the
//! earliest decides.

use std::rc::Rc;
use std::time::Duration;

use serde_json::json;

use super::spaces::{Followed, Stage, SyncSession};
use crate::carbon::{Cancel, Carbon};
use crate::channels::channel::held_in;

// How long a device waits for a sync with the revoking device before it records a revocation itself.
pub const WAIT_FOR_REVOKER: Duration = Duration::from_secs(10 * 60);

// A revocation this device is about to record in a channel: waiting for the
// revoking device, in the sync with it begun since, if one has, until its
// timer ends the wait; or being recorded.
pub(crate) enum Revoking {
  Waiting { revoker: String, session: Option<u64>, cancel: Option<Cancel> },
  Recording,
}

impl Carbon {
  // As the revoking device: record a device's revocation in each channel its
  // identity holds here that lacks it, before the list's entry goes out.
  pub(crate) fn revoke_in_held_channels(self: &Rc<Self>, identity: &str, device: &str) {
    for space in held_in(&self.directory_of(Some(identity))) {
      if let Some(followed) = self.followed(&space) {
        self.record_revocation(&space, &followed, device);
      }
    }
  }

  // As a space is followed, and whenever a list's authors change: each device
  // its identity's list revoked that the channel has no revocation of is
  // recorded now, when this device revoked it, or after waiting for the
  // device that did.
  pub(crate) fn revoke_as_listed(self: &Rc<Self>, space: &str) {
    let Some(followed) = self.followed(space) else { return };
    let access = match self.channel(space).and_then(|channel| self.access(&channel)) {
      Ok(access) => access,
      Err(error) => return eprintln!("[carbondb] {space}: its revocations are not followed: {}", error.message),
    };
    let revoked = self.authors(&followed.identity).into_iter().filter_map(|(device, author)| author.revoked_by.map(|revoker| (device, revoker)));
    let lacking: Vec<(String, String)> = revoked.filter(|(device, _)| *device != followed.device && !access.revokes_device(device) && !followed.revoking.borrow().contains_key(device)).collect();
    for (device, revoker) in lacking {
      match revoker == followed.device {
        true => self.record_revocation(space, &followed, &device),
        false => self.wait_for_revoker(space, &followed, device, revoker),
      }
    }
  }

  // A sync session of a followed space started or ended: a revocation waiting
  // on a sync with its revoking device is recorded once one begun since ends.
  pub(crate) fn synced(self: &Rc<Self>, sync: SyncSession) {
    let Some(followed) = self.followed(&sync.space) else { return };
    let ready: Vec<String> = followed.revoking.borrow_mut().iter_mut().filter_map(|(device, revoking)| advanced(revoking, &sync).then(|| device.clone())).collect();
    for device in ready {
      self.record_revocation(&sync.space, &followed, &device);
    }
  }

  // Wait for the revoking device to sync the channel, or for the wait to pass.
  fn wait_for_revoker(self: &Rc<Self>, space: &str, followed: &Followed, device: String, revoker: String) {
    let (carbon, waited, revoked) = (Rc::downgrade(self), space.to_string(), device.clone());
    let cancel = self.after(WAIT_FOR_REVOKER, Box::new(move || {
      let Some((carbon, followed)) = carbon.upgrade().and_then(|carbon| carbon.followed(&waited).map(|followed| (carbon, followed))) else { return };
      if matches!(followed.revoking.borrow().get(&revoked), Some(Revoking::Waiting { .. })) {
        carbon.record_revocation(&waited, &followed, &revoked);
      }
    }));
    followed.revoking.borrow_mut().insert(device, Revoking::Waiting { revoker, session: None, cancel: Some(cancel) });
  }

  // Record a device's revocation in a channel, as its identity, unless the
  // channel has one by now; until it settles, nothing records it again.
  fn record_revocation(self: &Rc<Self>, space: &str, followed: &Rc<Followed>, device: &str) {
    let previous = followed.revoking.borrow_mut().insert(device.to_string(), Revoking::Recording);
    if let Some(Revoking::Waiting { cancel: Some(cancel), .. }) = previous {
      cancel();
    }
    if self.channel(space).and_then(|channel| self.access(&channel)).is_ok_and(|access| access.revokes_device(device)) {
      followed.revoking.borrow_mut().remove(device);
      return;
    }
    let (settled, revoked, channel) = (Rc::clone(followed), device.to_string(), space.to_string());
    self.call(Some(space), Some(&followed.identity), "POST [channel]/revoke", json!({"device": device}), Box::new(move |recorded| {
      settled.revoking.borrow_mut().remove(&revoked);
      if let Err(error) = recorded {
        eprintln!("[carbondb] {channel} did not revoke {revoked}: {}", error.message);
      }
    }));
  }
}

// Whether a sync session lets a revocation waiting on its revoking device be
// recorded: one with that device begun since the wait did has ended. A
// session that starts is the one waited on, and one that fails is waited
// past for the next.
fn advanced(revoking: &mut Revoking, sync: &SyncSession) -> bool {
  let Revoking::Waiting { revoker, session, .. } = revoking else { return false };
  if *revoker != sync.remote {
    return false;
  }
  match (sync.stage, *session) {
    (Stage::Started, None) => {
      *session = Some(sync.session);
      false
    }
    (Stage::Ended, Some(waited)) => waited == sync.session,
    (Stage::Failed, Some(waited)) if waited == sync.session => {
      *session = None;
      false
    }
    _ => false,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn sync(remote: &str, session: u64, stage: Stage) -> SyncSession {
    SyncSession { space: "room".into(), remote: remote.into(), session, stage }
  }

  #[test]
  fn a_revocation_is_recorded_once_a_sync_with_its_revoking_device_begun_since_ends() {
    let cases: [(&str, Vec<SyncSession>, bool); 6] = [
      ("a sync with the revoking device begins and ends", vec![sync("a1", 7, Stage::Started), sync("a1", 7, Stage::Ended)], true),
      ("one begun before the wait ends", vec![sync("a1", 6, Stage::Ended)], false),
      ("a sync with another device ends", vec![sync("c3", 8, Stage::Started), sync("c3", 8, Stage::Ended)], false),
      ("it is still under way", vec![sync("a1", 7, Stage::Started)], false),
      ("it failed", vec![sync("a1", 7, Stage::Started), sync("a1", 7, Stage::Failed)], false),
      ("the next one after a failure ends", vec![sync("a1", 7, Stage::Started), sync("a1", 7, Stage::Failed), sync("a1", 9, Stage::Started), sync("a1", 9, Stage::Ended)], true),
    ];
    for (why, syncs, recorded) in cases {
      let mut revoking = Revoking::Waiting { revoker: "a1".into(), session: None, cancel: None };
      assert_eq!(syncs.iter().any(|sync| advanced(&mut revoking, sync)), recorded, "{why}");
    }
  }

  #[test]
  fn a_revocation_being_recorded_waits_on_no_sync() {
    let mut revoking = Revoking::Recording;
    assert!(!advanced(&mut revoking, &sync("a1", 7, Stage::Started)));
    assert!(!advanced(&mut revoking, &sync("a1", 7, Stage::Ended)));
  }
}
