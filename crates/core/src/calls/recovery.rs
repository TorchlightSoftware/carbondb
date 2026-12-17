//! What a store checks as it opens, on every start. A crash can cut short
//! what the core does between two commits, and a power loss can lose each
//! file's last commits on its own: stores and logs commit without waiting
//! for the disk (`crate::store::Store::open`), but for what the device tells
//! someone else, which is on disk first. Each store holds its results with
//! everything they depend on, so what it can disagree with is its channel's
//! log, and what became of the ops in other stores:
//!
//! - **Ops pruned from the log.** Those placed before the horizon the log was
//!   pruned behind are pruned here too. An op the log lost to a power loss
//!   needs nothing: p2panda offers it again, since its message was
//!   acknowledged only once the log holding it was on disk
//!   (`crate::nodes::receive`), and its result here already sits at its place
//!   (docs/decisions/lost-log-rows.md).
//! - **Ops the store lost** are pointed to again from the log (`take_up`),
//!   and run as pending.
//! - **Reconsidering**, which a store keeps in memory until its next turn
//!   (`ServiceStore::reconsider`), is lost with a crash, so each reason is
//!   checked again: an op whose outcome disagrees with its cause's, and a
//!   `callsync` reader whose row no longer hashes as it read it; and, as the
//!   channel's `[channel]` becomes ready, its access and its horizons
//!   (`recheck_channel`).

use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::json;

use crate::carbon::Carbon;
use crate::calls::dispatch::take_up;
use crate::calls::horizons::prune_store;
use crate::channels::CAUSE_FAILED;
use crate::channels::channel::{Channel, Kind};
use crate::channels::service::{LOCAL, ServiceStore};
use crate::error::Result;
use crate::ops::oplog::{self, Outcome};
use crate::ops::pointers::Pointer;
use crate::ops::prune;
use crate::ops::reads::{self, ReadRecord, Reading};
use crate::ops::results;

impl Carbon {
  // Prune a store behind its channel's log as it opens, point to every
  // op the log addresses to it, and reconsider what a crash may have kept
  // from being reconsidered.
  pub(crate) fn recover(self: &Rc<Self>, space: &Rc<ServiceStore>) -> Result<()> {
    self.prune_behind_log(space)?;
    take_up(space)?;
    self.recheck_causes(space)?;
    self.recheck_reads(space)
  }

  // Prune a store behind the horizon its channel's log was pruned behind.
  fn prune_behind_log(self: &Rc<Self>, space: &Rc<ServiceStore>) -> Result<()> {
    match prune::behind(space.channel.log())? {
      Some(pruned) => prune_store(&space.channel, space, pruned.as_of),
      None => Ok(()),
    }
  }

  // Reconsider the ops here whose outcome disagrees with their cause's: one
  // applied though its cause did not, or refused because its cause failed
  // though it now applies, or is still to settle, which counts as applying.
  fn recheck_causes(self: &Rc<Self>, space: &Rc<ServiceStore>) -> Result<()> {
    let caused = oplog::caused(space.channel.log(), &space.runs.name)?;
    if caused.is_empty() {
      return Ok(());
    }
    let hashes: Vec<String> = caused.iter().map(|(hash, _)| hash.clone()).collect();
    let outcomes = results::outcomes(space.store(), &hashes)?;
    let refused = results::failed_with(space.store(), &hashes, CAUSE_FAILED)?;
    let cause_rows = oplog::rows_of(space.channel.log(), &caused.iter().map(|(_, cause)| cause.clone()).collect::<Vec<_>>())?;
    let causes = self.outcomes_of(&space.channel, &cause_rows)?;
    let applies = |cause: &str| causes.get(cause).is_none_or(|outcome| outcome.applied());
    let disagrees = |(hash, cause): &&(String, String)| match outcomes.get(hash) {
      Some(Outcome::Applied) => !applies(cause),
      Some(_) => refused.contains(hash) && applies(cause),
      None => false,
    };
    caused.iter().filter(disagrees).for_each(|(hash, _)| space.reconsider(hash));
    Ok(())
  }

  // Reconsider the `callsync` readers here whose row, read again as of
  // their place, no longer hashes as they read it: an op placed before them
  // in the store read changed it, and the crash kept them from running again.
  // A reader of a store no longer here is reconsidered too.
  fn recheck_reads(self: &Rc<Self>, space: &Rc<ServiceStore>) -> Result<()> {
    let mut by_store: BTreeMap<String, Vec<(Pointer, ReadRecord)>> = BTreeMap::new();
    for (reader, read) in reads::recorded(space.store())? {
      by_store.entry(read.read_store.clone()).or_default().push((reader, read));
    }
    for (read_store, records) in by_store {
      let Some(store) = self.store_of(&space.channel, &read_store)? else {
        records.iter().for_each(|(reader, _)| space.reconsider(&reader.hash));
        continue;
      };
      for (reader, read) in records {
        let as_of = store.store().reader_as_of(Reading { place: reader.clone(), store: space.id.clone() })?;
        let hash = as_of.hash_of(&read.row);
        as_of.end()?;
        if hash? != read.row_hash {
          space.reconsider(&reader.hash);
        }
      }
    }
    Ok(())
  }

  // Reconsider, as a channel's `[channel]` becomes ready, the ops whose
  // outcome disagrees with its access or its horizons: a crash may have kept
  // a change of either from reaching them.
  pub(crate) fn recheck_channel(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<()> {
    if channel.kind == Kind::Local {
      return Ok(());
    }
    self.reconsider_denials(channel)?;
    self.follow_horizons(channel)
  }

  // A store of a channel by its id, opened, if the channel still has it.
  fn store_of(self: &Rc<Self>, channel: &Rc<Channel>, id: &str) -> Result<Option<Rc<ServiceStore>>> {
    if let Some(store) = self.opened(id) {
      return Ok(Some(store));
    }
    if id == channel.id {
      return self.channel_store(channel).map(Some);
    }
    if let Some(package) = LOCAL.iter().find(|package| channel.local(package) == id) {
      return self.local_store(channel, package).map(Some);
    }
    let named = self.read_tables(&channel.id, |db| db.get("SELECT name FROM service WHERE space = ?", &[json!(id)]))?;
    named["name"].as_str().map(|name| self.named_store(channel, name)).transpose()
  }
}
