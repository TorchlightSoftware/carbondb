//! p2panda nodes: each identity on this device runs one, signing with its
//! device key, with a store file of its own named by that key, since a node
//! takes one set of credentials and identities on one device must stay
//! unlinkable. The key names it from the moment it is made, before a device
//! joining an identity knows which. A node runs whenever its identity is listed in the
//! system database and the device syncs at all. Each channel the identity
//! holds is one p2panda space its node follows (`spaces`), what each sync of
//! it brings applying as one frame (`frames`), and each list it
//! reads a p2panda stream (`lists`): its own identity's, and those of the
//! identities it meets in its channels. Devices join identities, and
//! identities channels, by pairing (`pairing`), and leave them, or have a
//! device revoked, by revocations (`removals`), which every device of an
//! identity records as its list revokes a device (`revocations`). Each
//! channel followed votes on its horizons (`horizons`, `voting`), prunes
//! the node's store behind them (`store`), and catches up from a snapshot
//! when it holds nothing yet or stopped (`snapshots`).
//!
//! Every node in the process runs on one multi-threaded tokio runtime of its
//! own (`runtime`), not on the core's thread: that thread runs SQLite,
//! handlers and rewinds, which would stall the network's timers and sync
//! sessions. What a node does reaches the core as a task on the core's thread
//! awaiting it, the way any other thread's work wakes the core.

pub mod codes;
pub(crate) mod frames;
pub(crate) mod horizons;
pub(crate) mod lists;
mod load;
mod members;
pub mod pairing;
mod publish;
pub mod receive;
pub(crate) mod snapshots;
pub(crate) mod store;
pub(crate) mod removals;
pub(crate) mod revocations;
pub(crate) mod spaces;
pub(crate) mod voting;

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use p2panda::network::MdnsDiscoveryMode;
use p2panda::node::AckPolicy;
use p2panda::spaces::SpacesConfig;
use p2panda::{Credentials, Hash, Node, NodeBuilder};
use p2panda_net::gossip::GossipConfig;
use serde_json::Value;

use crate::carbon::Carbon;
use crate::config::{Mdns, Network, SyncMode};
use crate::error::{Result, ServiceError, internal};
use crate::services::carbon as local;

// The network CarbonDB's nodes form, apart from other p2panda applications'.
// It is not secret: spaces are encrypted towards their members.
const NETWORK: &str = "carbondb";

// The largest message a node gossips, on every node of CarbonDB's network
// alike: room for a horizon proposal and its endorsements from a channel of
// a few hundred devices (`horizons`), past p2panda's default of 4 KiB.
const GOSSIP_MAX_BYTES: usize = 256 * 1024;

// CarbonDB's network, as p2panda names it: a node connects only to nodes on the same one.
pub(crate) fn network_id() -> p2panda::NetworkId {
  Hash::digest(NETWORK).into()
}

// The runtime every node in this process runs on, started on first use.
pub fn runtime() -> &'static tokio::runtime::Runtime {
  static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
  RUNTIME.get_or_init(|| tokio::runtime::Builder::new_multi_thread().thread_name("carbondb-p2panda").enable_all().build().expect("a tokio runtime for p2panda"))
}

// Run something on the nodes' runtime, and answer on the core's thread once
// it has; what stops it before then is handed back.
pub(crate) fn on_network<T: Send + 'static>(carbon: &Rc<Carbon>, work: impl Future<Output = Result<T>> + Send + 'static, then: impl FnOnce(Result<T>) + 'static) -> tokio::task::AbortHandle {
  let running = runtime().spawn(work);
  let stopping = running.abort_handle();
  let _ = carbon.spawn(Box::pin(async move {
    then(running.await.unwrap_or_else(|error| Err(internal(format!("A p2panda task failed: {error}")))))
  }));
  stopping
}

// How a node that is starting reaches whoever asked for it.
pub type NodeReady = Box<dyn FnOnce(Result<Arc<Node>>)>;

// The nodes of the identities on this device, by identity id.
#[derive(Default)]
pub(crate) struct Nodes {
  by_identity: RefCell<HashMap<String, NodeState>>,
  // The p2panda spaces the nodes follow, by channel.
  pub(crate) spaces: spaces::Spaces,
  // The lists this device reads.
  pub(crate) lists: lists::Lists,
  // The pairings under way here.
  pub(crate) pairings: pairing::Pairings,
  // The voting rounds on horizons this device takes part in.
  pub(crate) votes: horizons::Votes,
  // The snapshots this device serves, and the channels catching up from one.
  pub(crate) snapshots: snapshots::Snapshots,
  // The channels loaded in the `ref` sync mode, whose refs and services are watched.
  loading: RefCell<std::collections::HashSet<String>>,
}

enum NodeState {
  Starting(Vec<NodeReady>),
  Running(Arc<Node>),
  Failed(ServiceError),
}

impl Carbon {
  // Run a node for each identity on this device, now and as identities are
  // added, by watching the system database's list of them, each following its
  // identity's list; in the `ref` sync mode, load what each identity's own
  // channel reaches (`load`). The devices here asking to join an identity
  // ask again.
  pub(crate) fn run_nodes(self: &Rc<Self>) -> Result<()> {
    self.take_arrivals();
    self.take_list_arrivals();
    self.take_vote_arrivals();
    self.take_snapshot_asks();
    self.resume_asking_devices();
    let carbon = Rc::downgrade(self);
    let deliver = Rc::new(move |listed: Result<Value>| {
      if let (Some(carbon), Ok(listed)) = (carbon.upgrade(), listed) {
        for identity in listed.as_array().into_iter().flatten() {
          let (Some(id), Some(channel)) = (identity["id"].as_str(), identity["channel"].as_str()) else { continue };
          carbon.start_node(id);
          carbon.follow_list(id, id);
          if carbon.config.sync == SyncMode::Ref {
            carbon.load_identity(id, channel);
          }
        }
      }
    });
    let system = self.system().id.clone();
    self.watch(&system, None, "GET [@carbon]/identities", deliver).map(|_| ())
  }

  // An identity's node, once it has started.
  pub fn with_node(&self, identity: &str, ready: NodeReady) {
    let mut nodes = self.nodes.by_identity.borrow_mut();
    match nodes.get_mut(identity) {
      Some(NodeState::Starting(waiting)) => waiting.push(ready),
      Some(NodeState::Running(node)) => {
        let node = Arc::clone(node);
        drop(nodes);
        ready(Ok(node))
      }
      Some(NodeState::Failed(error)) => {
        let error = error.clone();
        drop(nodes);
        ready(Err(error))
      }
      None => {
        drop(nodes);
        ready(Err(crate::error::not_found(format!("No node runs for identity {identity} on this device"))))
      }
    }
  }

  // Start an identity's node, unless it has one: its credentials from the
  // system database, its store beside it.
  fn start_node(self: &Rc<Self>, identity: &str) {
    if self.nodes.by_identity.borrow().contains_key(identity) {
      return;
    }
    match self.system.store().reader().and_then(|system| local::credentials(&system, identity)) {
      Ok(credentials) => self.spawn_node(identity, credentials),
      Err(error) => {
        self.nodes.by_identity.borrow_mut().insert(identity.to_string(), NodeState::Failed(error));
      }
    }
  }

  // Start the node of an identity being founded, from the secret of its
  // first device, before the identity is kept here: its node creates the
  // p2panda spaces of its channels. A single-node CarbonDB starts none.
  pub(crate) fn start_founding_node(self: &Rc<Self>, identity: &str, secret: &str) -> Result<()> {
    if self.config.sync == SyncMode::None {
      return Ok(());
    }
    self.spawn_node(identity, crate::keys::credentials(secret)?);
    Ok(())
  }

  // A node started under one key, now known by another, as a joining device's under its identity.
  pub(crate) fn rename_node(&self, from: &str, to: &str) {
    let mut nodes = self.nodes.by_identity.borrow_mut();
    if let Some(state) = nodes.remove(from) {
      nodes.insert(to.to_string(), state);
    }
  }

  // Stop an identity's node, as when founding the identity failed.
  pub(crate) fn stop_node(&self, identity: &str) {
    self.nodes.by_identity.borrow_mut().remove(identity);
  }

  pub(crate) fn spawn_node(self: &Rc<Self>, identity: &str, credentials: Credentials) {
    let builder = builder(credentials.clone(), &self.node_path(&credentials.verifying_key().to_hex()), &self.config.network);
    self.nodes.by_identity.borrow_mut().insert(identity.to_string(), NodeState::Starting(vec![]));
    let (carbon, identity) = (Rc::clone(self), identity.to_string());
    on_network(self, async move { builder.spawn().await.map_err(|error| internal(format!("Cannot start a p2panda node: {error}"))) }, move |started| {
      carbon.node_started(&identity, started.map(Arc::new))
    });
  }

  // A node has started, or failed to: whoever waits for it hears, unless it
  // was stopped meanwhile.
  fn node_started(self: &Rc<Self>, identity: &str, started: Result<Arc<Node>>) {
    let state = match &started {
      Ok(node) => NodeState::Running(Arc::clone(node)),
      Err(error) => NodeState::Failed(error.clone()),
    };
    let waiting = match self.nodes.by_identity.borrow_mut().get_mut(identity) {
      Some(starting @ NodeState::Starting(_)) => match std::mem::replace(starting, state) {
        NodeState::Starting(waiting) => waiting,
        _ => vec![],
      },
      _ => return,
    };
    waiting.into_iter().for_each(|ready| ready(started.clone()));
    if let Ok(node) = &started {
      self.serve_snapshots(Arc::clone(node));
      self.rejoin(identity);
      self.resume_held_pairings(identity);
    }
  }

  // Where a node keeps its store, named by the device key it signs with.
  pub(crate) fn node_path(&self, device: &str) -> PathBuf {
    self.config.directory().join(format!("{device}.p2panda.db"))
  }
}

// A node for an identity: its credentials and store, CarbonDB's network and
// its gossip limit, acknowledging each op once it is logged, keeping
// application messages out of each space's causal graph and taking a
// space's application log from where a peer pruned it (`store`), and the
// relays, bootstraps and mDNS the config names.
fn builder(credentials: Credentials, store: &std::path::Path, network: &Network) -> NodeBuilder {
  let builder = p2panda::builder()
    .credentials(credentials)
    .spaces_config(SpacesConfig { independent_application_messages: true, ..SpacesConfig::default() })
    .log_start(store::starts_log)
    .database_url(&format!("sqlite://{}?mode=rwc", store.display()))
    .network_id(network_id())
    .ack_policy(AckPolicy::Explicit)
    .gossip_config(GossipConfig { max_message_size: GOSSIP_MAX_BYTES, ..GossipConfig::default() })
    .mdns_mode(mdns_mode(network.mdns));
  let builder = network.relays.iter().fold(builder, |builder, relay| builder.relay_url(relay.clone()));
  network.bootstrap.iter().fold(builder, |builder, bootstrap| builder.bootstrap(bootstrap.node, bootstrap.relay.clone()))
}

fn mdns_mode(mdns: Mdns) -> MdnsDiscoveryMode {
  match mdns {
    Mdns::Active => MdnsDiscoveryMode::Active,
    Mdns::Passive => MdnsDiscoveryMode::Passive,
    Mdns::Off => MdnsDiscoveryMode::Disabled,
  }
}
