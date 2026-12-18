//! A channel on this device: one p2panda space, and one log every service in
//! it shares (`crate::ops::oplog`), beside the services' own stores. A
//! replicated channel's log is published to its space and takes in what its
//! peers publish; a local channel, the system, never replicates.
//!
//! A channel's files sit in its identity's directory: its log, the store of
//! its own `[channel]`, named by the channel's id, the stores of its
//! `[@carbon]` and `[@error]`, and one store per service it names. Which channels this device
//! holds is which logs are there; which services each holds follows from its
//! `[channel]`. The system's sit directly in the data directory.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::error::Result;
use crate::nodes::frames::Frame;
use crate::ops::access::Access;
use crate::ops::horizons::Horizons;
use crate::store::{Store, Synchronous};
use carbondb_service_bindings::migrations::Migration;

// The tables of a channel's log, as forward-only migrations.
pub const MIGRATIONS: &[Migration] = &[
  ("log/0001_channel_log", include_str!("../../migrations/log/0001_channel_log.sql")),
  ("log/0002_pairings", include_str!("../../migrations/log/0002_pairings.sql")),
];

// Whether a channel is synced with peers or is this device's own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
  Replicated,
  Local,
}

pub struct Channel {
  pub id: String,
  // The identity whose channel this is on this device; none for the system.
  pub identity: Option<String>,
  pub kind: Kind,
  // Where its files sit, and how they commit, as this device's config says.
  directory: PathBuf,
  synchronous: Synchronous,
  log: Store,
  // Its access as its log last held it, read again once it changes.
  access: RefCell<Option<Rc<Access>>>,
  // Its horizons as its `[channel]` last held them, read again once they change.
  horizons: RefCell<Option<Rc<Horizons>>>,
  // What the syncs catching up now bring, waiting to run together (`crate::nodes::frames`).
  pub(crate) frame: RefCell<Frame>,
}

impl Channel {
  // A channel's log in a directory, created on first open, its files
  // committing as `synchronous` says.
  pub fn open(directory: &Path, id: &str, identity: Option<&str>, kind: Kind, synchronous: Synchronous) -> Result<Channel> {
    std::fs::create_dir_all(directory).map_err(|error| crate::error::bad_request(format!("Cannot create {}: {error}", directory.display())))?;
    let log = Store::open(&log_path(directory, id), synchronous)?;
    log.migrate(MIGRATIONS)?;
    Ok(Channel { id: id.to_string(), identity: identity.map(str::to_string), kind, directory: directory.to_path_buf(), synchronous, log, access: RefCell::default(), horizons: RefCell::default(), frame: RefCell::default() })
  }

  // The file of one of its services' stores, opened, created on first open.
  pub fn open_store_file(&self, store: &str) -> Result<Store> {
    Store::open(&self.store_path(store), self.synchronous)
  }

  // How its files commit.
  pub fn synchronous(&self) -> Synchronous {
    self.synchronous
  }

  // Its shared log.
  pub fn log(&self) -> &Store {
    &self.log
  }

  // Whose ops it takes, as its revocations and welcomes say
  // (`crate::ops::access`), read with `read` when they changed since.
  pub fn access(&self, read: impl FnOnce() -> Result<Access>) -> Result<Rc<Access>> {
    if let Some(access) = self.access.borrow().as_ref() {
      return Ok(Rc::clone(access));
    }
    let access = Rc::new(read()?);
    *self.access.borrow_mut() = Some(Rc::clone(&access));
    Ok(access)
  }

  // Read its access again next time, now that it changed.
  pub fn access_changed(&self) {
    self.access.borrow_mut().take();
  }

  // The horizons it decided, as its `[channel]` last held them, read with
  // `read` when they changed since (`crate::ops::horizons`).
  pub fn horizons(&self, read: impl FnOnce() -> Result<Horizons>) -> Result<Rc<Horizons>> {
    if let Some(horizons) = self.horizons.borrow().as_ref() {
      return Ok(Rc::clone(horizons));
    }
    let horizons = Rc::new(read()?);
    *self.horizons.borrow_mut() = Some(Rc::clone(&horizons));
    Ok(horizons)
  }

  // Read its horizons again next time, now that they changed.
  pub fn horizons_changed(&self) {
    self.horizons.borrow_mut().take();
  }

  // Where one of its services' stores sits.
  pub fn store_path(&self, store: &str) -> PathBuf {
    self.directory.join(format!("{store}.db"))
  }

  // The id of the store in it of one of the core's local services, by its
  // package: `[@carbon]`'s, or `[@error]`'s.
  pub fn local(&self, package: &str) -> String {
    format!("{}.{package}", self.id)
  }

  // The id of its `[@carbon]`'s store.
  pub fn carbon(&self) -> String {
    self.local("carbon")
  }

  pub fn directory(&self) -> &Path {
    &self.directory
  }
}

// Where a channel's log sits in a directory.
pub fn log_path(directory: &Path, id: &str) -> PathBuf {
  directory.join(format!("{id}.log.db"))
}

// The channels whose logs a directory holds, by id.
pub fn held_in(directory: &Path) -> Vec<String> {
  let Ok(entries) = std::fs::read_dir(directory) else { return vec![] };
  entries.filter_map(|entry| entry.ok()?.file_name().to_str()?.strip_suffix(".log.db").map(str::to_string)).collect()
}
