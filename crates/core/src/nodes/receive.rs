//! Receiving: every message that arrives on a followed p2panda space passes
//! one check before the op log, which decides whether it is an op at all; once
//! it is, it takes the same path as every op (`Carbon::receive`), and is
//! acknowledged once its row is logged and the log is on disk: the log
//! commits without waiting for the disk, so a power loss may lose the row,
//! and p2panda offers again only what was never acknowledged.
//!
//! The check recomputes the op's hash from its envelope, checks that its
//! device is its p2panda author, and that its device acts for its author
//! identity, as the identity's list names it (`lists`): its first device,
//! whose key the identity's id derives from, or one listed since, which the
//! receiving identity's node follows the list for from then on. The p2panda signature covers the
//! effects, which the op's hash does not.
//!
//! - A message that fails is kept as evidence in its channel's `[@error]`
//!   (`crate::services::error`), with a code only the core gives, never
//!   applied, and acknowledged once kept and the log is on disk, since its
//!   acknowledgement covers its author's messages logged before it.
//! - One whose device is not yet listed is held unacknowledged and offered
//!   again after every commit and whenever a list's authors change, since the
//!   entry listing a newly welcomed device can arrive later; after
//!   `UNLISTED_FOR` it fails as an unlisted device.
//! - One refused for now (425, too far ahead of this device's clock) is held
//!   and offered again once the clock has caught up.
//!
//! An author's later messages wait behind one of theirs held, since an
//! acknowledgement is a high-water mark per author log. A device's own
//! published op that p2panda echoes back is already logged: its seq is
//! recorded (`publish`), and it is acknowledged.

use std::rc::Rc;
use std::time::Duration;


use super::spaces::{Arrival, Followed, Held};
use crate::carbon::Carbon;
use crate::Op;
use crate::ops::oplog::LogRow;
use crate::ops::clock;
use crate::ops::op::hash_holds;
use crate::services::error::Message;

// How long a message whose device its identity's list does not name is held before it fails.
pub const UNLISTED_FOR: Duration = Duration::from_secs(2 * 60 * 60);

// How long logged messages gather before their log's checkpoint, which
// syncs it once for all of them, unless a frame ending runs it sooner.
pub const RELEASE_AFTER: Duration = Duration::from_millis(500);

// What the check makes of a message.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Check {
  Holds,
  Fails(&'static str),
  Unlisted,
}

// Check a message's op against its p2panda author, and whether its device belongs to its author identity.
pub(crate) fn check(author: &str, op: &Op, listed: impl Fn(&str, &str) -> bool) -> Check {
  let (Some(identity), Some(device)) = (op.author.as_deref(), op.device.as_deref()) else { return Check::Fails("an op from no identity or device") };
  if !hash_holds(op) {
    return Check::Fails("hash");
  }
  if device != author {
    return Check::Fails("device is not the p2panda author");
  }
  match listed(identity, device) {
    true => Check::Holds,
    false => Check::Unlisted,
  }
}

impl Carbon {
  // A message arrived on a followed space.
  pub(crate) fn arrived(self: &Rc<Self>, arrival: Arrival) {
    let Some(followed) = self.followed(&arrival.space) else { return };
    if arrival.own {
      return self.published(&followed, &arrival);
    }
    if followed.held.borrow().iter().any(|held| held.arrival.author == arrival.author) {
      return followed.held.borrow_mut().push(Held { arrival, expiring: false });
    }
    self.offer(&followed, Held { arrival, expiring: false });
  }

  // Offer a message to the check and the op log, holding it if it cannot enter yet.
  fn offer(self: &Rc<Self>, followed: &Rc<Followed>, held: Held) {
    match check(&held.arrival.author, &held.arrival.row.op, |identity, device| self.lists(identity, device)) {
      Check::Holds => self.log_message(followed, held),
      Check::Fails(failed) => self.refuse_message(followed, &held.arrival, failed),
      Check::Unlisted => {
        if let Some(identity) = &held.arrival.row.op.author {
          self.follow_list(&followed.identity, identity);
        }
        if !held.expiring {
          self.expire_later(&held.arrival.space, held.arrival.operation);
        }
        followed.held.borrow_mut().push(Held { expiring: true, ..held });
      }
    }
  }

  // Log a message's op, and acknowledge it once its log is on disk; hold it when it is too early.
  fn log_message(self: &Rc<Self>, followed: &Rc<Followed>, held: Held) {
    let (carbon, kept, time) = (Rc::clone(self), Rc::clone(followed), held.arrival.row.op.time);
    let space = held.arrival.space.clone();
    let row = LogRow { seq: Some(held.arrival.seq), ..held.arrival.row.clone() };
    self.receive(&space.clone(), row, Box::new(move |received| match received {
      Ok(()) => carbon.ack_once_on_disk(&kept, &held.arrival),
      Err(error) if error.status == 425 => {
        kept.held.borrow_mut().push(held);
        carbon.offer_later(&space, Duration::from_millis(time.saturating_sub(clock::wall().saturating_add(clock::AHEAD)) + 1));
      }
      Err(error) => eprintln!("[carbondb] {space} could not take a message: {}", error.message),
    }));
  }

  // Keep a message that failed the check as evidence, and acknowledge it
  // once kept, with its author's messages logged before it.
  fn refuse_message(self: &Rc<Self>, followed: &Rc<Followed>, arrival: &Arrival, failed: &str) {
    let message = Message { operation: arrival.operation.to_hex(), author: arrival.author.clone(), arrived: clock::wall(), failed: failed.to_string(), signed: arrival.signed.clone() };
    match self.channel(&arrival.space).and_then(|channel| self.note_message(&channel, &message)) {
      Ok(()) => self.ack_once_on_disk(followed, arrival),
      Err(error) => eprintln!("[carbondb] {} could not keep evidence: {}", arrival.space, error.message),
    }
  }

  // Acknowledge a message taken in once its channel's log is on disk: the
  // log commits without waiting for the disk, and a message p2panda counts
  // as acknowledged is never offered again. An acknowledgement covers every
  // earlier message of its author, which an author's messages are taken in
  // after, so only the newest of each waits. They gather until a release is
  // due, `RELEASE_AFTER` from the first, or sooner as a frame ends
  // (`release_acks`).
  fn ack_once_on_disk(self: &Rc<Self>, followed: &Rc<Followed>, arrival: &Arrival) {
    followed.acknowledging.borrow_mut().insert(arrival.author.clone(), arrival.operation);
    if !followed.releasing.replace(true) {
      self.release_acks_later(&arrival.space);
    }
  }

  // Release a channel's acknowledgements after `RELEASE_AFTER`.
  fn release_acks_later(self: &Rc<Self>, space: &str) {
    let (carbon, space) = (Rc::downgrade(self), space.to_string());
    let _ = self.after(RELEASE_AFTER, Box::new(move || {
      if let Some(carbon) = carbon.upgrade() {
        carbon.release_acks(&space);
      }
    }));
  }

  // Run SQLite's WAL checkpoint on a channel's log, and once every commit is
  // on disk, acknowledge the messages taken in before it. A checkpoint a
  // reader held short is tried again after `RELEASE_AFTER`.
  pub(crate) fn release_acks(self: &Rc<Self>, space: &str) {
    let Some(followed) = self.followed(space) else { return };
    if followed.acknowledging.borrow().is_empty() {
      return followed.releasing.set(false);
    }
    match self.channel(space).and_then(|channel| channel.log().checkpoint()) {
      Ok(true) => {
        followed.releasing.set(false);
        std::mem::take(&mut *followed.acknowledging.borrow_mut()).into_values().for_each(|operation| followed.ack(operation));
      }
      Ok(false) => self.release_acks_later(space),
      Err(error) => {
        eprintln!("[carbondb] {space} could not put its log on disk: {}", error.message);
        self.release_acks_later(space);
      }
    }
  }

  // Offer a space's held messages again, in the order they arrived.
  pub(crate) fn offer_held(self: &Rc<Self>, space: &str) {
    let Some(followed) = self.followed(space) else { return };
    let held = std::mem::take(&mut *followed.held.borrow_mut());
    for one in held {
      if followed.held.borrow().iter().any(|waiting| waiting.arrival.author == one.arrival.author) {
        followed.held.borrow_mut().push(one);
      } else {
        self.offer(&followed, one);
      }
    }
  }

  // A message whose device is still unlisted `UNLISTED_FOR` after it was first held fails the check.
  fn expire_later(self: &Rc<Self>, space: &str, operation: p2panda::Hash) {
    let (carbon, space) = (Rc::downgrade(self), space.to_string());
    let _ = self.after(UNLISTED_FOR, Box::new(move || carbon.upgrade().into_iter().for_each(|carbon| carbon.expire(&space, operation))));
  }

  fn expire(self: &Rc<Self>, space: &str, operation: p2panda::Hash) {
    let Some(followed) = self.followed(space) else { return };
    let position = followed.held.borrow().iter().position(|held| held.arrival.operation == operation);
    let Some(held) = position.map(|position| followed.held.borrow_mut().remove(position)) else { return };
    match check(&held.arrival.author, &held.arrival.row.op, |identity, device| self.lists(identity, device)) {
      Check::Unlisted => self.refuse_message(&followed, &held.arrival, "unlisted device"),
      _ => self.offer(&followed, held),
    }
    self.offer_held(space);
  }

  // Offer a space's held messages again after a wait.
  fn offer_later(self: &Rc<Self>, space: &str, wait: Duration) {
    let (carbon, space) = (Rc::downgrade(self), space.to_string());
    let _ = self.after(wait, Box::new(move || carbon.upgrade().into_iter().for_each(|carbon| carbon.offer_held(&space))));
  }

  // Offer every followed space's held messages again, as after a commit, which may list a device.
  pub(crate) fn offer_all_held(self: &Rc<Self>) {
    let spaces: Vec<String> = self.nodes.spaces.followed_ids().into_iter().filter(|space| self.followed(space).is_some_and(|followed| !followed.held.borrow().is_empty())).collect();
    spaces.iter().for_each(|space| self.offer_held(space));
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::ops::op::stamp;
  use crate::{Actor, Call, Routing};
  use carbondb_svc_list::id_of;
  use serde_json::json;

  fn op(identity: &str, device: &str) -> Op {
    let actor = Actor { identity: Some(identity.into()), device: Some(device.into()) };
    stamp(&actor, &Call::from_key("POST [chat]/messages").unwrap(), &json!({"text": "hi"}), "v1", 1)
  }

  #[test]
  fn checks_the_hash_the_author_and_that_the_device_belongs_to_its_identity() {
    let first = "a1".repeat(32);
    let identity = id_of(&first);
    let forged = { let honest = op(&identity, &first); Op::new(honest.key, json!({"text": "bye"}), honest.author, honest.device, honest.version, honest.time, honest.hash) };
    let cases = [
      ("a device its list names", op(&identity, &first), first.clone(), true, Check::Holds),
      ("a device not yet listed", op(&identity, "b2"), "b2".to_string(), false, Check::Unlisted),
      ("another device as author", op(&identity, &first), "c3".to_string(), true, Check::Fails("device is not the p2panda author")),
      ("a forged input", forged, first.clone(), true, Check::Fails("hash")),
    ];
    for (named, op, author, listed, expected) in cases {
      assert_eq!(check(&author, &op, |_, _| listed), expected, "{named}");
    }
  }
}
