//! Publishing: a channel's log is its outbox. After every commit in a
//! followed channel, and once it is followed, this device publishes its own
//! ops that are publishable and not yet published, in the shared order, each
//! with the effects its first run recorded and its cause: those that applied
//! here, and whose cause did too, all the way up (`crate::ops::published`).
//! p2panda hands each one back as it publishes it, with its seq, which the
//! core records in the log (`published`); until then it is being published.
//! A crash between the two publishes it once more, and peers drop the
//! duplicate by op hash.

use std::rc::Rc;
use std::sync::Arc;

use super::on_network;
use super::spaces::{Arrival, Followed};
use crate::carbon::Carbon;
use crate::error::{Result, internal};
use crate::channels::channel::Channel;
use crate::ops::oplog::{self, LogRow};
use crate::ops::{access, published};

impl Carbon {
  // Publish this device's publishable ops in a channel that are not yet published.
  pub(crate) fn publish(self: &Rc<Self>, channel: &str) {
    let Some(followed) = self.followed(channel) else { return };
    match self.publishable(channel, &followed) {
      Ok(rows) => rows.into_iter().for_each(|row| self.publish_row(&followed, channel, row)),
      Err(error) => eprintln!("[carbondb] {channel} did not publish: {}", error.message),
    }
  }

  // The ops to publish that are not being published now.
  fn publishable(self: &Rc<Self>, channel: &str, followed: &Followed) -> Result<Vec<LogRow>> {
    let rows = self.publishable_in(&self.channel(channel)?, &followed.device)?;
    Ok(rows.into_iter().filter(|row| !followed.publishing.borrow().contains(&row.op.hash)).collect())
  }

  // A device's ops in a channel not yet published that are publishable, in
  // the shared order, by what became of each and its causes in their stores.
  pub(crate) fn publishable_in(self: &Rc<Self>, channel: &Rc<Channel>, device: &str) -> Result<Vec<LogRow>> {
    let log = channel.log();
    let rows = published::unpublished(log, device)?;
    let outcomes = self.outcomes_of(channel, &published::with_causes(log, &rows)?)?;
    Ok(published::publishable(log, rows, &outcomes))
  }

  fn publish_row(self: &Rc<Self>, followed: &Rc<Followed>, channel: &str, row: LogRow) {
    let hash = row.op.hash.clone();
    followed.publishing.borrow_mut().insert(hash.clone());
    let target = Arc::clone(&followed.space);
    let publishing = async move {
      let accepted = target.publish(row).await.map_err(|error| internal(format!("Cannot publish an op: {error}")))?;
      accepted.await.map_err(|error| internal(format!("p2panda did not take an op: {error}")))
    };
    let (kept, channel) = (Rc::clone(followed), channel.to_string());
    on_network(self, publishing, move |accepted: Result<()>| {
      if let Err(error) = accepted {
        kept.publishing.borrow_mut().remove(&hash);
        eprintln!("[carbondb] {channel} did not publish {hash}: {}", error.message);
      }
    });
  }

  // p2panda handed back one of this device's ops as it published it: its seq
  // is recorded, on disk so the op is never published twice, and it is
  // published. A revocation it carries is now in p2panda.
  pub(crate) fn published(self: &Rc<Self>, followed: &Followed, arrival: &Arrival) {
    let hash = &arrival.row.op.hash;
    let recorded = |channel: Rc<Channel>| channel.log().on_disk(|log| oplog::record_seq(log, hash, arrival.seq)).map(|()| channel);
    let channel = match self.channel(&arrival.space).and_then(recorded) {
      Ok(channel) => channel,
      Err(error) => return eprintln!("[carbondb] {} did not record publishing {hash}: {}", arrival.space, error.message),
    };
    followed.publishing.borrow_mut().remove(hash);
    followed.ack(arrival.operation);
    if arrival.row.effects.as_deref().is_some_and(access::carried) {
      self.access_changed(&channel);
    }
  }
}
