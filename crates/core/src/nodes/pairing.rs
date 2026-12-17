//! Pairing: how a device joins an identity, and an identity a channel. The
//! side joining and a device already in pair once one hands the other a code
//! out of band (`codes`): a device or an identity asks with a request code,
//! which a device already in scans to welcome it; or a device already in
//! invites with a code, which the joining side accepts. Both sides must be
//! online and reach each other, which the code says how to.
//!
//! A pairing is one of three roles on a device, each on the ephemeral topic
//! the code's secret names:
//!
//! - **asking**: the joining side asks until a device already in answers; it
//!   then records what it joined by an op: a device its identity, on its
//!   system handle; an identity a ref to the channel, on the channel it asked
//!   from.
//! - **inviting**: a device that invited waits for the joining side to ask,
//!   once, then welcomes it by an op on the identity's or the channel's
//!   handle, as though it had scanned its request code. An identity asking is
//!   welcomed only once its list names the device that asked.
//! - **answering**: a device that welcomed answers the joining side's asks
//!   with the identity or the channel it joined.
//!
//! Each is kept in the log of the channel it was made in (`carbon_pairing`),
//! the system's for a device asking, until it ends or `EXPIRES`, so it runs
//! again after a restart. The roles a device's identity plays start once its
//! node has.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::AbortHandle;
use tokio_stream::StreamExt;

use super::codes::{self, Admits, Answered, Asked, Code, Pairing, Reach};
use super::on_network;
use crate::calls::service_call::ServiceCall;
use crate::carbon::{Cancel, Carbon};
use crate::channels::channel::Channel;
use crate::error::{Result, bad_request, forbidden, internal, not_found, single_node};
use carbondb_svc_list::facts::{Entry, Fact};
use crate::hash::to_hex;
use crate::keys;
use crate::ops::clock;
use crate::ops::effects::timed;
use crate::services::carbon as local;
use crate::{Db, HandlerContext, Reply};

// How long a code can be used, and its pairing runs.
pub const EXPIRES: Duration = Duration::from_secs(2 * 24 * 60 * 60);

// How often the joining side asks.
const ASK_EVERY: Duration = Duration::from_millis(500);

// How long an invitation's device waits for the list of an identity that asked to name the device it asked from.
const LISTED_WITHIN: Duration = Duration::from_secs(60);

// What a pairing does on this device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub(crate) enum Role {
  // Ask to join, reaching the side already in where the code it accepted
  // says; a device asking keeps its secret key until it joins.
  Asking { asked: Asked, reach: Vec<Reach>, credentials: Option<String> },
  // Wait for the joining side to ask, once.
  Inviting { admits: Admits },
  // Answer the joining side's asks.
  Answering { asker: Asked, answered: Answered },
}

// A pairing under way, as its channel's log keeps it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pending {
  pub key: String,
  // The identity whose node runs it, or the asking device's key.
  pub node: String,
  pub secret: String,
  pub role: Role,
  pub expires: u64,
}

// A pairing running here: the channel whose log keeps it, its task on the network once started, and its expiry.
struct Running {
  channel: String,
  task: Option<AbortHandle>,
  expiry: Option<Cancel>,
}

// The pairings running on this device, by key, and the devices here that
// joined an identity and wait to record it, by device key.
#[derive(Default)]
pub(crate) struct Pairings {
  running: RefCell<HashMap<String, Running>>,
  joined: RefCell<HashMap<String, (String, Answered)>>,
}

fn kept(log: &dyn Db, pending: &Pending) -> Result<()> {
  log.run(
    "INSERT OR REPLACE INTO carbon_pairing (key, node, secret, role, expires) VALUES (?, ?, ?, ?, ?)",
    &[json!(pending.key), json!(pending.node), json!(pending.secret), json!(serde_json::to_string(&pending.role)?), json!(pending.expires)],
  )?;
  Ok(())
}

// The pairings a channel's log keeps.
fn kept_in(log: &dyn Db) -> Result<Vec<Pending>> {
  let rows = log.all("SELECT key, node, secret, role, expires FROM carbon_pairing ORDER BY key", &[])?;
  rows.iter().map(|row| Ok(Pending { key: text(row, "key"), node: text(row, "node"), secret: text(row, "secret"), role: serde_json::from_str(row["role"].as_str().unwrap_or_default())?, expires: row["expires"].as_u64().unwrap_or_default() })).collect()
}

fn text(row: &Value, column: &str) -> String {
  row[column].as_str().unwrap_or_default().to_string()
}

// A key for a pairing: random, in hex.
fn new_key() -> Result<String> {
  let mut key = [0u8; 16];
  getrandom::fill(&mut key).map_err(|error| internal(format!("No randomness for a pairing: {error}")))?;
  Ok(to_hex(&key))
}

fn expires() -> u64 {
  clock::wall() + EXPIRES.as_millis() as u64
}

impl Carbon {
  // Where this device's node can be reached: itself through its relay, and the bootstraps it knows.
  fn reach(&self, node: &str) -> Vec<Reach> {
    let network = &self.config.network;
    let own = network.relays.first().map(|relay| Reach { node: node.to_string(), relay: relay.to_string() });
    own.into_iter().chain(network.bootstrap.iter().map(|bootstrap| Reach { node: bootstrap.node.to_string(), relay: bootstrap.relay.to_string() })).collect()
  }

  // Keep a pairing in a channel's log, on disk before its code is shown, and run it.
  fn keep_pairing(self: &Rc<Self>, channel: &Channel, pending: Pending) -> Result<()> {
    channel.log().on_disk(|log| kept(log, &pending))?;
    self.run_pairing(&channel.id, pending);
    Ok(())
  }

  // Run a pairing until it ends or expires.
  fn run_pairing(self: &Rc<Self>, channel: &str, pending: Pending) {
    let (carbon, key) = (Rc::downgrade(self), pending.key.clone());
    let expiry = self.after(Duration::from_millis(pending.expires.saturating_sub(clock::wall())), Box::new(move || {
      if let Some(carbon) = carbon.upgrade() {
        carbon.end_pairing(&key);
      }
    }));
    self.nodes.pairings.running.borrow_mut().insert(pending.key.clone(), Running { channel: channel.to_string(), task: None, expiry: Some(expiry) });
    let carbon = Rc::clone(self);
    self.with_node(&pending.node.clone(), Box::new(move |node| match node {
      Ok(node) => carbon.pair(node, pending),
      Err(error) => {
        eprintln!("[carbondb] pairing {} has no node: {}", pending.key, error.message);
        carbon.end_pairing(&pending.key);
      }
    }));
  }

  // Start a pairing's role on its node's network, unless it ended meanwhile.
  fn pair(self: &Rc<Self>, node: Arc<p2panda::Node>, pending: Pending) {
    if !self.nodes.pairings.running.borrow().contains_key(&pending.key) {
      return;
    }
    let secret = match codes::secret(&pending.secret) {
      Ok(secret) => secret,
      Err(error) => return eprintln!("[carbondb] pairing {}: {}", pending.key, error.message),
    };
    let (carbon, key) = (Rc::clone(self), pending.key.clone());
    let task = match pending.role.clone() {
      Role::Asking { asked, reach, .. } => on_network(self, ask(node, secret, asked, reach), move |answered| carbon.pairing_answered(&key, answered)),
      Role::Inviting { admits } => on_network(self, wait_for_ask(node, secret, admits), move |asked| carbon.invitation_asked(&key, asked)),
      Role::Answering { asker, answered } => on_network(self, answer(node, secret, asker, answered), |_: Result<()>| {}),
    };
    if let Some(running) = self.nodes.pairings.running.borrow_mut().get_mut(&pending.key) {
      running.task = Some(task);
    }
  }

  // End a pairing: its task stops, its expiry is let go, and its channel's
  // log forgets it; a device that asked and never joined stops its node.
  pub(crate) fn end_pairing(self: &Rc<Self>, key: &str) -> Option<Pending> {
    let running = self.nodes.pairings.running.borrow_mut().remove(key)?;
    running.task.into_iter().for_each(|task| task.abort());
    running.expiry.into_iter().for_each(|cancel| cancel());
    let ended = self.channel(&running.channel).and_then(|channel| {
      let pending = kept_in(channel.log())?.into_iter().find(|pending| pending.key == key);
      channel.log().run("DELETE FROM carbon_pairing WHERE key = ?", &[json!(key)])?;
      Ok(pending)
    });
    let pending = ended.unwrap_or_else(|error| {
      eprintln!("[carbondb] pairing {key} did not end cleanly: {}", error.message);
      None
    });
    if let Some(Pending { node, role: Role::Asking { credentials: Some(_), .. }, .. }) = &pending
      && !self.nodes.pairings.joined.borrow().contains_key(node)
    {
      self.stop_node(node);
    }
    pending
  }

  // Run again the pairings a channel's log keeps whose node is an identity's,
  // once that node has started; those expired end.
  pub(crate) fn resume_pairings(self: &Rc<Self>, channel: &Rc<Channel>, node: &str) {
    let kept = match kept_in(channel.log()) {
      Ok(kept) => kept,
      Err(error) => return eprintln!("[carbondb] {} keeps no pairings: {}", channel.id, error.message),
    };
    for pending in kept.into_iter().filter(|pending| pending.node == node && !self.nodes.pairings.running.borrow().contains_key(&pending.key)) {
      match pending.expires > clock::wall() {
        true => self.run_pairing(&channel.id, pending),
        false => {
          let _ = channel.log().run("DELETE FROM carbon_pairing WHERE key = ?", &[json!(pending.key)]);
        }
      }
    }
  }

  // Run again the devices here asking to join an identity, each on a node of its own, as at start.
  pub(crate) fn resume_asking_devices(self: &Rc<Self>) {
    let system = Rc::clone(&self.system.channel);
    let kept = kept_in(system.log()).unwrap_or_default();
    for pending in kept {
      if let Role::Asking { credentials: Some(secret), .. } = &pending.role
        && pending.expires > clock::wall()
        && let Ok(credentials) = keys::credentials(secret)
      {
        self.spawn_node(&pending.node, credentials);
      }
      self.resume_pairings(&system, &pending.node);
    }
  }

  // The side already in answered: record what it joined, by an op.
  fn pairing_answered(self: &Rc<Self>, key: &str, answered: Result<Answered>) {
    let Some(channel) = self.running_in(key) else { return };
    let answered = match answered {
      Ok(answered) => answered,
      Err(error) => return eprintln!("[carbondb] pairing {key} was not answered: {}", error.message),
    };
    let pending = self.channel(&channel).and_then(|channel| kept_in(channel.log())).ok().and_then(|kept| kept.into_iter().find(|pending| pending.key == key));
    let Some(pending) = pending else { return };
    if let (Role::Asking { credentials: Some(credentials), .. }, Answered::Identity { .. }) = (&pending.role, &answered) {
      self.nodes.pairings.joined.borrow_mut().insert(pending.node.clone(), (credentials.clone(), answered.clone()));
    }
    self.end_pairing(key);
    match answered {
      Answered::Identity { slug, .. } => self.record(None, None, "POST [@carbon]/identity", json!({"slug": slug, "device": pending.node, "joining": pending.node})),
      Answered::Channel { channel: joined, kind, name } => self.record(Some(&channel), Some(&pending.node), "POST [channel]/ref", json!({"channel": joined, "kind": kind, "name": name})),
    }
  }

  // The joining side asked an invitation: it is spent, and the device that made it welcomes the joining side.
  fn invitation_asked(self: &Rc<Self>, key: &str, asked: Result<(String, Asked)>) {
    let Some(channel) = self.running_in(key) else { return };
    let (author, asked) = match asked {
      Ok(asked) => asked,
      Err(error) => return eprintln!("[carbondb] invitation {key} was not asked: {}", error.message),
    };
    let Some(pending) = self.end_pairing(key) else { return };
    match asked {
      Asked::Device { member } => {
        let code = Code::Device { member, secret: pending.secret, reach: vec![] }.encode();
        self.record(Some(&channel), Some(&pending.node), "POST [identity]/welcome", json!({"code": code, "invitation": key}));
      }
      Asked::Identity { identity } => {
        let (carbon, key) = (Rc::clone(self), key.to_string());
        self.follow_list(&pending.node, &identity);
        self.when_listed(&identity.clone(), &author.clone(), LISTED_WITHIN, Box::new(move |listed| match listed {
          true => {
            let code = Code::Identity { identity, secret: pending.secret, reach: vec![] }.encode();
            carbon.record(Some(&channel), Some(&pending.node), "POST [channel]/welcome", json!({"code": code, "invitation": key}));
          }
          false => eprintln!("[carbondb] invitation {key} was asked from device {author}, which {identity}'s list does not name"),
        }));
      }
    }
  }

  // Whether a pairing runs here.
  #[cfg(test)]
  pub(crate) fn pairing_runs(&self, key: &str) -> bool {
    self.nodes.pairings.running.borrow().contains_key(key)
  }

  // The channel whose log keeps a pairing still running; none once it ended,
  // which also stops its task, so what that task answers after is let go.
  fn running_in(&self, key: &str) -> Option<String> {
    self.nodes.pairings.running.borrow().get(key).map(|running| running.channel.clone())
  }

  // Make a call as an identity on this device, or as no one on the system handle, reporting a failure.
  pub(crate) fn record(self: &Rc<Self>, channel: Option<&str>, identity: Option<&str>, key: &str, input: Value) {
    let what = key.to_string();
    self.call(channel, identity, key, input, Box::new(move |recorded| {
      if let Err(error) = recorded {
        eprintln!("[carbondb] {what} failed: {}", error.message);
      }
    }));
  }

  // The device here waiting to record the identity it joined: taken, with its secret key, to record it.
  pub(crate) fn take_joined(&self, device: &str) -> Option<(String, Answered)> {
    self.nodes.pairings.joined.borrow_mut().remove(device)
  }

  // An identity's node, once the device that joined it has recorded it: it was the device's.
  pub(crate) fn node_joins(&self, device: &str, identity: &str) {
    self.rename_node(device, identity);
  }
}

// Ask on a pairing topic, reaching the other side first, until it answers.
async fn ask(node: Arc<p2panda::Node>, secret: [u8; 32], asked: Asked, reach: Vec<Reach>) -> Result<Answered> {
  for (id, relay) in reach.iter().filter_map(|reach| reach.parsed().ok()) {
    let _ = node.insert_bootstrap(id, relay).await;
  }
  let (publisher, mut subscription) = node.ephemeral_stream::<Pairing>(codes::topic(&secret)).await.map_err(|error| internal(format!("Cannot open a pairing topic: {error}")))?;
  let mut asking = tokio::time::interval(ASK_EVERY);
  loop {
    tokio::select! {
      _ = asking.tick() => {
        let (nonce, sealed) = codes::seal(&secret, &asked)?;
        let _ = publisher.publish(Pairing::Ask { nonce, sealed }).await;
      }
      message = subscription.next() => match message {
        Some(message) => if let Pairing::Answer { nonce, sealed } = message.body() && let Some(answered) = codes::open(&secret, nonce, sealed) {
          return Ok(answered);
        },
        None => return Err(internal("The pairing topic closed")),
      },
    }
  }
}

// Wait on a pairing topic for the joining side to ask as an invitation admits, answering the device it asked from.
async fn wait_for_ask(node: Arc<p2panda::Node>, secret: [u8; 32], admits: Admits) -> Result<(String, Asked)> {
  let (_publisher, mut subscription) = node.ephemeral_stream::<Pairing>(codes::topic(&secret)).await.map_err(|error| internal(format!("Cannot open a pairing topic: {error}")))?;
  while let Some(message) = subscription.next().await {
    if let Pairing::Ask { nonce, sealed } = message.body()
      && let Some(asked) = codes::open::<Asked>(&secret, nonce, sealed)
      && matches!((&asked, admits), (Asked::Device { .. }, Admits::Device) | (Asked::Identity { .. }, Admits::Identity))
    {
      return Ok((message.author().to_hex(), asked));
    }
  }
  Err(internal("The pairing topic closed"))
}

// Answer the joining side's asks on a pairing topic with what it joined.
async fn answer(node: Arc<p2panda::Node>, secret: [u8; 32], asker: Asked, answered: Answered) -> Result<()> {
  let (publisher, mut subscription) = node.ephemeral_stream::<Pairing>(codes::topic(&secret)).await.map_err(|error| internal(format!("Cannot open a pairing topic: {error}")))?;
  while let Some(message) = subscription.next().await {
    if let Pairing::Ask { nonce, sealed } = message.body()
      && codes::open::<Asked>(&secret, nonce, sealed).as_ref() == Some(&asker)
    {
      let (nonce, sealed) = codes::seal(&secret, &answered)?;
      let _ = publisher.publish(Pairing::Answer { nonce, sealed }).await;
    }
  }
  Ok(())
}

// A new device's key pair and its p2panda member in hex, once its node has made it.
type NewDevice = Box<dyn FnOnce(Result<(keys::KeyPair, String)>)>;

// What a device asking to join an identity shows or accepts: its new key
// pair, its node started under it, and its p2panda member once ready.
fn new_device(carbon: &Rc<Carbon>, then: NewDevice) {
  if carbon.config.sync == crate::config::SyncMode::None {
    return then(Err(single_node("Joining an identity")));
  }
  let pair = match keys::generate().and_then(|pair| keys::credentials(&pair.secret).map(|credentials| (pair, credentials))) {
    Ok(pair) => pair,
    Err(error) => return then(Err(error)),
  };
  let (pair, credentials) = pair;
  carbon.spawn_node(&pair.public, credentials);
  let ready = Rc::clone(carbon);
  carbon.with_node(&pair.public.clone(), Box::new(move |node| {
    let node = match node {
      Ok(node) => node,
      Err(error) => return then(Err(error)),
    };
    on_network(&ready, async move { node.me().await.map_err(|error| internal(format!("This device's key bundle is not ready: {error}"))) }, move |member| {
      then(member.map(|member| (pair, to_hex(&member.to_bytes()))))
    });
  }));
}

impl Carbon {
  // `POST [@carbon]/request`, on the system handle: a new device asks to
  // join an identity, showing a code for a device already in to welcome it.
  pub(crate) fn request_device(self: &Rc<Self>, call: Rc<ServiceCall>) {
    let carbon = Rc::clone(self);
    new_device(self, Box::new(move |made| {
      let shown = made.and_then(|(pair, member)| {
        let secret = codes::new_secret()?;
        let code = Code::Device { member: member.clone(), secret: secret.clone(), reach: carbon.reach(&pair.public) };
        let pending = Pending { key: pair.public.clone(), node: pair.public.clone(), secret, role: Role::Asking { asked: Asked::Device { member }, reach: vec![], credentials: Some(pair.secret) }, expires: expires() };
        carbon.keep_pairing(&carbon.system.channel, pending.clone())?;
        Ok(json!({"code": code.encode(), "device": pair.public, "expires": pending.expires}))
      });
      let _ = call.settle(shown);
    }));
  }

  // `POST [@carbon]/accept`, on the system handle: a new device accepts an
  // invitation to join an identity, asking the device that made it.
  pub(crate) fn accept_device(self: &Rc<Self>, call: Rc<ServiceCall>) {
    let reach = match invitation(&call.input, Admits::Device) {
      Ok(reach) => reach,
      Err(error) => {
        let _ = call.settle(Err(error));
        return;
      }
    };
    let carbon = Rc::clone(self);
    new_device(self, Box::new(move |made| {
      let accepted = made.and_then(|(pair, member)| {
        let (secret, reach) = reach;
        let pending = Pending { key: pair.public.clone(), node: pair.public.clone(), secret, role: Role::Asking { asked: Asked::Device { member }, reach, credentials: Some(pair.secret) }, expires: expires() };
        carbon.keep_pairing(&carbon.system.channel, pending.clone())?;
        Ok(json!({"device": pair.public, "expires": pending.expires}))
      });
      let _ = call.settle(accepted);
    }));
  }

  // `DELETE [@carbon]/requests/:device`: a device here stops asking to join an identity.
  pub(crate) fn cancel_device(self: &Rc<Self>, device: &str) -> Result<Value> {
    match self.end_pairing(device) {
      Some(_) => Ok(json!({})),
      None => Err(not_found(format!("No device {device} here is asking to join an identity"))),
    }
  }
}

// The secret and reach of an invitation's code, for the joining side it admits.
fn invitation(input: &Value, admits: Admits) -> Result<(String, Vec<Reach>)> {
  let text = input["code"].as_str().ok_or_else(|| bad_request("Accepting needs the invitation's code"))?;
  match Code::decode(text)? {
    Code::Invitation { admits: invited, secret, reach } if invited == admits => Ok((secret, reach)),
    _ => Err(bad_request(format!("This code is not an invitation for {}", match admits { Admits::Device => "a device", Admits::Identity => "an identity" }))),
  }
}

// What a builtin asking for a membership effect is: `[identity]` admits devices, `[channel]` identities.
fn admits(caller: &ServiceCall) -> Result<Admits> {
  match caller.space().service().map(|service| service.name.clone()).as_deref() {
    Some("identity") => Ok(Admits::Device),
    Some("channel") => Ok(Admits::Identity),
    _ => Err(forbidden("Only [identity] and [channel] pair")),
  }
}

// What every membership effect starts from: the identity acting, on this device, which syncs.
pub(crate) fn acting(caller: &ServiceCall, what: &str) -> Result<String> {
  if caller.carbon().config.sync == crate::config::SyncMode::None {
    return Err(single_node(what));
  }
  caller.actor.identity.clone().ok_or_else(|| forbidden(format!("{what} needs an acting identity")))
}

// The `invite` effect: an invitation this device answers once, kept in the
// caller's channel's log; answers its key, its code and when it expires.
pub(crate) fn invite_effect(caller: Rc<ServiceCall>, _input: Value, _timeout: Duration, reply: Reply) {
  let invited = admits(&caller).and_then(|admits| {
    let identity = acting(&caller, "Inviting")?;
    let (key, secret) = (new_key()?, codes::new_secret()?);
    let carbon = caller.carbon();
    let reach = carbon.reach(caller.actor.device.as_deref().unwrap_or_default());
    let code = Code::Invitation { admits, secret: secret.clone(), reach };
    let pending = Pending { key: key.clone(), node: identity, secret, role: Role::Inviting { admits }, expires: expires() };
    carbon.keep_pairing(&caller.space().channel, pending.clone())?;
    Ok(json!({"invitation": key, "code": code.encode(), "expires": pending.expires}))
  });
  reply(invited)
}

// The `uninvite` and `unrequest` effects: a pairing this device runs ends;
// one another device runs is left to its own device.
pub(crate) fn end_effect(caller: Rc<ServiceCall>, input: Value, _timeout: Duration, reply: Reply) {
  let key = input["invitation"].as_str().or_else(|| input["request"].as_str()).unwrap_or_default();
  caller.carbon().end_pairing(key);
  reply(Ok(json!({})))
}

// The `request` effect: an identity asks to join a channel, from the
// caller's channel, which the ref to it is written in once a manager's device
// welcomes it; answers its key, the code that shows it and when it expires.
pub(crate) fn request_effect(caller: Rc<ServiceCall>, _input: Value, _timeout: Duration, reply: Reply) {
  let requested = (|| {
    let identity = acting(&caller, "Requesting")?;
    let (key, secret) = (new_key()?, codes::new_secret()?);
    let carbon = caller.carbon();
    let code = Code::Identity { identity: identity.clone(), secret: secret.clone(), reach: carbon.reach(caller.actor.device.as_deref().unwrap_or_default()) };
    let pending = Pending { key: key.clone(), node: identity.clone(), secret, role: Role::Asking { asked: Asked::Identity { identity }, reach: vec![], credentials: None }, expires: expires() };
    carbon.keep_pairing(&caller.space().channel, pending.clone())?;
    Ok(json!({"request": key, "code": code.encode(), "expires": pending.expires}))
  })();
  reply(requested)
}

// The `accept` effect: an identity accepts an invitation to a channel, from
// the caller's channel, asking the device that made it; answers the key it
// asks by, which `DELETE [channel]/requests/:request` cancels, and when it expires.
pub(crate) fn accept_effect(caller: Rc<ServiceCall>, input: Value, _timeout: Duration, reply: Reply) {
  let accepted = (|| {
    let identity = acting(&caller, "Accepting")?;
    let (secret, reach) = invitation(&input, Admits::Identity)?;
    let key = new_key()?;
    let pending = Pending { key: key.clone(), node: identity.clone(), secret, role: Role::Asking { asked: Asked::Identity { identity }, reach, credentials: None }, expires: expires() };
    caller.carbon().keep_pairing(&caller.space().channel, pending.clone())?;
    Ok(json!({"request": key, "expires": pending.expires}))
  })();
  reply(accepted)
}

// The `welcome` effect: this device welcomes the side a request code shows,
// reaching it, and answers its asks until the code expires. `[identity]`
// welcomes a device, whose key bundle the identity's node registers, and
// answers the device's key and key bundle; `[channel]` an identity, whose
// list this device follows, and answers the identity.
pub(crate) fn welcome_effect(caller: Rc<ServiceCall>, input: Value, timeout: Duration, reply: Reply) {
  let reply = timed(caller.carbon(), "welcome", timeout, reply);
  let planned = (|| {
    let admits = admits(&caller)?;
    let identity = acting(&caller, "Welcoming")?;
    let code = Code::decode(input["code"].as_str().unwrap_or_default())?;
    let (asker, answered, answer) = match (admits, code.clone()) {
      (Admits::Device, Code::Device { member, .. }) => {
        let held = local::acting(&caller.carbon().system.store().reader()?, &identity)?;
        let device = codes::member(&member)?.id().to_hex();
        let answered = Answered::Identity { slug: held.slug, id: held.id, channel: held.channel, personal: held.personal };
        (Asked::Device { member: member.clone() }, answered, json!({"device": device, "bundle": member}))
      }
      (Admits::Identity, Code::Identity { identity: asking, .. }) => {
        let channel = caller.space().channel.id.clone();
        let origin = caller.carbon().read_tables(&channel, |db| db.get("SELECT kind, name FROM origin", &[]))?;
        let answered = Answered::Channel { channel, kind: text(&origin, "kind"), name: text(&origin, "name") };
        (Asked::Identity { identity: asking.clone() }, answered, json!({"identity": asking}))
      }
      _ => return Err(bad_request(format!("This code is not a request {}", match admits { Admits::Device => "from a device", Admits::Identity => "from an identity" }))),
    };
    let pending = Pending { key: new_key()?, node: identity.clone(), secret: code.secret().to_string(), role: Role::Answering { asker, answered }, expires: expires() };
    Ok((identity, code, pending, answer))
  })();
  let (identity, code, pending, answer) = match planned {
    Ok(planned) => planned,
    Err(error) => return reply(Err(error)),
  };
  let carbon = Rc::clone(caller.carbon());
  Rc::clone(&carbon).with_node(&identity.clone(), Box::new(move |node| {
    let node = match node {
      Ok(node) => node,
      Err(error) => return reply(Err(error)),
    };
    let registering = Arc::clone(&node);
    let reached = async move {
      for (id, relay) in code.reach().iter().filter_map(|reach| reach.parsed().ok()) {
        let _ = registering.insert_bootstrap(id, relay).await;
      }
      if let Code::Device { member, .. } = &code {
        registering.register_member(codes::member(member)?).await.map_err(|error| internal(format!("Cannot register a device's key bundle: {error}")))?;
      }
      Ok(())
    };
    let answering = Rc::clone(&carbon);
    on_network(&carbon, reached, move |reached: Result<()>| {
      if let (Ok(()), Role::Answering { asker: Asked::Identity { identity: asking }, .. }) = (&reached, &pending.role) {
        answering.follow_list(&identity, asking);
      }
      let begun = reached.and_then(|()| answering.channel(&caller.space().channel.id)).and_then(|channel| answering.keep_pairing(&channel, pending));
      reply(begun.map(|()| answer))
    });
  }));
}

// The `publish` effect: `[list]` publishes an entry to its list's stream, by
// the acting identity's node. A device that does not sync has nowhere to
// publish, and revokes no device, since no channel of its has another device
// to deny the revoked one's ops.
pub(crate) fn publish_effect(caller: Rc<ServiceCall>, input: Value, timeout: Duration, reply: Reply) {
  let entry: Entry = match serde_json::from_value(input["entry"].clone()) {
    Ok(entry) => entry,
    Err(error) => return reply(Err(error.into())),
  };
  if caller.carbon().config.sync == crate::config::SyncMode::None {
    return reply(match entry.fact {
      Fact::Revoked { .. } => Err(single_node("Revoking a device")),
      _ => Ok(json!({"published": false})),
    });
  }
  match caller.actor.identity.clone() {
    Some(identity) => caller.carbon().publish_entry(&identity, entry, timed(caller.carbon(), "publish", timeout, reply)),
    None => reply(Err(forbidden("Publishing needs an acting identity"))),
  }
}
