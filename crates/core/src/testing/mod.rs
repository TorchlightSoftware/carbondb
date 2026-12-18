//! Test helpers shared across the core's modules: a CarbonDB on a fresh
//! directory with the scripted test service `[notes]` (`notes`), an identity
//! on it, and a way to make a call and read its answer at once. The host's
//! timers and tasks run as the test drives them (`tasks`), and the world
//! outside is an HTTP server of the test's own (`outside`); the network, a
//! relay of its own on localhost (`network`). A power loss is a copy of a
//! file put back once the device stops (`power_loss`). A replica joins a
//! channel as a device does, from the rows it receives (`joining`).

mod joining;
mod network;
mod notes;
mod outside;
mod power_loss;
pub mod scenarios;
mod tasks;

pub use joining::*;
pub use network::*;
pub use notes::*;
pub use outside::*;
pub use power_loss::*;
pub use tasks::*;

use std::rc::Rc;

use serde_json::{Value, json};

use crate::error::Result;
use crate::{Actor, Call, Carbon, Identity, Routing, ServiceStore, Settled};

// A path in the repository's `target/`, where tests keep what they make.
fn in_target(name: &str) -> std::path::PathBuf {
  std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(name)
}

// A fresh directory for a test's data, removed when dropped. It sits under
// `target/test-data`, on disk, not in the system's temporary directory,
// which is memory on some hosts.
pub fn directory() -> tempfile::TempDir {
  let root = in_target("test-data");
  std::fs::create_dir_all(&root).unwrap();
  tempfile::tempdir_in(root).unwrap()
}

// A single-node CarbonDB in a temporary directory, which lives as long as the
// directory, running `[notes]`.
pub fn carbon() -> (tempfile::TempDir, Rc<Carbon>) {
  let (directory, carbon, _timers) = timed();
  (directory, carbon)
}

// A test's config: single-node, its compiled components kept where every
// test's are, so a run compiles each component once.
pub fn config() -> String {
  config_syncing("mode = \"none\"")
}

// A test's config with the `[sync]` section given.
pub fn config_syncing(sync: &str) -> String {
  let compiled = in_target("carbondb-compiled");
  format!("system = \"data/system.db\"\ncompiled = {:?}\n[sync]\n{sync}\n", compiled.display().to_string())
}

// A CarbonDB that syncs in the `ref` mode, its nodes finding no peers: no
// relay, no bootstrap and no mDNS.
pub fn replicated() -> (tempfile::TempDir, Rc<Carbon>) {
  syncing("mode = \"ref\"\nmdns = \"off\"")
}

// A CarbonDB with the `[sync]` section given, running `[notes]`.
pub fn syncing(sync: &str) -> (tempfile::TempDir, Rc<Carbon>) {
  let (directory, carbon, _timers) = syncing_timed(sync);
  (directory, carbon)
}

// The same, with the timers it schedules on.
pub fn syncing_timed(sync: &str) -> (tempfile::TempDir, Rc<Carbon>, Timers) {
  show_traces();
  let directory = directory();
  std::fs::write(directory.path().join("carbondb.toml"), config_syncing(sync)).unwrap();
  let timers = Timers::default();
  let carbon = Carbon::open(&directory.path().join("carbondb.toml"), timers.schedule(), tasks()).unwrap();
  register_notes(&carbon);
  (directory, carbon, timers)
}

// Print what p2panda and iroh trace to stderr, filtered as RUST_LOG says (as
// `RUST_LOG=p2panda_net=debug`); without RUST_LOG, nothing.
fn show_traces() {
  if std::env::var_os("RUST_LOG").is_some() {
    let _ = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).with_writer(std::io::stderr).try_init();
  }
}

// The core's test fixture `[probe]`, a Rust component that reports what it sees of its host.
pub const PROBE: &[u8] = include_bytes!("../../fixtures/probe.wasm");

// The `[chat]` package, packages/services/chat as `scripts/build-components` built it.
pub const CHAT: &[u8] = include_bytes!("../../fixtures/chat.wasm");

// A package's bytes with a custom section of its own appended, so its version
// is new and this process compiles it afresh.
pub fn afresh(bytes: &[u8]) -> Vec<u8> {
  static FRESH: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
  let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
  let name = format!("carbondb:test:{since}:{}", FRESH.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
  [bytes, &[0, name.len() as u8 + 1, name.len() as u8], name.as_bytes()].concat()
}

// Register a package under `name`, once it has compiled.
pub fn add(carbon: &Rc<Carbon>, name: &str, bytes: &[u8]) -> Result<()> {
  let package = crate::wasm::Package::read(bytes)?;
  awaited(|added| carbon.add(name, package, added))
}

// A personal channel running `[probe]` beside `[notes]`, with the timers.
pub fn probed() -> (tempfile::TempDir, Rc<Carbon>, Timers, Identity) {
  let (directory, carbon, timers) = timed();
  add(&carbon, "probe", PROBE).unwrap();
  let identity = alice(&carbon);
  on(&carbon, &identity.personal, &identity, "POST [@carbon]/services", json!({"name": "probe"})).unwrap();
  (directory, carbon, timers, identity)
}

// A test's config, its logs and stores committing as `[sqlite]` says.
pub fn config_on(sqlite: &crate::config::Sqlite) -> String {
  format!("{}[sqlite]\n{}", config(), toml::to_string(sqlite).unwrap())
}

// The same, with the timers it schedules on.
pub fn timed() -> (tempfile::TempDir, Rc<Carbon>, Timers) {
  timed_on(&crate::config::Sqlite::default())
}

// The same, its logs and stores committing as `[sqlite]` says.
pub fn timed_on(sqlite: &crate::config::Sqlite) -> (tempfile::TempDir, Rc<Carbon>, Timers) {
  let directory = directory();
  std::fs::write(directory.path().join("carbondb.toml"), config_on(sqlite)).unwrap();
  let timers = Timers::default();
  let carbon = Carbon::open(&directory.path().join("carbondb.toml"), timers.schedule(), tasks()).unwrap();
  register_notes(&carbon);
  (directory, carbon, timers)
}

// The CarbonDB in a directory again, as after a restart, without `[notes]`.
pub fn reopen(directory: impl AsRef<std::path::Path>) -> Rc<Carbon> {
  Carbon::open(&directory.as_ref().join("carbondb.toml"), Timers::default().schedule(), tasks()).unwrap()
}

pub fn call_now(carbon: &Rc<Carbon>, space: &Rc<ServiceStore>, actor: &Actor, key: &str, input: Value) -> Result<Settled> {
  now(|reply| carbon.submit(space, actor.clone(), Call::from_key(key).unwrap(), input, reply))
}

pub fn space_now(carbon: &Rc<Carbon>, id: &str) -> Result<Rc<ServiceStore>> {
  now(|opened| carbon.with_store(id, opened))
}

// An op logged for a store and pointed to, as a crash leaves it before it ran.
pub fn left(space: &ServiceStore, op: crate::Op) {
  crate::ops::oplog::append(space.channel.log(), &crate::ops::oplog::LogRow::new(op.clone())).unwrap();
  crate::ops::pointers::write(space.store(), &crate::ops::pointers::Pointer { hash: op.hash, time: op.time, device: op.device }).unwrap();
}

// The ops addressed to a store, from its channel's log, in the shared order.
pub fn entries(space: &ServiceStore) -> Vec<crate::Op> {
  crate::ops::oplog::addressed(space.channel.log(), &space.runs.name).unwrap()
}

// Why an op did not apply in a space's channel, and who said so, as its
// `[@error]` keeps it, read from its file.
pub fn error_of(space: &ServiceStore, hash: &str) -> Option<(crate::services::error::By, crate::ServiceError)> {
  let path = space.channel.store_path(&space.channel.local(crate::services::error::PACKAGE));
  let reader = crate::store::Reader::open(&path).unwrap();
  let kept = crate::services::error::of(&reader, hash).unwrap();
  reader.end().unwrap();
  kept
}

pub fn alice(carbon: &Rc<Carbon>) -> Identity {
  found(carbon, "alice", &["notes"])
}

// An identity founded on this device, its personal channel running the
// services named; when this device syncs, once its node has created the
// p2panda spaces.
pub fn found(carbon: &Rc<Carbon>, slug: &str, services: &[&str]) -> Identity {
  let input = json!({"slug": slug, "device": "Pixel9", "services": services});
  let created = awaited(|reply| carbon.submit(carbon.system(), Actor::default(), Call::from_key("POST [@carbon]/identity").unwrap(), input, reply)).unwrap();
  serde_json::from_value(created.value).unwrap()
}

// An identity acting from its first device.
pub fn actor(identity: &Identity) -> Actor {
  Actor { identity: Some(identity.id.clone()), device: Some(identity.device.clone()) }
}

// A call on a channel's handle, as the identity, answered at once.
pub fn on(carbon: &Rc<Carbon>, channel: &str, identity: &Identity, key: &str, input: Value) -> Result<Value> {
  now(|answer| carbon.call(Some(channel), Some(&identity.id), key, input, answer))
}

// A call on a channel's handle, as the identity, once it has answered, as
// one that waits on p2panda does.
pub fn on_awaited(carbon: &Rc<Carbon>, channel: &str, identity: &Identity, key: &str, input: Value) -> Result<Value> {
  awaited(|answer| carbon.call(Some(channel), Some(&identity.id), key, input, answer))
}

// The space a channel names for `[name]`.
pub fn service(carbon: &Rc<Carbon>, channel: &str, name: &str) -> Rc<ServiceStore> {
  carbon.service_space(channel, &Call::from_key(&format!("GET [{name}]/any")).unwrap()).unwrap()
}

// The identity's personal channel's `[notes]`.
pub fn personal_notes(carbon: &Rc<Carbon>, identity: &Identity) -> Rc<ServiceStore> {
  service(carbon, &identity.personal, "notes")
}

// A channel "Room" in the identity's personal channel, running `[notes]`: its id.
pub fn room_channel(carbon: &Rc<Carbon>, identity: &Identity) -> String {
  let created = on(carbon, &identity.personal, identity, "POST [@carbon]/channel", json!({"name": "Room"})).unwrap();
  let room = created["channel"].as_str().unwrap().to_string();
  on(carbon, &room, identity, "POST [@carbon]/services", json!({"name": "notes"})).unwrap();
  room
}

// The `[notes]` of a fresh "Room" channel in the identity's personal channel.
pub fn room(carbon: &Rc<Carbon>, identity: &Identity) -> Rc<ServiceStore> {
  let room = room_channel(carbon, identity);
  service(carbon, &room, "notes")
}




// A `[notes]` op as it would arrive on a space of an identity's, made by a
// device of it at a time, from the p2panda author given; `n` names its
// operation and its seq.
pub fn arrival(space: &str, identity: &Identity, (device, author): (&str, &str), time: u64, n: u8, script: Value) -> crate::nodes::spaces::Arrival {
  let actor = Actor { identity: Some(identity.id.clone()), device: Some(device.to_string()) };
  let call = <crate::Call as crate::Routing>::from_key("POST [notes]/run").unwrap();
  let op = crate::ops::op::stamp(&actor, &call, &json!({"do": script}), "notes-v1", time);
  crate::nodes::spaces::Arrival { space: space.to_string(), operation: p2panda::Hash::digest([n]), author: author.to_string(), seq: u64::from(n), row: crate::ops::oplog::LogRow::new(op), own: false, signed: "{}".into() }
}
