//! A channel's horizons as ops apply (`crate::ops::horizons`): an op a
//! horizon refuses is refused before it runs (`dispatch`). The horizons
//! change when `[channel]` commits a change to its chain, or what became of
//! a horizon op changes. The ops that applied here though a horizon now
//! refuses them are then taken up again in their stores, undone, and refused
//! at their turn, on every replica alike, whichever arrived first. A horizon
//! this device pruned behind that no longer holds, which an exclusion undid
//! or which failed when it ran again, stops the channel here: what was pruned
//! is gone, so it starts again from a snapshot (`crate::nodes::snapshots`).
//!
//! Behind the last decided horizon, the channel's history is pruned here
//! (`crate::ops::prune`) once this device holds every log to its cutlines,
//! every op there has settled, and every store of the channel is idle; a
//! horizon decided tries at once, and each tick of the channel's voting
//! after (`crate::nodes::horizons`), until it can (`prune`); and so are the
//! logs in the node's p2panda store (`crate::nodes::store`).

use std::rc::Rc;

use serde_json::json;

use carbondb_svc_channel::horizons::Horizon;

use crate::carbon::Carbon;
use crate::channels::channel::{Channel, Kind};
use crate::channels::service::{LOCAL, RunState, ServiceStore};
use crate::error::{Result, internal};
use crate::ops::horizons::Horizons;
use crate::ops::oplog::{self, Outcome};
use crate::ops::prune::{self, Pruned};
use crate::ops::results;
use crate::services::carbon as local;

// The key of the op that records a decided horizon.
pub const HORIZON: &str = "POST [channel]/horizon";

impl Carbon {
  // The horizons a channel decided. A local channel decides none, and nor has
  // one whose `[channel]` is not yet set up, since it has applied no op.
  pub(crate) fn horizons(self: &Rc<Self>, channel: &Channel) -> Result<Rc<Horizons>> {
    if channel.kind == Kind::Local || self.store(&channel.id)?.service().is_none() {
      return Ok(Rc::default());
    }
    channel.horizons(|| self.read_tables(&channel.id, Horizons::read))
  }

  // This device's key in a channel, through the identity holding it here.
  pub(crate) fn device_in(self: &Rc<Self>, channel: &Channel) -> Result<Option<String>> {
    let Some(identity) = &channel.identity else { return Ok(None) };
    Ok(Some(local::acting(&self.system.store().reader()?, identity)?.device))
  }

  // What became of a `[channel]` op changed: when it records a horizon, the channel's horizons changed.
  pub(crate) fn when_horizon_settled(self: &Rc<Self>, space: &ServiceStore, hash: &str) {
    if space.runs.name != "channel" {
      return;
    }
    match oplog::row(space.channel.log(), hash) {
      Ok(Some(row)) if row.op.key == HORIZON => self.horizons_changed(&space.channel),
      Ok(_) => {}
      Err(failure) => eprintln!("[carbondb] {}: the horizon {hash} records is not followed: {}", space.channel.id, failure.message),
    }
  }

  // A channel's horizons changed: a horizon pruned behind that no longer
  // holds stops it here; otherwise the ops they now refuse settle again.
  pub(crate) fn horizons_changed(self: &Rc<Self>, channel: &Rc<Channel>) {
    channel.horizons_changed();
    if let Err(failure) = self.follow_horizons(channel) {
      eprintln!("[carbondb] {}: its horizons are not followed: {}", channel.id, failure.message);
    }
    self.round_ended(&channel.id);
  }

  pub(crate) fn follow_horizons(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<()> {
    let horizons = self.horizons(channel)?;
    if let Some(undone) = self.undone_behind(channel, &horizons)? {
      let failure = internal(format!("Horizon {undone}, which this device pruned behind, no longer holds: the channel starts again from a snapshot"));
      self.stop_channel(channel, failure);
      self.catch_up(&channel.id);
      return Ok(());
    }
    let Some(as_of) = horizons.as_of() else { return Ok(()) };
    let placed = oplog::placed_before(channel.log(), as_of)?;
    let outcomes = self.outcomes_of(channel, &placed)?;
    let applied = oplog::settled(placed, &outcomes).into_iter().filter(|(_, outcome)| outcome.applied());
    let refused: Vec<_> = applied.map(|(row, _)| row).filter(|row| horizons.refuses(row).is_some()).collect();
    self.take_up_again(channel, &refused)
  }

  // The horizon this device pruned behind, when it no longer holds: an
  // exclusion undid it, or its op no longer applies. Undone only to run
  // again, it is still pending, and stops nothing.
  fn undone_behind(self: &Rc<Self>, channel: &Channel, horizons: &Horizons) -> Result<Option<String>> {
    let Some(pruned) = crate::ops::prune::behind(channel.log())? else { return Ok(None) };
    if horizons.holds(&pruned.horizon) {
      return Ok(None);
    }
    let failed = matches!(results::outcome(self.store(&channel.id)?.store(), &pruned.op)?, Some(Outcome::Error | Outcome::Denied));
    let excluded = self.read_tables(&channel.id, |db| Ok(!db.get("SELECT 1 AS present FROM horizon WHERE hash = ? AND holds = 0", &[json!(pruned.horizon)])?.is_null()))?;
    Ok((failed || excluded).then_some(pruned.horizon))
  }

  // Prune a channel's history behind its last decided horizon, when this
  // device is ready to: it holds every log to the horizon's cutlines, every
  // op there settled here, and every store of the channel is idle.
  // Behind it, the logs in the p2panda store of the node following the
  // channel are pruned to each device's cutline op, and checked for a peer
  // withholding ops, at every tick, since pruning them again prunes nothing.
  pub(crate) fn prune(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<()> {
    let horizons = self.horizons(channel)?;
    let Some(last) = horizons.decided.last() else { return Ok(()) };
    if self.prune_behind(channel, last, &horizons)? {
      self.tend_node_logs(&channel.id, &last.cutline);
    }
    Ok(())
  }

  // Prune a channel's history behind a horizon, when this device is ready
  // to; answers whether it is pruned behind it, now or before.
  fn prune_behind(self: &Rc<Self>, channel: &Rc<Channel>, last: &carbondb_svc_channel::horizons::Decided, horizons: &Horizons) -> Result<bool> {
    let log = channel.log();
    if prune::behind(log)?.is_some_and(|pruned| pruned.horizon == last.hash) {
      return Ok(true);
    }
    if !prune::holds_to(log, &last.cutline, &horizons.decided)? {
      return Ok(false);
    }
    let stores = self.stores_in(channel)?;
    if stores.iter().any(|store| store.run_state() != RunState::Idle) {
      return Ok(false);
    }
    let own = self.device_in(channel)?;
    let covered = prune::covered(log, &last.cutline)?;
    let outcomes = self.outcomes_of(channel, &covered)?;
    let Some(hashes) = prune::prunable(&covered, &outcomes, own.as_deref()) else { return Ok(false) };
    let pruned = Pruned { horizon: last.hash.clone(), op: recorded_horizon(log, self.store(&channel.id)?.store(), &last.hash)?.0, as_of: last.as_of };
    self.forget_errors(channel, &hashes)?;
    // On disk before any store prunes: a store pruned behind a log that still
    // held the ops would point to them again and run them twice.
    log.on_disk(|log| log.write(|log| prune::drop_from_log(log, &hashes, &pruned)))?;
    stores.iter().try_for_each(|store| prune_store(channel, store, last.as_of))?;
    Ok(true)
  }

  // Every store of a channel, opened: the replicated ones, and its local services'.
  pub(crate) fn stores_in(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<Vec<Rc<ServiceStore>>> {
    let local = LOCAL.iter().map(|package| self.named_store(channel, &format!("@{package}")));
    self.replicated_stores_in(channel)?.into_iter().map(Ok).chain(local).collect()
  }

  // The stores of a channel every replica holds alike, opened: its `[channel]`, and each service it names.
  pub(crate) fn replicated_stores_in(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<Vec<Rc<ServiceStore>>> {
    let named = self.read_tables(&channel.id, |db| db.all("SELECT name FROM service", &[]))?;
    let names = named.iter().filter_map(|row| row["name"].as_str().map(str::to_string));
    std::iter::once("channel".to_string()).chain(names).map(|name| self.named_store(channel, &name)).collect()
  }

  // Stop every store of a channel open here with the same failure.
  pub(crate) fn stop_channel(self: &Rc<Self>, channel: &Channel, failure: crate::error::ServiceError) {
    for store in self.open_stores().into_iter().filter(|store| store.channel.id == channel.id) {
      self.stop(&store, failure.clone());
    }
  }
}

// Drop from a store the results of the ops placed before a horizon's
// `as_of` that the log no longer holds: pruned from the log, they are
// pruned here too, also when a prune a crash cut short ends as the store
// opens (`crate::calls::recovery`).
pub(crate) fn prune_store(channel: &Channel, store: &ServiceStore, as_of: u64) -> Result<()> {
  let pointed = results::pointed_before(store.store(), as_of)?;
  let logged = oplog::logged(channel.log(), &pointed)?;
  let gone: Vec<String> = pointed.into_iter().filter(|hash| !logged.contains(hash)).collect();
  store.store().write(|db| results::prune(db, &gone)).map(|_| ())
}

// The op that recorded a decided horizon, and the horizon as it recorded
// it, with its endorsements: found by its proposal's hash among the ops that
// applied in `[channel]`, since another minting the same one fails.
pub(crate) fn recorded_horizon(log: &dyn crate::Db, channel_store: &dyn crate::Db, horizon: &str) -> Result<(String, Horizon)> {
  let rows = log.all("SELECT hash, input FROM carbon_oplog WHERE key = ?", &[json!(HORIZON)])?;
  let hashes: Vec<String> = rows.iter().filter_map(|row| row["hash"].as_str().map(str::to_string)).collect();
  let outcomes = results::outcomes(channel_store, &hashes)?;
  let applied = rows.into_iter().filter(|row| outcomes.get(row["hash"].as_str().unwrap_or_default()).is_some_and(|outcome| outcome.applied()));
  for row in applied {
    let input: serde_json::Value = serde_json::from_str(row["input"].as_str().unwrap_or("null"))?;
    // An op that recorded no horizon has an input that is none.
    if let Ok(recorded) = serde_json::from_value::<Horizon>(input)
      && recorded.proposal.hash() == horizon
    {
      return Ok((row["hash"].as_str().unwrap_or_default().to_string(), recorded));
    }
  }
  Err(internal(format!("Horizon {horizon} is decided, but no op in the log records it")))
}
