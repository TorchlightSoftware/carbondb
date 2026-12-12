//! Lists as this device reads and publishes them: each list's entries arrive
//! on a p2panda stream, signed and not encrypted, on a topic its id names,
//! which anyone who knows the list follows (`carbondb_svc_list`). A list is
//! followed by an identity's node: each node follows its own identity's list,
//! which serves it to others, and the lists of the identities whose ops reach
//! it or who are members of a channel it manages. The stream is read from its
//! start every time it opens, so what arrived is held here, in memory, and
//! the authors are read back from it as entries arrive; whatever arrives that
//! does not chain back to the list's origin counts for nothing.
//!
//! A list whose authors change offers the messages held for an unlisted
//! device again (`receive`), has the channels this device manages add the
//! devices it now names and drop those it revoked (`members`), has each
//! channel this device holds revoke the devices its identity's list revoked
//! (`revocations`), and answers whoever waits for a device to be listed.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use carbondb_svc_list::facts::{self, Author, Entry, Fact, Signed};
use p2panda::streams::{StreamEvent, StreamFrom, StreamPublisher, StreamSubscription};
use p2panda::{Hash, Topic};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_stream::StreamExt;

use super::on_network;
use crate::carbon::{Cancel, Carbon};
use crate::error::{Result, internal};
use crate::Reply;

// Who waits for a device to be listed: the list, the device, and what to do once it is, or once the wait is over.
struct Waiting {
  list: String,
  device: String,
  then: Option<Box<dyn FnOnce(bool)>>,
  cancel: Option<Cancel>,
}

// Who waits for a list's stream to open, to publish to it.
type Ready = Box<dyn FnOnce(Result<Arc<StreamPublisher<Entry>>>)>;

// A list's stream on one node: being opened, with who waits for its publisher, or open.
enum Stream {
  Opening(Vec<Ready>),
  Open(Arc<StreamPublisher<Entry>>),
}

// The lists this device reads, and the streams its nodes follow them by.
pub(crate) struct Lists {
  // What arrived on each list's stream, by list.
  arrived: RefCell<HashMap<String, Vec<Signed>>>,
  // Each list's stream on each node that follows it, by (identity, list).
  streams: RefCell<HashMap<(String, String), Stream>>,
  waiting: RefCell<Vec<Rc<RefCell<Waiting>>>>,
  arrivals: UnboundedSender<(String, Signed)>,
  arriving: RefCell<Option<UnboundedReceiver<(String, Signed)>>>,
}

impl Default for Lists {
  fn default() -> Lists {
    let (arrivals, arriving) = unbounded_channel();
    Lists { arrived: RefCell::default(), streams: RefCell::default(), waiting: RefCell::default(), arrivals, arriving: RefCell::new(Some(arriving)) }
  }
}

// The stream topic a list's id names.
fn topic(list: &str) -> Topic {
  Topic::from(Hash::digest(format!("carbondb list {list}")))
}

impl Carbon {
  // Take what arrives on every list's stream on the core's thread, as long as this CarbonDB is open.
  pub(crate) fn take_list_arrivals(self: &Rc<Self>) {
    let Some(mut arriving) = self.nodes.lists.arriving.borrow_mut().take() else { return };
    let carbon = Rc::downgrade(self);
    let _ = self.spawn(Box::pin(async move {
      while let Some((list, signed)) = arriving.recv().await {
        let Some(carbon) = carbon.upgrade() else { return };
        carbon.list_arrived(&list, signed);
      }
    }));
  }

  // A list's authors as this device has read them, each with its key bundle and whether it was revoked.
  pub(crate) fn authors(&self, list: &str) -> BTreeMap<String, Author> {
    self.nodes.lists.arrived.borrow().get(list).map_or_else(BTreeMap::new, |arrived| facts::authors(list, arrived))
  }

  // Whether a list names a device as one of its authors, as far as this device has read it.
  pub(crate) fn lists(&self, list: &str, device: &str) -> bool {
    self.nodes.lists.arrived.borrow().get(list).map_or_else(|| facts::names(list, &[], device), |arrived| facts::names(list, arrived, device))
  }

  // Follow a list by an identity's node, once: open its stream from the start.
  pub(crate) fn follow_list(self: &Rc<Self>, identity: &str, list: &str) {
    self.list_stream(identity, list, Box::new(|_| {}));
  }

  // Publish an entry to its list's stream by an identity's node, answering
  // once p2panda has taken it. An entry revoking a device goes out after the
  // channels the identity holds here have recorded their revocations of it
  // (`crate::nodes::revocations`).
  pub(crate) fn publish_entry(self: &Rc<Self>, identity: &str, entry: Entry, reply: Reply) {
    if let Fact::Revoked { device } = &entry.fact {
      self.revoke_in_held_channels(identity, device);
    }
    let carbon = Rc::clone(self);
    self.list_stream(identity, &entry.list.clone(), Box::new(move |publisher| {
      let publisher = match publisher {
        Ok(publisher) => publisher,
        Err(error) => return reply(Err(error)),
      };
      let publishing = async move {
        let published = publisher.publish(entry).await.map_err(|error| internal(format!("Cannot publish a list's entry: {error}")))?;
        published.await.map(|_| ()).map_err(|error| internal(format!("p2panda did not take a list's entry: {error}")))
      };
      on_network(&carbon, publishing, move |published: Result<()>| reply(published.map(|()| serde_json::json!({"published": true}))));
    }));
  }

  // Wait for a list to name a device, answering whether it did before the wait was over.
  pub(crate) fn when_listed(self: &Rc<Self>, list: &str, device: &str, wait: Duration, then: Box<dyn FnOnce(bool)>) {
    if self.lists(list, device) {
      return then(true);
    }
    let waiting = Rc::new(RefCell::new(Waiting { list: list.to_string(), device: device.to_string(), then: Some(then), cancel: None }));
    let (carbon, over) = (Rc::downgrade(self), Rc::clone(&waiting));
    let cancel = self.after(wait, Box::new(move || {
      if let Some(carbon) = carbon.upgrade() {
        carbon.nodes.lists.waiting.borrow_mut().retain(|one| !Rc::ptr_eq(one, &over));
      }
      if let Some(then) = over.borrow_mut().then.take() {
        then(false)
      }
    }));
    waiting.borrow_mut().cancel = Some(cancel);
    self.nodes.lists.waiting.borrow_mut().push(waiting);
  }

  // A list's stream on an identity's node, opened the first time it is asked for.
  fn list_stream(self: &Rc<Self>, identity: &str, list: &str, ready: Ready) {
    let key = (identity.to_string(), list.to_string());
    let mut streams = self.nodes.lists.streams.borrow_mut();
    match streams.get_mut(&key) {
      Some(Stream::Open(publisher)) => {
        let publisher = Arc::clone(publisher);
        drop(streams);
        return ready(Ok(publisher));
      }
      Some(Stream::Opening(waiting)) => return waiting.push(ready),
      None => {
        streams.insert(key.clone(), Stream::Opening(vec![ready]));
      }
    }
    drop(streams);
    let carbon = Rc::clone(self);
    self.with_node(identity, Box::new(move |node| {
      let node = match node {
        Ok(node) => node,
        Err(error) => return carbon.list_opened(&key, Err(error)),
      };
      let (opened, named) = (Rc::clone(&carbon), topic(&key.1));
      let opening = async move { node.stream_from::<Entry>(named, StreamFrom::Start, None).await.map_err(|error| internal(format!("Cannot open a list's stream: {error}"))) };
      let key_then = key.clone();
      on_network(&carbon, opening, move |stream| {
        let stream = stream.map(|(publisher, subscription)| {
          super::runtime().spawn(forward(key_then.1.clone(), subscription, opened.nodes.lists.arrivals.clone()));
          Arc::new(publisher)
        });
        opened.list_opened(&key_then, stream)
      });
    }));
  }

  // A list's stream opened, or failed to: whoever waits for it hears; a failed one is tried again when next asked for.
  fn list_opened(&self, key: &(String, String), opened: Result<Arc<StreamPublisher<Entry>>>) {
    let state = match &opened {
      Ok(publisher) => Some(Stream::Open(Arc::clone(publisher))),
      Err(_) => None,
    };
    let previous = match state {
      Some(state) => self.nodes.lists.streams.borrow_mut().insert(key.clone(), state),
      None => self.nodes.lists.streams.borrow_mut().remove(key),
    };
    if let Some(Stream::Opening(waiting)) = previous {
      waiting.into_iter().for_each(|ready| ready(opened.clone()));
    }
    if let Err(error) = opened {
      eprintln!("[carbondb] list {} is not followed by {}: {}", key.1, key.0, error.message);
    }
  }

  // An entry arrived on a list's stream: once its authors change, what waits on them goes on.
  pub(crate) fn list_arrived(self: &Rc<Self>, list: &str, signed: Signed) {
    let before = self.authors(list);
    {
      let mut arrived = self.nodes.lists.arrived.borrow_mut();
      let entries = arrived.entry(list.to_string()).or_default();
      if entries.contains(&signed) {
        return;
      }
      entries.push(signed);
    }
    if self.authors(list) != before {
      self.listed_changed();
    }
  }

  // A list's authors changed.
  fn listed_changed(self: &Rc<Self>) {
    let ready: Vec<Rc<RefCell<Waiting>>> = {
      let mut waiting = self.nodes.lists.waiting.borrow_mut();
      let (ready, still) = waiting.drain(..).partition(|one| self.lists(&one.borrow().list, &one.borrow().device));
      *waiting = still;
      ready
    };
    for one in ready {
      let (then, cancel) = { let mut one = one.borrow_mut(); (one.then.take(), one.cancel.take()) };
      cancel.into_iter().for_each(|cancel| cancel());
      then.into_iter().for_each(|then| then(true));
    }
    self.offer_all_held();
    for space in self.nodes.spaces.followed_ids() {
      self.converge_members(&space);
      self.revoke_as_listed(&space);
    }
  }
}

// Forward what arrives on a list's stream to the core, acknowledging each entry once forwarded.
async fn forward(list: String, mut subscription: StreamSubscription<Entry>, arrivals: UnboundedSender<(String, Signed)>) {
  while let Some(event) = subscription.next().await {
    if let StreamEvent::Processed { operation, .. } = event {
      let signed = Signed { signer: operation.author().to_hex(), entry: operation.message().clone() };
      if arrivals.send((list.clone(), signed)).is_err() {
        return;
      }
      let _ = operation.ack().await;
    }
  }
}
