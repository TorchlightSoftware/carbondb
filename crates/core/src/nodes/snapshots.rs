//! Catching up from a snapshot (`crate::ops::snapshots`): a device that
//! joins a channel holding nothing of it, or stopped one because a horizon
//! it pruned behind no longer holds, starts from its peers' stores at a
//! decided horizon instead of a history they pruned.
//!
//! Devices talk over a connection of CarbonDB's own on the node's endpoint
//! (`ALPN`), which proves each side's device key; a device answers only the
//! channel's member devices. The device catching up asks up to `AT_ONCE`
//! member devices at a time for the last horizons they hold, and more while
//! too few agree; it counts an answer by the identity whose list names its
//! device, and takes the newest horizon enough identities agree on
//! (`snapshots::needed`). It then asks one of them for the snapshot at that
//! horizon. The serving device builds it then, each replicated store as it
//! stood at the horizon's `as_of`, and answers with the hash of an
//! iroh-blobs collection of them, which it serves on the node's endpoint to
//! that device alone. The bytes travel BLAKE3-verified, and a fetch cut
//! short resumes from where it was.
//!
//! The device catching up keeps a snapshot only when each store's cell hash
//! is the one the horizon's endorsers signed, and the horizon holds after
//! the chain the snapshot's `[channel]` keeps, counting only member
//! devices' endorsements. The policy that `[channel]` restores may ask for
//! more identities to agree than did: the device then asks more member
//! devices before it keeps one. Once kept, it replaces its replicated stores
//! with the snapshot's, drops from its log the ops the horizon's cutlines
//! cover, runs the rest again on the new stores, and records that it pruned
//! behind the horizon, whose op arrives by sync like any other. Its node
//! takes each device's log from the cutline op on, as its peers pruned it
//! (`crate::nodes::store`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use carbondb_service_bindings::signature::all_verify;
use carbondb_svc_channel::horizons::{self as chain, Horizon};
use iroh::endpoint::Connection;
use iroh::protocol::{AcceptError, ProtocolHandler};
use iroh_blobs::api::TempTag;
use iroh_blobs::format::collection::Collection;
use iroh_blobs::provider::events::{AbortReason, ConnectMode, EventMask, EventSender, ObserveMode, ProviderMessage, RequestMode, ThrottleMode};
use iroh_blobs::store::fs::FsStore;
use iroh_blobs::store::fs::options::Options;
use iroh_blobs::store::GcConfig;
use iroh_blobs::{BlobsProtocol, Hash as BlobHash, HashAndFormat};
use p2panda::Node;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use super::members::members_of;
use super::on_network;
use super::store::author;
use crate::Db;
use crate::calls::horizons::recorded_horizon;
use crate::carbon::Carbon;
use crate::channels::channel::Channel;
use crate::error::{Result, ServiceError, internal};
use crate::hash::to_hex;
use crate::ops::clock::wall;
use crate::ops::prune::{self, Pruned};
use crate::ops::snapshots::{self, agreed, needed};
use crate::store::{Store, Synchronous};

// The protocol devices ask each other for horizons and snapshots on.
const ALPN: &[u8] = b"carbondb/snapshots/1";

// How many member devices a device catching up asks at a time.
const AT_ONCE: usize = 5;

// How many of the last horizons a device answers with.
const LAST: usize = 3;

// How long a device catching up waits before asking again, when too few agreed.
const RETRY: Duration = Duration::from_secs(60);

// How long a member device has to answer.
const WAIT: Duration = Duration::from_secs(20);

// The largest ask, and the largest answer: horizons with the endorsements of a few hundred devices.
const ASK_BYTES: usize = 64 * 1024;
const TOLD_BYTES: usize = 16 * 1024 * 1024;

// How often a node's blob store drops the snapshots it no longer serves or fetches.
const GC: Duration = Duration::from_secs(10 * 60);

// What a device asks a member device of a channel.
#[derive(Debug, Clone, Serialize, Deserialize)]
enum Ask {
  // The last horizons it holds.
  Horizons { channel: String },
  // The snapshot of the channel at a horizon it holds.
  Snapshot { channel: String, horizon: String },
}

impl Ask {
  fn channel(&self) -> &str {
    match self {
      Ask::Horizons { channel } | Ask::Snapshot { channel, .. } => channel,
    }
  }
}

// What a member device answers.
#[derive(Debug, Clone, Serialize, Deserialize)]
enum Told {
  // The last horizons it holds, newest last, as the identity whose node follows the channel.
  Horizons { identity: String, held: Vec<Horizon> },
  // A snapshot it serves.
  Snapshot(Served),
  // Why it answers neither.
  Refused { why: String },
}

// A snapshot a device serves: the collection of its stores, by service
// name, and the op that recorded the horizon.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Served {
  collection: BlobHash,
  recorded_by: String,
}

// A snapshot's stores as files in a directory of their own, by service name.
struct Files {
  directory: PathBuf,
  stores: Vec<(String, PathBuf)>,
}

// A snapshot this device built at a horizon, with the op that recorded the horizon.
struct Built {
  files: Files,
  recorded_by: String,
}

// What a snapshot's verified `[channel]` restores: the store id of each
// service, and how many identities its policy asks to agree on a horizon.
struct Verified {
  ids: BTreeMap<String, String>,
  verify_min: u64,
}

// The horizon a device catching up chose, how many identities agreed on it
// out of the member identities it could hear from, the member devices, and
// the device it fetches the snapshot from.
struct Chosen {
  horizon: Horizon,
  agreeing: usize,
  members: usize,
  member_devices: BTreeSet<String>,
  from: String,
}

// A node's blob store, and who may fetch what from it.
#[derive(Clone)]
pub(crate) struct Blobs {
  store: FsStore,
  granted: Arc<Mutex<Granted>>,
}

#[derive(Default)]
struct Granted {
  // The device that asked for each collection, the only one that may fetch it.
  fetcher: HashMap<BlobHash, String>,
  // The snapshot kept for each channel served, until the next replaces it.
  kept: HashMap<String, TempTag>,
  // The device behind each connection to the blob store, by connection id.
  connected: HashMap<u64, String>,
}

// An ask that reached this device's node, by its device key, for the core to answer.
struct Asked {
  device: String,
  remote: String,
  ask: Ask,
  reply: oneshot::Sender<Told>,
}

// A device catching up in a channel: the member devices other than this
// one, those asked so far, the answers heard from devices their identity's
// list names, by device, and the `verify_min` of the policy a verified
// snapshot restored, once one asked for more identities than agreed.
#[derive(Default)]
struct Catching {
  members: BTreeSet<String>,
  asked: BTreeSet<String>,
  answers: BTreeMap<String, (String, Vec<Horizon>)>,
  restored: Option<u64>,
}

// The blob store each of this device's nodes serves snapshots from, by
// device key, the asks reaching them, and the channels catching up.
pub(crate) struct Snapshots {
  blobs: RefCell<HashMap<String, Blobs>>,
  asked: UnboundedSender<Asked>,
  asking: RefCell<Option<UnboundedReceiver<Asked>>>,
  catching: RefCell<HashMap<String, Catching>>,
}

impl Default for Snapshots {
  fn default() -> Snapshots {
    let (asked, asking) = unbounded_channel();
    Snapshots { blobs: RefCell::default(), asked, asking: RefCell::new(Some(asking)), catching: RefCell::default() }
  }
}

impl Carbon {
  // Answer what other devices ask this device's nodes, on the core's thread, as long as this CarbonDB is open.
  pub(crate) fn take_snapshot_asks(self: &Rc<Self>) {
    let Some(mut asking) = self.nodes.snapshots.asking.borrow_mut().take() else { return };
    let carbon = Rc::downgrade(self);
    let _ = self.spawn(Box::pin(async move {
      while let Some(asked) = asking.recv().await {
        let Some(carbon) = carbon.upgrade() else { return };
        carbon.answer_ask(asked);
      }
    }));
  }

  // Serve horizons and snapshots on a node's endpoint, from a blob store
  // beside its p2panda store. Both are known by the node's device key, which
  // stays as the identity the node is known by may change
  // (`crate::nodes::rename_node`).
  pub(crate) fn serve_snapshots(self: &Rc<Self>, node: Arc<Node>) {
    let device = node.id().to_hex();
    let path = self.config.directory().join(format!("{device}.blobs"));
    let answering = Answering { device: device.clone(), asked: self.nodes.snapshots.asked.clone() };
    let carbon = Rc::clone(self);
    on_network(self, serve(node, path, answering), move |served| match served {
      Ok(blobs) => {
        carbon.nodes.snapshots.blobs.borrow_mut().insert(device, blobs);
      }
      Err(failure) => eprintln!("[carbondb] Device {device}'s node serves no snapshots: {}", failure.message),
    });
  }

  // This device's key in a channel it follows, which its node signs with.
  fn device_following(self: &Rc<Self>, channel: &str) -> Option<String> {
    self.followed(channel)?;
    self.channel(channel).and_then(|held| self.device_in(&held)).ok().flatten()
  }

  // The blob store of the node following a channel here.
  fn blobs_following(self: &Rc<Self>, channel: &str) -> Option<Blobs> {
    let device = self.device_following(channel)?;
    self.nodes.snapshots.blobs.borrow().get(&device).cloned()
  }

  // Answer an ask from a device, when it is a member device of the channel this node follows.
  fn answer_ask(self: &Rc<Self>, asked: Asked) {
    let following = self.device_following(asked.ask.channel()).is_some_and(|device| device == asked.device);
    let Some(followed) = self.followed(asked.ask.channel()).filter(|_| following) else {
      return refuse(asked.reply, "This device does not follow that channel");
    };
    let (carbon, space, identity) = (Rc::clone(self), Arc::clone(&followed.space), followed.identity.clone());
    on_network(self, async move { members_of(&space).await }, move |members| {
      let Asked { remote, ask, reply, .. } = asked;
      if !members.is_ok_and(|members| members.contains(&remote)) {
        return refuse(reply, "Only the channel's member devices are answered");
      }
      match ask {
        Ask::Horizons { channel } => {
          let told = carbon.held_horizons(&channel).map(|held| Told::Horizons { identity, held });
          let _ = reply.send(told.unwrap_or_else(|failure| Told::Refused { why: failure.message }));
        }
        Ask::Snapshot { channel, horizon } => carbon.serve_snapshot(&channel, &horizon, &remote, reply),
      }
    });
  }

  // The last decided horizons of a channel this device can build a snapshot
  // at, newest last: those at or after the one it pruned behind, whose ops
  // it still holds.
  fn held_horizons(self: &Rc<Self>, channel: &str) -> Result<Vec<Horizon>> {
    let channel = self.channel(channel)?;
    let pruned_as_of = self.pruned_as_of(&channel)?;
    let decided = self.horizons(&channel)?.decided.clone();
    let servable = decided.iter().filter(|horizon| horizon.as_of >= pruned_as_of);
    let last: Vec<_> = servable.rev().take(LAST).collect();
    last.into_iter().rev().map(|decided| Ok(recorded_horizon(channel.log(), self.store(&channel.id)?.store(), &decided.hash)?.1)).collect()
  }

  // The `as_of` of the horizon a channel's log was pruned behind here, or none.
  fn pruned_as_of(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<u64> {
    let Some(pruned) = prune::behind(channel.log())? else { return Ok(0) };
    Ok(self.horizons(channel)?.decided.iter().find(|horizon| horizon.hash == pruned.horizon).map_or(u64::MAX, |horizon| horizon.as_of))
  }

  // Build the snapshot of a channel at a horizon this device holds, and
  // serve it to the device that asked: its stores as a collection in the
  // node's blob store, which that device alone may fetch.
  fn serve_snapshot(self: &Rc<Self>, channel: &str, horizon: &str, remote: &str, reply: oneshot::Sender<Told>) {
    let built = self.channel(channel).and_then(|held| self.build_snapshot(&held, horizon).map(|built| (held, built)));
    let (held, Built { files, recorded_by }) = match built {
      Ok(built) => built,
      Err(failure) => return refuse(reply, &failure.message),
    };
    let Some(blobs) = self.blobs_following(&held.id) else { return refuse(reply, "This device serves no snapshots") };
    let (channel, remote) = (channel.to_string(), remote.to_string());
    let serving = async move {
      let collection = blobs.add(&channel, &files.stores, &remote).await;
      let _ = std::fs::remove_dir_all(&files.directory);
      Ok(Served { collection: collection?, recorded_by })
    };
    on_network(self, serving, move |served: Result<Served>| {
      let _ = reply.send(served.map_or_else(|failure| Told::Refused { why: failure.message }, Told::Snapshot));
    });
  }

  // Build a channel's snapshot at a horizon, when this device can: it
  // pruned behind none after it, holds every log to its cutlines, and every
  // op before it settled here. Each replicated store must come to the hash
  // the horizon's endorsers signed for it.
  fn build_snapshot(self: &Rc<Self>, channel: &Rc<Channel>, hash: &str) -> Result<Built> {
    let horizons = self.horizons(channel)?;
    let decided = horizons.decided.iter().find(|horizon| horizon.hash == hash).ok_or_else(|| internal(format!("This device holds no decided horizon {hash}")))?;
    let log = channel.log();
    if self.pruned_as_of(channel)? > decided.as_of || !prune::holds_to(log, &decided.cutline, &horizons.decided)? || !self.settled_before(channel, decided.as_of)? {
      return Err(internal(format!("This device cannot build a snapshot at horizon {hash}")));
    }
    let (recorded_by, _) = recorded_horizon(log, self.store(&channel.id)?.store(), hash)?;
    let directory = self.config.directory().join("snapshots").join(format!("{}-{hash}", channel.id));
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).map_err(|error| internal(format!("Cannot make {}: {error}", directory.display())))?;
    let mut stores = Vec::new();
    for store in self.replicated_stores_in(channel)? {
      let name = store.runs.name.clone();
      let into = directory.join(format!("{name}.db"));
      let cells = snapshots::build(store.store().path(), &into, decided.as_of, channel.synchronous())?;
      if decided.stores.get(&name) != Some(&cells) {
        return Err(internal(format!("This device's [{name}] does not come to the cell hash horizon {hash} signed")));
      }
      stores.push((name, into));
    }
    Ok(Built { files: Files { directory, stores }, recorded_by })
  }

  // Start catching up in a channel from a snapshot, unless it already is.
  pub(crate) fn catch_up(self: &Rc<Self>, channel: &str) {
    if self.nodes.snapshots.catching.borrow().contains_key(channel) {
      return;
    }
    let Some(followed) = self.followed(channel) else { return };
    self.nodes.snapshots.catching.borrow_mut().insert(channel.to_string(), Catching::default());
    let (carbon, channel, device) = (Rc::clone(self), channel.to_string(), followed.device.clone());
    let space = Arc::clone(&followed.space);
    on_network(self, async move { members_of(&space).await }, move |members| match members {
      Ok(members) => {
        let others: BTreeSet<String> = members.into_iter().filter(|member| *member != device).collect();
        // A channel with no other member device, as one just founded here, has no one to catch up from.
        if others.is_empty() {
          return carbon.caught_up(&channel);
        }
        if let Some(catching) = carbon.nodes.snapshots.catching.borrow_mut().get_mut(&channel) {
          catching.members = others;
        }
        carbon.ask_horizons(&channel);
      }
      Err(failure) => {
        eprintln!("[carbondb] {channel}: cannot catch up: {}", failure.message);
        carbon.catch_up_later(&channel);
      }
    });
  }

  // A channel this device follows holds nothing yet: it catches up from a snapshot, if its peers decided a horizon.
  pub(crate) fn catch_up_if_new(self: &Rc<Self>, channel: &str) {
    let empty = self.channel(channel).and_then(|held| Ok(held.log().get("SELECT 1 AS present FROM carbon_oplog LIMIT 1", &[])?.is_null() && prune::behind(held.log())?.is_none()));
    if empty.unwrap_or(false) {
      self.catch_up(channel);
    }
  }

  // Ask the next member devices not yet asked for the horizons they hold; when every one was asked, ask again later.
  fn ask_horizons(self: &Rc<Self>, channel: &str) {
    let next: Vec<String> = {
      let catching = self.nodes.snapshots.catching.borrow();
      let Some(catching) = catching.get(channel) else { return };
      let mut unasked: Vec<&String> = catching.members.iter().filter(|member| !catching.asked.contains(*member)).collect();
      unasked.sort_by_key(|member| blake3::hash(format!("{member} {}", wall()).as_bytes()).to_hex().to_string());
      unasked.into_iter().take(AT_ONCE).cloned().collect()
    };
    if next.is_empty() {
      return self.catch_up_later(channel);
    }
    let Some(followed) = self.followed(channel) else { return };
    if let Some(catching) = self.nodes.snapshots.catching.borrow_mut().get_mut(channel) {
      catching.asked.extend(next.iter().cloned());
    }
    let (carbon, channel) = (Rc::clone(self), channel.to_string());
    self.with_node(&followed.identity, Box::new(move |node| {
      let Ok(node) = node else { return carbon.catch_up_later(&channel) };
      let ask = Ask::Horizons { channel: channel.clone() };
      let asking = async move {
        let told = futures_util::future::join_all(next.iter().map(|device| exchange(&node, device, &ask))).await;
        Ok(next.into_iter().zip(told).map(|(device, told)| (device, told.unwrap_or_else(|failure| Told::Refused { why: failure.message }))).collect::<Vec<_>>())
      };
      let heard = Rc::clone(&carbon);
      on_network(&carbon, asking, move |told: Result<Vec<(String, Told)>>| heard.heard_horizons(&channel, told.unwrap_or_default()));
    }));
  }

  // Member devices answered with the horizons they hold: keep the answers
  // of devices their identity's list names, and fetch the snapshot at the
  // newest horizon enough identities agree on, or ask more devices.
  fn heard_horizons(self: &Rc<Self>, channel: &str, told: Vec<(String, Told)>) {
    let Some(followed) = self.followed(channel) else { return };
    for (device, told) in told {
      match told {
        Told::Horizons { identity, held } if self.lists(&identity, &device) => {
          if let Some(catching) = self.nodes.snapshots.catching.borrow_mut().get_mut(channel) {
            catching.answers.insert(device, (identity, held));
          }
        }
        // Its identity's list is followed, so asking again later counts it.
        Told::Horizons { identity, .. } => self.follow_list(&followed.identity, &identity),
        Told::Refused { why } => eprintln!("[carbondb] {channel}: {device} gives no horizons: {why}"),
        Told::Snapshot(_) => {}
      }
    }
    let (chosen, nothing_yet) = {
      let catching = self.nodes.snapshots.catching.borrow();
      let Some(catching) = catching.get(channel) else { return };
      let members = self.member_identities(&followed.identity, catching);
      let by_identity = catching.answers.values().fold(BTreeMap::<String, Vec<Horizon>>::new(), |mut by_identity, (identity, held)| {
        by_identity.entry(identity.clone()).or_default().extend(held.iter().cloned());
        by_identity
      });
      let chosen = agreed(&by_identity, needed(catching.restored, members), &all_verify).and_then(|(horizon, agreeing)| {
        let hash = horizon.proposal.hash();
        let from = catching.answers.iter().find(|(_, (_, held))| held.iter().any(|held| held.proposal.hash() == hash)).map(|(device, _)| device.clone())?;
        Some(Chosen { horizon, agreeing, members, member_devices: catching.members.clone(), from })
      });
      (chosen, !catching.answers.is_empty() && catching.answers.values().all(|(_, held)| held.is_empty()))
    };
    match (chosen, nothing_yet) {
      (Some(chosen), _) => self.fetch_snapshot(channel, chosen),
      // No horizon decided yet: the channel's history is whole, and replays from its origin.
      (None, true) => self.caught_up(channel),
      (None, false) => self.ask_horizons(channel),
    }
  }

  // How many identities this device could hear from in a channel: one for
  // each identity with a member device other than this one, as its list
  // names it, among this device's own identity and those that answered; a
  // device no list read here names counts as one of its own.
  fn member_identities(&self, own: &str, catching: &Catching) -> usize {
    let identities: BTreeSet<&str> = std::iter::once(own).chain(catching.answers.values().map(|(identity, _)| identity.as_str())).collect();
    let named: HashMap<String, String> = identities.iter().flat_map(|identity| self.authors(identity).into_keys().map(move |device| (device, identity.to_string()))).collect();
    catching.members.iter().map(|device| named.get(device).unwrap_or(device)).collect::<BTreeSet<_>>().len()
  }

  // Ask a member device for the snapshot at the horizon agreed on, fetch
  // its stores, and start from it once it checks; or ask more member
  // devices, when the policy it restores asks more identities to agree.
  fn fetch_snapshot(self: &Rc<Self>, channel: &str, chosen: Chosen) {
    let Some(followed) = self.followed(channel) else { return };
    let Some(blobs) = self.blobs_following(channel) else { return self.catch_up_later(channel) };
    let hash = chosen.horizon.proposal.hash();
    let directory = self.config.directory().join("snapshots").join(format!("{channel}-{hash}-fetched"));
    let expected: BTreeSet<String> = chosen.horizon.proposal.stores.keys().cloned().collect();
    let ask = Ask::Snapshot { channel: channel.to_string(), horizon: hash };
    let (carbon, channel, from) = (Rc::clone(self), channel.to_string(), chosen.from.clone());
    self.with_node(&followed.identity, Box::new(move |node| {
      let Ok(node) = node else { return carbon.catch_up_later(&channel) };
      let fetching = async move {
        let served = match exchange(&node, &from, &ask).await? {
          Told::Snapshot(served) => served,
          Told::Refused { why } => return Err(internal(format!("{from} serves no snapshot: {why}"))),
          _ => return Err(internal(format!("{from} answered with no snapshot"))),
        };
        let stores = blobs.fetch(&node, &from, served.collection, &expected, &directory).await?;
        Ok((served, Files { directory, stores }))
      };
      let fetched_by = Rc::clone(&carbon);
      on_network(&carbon, fetching, move |fetched: Result<(Served, Files)>| fetched_by.fetched(&channel, &chosen, fetched));
    }));
  }

  // A snapshot was fetched: keep it once it checks and enough identities
  // agreed for the policy it restores; ask more member devices when too few did.
  fn fetched(self: &Rc<Self>, channel: &str, chosen: &Chosen, fetched: Result<(Served, Files)>) {
    let kept = fetched.and_then(|(served, files)| {
      let kept = self.verify_snapshot(chosen, &files.stores).and_then(|verified| match needed(Some(verified.verify_min), chosen.members) <= chosen.agreeing {
        true => self.start_from_snapshot(channel, &chosen.horizon, &files.stores, &verified, &served).map(|()| None),
        false => Ok(Some(verified.verify_min)),
      });
      let _ = std::fs::remove_dir_all(&files.directory);
      kept
    });
    match kept {
      Ok(None) => self.caught_up(channel),
      Ok(Some(verify_min)) => {
        if let Some(catching) = self.nodes.snapshots.catching.borrow_mut().get_mut(channel) {
          catching.restored = Some(verify_min);
        }
        self.ask_horizons(channel);
      }
      Err(failure) => {
        eprintln!("[carbondb] {channel}: the snapshot at horizon {} was not kept: {}", chosen.horizon.proposal.hash(), failure.message);
        self.catch_up_later(channel);
      }
    }
  }

  // Check a fetched snapshot: each store at the cell hash the horizon's
  // endorsers signed, and the horizon holding after the chain its
  // `[channel]` keeps, counting member devices' endorsements only.
  fn verify_snapshot(&self, chosen: &Chosen, files: &[(String, PathBuf)]) -> Result<Verified> {
    let signed = &chosen.horizon.proposal.stores;
    let synchronous = self.config.sqlite.synchronous;
    for (name, file) in files {
      snapshots::check(file, signed.get(name).ok_or_else(|| internal(format!("Horizon {} signed no [{name}]", chosen.horizon.proposal.hash())))?, synchronous)?;
    }
    let channel_file = files.iter().find(|(name, _)| name == "channel").map(|(_, file)| file).ok_or_else(|| internal("A snapshot holds a [channel]"))?;
    check_channel(channel_file, &chosen.horizon, &chosen.member_devices, synchronous)
  }

  // Start a channel from a verified snapshot: its replicated stores are
  // replaced, the ops the horizon's cutlines cover leave the log, and the
  // rest run again on the new stores.
  fn start_from_snapshot(self: &Rc<Self>, channel: &str, horizon: &Horizon, files: &[(String, PathBuf)], verified: &Verified, served: &Served) -> Result<()> {
    let held = self.channel(channel)?;
    for (name, file) in files {
      let id = if name == "channel" { held.id.clone() } else { verified.ids.get(name).cloned().ok_or_else(|| internal(format!("The snapshot's [channel] names no [{name}]")))? };
      self.replace_store(&held, &id, file)?;
    }
    let own = self.device_in(&held)?;
    let covered = prune::covered(held.log(), &horizon.proposal.cutline)?;
    let others: Vec<String> = covered.iter().filter(|row| row.op.device.as_deref() != own.as_deref()).map(|row| row.op.hash.clone()).collect();
    self.forget_errors(&held, &others)?;
    let pruned = Pruned { horizon: horizon.proposal.hash(), op: served.recorded_by.clone(), as_of: horizon.proposal.as_of };
    let covered: Vec<String> = covered.into_iter().map(|row| row.op.hash).collect();
    // The replaced stores hold nothing of the ops left, which run again on them as they open.
    held.log().on_disk(|log| log.write(|log| prune::drop_from_log(log, &covered, &pruned)))?;
    held.horizons_changed();
    held.access_changed();
    self.replicated_stores_in(&held)?;
    Ok(())
  }

  // Ask again later, while the channel still needs a snapshot: it stopped, or holds nothing yet.
  fn catch_up_later(self: &Rc<Self>, channel: &str) {
    self.nodes.snapshots.catching.borrow_mut().remove(channel);
    let (carbon, channel) = (Rc::downgrade(self), channel.to_string());
    let _ = self.after(RETRY, Box::new(move || {
      let Some(carbon) = carbon.upgrade() else { return };
      let stopped = carbon.channel(&channel).is_ok_and(|held| carbon.open_stores().iter().any(|store| store.channel.id == held.id && matches!(store.run_state(), crate::channels::service::RunState::Stopped { .. })));
      match stopped {
        true => carbon.catch_up(&channel),
        false => carbon.catch_up_if_new(&channel),
      }
    }));
  }

  // A channel caught up, or has nothing to catch up from.
  fn caught_up(&self, channel: &str) {
    self.nodes.snapshots.catching.borrow_mut().remove(channel);
  }
}

// Refuse an ask, saying why.
fn refuse(reply: oneshot::Sender<Told>, why: &str) {
  let _ = reply.send(Told::Refused { why: why.to_string() });
}

// Check a snapshot's `[channel]`: the horizon holds after the chain it
// keeps, counting member devices' endorsements only. Answers what it
// restores: the store id it names for each service, and its policy's
// `verify_min`.
fn check_channel(file: &Path, horizon: &Horizon, members: &BTreeSet<String>, synchronous: Synchronous) -> Result<Verified> {
  let snapshot = Store::open(file, synchronous)?;
  let counted = Horizon { endorsements: horizon.endorsements.iter().filter(|signed| members.contains(&signed.device)).cloned().collect(), ..horizon.clone() };
  chain::holds_after_tables(&snapshot, &counted, &all_verify)?;
  let ids = snapshot.all("SELECT name, space FROM service", &[])?.iter().filter_map(|row| Some((row["name"].as_str()?.to_string(), row["space"].as_str()?.to_string()))).collect();
  let verify_min = chain::policy(&snapshot)?.unwrap_or_default().verify_min;
  Ok(Verified { ids, verify_min })
}

// Open a node's blob store and serve it, and CarbonDB's asks, on the node's endpoint.
async fn serve(node: Arc<Node>, path: PathBuf, answering: Answering) -> Result<Blobs> {
  let mut options = Options::new(&path);
  options.gc = Some(GcConfig { interval: GC, add_protected: None });
  let store = FsStore::load_with_opts(path.join("blobs.db"), options).await.map_err(|error| internal(format!("Cannot open a blob store: {error}")))?;
  let granted = Arc::new(Mutex::new(Granted::default()));
  let mask = EventMask { connected: ConnectMode::Intercept, get: RequestMode::Intercept, get_many: RequestMode::Disabled, push: RequestMode::Disabled, observe: ObserveMode::Disabled, throttle: ThrottleMode::None };
  let (events, intercepted) = EventSender::channel(32, mask);
  tokio::spawn(intercept(intercepted, Arc::clone(&granted)));
  let endpoint = node.endpoint();
  endpoint.accept(iroh_blobs::ALPN, BlobsProtocol::new(&store, Some(events))).await.map_err(|error| internal(format!("Cannot serve blobs: {error}")))?;
  endpoint.accept(ALPN, answering).await.map_err(|error| internal(format!("Cannot answer asks for snapshots: {error}")))?;
  Ok(Blobs { store, granted })
}

// Let a device fetch from the blob store only the collection it asked for.
async fn intercept(mut intercepted: tokio::sync::mpsc::Receiver<ProviderMessage>, granted: Arc<Mutex<Granted>>) {
  while let Some(message) = intercepted.recv().await {
    match message {
      ProviderMessage::ClientConnected(message) => {
        let device = message.inner.endpoint_id.map(|id| to_hex(id.as_bytes()));
        let allowed = device.map(|device| granted.lock().expect("granted").connected.insert(message.inner.connection_id, device)).is_some();
        let _ = message.tx.send(if allowed { Ok(()) } else { Err(AbortReason::Permission) }).await;
      }
      ProviderMessage::ConnectionClosed(message) => {
        granted.lock().expect("granted").connected.remove(&message.inner.connection_id);
      }
      ProviderMessage::GetRequestReceived(message) => {
        let allowed = {
          let granted = granted.lock().expect("granted");
          granted.connected.get(&message.inner.connection_id).is_some_and(|device| granted.fetcher.get(&message.inner.request.hash) == Some(device))
        };
        let _ = message.tx.send(if allowed { Ok(()) } else { Err(AbortReason::Permission) }).await;
      }
      _ => {}
    }
  }
}

impl Blobs {
  // Add a channel's snapshot to the blob store as a collection of its
  // stores by service name, kept until the channel's next one, which only
  // the device given may fetch.
  async fn add(&self, channel: &str, files: &[(String, PathBuf)], fetcher: &str) -> Result<BlobHash> {
    let mut collection = Vec::new();
    for (name, file) in files {
      let tag = self.store.add_path(file).temp_tag().await.map_err(|error| internal(format!("Cannot add a snapshot's [{name}]: {error}")))?;
      collection.push((name.clone(), tag.hash()));
    }
    let root = Collection::from_iter(collection).store(&self.store).await.map_err(|error| internal(format!("Cannot collect a snapshot: {error}")))?;
    let hash = root.hash();
    let mut granted = self.granted.lock().expect("granted");
    granted.fetcher.insert(hash, fetcher.to_string());
    granted.kept.insert(channel.to_string(), root);
    Ok(hash)
  }

  // Fetch a snapshot's collection from the device serving it, and export
  // its stores into a directory, each named for the service it holds;
  // only the stores expected.
  async fn fetch(&self, node: &Node, from: &str, collection: BlobHash, expected: &BTreeSet<String>, directory: &Path) -> Result<Vec<(String, PathBuf)>> {
    let connection = node.endpoint().connect(author(from)?, iroh_blobs::ALPN).await.map_err(|error| internal(format!("Cannot reach {from}: {error}")))?;
    self.store.remote().fetch(connection.clone(), HashAndFormat::hash_seq(collection)).await.map_err(|error| internal(format!("Cannot fetch a snapshot from {from}: {error}")))?;
    connection.close(0u32.into(), b"fetched");
    let collection = Collection::load(collection, &*self.store).await.map_err(|error| internal(format!("A snapshot's collection does not load: {error}")))?;
    let names: BTreeSet<String> = collection.iter().map(|(name, _)| name.clone()).collect();
    if &names != expected {
      return Err(internal(format!("A snapshot holds {names:?}, not the stores its horizon signed, {expected:?}")));
    }
    let _ = std::fs::remove_dir_all(directory);
    std::fs::create_dir_all(directory).map_err(|error| internal(format!("Cannot make {}: {error}", directory.display())))?;
    let mut files = Vec::new();
    for (name, hash) in collection.iter() {
      let file = directory.join(format!("{name}.db"));
      self.store.export(*hash, &file).await.map_err(|error| internal(format!("Cannot export a snapshot's [{name}]: {error}")))?;
      files.push((name.clone(), file));
    }
    Ok(files)
  }
}

// Ask a member device something over CarbonDB's protocol, and take its answer, within `WAIT`.
async fn exchange(node: &Node, device: &str, ask: &Ask) -> Result<Told> {
  let exchanging = async {
    let connection = node.endpoint().connect(author(device)?, ALPN).await.map_err(|error| internal(format!("Cannot reach {device}: {error}")))?;
    let (mut send, mut receive) = connection.open_bi().await.map_err(failed)?;
    send.write_all(&serde_json::to_vec(ask)?).await.map_err(failed)?;
    send.finish().map_err(failed)?;
    let told = serde_json::from_slice(&receive.read_to_end(TOLD_BYTES).await.map_err(failed)?)?;
    connection.close(0u32.into(), b"told");
    Ok(told)
  };
  tokio::time::timeout(WAIT, exchanging).await.map_err(|_| internal(format!("{device} did not answer within {WAIT:?}")))?
}

fn failed(error: impl std::fmt::Display) -> ServiceError {
  internal(format!("An exchange with a member device failed: {error}"))
}

// Hands each ask reaching a node's endpoint to the core, and its answer back.
#[derive(Debug, Clone)]
struct Answering {
  device: String,
  asked: UnboundedSender<Asked>,
}

impl ProtocolHandler for Answering {
  async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
    let remote = to_hex(connection.remote_id().as_bytes());
    let (mut send, mut receive) = connection.accept_bi().await?;
    let ask: Ask = serde_json::from_slice(&receive.read_to_end(ASK_BYTES).await.map_err(AcceptError::from_err)?).map_err(AcceptError::from_err)?;
    let (reply, told) = oneshot::channel();
    let _ = self.asked.send(Asked { device: self.device.clone(), remote, ask, reply });
    let told = told.await.unwrap_or_else(|_| Told::Refused { why: "This device stopped".into() });
    send.write_all(&serde_json::to_vec(&told).map_err(AcceptError::from_err)?).await.map_err(AcceptError::from_err)?;
    send.finish()?;
    connection.closed().await;
    Ok(())
  }
}
