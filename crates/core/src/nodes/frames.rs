//! Frames: what a sync session of a channel brings as it catches up arrives
//! one author's log after another, ordered by key, not by time, so an op can
//! arrive before an earlier op it depends on. Running each store as each op
//! arrives would run the later op first and rewind it moments later. So
//! while any sync of a channel is catching up, its ops are logged and
//! acknowledged as they arrive, but their stores run only once every such
//! sync has ended, or ended failing, and then in the shared order, as stores
//! always pick their pending ops: those that arrive together never rewind
//! each other.
//!
//! A frame is also a budget for how stale the app's view may get: while the
//! catching up goes on, the frame runs what it holds every frame limit. The
//! limit is the channel's (`[channel]`'s `frame_ms`), `FRAME` unless a manager
//! set it; a channel whose origin has not applied here yet is being joined,
//! its whole log arriving at once, and gets `JOINING`. Ops that arrive live,
//! once every sync has caught up, and this device's own calls run at once; a
//! call made during a frame runs the ops it holds so far, and the rest
//! rewind it at most once.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use serde_json::Value;

use super::spaces::{Stage, SyncSession};
use crate::carbon::{Cancel, Carbon};
use crate::channels::channel::Channel;
use crate::channels::service::ServiceStore;

// The frame limit of a channel being joined, before its origin has applied here.
pub const JOINING: Duration = Duration::from_secs(5);

// The frame limit of a channel whose managers set none.
pub const FRAME: Duration = Duration::from_millis(200);

// A channel's frame: the syncs of it catching up now, by session, and the
// stores whose received ops wait to run, by id, with whether one of those
// ops changed the channel's access; and the timer that runs them at the
// frame limit.
#[derive(Default)]
pub(crate) struct Frame {
  catching_up: HashSet<u64>,
  waiting: HashMap<String, Rc<ServiceStore>>,
  access_changed: bool,
  limit: Option<Cancel>,
}

impl Frame {
  // Whether a sync of the channel is catching up, so what arrives waits.
  fn open(&self) -> bool {
    !self.catching_up.is_empty()
  }

  // A sync of the channel started or ended: whether that ended the frame,
  // the last sync catching up having ended.
  fn synced(&mut self, sync: &SyncSession) -> bool {
    match sync.stage {
      Stage::Started => {
        self.catching_up.insert(sync.session);
        false
      }
      Stage::Ended | Stage::Failed => self.catching_up.remove(&sync.session) && self.catching_up.is_empty(),
    }
  }

  // Hold a store to run with the frame: whether it is the first held, so the frame's limit starts now.
  fn hold(&mut self, store: &Rc<ServiceStore>, access_changed: bool) -> bool {
    self.access_changed |= access_changed;
    self.waiting.insert(store.id.clone(), Rc::clone(store));
    self.limit.is_none()
  }

  // What the frame held, to run now, and whether its access changed; the frame starts over.
  fn take(&mut self) -> (Vec<Rc<ServiceStore>>, bool) {
    if let Some(cancel) = self.limit.take() {
      cancel();
    }
    let waiting = std::mem::take(&mut self.waiting).into_values().collect();
    (waiting, std::mem::take(&mut self.access_changed))
  }
}

// A channel's frame limit, from its `[channel]` origin row: `JOINING` while
// it has none, `FRAME` while its managers set none.
fn limit(origin: &Value) -> Duration {
  match (origin.is_null(), origin["frame_ms"].as_u64()) {
    (true, _) => JOINING,
    (false, Some(ms)) => Duration::from_millis(ms),
    (false, None) => FRAME,
  }
}

impl Carbon {
  // Run a store an op from another device was just logged to: with its
  // channel's frame while a sync of the channel catches up, otherwise now.
  pub(crate) fn run_received(self: &Rc<Self>, store: &Rc<ServiceStore>, access_changed: bool) {
    let channel = &store.channel;
    let open = channel.frame.borrow().open();
    match open {
      true => self.hold_for_frame(channel, store, access_changed),
      false => self.run_logged(&channel.id, vec![Rc::clone(store)], access_changed),
    }
  }

  // A sync of a channel started or ended: once the last one catching up has ended, the frame runs.
  pub(crate) fn frame_synced(self: &Rc<Self>, sync: &SyncSession) {
    let Ok(channel) = self.channel(&sync.space) else { return };
    let ended = channel.frame.borrow_mut().synced(sync);
    if ended {
      self.end_frame(&channel);
    }
  }

  // The frame limit of a channel, as its `[channel]` says now.
  pub(crate) fn frame_limit(self: &Rc<Self>, channel: &str) -> Duration {
    self.read_tables(channel, |db| db.get("SELECT frame_ms FROM origin", &[])).map_or(JOINING, |origin| limit(&origin))
  }

  fn hold_for_frame(self: &Rc<Self>, channel: &Rc<Channel>, store: &Rc<ServiceStore>, access_changed: bool) {
    if !channel.frame.borrow_mut().hold(store, access_changed) {
      return;
    }
    let (carbon, held) = (Rc::downgrade(self), Rc::downgrade(channel));
    let cancel = self.after(self.frame_limit(&channel.id), Box::new(move || {
      let (Some(carbon), Some(channel)) = (carbon.upgrade(), held.upgrade()) else { return };
      channel.frame.borrow_mut().limit.take();
      carbon.end_frame(&channel);
    }));
    channel.frame.borrow_mut().limit = Some(cancel);
  }

  // Run what a channel's frame held, in the shared order each store keeps.
  // The frame's messages are all logged, so their acknowledgements are released first.
  fn end_frame(self: &Rc<Self>, channel: &Channel) {
    self.release_acks(&channel.id);
    let (waiting, access_changed) = channel.frame.borrow_mut().take();
    self.run_logged(&channel.id, waiting, access_changed);
  }

  // Run stores whose ops were logged: the channel's access settles again
  // first, should one of them have changed it, then each applies what it has pending.
  fn run_logged(self: &Rc<Self>, channel: &str, stores: Vec<Rc<ServiceStore>>, access_changed: bool) {
    if access_changed && let Ok(channel) = self.channel(channel) {
      self.access_changed(&channel);
    }
    stores.iter().for_each(|store| self.drain(store));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn sync(session: u64, stage: Stage) -> SyncSession {
    SyncSession { space: "room".into(), remote: "b1".into(), session, stage }
  }

  #[test]
  fn a_frame_ends_once_every_sync_catching_up_has_ended_or_failed() {
    let cases: [(&str, Vec<SyncSession>, bool); 5] = [
      ("one sync ends", vec![sync(1, Stage::Started), sync(1, Stage::Ended)], true),
      ("one sync fails", vec![sync(1, Stage::Started), sync(1, Stage::Failed)], true),
      ("one of two ends", vec![sync(1, Stage::Started), sync(2, Stage::Started), sync(1, Stage::Ended)], false),
      ("both of two end", vec![sync(1, Stage::Started), sync(2, Stage::Started), sync(2, Stage::Ended), sync(1, Stage::Failed)], true),
      ("a sync this device never saw start", vec![sync(3, Stage::Ended)], false),
    ];
    for (why, syncs, ended) in cases {
      let mut frame = Frame::default();
      assert_eq!(syncs.iter().map(|sync| frame.synced(sync)).last(), Some(ended), "{why}");
      assert_eq!(frame.open(), !ended && why != "a sync this device never saw start", "{why}: still open");
    }
  }

  #[test]
  fn a_frame_limit_is_long_while_the_channel_is_joined_and_the_managers_own_once_it_has_an_origin() {
    let cases = [("no origin yet", Value::Null, JOINING), ("an origin setting none", json!({"frame_ms": null}), FRAME), ("an origin setting one", json!({"frame_ms": 500}), Duration::from_millis(500))];
    for (why, origin, expected) in cases {
      assert_eq!(limit(&origin), expected, "{why}");
    }
  }
}
