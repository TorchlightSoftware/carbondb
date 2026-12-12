//! Frames (`crate::nodes::frames`): what the syncs of a channel bring as they
//! catch up is logged as it arrives and applied together, in the shared
//! order, once they have ended, or every frame limit while they go on; what
//! arrives live, and this device's own calls, apply at once.

use super::*;
use crate::nodes::frames::{FRAME, JOINING};
use crate::nodes::spaces::{Stage, SyncSession};
use crate::testing::{Timers, arrival, personal_notes, until};

// Alice on a syncing device, her personal channel followed, and a minute
// ago, which the ops arriving on it are timed from.
struct Syncing {
  carbon: Rc<crate::Carbon>,
  timers: Timers,
  identity: crate::Identity,
  notes: Rc<crate::ServiceStore>,
  ago: u64,
  _directory: tempfile::TempDir,
}

fn syncing() -> Syncing {
  let (_directory, carbon, timers) = crate::testing::syncing_timed("mode = \"ref\"\nmdns = \"off\"");
  let identity = alice(&carbon);
  until(|| carbon.followed(&identity.personal).is_some());
  let notes = personal_notes(&carbon, &identity);
  Syncing { carbon, timers, identity, notes, ago: crate::ops::clock::wall() - 60_000, _directory }
}

impl Syncing {
  // A sync of alice's personal channel starting, ending or failing.
  fn synced(&self, session: u64, stage: Stage) {
    self.carbon.sync_changed(SyncSession { space: self.identity.personal.clone(), remote: "peer".into(), session, stage });
  }

  // A `[notes]` op of alice's arriving, made `n` milliseconds into the last minute.
  fn arrives(&self, n: u8, script: Value) {
    self.carbon.arrived(arrival(&self.identity.personal, &self.identity, (&self.identity.device, &self.identity.device), self.ago + u64::from(n), n, script));
  }

  fn texts(&self) -> Value {
    texts(self.notes.store()).unwrap()
  }

  // The ops listed in `[@error]`: any an op that arrived before one it needed would leave behind.
  fn errors(&self) -> Value {
    on(&self.carbon, &self.identity.personal, &self.identity, "GET [@error]/all", Value::Null).unwrap()
  }
}

#[test]
fn ops_a_sync_brings_out_of_order_apply_together_in_the_shared_order_once_it_ends() {
  let syncing = syncing();
  syncing.synced(1, Stage::Started);
  syncing.arrives(2, json!([{"replace": ["a", "b"]}]));
  syncing.arrives(1, json!([{"insert": "a"}]));
  assert_eq!(syncing.texts(), json!([]), "nothing applies while the sync catches up");
  syncing.synced(1, Stage::Ended);
  until(|| syncing.texts() == json!(["b"]));
  assert_eq!(syncing.errors(), json!([]), "the edit never ran before the note it edits");
}

#[test]
fn a_frame_ends_once_every_sync_catching_up_has_ended_and_a_failed_one_ends_too() {
  let syncing = syncing();
  syncing.synced(1, Stage::Started);
  syncing.synced(2, Stage::Started);
  syncing.arrives(1, json!([{"insert": "a"}]));
  syncing.synced(1, Stage::Ended);
  assert_eq!(syncing.texts(), json!([]), "the other sync still catches up");
  syncing.synced(2, Stage::Failed);
  until(|| syncing.texts() == json!(["a"]));
}

#[test]
fn a_frame_applies_what_it_holds_at_the_channels_frame_limit_while_the_sync_goes_on() {
  let syncing = syncing();
  syncing.synced(1, Stage::Started);
  syncing.arrives(1, json!([{"insert": "a"}]));
  assert!(syncing.timers.delays().contains(&FRAME), "a channel with an origin and no frame limit set has the default");
  syncing.timers.pass(FRAME);
  until(|| syncing.texts() == json!(["a"]));
  syncing.arrives(2, json!([{"insert": "b"}]));
  assert_eq!(syncing.texts(), json!(["a"]), "the next frame holds what comes after");
  syncing.synced(1, Stage::Ended);
  until(|| syncing.texts() == json!(["a", "b"]));
}

#[test]
fn an_op_arriving_with_no_sync_catching_up_applies_at_once() {
  let syncing = syncing();
  syncing.arrives(1, json!([{"insert": "a"}]));
  until(|| syncing.texts() == json!(["a"]));
}

#[test]
fn this_devices_own_call_during_a_frame_applies_at_once_with_what_the_frame_holds_so_far() {
  let syncing = syncing();
  syncing.synced(1, Stage::Started);
  syncing.arrives(1, json!([{"insert": "a"}]));
  on(&syncing.carbon, &syncing.identity.personal, &syncing.identity, "POST [notes]/run", json!({"do": [{"insert": "c"}]})).unwrap();
  assert_eq!(syncing.texts(), json!(["a", "c"]));
}

// A channel sets its frame limit with its origin, and a manager changes it;
// one being joined, with no origin here yet, waits longer.
#[test]
fn a_channel_sets_its_frame_limit_with_its_origin_and_a_manager_changes_it() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let created = on(&carbon, &identity.personal, &identity, "POST [@carbon]/channel", json!({"name": "Room", "frame_ms": 500})).unwrap();
  let room = created["channel"].as_str().unwrap().to_string();
  assert_eq!(on(&carbon, &room, &identity, "GET [channel]/origin", Value::Null).unwrap()["frame_ms"], json!(500));
  assert_eq!(carbon.frame_limit(&room), std::time::Duration::from_millis(500));
  assert_eq!(on(&carbon, &room, &identity, "PUT [channel]/frame", json!({"frame_ms": 50})).unwrap(), json!({"frame_ms": 50}));
  assert_eq!(carbon.frame_limit(&room), std::time::Duration::from_millis(50));
  for frame_ms in [0, 1001] {
    assert_eq!(on(&carbon, &room, &identity, "PUT [channel]/frame", json!({"frame_ms": frame_ms})).unwrap_err().status, 400, "{frame_ms}");
  }
  let refused = on(&carbon, &identity.personal, &identity, "POST [@carbon]/channel", json!({"name": "Hall", "frame_ms": 5000})).unwrap_err();
  assert_eq!(refused.status, 400, "an origin's frame limit is checked too");
  assert_eq!(carbon.frame_limit("a channel not held here"), JOINING);
}
