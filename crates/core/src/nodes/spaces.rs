//! The p2panda space of each channel a node syncs. Its messages are the
//! ops of the channel's log, as their rows hold them, with the effects their
//! first run recorded and their cause. A channel's p2panda space is created
//! with it, by `[@carbon]`'s `create` effect (`crate::services::carbon`), or
//! joined when this device loads it; either way it is followed, until a
//! `[@carbon]` op that created it fails:
//! what arrives on it reaches the core's thread, which acknowledges each
//! message once it has dealt with it (`crate::nodes::receive`), with each
//! sync session with another device as it starts and ends, in the order
//! p2panda gave them, which frames what a sync brings (`crate::nodes::frames`)
//! and lets revocations go on (`crate::nodes::revocations`); and this
//! device's applied ops are published to it from the op log (`publish`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::Arc;

use p2panda::spaces::Space;
use p2panda::streams::{ProcessedOperation, Source, StreamEvent};
use p2panda::Hash;
use serde_json::json;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_stream::StreamExt;

use super::on_network;
use crate::carbon::Carbon;
use crate::error::{Result, bad_request, internal};
use crate::hash::to_hex;
use crate::channels::channel::held_in;
use crate::ops::oplog::LogRow;
use super::revocations::Revoking;

// A channel's p2panda space, as the core holds it: the space, the
// identity whose node syncs it and this device's key in it, where
// acknowledgements go, and what is under way.
pub(crate) struct Followed {
  pub space: Arc<Space<LogRow>>,
  // The identity whose node syncs it.
  pub identity: String,
  // This device's key in the identity, its node's id: the device whose ops it publishes.
  pub device: String,
  acks: UnboundedSender<Hash>,
  // Messages taken in, logged or kept as evidence, waiting for the log to be
  // on disk before they are acknowledged (`crate::nodes::receive`): the
  // newest of each author, by its key, which covers every earlier one of
  // theirs; and whether a release is due.
  pub(crate) acknowledging: RefCell<BTreeMap<String, Hash>>,
  pub(crate) releasing: Cell<bool>,
  // The ops p2panda is publishing now, by op hash.
  pub(crate) publishing: RefCell<HashSet<String>>,
  // Messages held unacknowledged, to be offered again (`crate::nodes::receive`).
  pub(crate) held: RefCell<Vec<Held>>,
  // The devices being added or removed as members now (`crate::nodes::members`).
  pub(crate) changing: RefCell<HashSet<String>>,
  // The revocations this device is about to record here, by the device revoked (`crate::nodes::revocations`).
  pub(crate) revoking: RefCell<HashMap<String, Revoking>>,
}

// A message held unacknowledged, and whether it fails once held too long, its device still unlisted.
pub(crate) struct Held {
  pub arrival: Arrival,
  pub expiring: bool,
}

impl Followed {
  // Acknowledge a message, so p2panda does not offer it again.
  pub(crate) fn ack(&self, operation: Hash) {
    let _ = self.acks.send(operation);
  }
}

// A message that arrived on a p2panda space, for the core: the p2panda
// operation it came in, its verified p2panda author and its seq in the
// author's log for the space, the op it carries, whether this device
// published it, and the signed operation kept as evidence should it
// fail the check.
pub(crate) struct Arrival {
  pub space: String,
  pub operation: Hash,
  pub author: String,
  pub seq: u64,
  pub row: LogRow,
  pub own: bool,
  pub signed: String,
}

// A sync session of a space with another device, by its node's id, as it
// starts, ends, or ends failing.
pub(crate) struct SyncSession {
  pub space: String,
  pub remote: String,
  pub session: u64,
  pub stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
  Started,
  Ended,
  Failed,
}

// What a followed space hands the core, one at a time, in p2panda's order.
pub(crate) enum FromSpace {
  Arrived(Box<Arrival>),
  Synced(SyncSession),
}

// The p2panda spaces followed, by channel id, and the way what arrives on them reaches the core.
pub(crate) struct Spaces {
  followed: RefCell<HashMap<String, Rc<Followed>>>,
  // The spaces being joined now.
  joining: RefCell<HashSet<String>>,
  arrivals: UnboundedSender<FromSpace>,
  arriving: RefCell<Option<UnboundedReceiver<FromSpace>>>,
}

impl Default for Spaces {
  fn default() -> Spaces {
    let (arrivals, arriving) = unbounded_channel();
    Spaces { followed: RefCell::default(), joining: RefCell::default(), arrivals, arriving: RefCell::new(Some(arriving)) }
  }
}

impl Spaces {
  // The channels whose p2panda spaces are followed.
  pub(crate) fn followed_ids(&self) -> Vec<String> {
    self.followed.borrow().keys().cloned().collect()
  }
}

// How a new channel is held here, by its p2panda space's id, before the space is followed.
pub(crate) type Hold = Box<dyn FnOnce(&str) -> Result<()>>;

impl Carbon {
  // Take what arrives on every followed space on the core's thread, as long as this CarbonDB is open.
  pub(crate) fn take_arrivals(self: &Rc<Self>) {
    let Some(mut arriving) = self.nodes.spaces.arriving.borrow_mut().take() else { return };
    let carbon = Rc::downgrade(self);
    let _ = self.spawn(Box::pin(async move {
      while let Some(from) = arriving.recv().await {
        let Some(carbon) = carbon.upgrade() else { return };
        match from {
          FromSpace::Arrived(arrival) => carbon.arrived(*arrival),
          FromSpace::Synced(sync) => carbon.sync_changed(sync),
        }
      }
    }));
  }

  // A sync of a followed space started or ended: its frame, and the revocations waiting on a sync, go on.
  pub(crate) fn sync_changed(self: &Rc<Self>, sync: SyncSession) {
    self.frame_synced(&sync);
    self.synced(sync);
  }

  // A channel's p2panda space, when this device follows it.
  pub(crate) fn followed(&self, space: &str) -> Option<Rc<Followed>> {
    self.nodes.spaces.followed.borrow().get(space).cloned()
  }

  // Create the p2panda space of a new channel, by the node of the identity
  // creating it, hold the channel here by the space's id, which is the
  // channel's, and follow the space once it is held.
  pub(crate) fn create_p2panda_space(self: &Rc<Self>, identity: &str, hold: Hold, created: Box<dyn FnOnce(Result<String>)>) {
    let (carbon, identity) = (Rc::clone(self), identity.to_string());
    self.with_node(&identity.clone(), Box::new(move |node| {
      let node = match node {
        Ok(node) => node,
        Err(error) => return created(Err(error)),
      };
      let device = node.id().to_hex();
      on_network(&carbon.clone(), async move { node.create_space::<LogRow>().await.map_err(|error| internal(format!("Cannot create a p2panda space: {error}"))) }, move |made| {
        let held = made.and_then(|(space, subscription)| {
          let id = space.id().to_hex();
          hold(&id)?;
          carbon.follow(&id, &identity, &device, space, subscription);
          Ok(id)
        });
        created(held)
      });
    }));
  }

  // Join the p2panda space of a channel this device holds, by the node of
  // the identity that holds it, and follow it once this device's node is a
  // member, which for a channel it created is at once.
  pub(crate) fn join_p2panda_space(self: &Rc<Self>, space: &str, identity: &str) {
    if self.followed(space).is_some() || !self.nodes.spaces.joining.borrow_mut().insert(space.to_string()) {
      return;
    }
    let id = match Hash::from_str(space) {
      Ok(id) => id,
      Err(error) => {
        self.nodes.spaces.joining.borrow_mut().remove(space);
        return self.space_failed(space, bad_request(format!("{space} is not a p2panda space id: {error}")));
      }
    };
    let (carbon, space, identity) = (Rc::clone(self), space.to_string(), identity.to_string());
    self.with_node(&identity.clone(), Box::new(move |node| {
      let node = match node {
        Ok(node) => node,
        Err(error) => {
          carbon.nodes.spaces.joining.borrow_mut().remove(&space);
          return carbon.space_failed(&space, error);
        }
      };
      let device = node.id().to_hex();
      let joining = async move {
        let (pending, subscription) = node.space::<LogRow>(id).await.map_err(|error| internal(format!("Cannot subscribe to a p2panda space: {error}")))?;
        let joined = pending.joined().await.map_err(|error| internal(format!("Cannot join a p2panda space: {error}")))?;
        Ok((joined, subscription))
      };
      on_network(&carbon.clone(), joining, move |joined| {
        carbon.nodes.spaces.joining.borrow_mut().remove(&space);
        match joined {
          Ok((joined, subscription)) => carbon.follow(&space, &identity, &device, joined, subscription),
          Err(error) => carbon.space_failed(&space, error),
        }
      });
    }));
  }

  // Follow a p2panda space: what arrives on it goes to the core from a task
  // on the nodes' runtime, which acknowledges each message when the core says.
  fn follow(self: &Rc<Self>, space: &str, identity: &str, device: &str, joined: Space<LogRow>, subscription: p2panda::spaces::SpaceSubscription<LogRow>) {
    let (acks, acking) = unbounded_channel();
    let followed = Rc::new(Followed { space: Arc::new(joined), identity: identity.to_string(), device: device.to_string(), acks, acknowledging: RefCell::default(), releasing: Cell::default(), publishing: RefCell::default(), held: RefCell::default(), changing: RefCell::default(), revoking: RefCell::default() });
    self.nodes.spaces.followed.borrow_mut().insert(space.to_string(), followed);
    super::runtime().spawn(forward(space.to_string(), subscription, self.nodes.spaces.arrivals.clone(), acking));
    self.publish(space);
    self.converge_members(space);
    self.revoke_as_listed(space);
    self.vote_on_horizons(space);
    self.catch_up_if_new(space);
  }

  // Stop following a space's p2panda space, as when the `[@carbon]` op that
  // created it failed: its forwarding task ends with its acknowledgements,
  // and dropping its last handle closes p2panda's stream for it.
  pub(crate) fn unfollow(&self, space: &str) {
    self.stop_voting(space);
    self.nodes.spaces.followed.borrow_mut().remove(space);
  }

  // A p2panda space this device could not follow: its channel is not synced, and the failure is reported.
  fn space_failed(&self, space: &str, error: crate::ServiceError) {
    eprintln!("[carbondb] {space} is not synced: {}", error.message);
  }

  // Follow again the p2panda spaces of the channels an identity holds here, once its node has started.
  pub(crate) fn rejoin(self: &Rc<Self>, identity: &str) {
    held_in(&self.directory_of(Some(identity))).iter().for_each(|channel| self.join_p2panda_space(channel, identity));
  }

  // Run again the pairings the channels an identity holds here keep, once its node has started.
  pub(crate) fn resume_held_pairings(self: &Rc<Self>, identity: &str) {
    for channel in held_in(&self.directory_of(Some(identity))).iter().filter_map(|channel| self.channel(channel).ok()) {
      self.resume_pairings(&channel, identity);
    }
  }
}

// Forward what arrives on a p2panda space to the core, keeping each message
// until the core says to acknowledge it, or one after it that covers it.
// p2panda hands on every operation a sync session received before the
// session's end.
async fn forward(space: String, mut subscription: p2panda::spaces::SpaceSubscription<LogRow>, arrivals: UnboundedSender<FromSpace>, mut acking: UnboundedReceiver<Hash>) {
  let mut unacknowledged: HashMap<Hash, ProcessedOperation<LogRow>> = HashMap::new();
  loop {
    tokio::select! {
      event = subscription.next() => {
        let from = match event {
          Some(StreamEvent::Processed { operation, source }) => {
            let seq = u64::from(operation.processed().operation.header.seq_num);
            let arrival = Arrival { space: space.clone(), operation: operation.id(), author: operation.author().to_hex(), seq, row: operation.message().clone(), own: matches!(source, Source::Egress), signed: evidence(&operation) };
            unacknowledged.insert(operation.id(), operation);
            FromSpace::Arrived(Box::new(arrival))
          }
          Some(StreamEvent::SyncStarted { remote_node_id, session_id, .. }) => FromSpace::Synced(SyncSession { space: space.clone(), remote: remote_node_id.to_hex(), session: session_id, stage: Stage::Started }),
          Some(StreamEvent::SyncEnded { remote_node_id, session_id, error, .. }) => {
            let stage = if error.is_some() { Stage::Failed } else { Stage::Ended };
            FromSpace::Synced(SyncSession { space: space.clone(), remote: remote_node_id.to_hex(), session: session_id, stage })
          }
          Some(_) => continue,
          None => return,
        };
        if arrivals.send(from).is_err() {
          return;
        }
      },
      acked = acking.recv() => match acked {
        Some(id) => {
          if let Some(operation) = unacknowledged.remove(&id) {
            let acked = position(&operation);
            unacknowledged.retain(|_, other| !covers(&acked, &position(other)));
            let _ = operation.ack().await;
          }
        }
        None => return,
      },
    }
  }
}

// Where a message sits: its author's log, and its seq there.
fn position(operation: &ProcessedOperation<LogRow>) -> ((String, p2panda::operation::LogId), u64) {
  let header = &operation.processed().operation.header;
  ((header.verifying_key.to_hex(), header.extensions.log_id()), u64::from(header.seq_num))
}

// Whether acknowledging a message covers another: p2panda's acknowledgement
// moves a cursor over each author's log, past every earlier message of it.
fn covers<Log: PartialEq>((log, seq): &(Log, u64), (other_log, other_seq): &(Log, u64)) -> bool {
  log == other_log && other_seq < seq
}

// A p2panda operation as evidence: its signed header and its body, in hex.
fn evidence(operation: &ProcessedOperation<LogRow>) -> String {
  let signed = &operation.processed().operation;
  json!({"header": to_hex(&signed.header.encode()), "body": signed.body.as_ref().map(|body| to_hex(&body.to_bytes()))}).to_string()
}

#[cfg(test)]
mod tests {
  use super::covers;

  #[test]
  fn acknowledging_a_message_covers_the_earlier_messages_of_its_authors_log_alone() {
    let acked = ("alice", 5);
    let cases = [("an earlier one of the same log", ("alice", 4), true), ("itself", ("alice", 5), false), ("a later one", ("alice", 6), false), ("an earlier one of another log", ("bob", 1), false)];
    for (named, other, covered) in cases {
      assert_eq!(covers(&acked, &other), covered, "{named}");
    }
  }
}
