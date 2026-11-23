//! A channel's cutoffs as ops apply (`crate::ops::cutoffs`): an op a cutoff
//! cuts off is refused before it runs (`dispatch`). Its cutoffs change when a
//! `[channel]` op carrying a cutoff or a welcome is logged, or what became of
//! one changes. The ops that settled otherwise than they now say, applied
//! though cut off or refused as cut off though no longer, are then taken up
//! again in their stores, undone where they applied, so they settle as the
//! cutoffs say on every replica, whichever arrived first. This device then
//! follows them in p2panda and on its own copy (`crate::nodes::removals`).

use std::rc::Rc;

use crate::carbon::Carbon;
use crate::channels::channel::Channel;
use crate::channels::service::ServiceStore;
use crate::error::Result;
use crate::ops::cutoffs::{self, CUT_OFF};
use crate::ops::oplog;
use crate::ops::results::{self, Outcome};

impl Carbon {
  // What became of a `[channel]` op changed: when it carries a cutoff or a welcome, the channel's cutoffs changed.
  pub(crate) fn when_cutoff_settled(self: &Rc<Self>, space: &ServiceStore, hash: &str) {
    if space.runs.name != "channel" {
      return;
    }
    match oplog::effects(space.channel.log(), hash) {
      Ok(Some(effects)) if cutoffs::carried(&effects) => self.cutoffs_changed(&space.channel),
      Ok(_) => {}
      Err(failure) => eprintln!("[carbondb] {}: the cutoffs of {hash} are not followed: {}", space.channel.id, failure.message),
    }
  }

  // A channel's cutoffs changed: its ops settle again as they now say, and this device follows them.
  pub(crate) fn cutoffs_changed(self: &Rc<Self>, channel: &Rc<Channel>) {
    channel.cutoffs_changed();
    if let Err(failure) = self.take_up_cut(channel) {
      eprintln!("[carbondb] {}: its cutoffs are not followed: {}", channel.id, failure.message);
    }
    self.follow_cutoffs(channel);
  }

  // Take up again the ops that settled otherwise than the channel's cutoffs now say.
  fn take_up_cut(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<()> {
    let cutoffs = channel.cutoffs()?;
    for row in oplog::settled_of(channel.log(), &cutoffs.identities())? {
      let store = self.named_store(channel, &row.service()?)?;
      let settled = results::of(store.store(), &row.op.hash)?;
      if settled.is_some_and(|settled| settled_otherwise(&settled, cutoffs.refuses(&row).is_some())) {
        store.reconsider(&row.op.hash);
        self.drain(&store);
      }
    }
    Ok(())
  }
}

// Whether an op settled otherwise than its channel's cutoffs say: applied though cut off, or refused as cut off though no longer.
fn settled_otherwise(settled: &Outcome, cut: bool) -> bool {
  match settled {
    Outcome::Applied { .. } => cut,
    Outcome::Refused { error, .. } => error.code == CUT_OFF && !cut,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::error::conflict;
  use serde_json::json;

  #[test]
  fn an_op_settled_otherwise_when_its_outcome_and_its_cutoff_disagree() {
    let applied = Outcome::Applied { output: json!({}), calls: json!([]) };
    let cut_off = Outcome::Refused { error: crate::ServiceError::new(403, CUT_OFF, "cut"), calls: json!([]) };
    let refused = Outcome::Refused { error: conflict("taken"), calls: json!([]) };
    let cases = [
      ("applied, now cut off", &applied, true, true),
      ("applied, not cut off", &applied, false, false),
      ("refused as cut off, no longer", &cut_off, false, true),
      ("refused as cut off, still", &cut_off, true, false),
      ("refused on its own merits, now cut off", &refused, true, false),
      ("refused on its own merits", &refused, false, false),
    ];
    for (why, settled, cut, otherwise) in cases {
      assert_eq!(settled_otherwise(settled, cut), otherwise, "{why}");
    }
  }
}
