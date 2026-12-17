//! A channel's access as ops apply (`crate::ops::access`): an op a revocation
//! covers is denied before it runs (`dispatch`). Its access changes when a
//! `[channel]` op carrying a revocation or a welcome is logged, or what became
//! of one changes. The ops whose denial no longer matches it, denied though
//! no revocation covers them any more, or applied though one now does, are
//! then reconsidered in their stores, undone where they applied, so they
//! settle as the channel's access says on every replica, whichever arrived
//! first. An error stands, though a revocation now covers it: it applies on
//! no replica either way. Each op's outcome, which its store keeps, says
//! which to reconsider (`crate::calls::outcomes`). This device then
//! follows the access in p2panda and on its own copy (`crate::nodes::removals`).

use std::rc::Rc;

use crate::carbon::Carbon;
use crate::channels::channel::{Channel, Kind};
use crate::channels::service::ServiceStore;
use crate::error::Result;
use crate::ops::access::{self, Access};
use crate::ops::oplog::{self, LogRow, Outcome};

impl Carbon {
  // What became of a `[channel]` op changed: when it carries a revocation or a welcome, the channel's access changed.
  pub(crate) fn when_access_settled(self: &Rc<Self>, space: &ServiceStore, hash: &str) {
    if space.runs.name != "channel" {
      return;
    }
    match oplog::effects(space.channel.log(), hash) {
      Ok(Some(effects)) if access::carried(&effects) => self.access_changed(&space.channel),
      Ok(_) => {}
      Err(failure) => eprintln!("[carbondb] {}: the access {hash} changes is not followed: {}", space.channel.id, failure.message),
    }
  }

  // A channel's access changed: its ops settle again as it now says, and this device follows it.
  pub(crate) fn access_changed(self: &Rc<Self>, channel: &Rc<Channel>) {
    channel.access_changed();
    if let Err(failure) = self.reconsider_denials(channel) {
      eprintln!("[carbondb] {}: its access is not followed: {}", channel.id, failure.message);
    }
    self.follow_access(channel);
  }

  // Whose ops a channel takes, read from its log and its `[channel]`'s
  // store when it changed since. A local channel takes every op of this device.
  pub(crate) fn access(self: &Rc<Self>, channel: &Channel) -> Result<Rc<Access>> {
    if channel.kind == Kind::Local {
      return Ok(Rc::default());
    }
    channel.access(|| Access::read(channel.log(), self.store(&channel.id)?.store()))
  }

  // Reconsider the ops whose denial no longer matches the channel's access:
  // of those settled here, the ops of the identities its revocations name,
  // and those denied.
  pub(crate) fn reconsider_denials(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<()> {
    let access = self.access(channel)?;
    let rows = oplog::of_identities(channel.log(), &access.identities(), &self.denied_in(channel)?)?;
    let outcomes = self.outcomes_of(channel, &rows)?;
    let settled = oplog::settled(rows, &outcomes);
    let otherwise: Vec<LogRow> = settled.into_iter().filter(|(row, outcome)| denied_otherwise(*outcome, access.denies(row).is_some())).map(|(row, _)| row).collect();
    self.take_up_again(channel, &otherwise)
  }

  // Take ops up again in their stores, undone where they applied, to settle anew at their turn.
  pub(crate) fn take_up_again(self: &Rc<Self>, channel: &Rc<Channel>, rows: &[LogRow]) -> Result<()> {
    for row in rows {
      let store = self.named_store(channel, &row.service()?)?;
      store.reconsider(&row.op.hash);
      self.drain(&store);
    }
    Ok(())
  }
}

// Whether an op's outcome disagrees with whether its channel's access denies
// it now: applied though denied now, or denied though no longer. An error
// stands. Reconsidering it would keep it an error while it runs again, so a
// removal that failed only for arriving before the channel's origin would
// not count meanwhile, and the removal it should deny could apply first and
// deny it for good (`tests::access`, two managers removing each other).
fn denied_otherwise(outcome: Outcome, denied: bool) -> bool {
  match outcome {
    Outcome::Applied => denied,
    Outcome::Denied => !denied,
    Outcome::Error => false,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_op_is_denied_otherwise_when_its_outcome_and_its_access_disagree() {
    let cases = [
      ("applied, now denied", Outcome::Applied, true, true),
      ("applied, not denied", Outcome::Applied, false, false),
      ("denied, no longer", Outcome::Denied, false, true),
      ("denied, still", Outcome::Denied, true, false),
      ("an error on its own merits, now denied", Outcome::Error, true, false),
      ("an error on its own merits", Outcome::Error, false, false),
    ];
    for (why, outcome, denied, otherwise) in cases {
      assert_eq!(denied_otherwise(outcome, denied), otherwise, "{why}");
    }
  }
}
