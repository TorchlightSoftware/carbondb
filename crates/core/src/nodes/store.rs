//! A node's p2panda store, as horizons prune it. The store holds every
//! message of each space the node follows, per author log, and serves them
//! to peers by sync. Behind a horizon this device pruned behind
//! (`crate::calls::horizons`), each device's log of the channel's space is
//! pruned to that device's cutline op, which stays (`prune_logs`).
//!
//! A device that holds none of such a log takes it from the cutline op,
//! whose backlink it lacks: the node is built to take a space's application
//! log from wherever it starts (`starts_log`), since CarbonDB vouches for
//! the ops before it by a snapshot of the stores they made
//! (`crate::nodes::snapshots`), and checks there that each log starts no
//! later than its cutline. p2panda still checks every op after a log's start
//! links back to the one before it.
//!
//! p2panda also orders a space's messages by the ones each depends on. The
//! node keeps application messages out of that order (p2panda's
//! `independent_application_messages`): each depends only on the membership
//! messages its decryption needs, and none depends on another, so pruned ops
//! leave nothing waiting. CarbonDB orders ops by its own shared order, and
//! judges a revoked device's ops by its own revocations (`crate::ops::access`).

use std::collections::BTreeMap;
use std::rc::Rc;
use std::str::FromStr;

use p2panda::operation::{ExtensionsVariantV1, LogId, Operation, SpaceExtensions, SpacesHeaderArgs};
use p2panda::spaces::{SpaceId, application_log_id};
use p2panda::{Topic, VerifyingKey};
use p2panda_core::SeqNum;
use p2panda_store::logs::LogStore;
use p2panda_store::topics::TopicStore;
use p2panda_store::{SqliteStore, Transaction};
use tokio_stream::StreamExt;

use super::on_network;
use crate::carbon::Carbon;
use crate::error::{Result, bad_request, internal};
use crate::ops::prune;

impl Carbon {
  // Prune each device's log of a channel's space in the store of the node
  // following it to the device's cutline op, which stays, and stop the
  // channel when a log there starts past where the cutlines leave off: a
  // peer withheld the ops between (`prune::withheld`). Pruning a log already
  // pruned prunes nothing, so this repeats safely.
  pub(crate) fn tend_node_logs(self: &Rc<Self>, channel: &str, cutline: &BTreeMap<String, u64>) {
    let Some(followed) = self.followed(channel) else { return };
    let (carbon, space, cutline, channel) = (Rc::clone(self), followed.space.id(), cutline.clone(), channel.to_string());
    self.with_node(&followed.identity, Box::new(move |node| {
      let Ok(node) = node else { return };
      let tending = {
        let cutline = cutline.clone();
        async move {
          let store = node.store();
          prune_logs(&store, space, &cutline).await?;
          log_starts(&store, space).await
        }
      };
      on_network(&carbon.clone(), tending, move |starts| match starts.map(|starts| prune::withheld(&starts, &cutline)) {
        Ok(withheld) if withheld.is_empty() => {}
        Ok(withheld) => carbon.withheld_from(&channel, &withheld),
        Err(failure) => eprintln!("[carbondb] {channel}: its p2panda logs were not tended: {}", failure.message),
      });
    }));
  }

  // A peer withheld ops of these devices' logs: the channel stops here, since nothing it holds has them.
  fn withheld_from(self: &Rc<Self>, channel: &str, devices: &[String]) {
    let Ok(held) = self.channel(channel) else { return };
    let failure = internal(format!("A peer withheld ops of {}, which this device's p2panda store takes only from where a horizon's cutlines leave off", devices.join(", ")));
    self.stop_channel(&held, failure);
  }
}

// A channel's space id, as its p2panda space is named.
pub(crate) fn space_id(channel: &str) -> Result<SpaceId> {
  SpaceId::from_str(channel).map_err(|error| bad_request(format!("{channel} is not a p2panda space id: {error}")))
}

// A device's key, as p2panda names an author.
pub(crate) fn author(device: &str) -> Result<VerifyingKey> {
  device.parse::<VerifyingKey>().map_err(|error| internal(format!("{device} is not a device key: {error}")))
}

// Prune each device's log of a space to its cutline op.
async fn prune_logs(store: &SqliteStore, space: SpaceId, cutline: &BTreeMap<String, u64>) -> Result<()> {
  let log = application_log_id(space);
  for (device, seq) in cutline {
    let seq = seq_num(*seq)?;
    let permit = store.begin().await.map_err(failed)?;
    store.prune_entries_tx(&author(device)?, &log, &seq).await.map_err(failed)?;
    store.commit(permit).await.map_err(failed)?;
  }
  Ok(())
}

// Where each device's log of a space starts in a node's store, by device.
async fn log_starts(store: &SqliteStore, space: SpaceId) -> Result<BTreeMap<String, u64>> {
  let log = application_log_id(space);
  let authors = <SqliteStore as TopicStore<Topic, VerifyingKey, LogId>>::resolve(store, &Topic::from(space)).await.map_err(failed)?;
  let mut starts = BTreeMap::new();
  for author in authors.into_iter().filter(|(_, logs)| logs.contains(&log)).map(|(author, _)| author) {
    let mut entries = store.log_entries(&author, &log, None, None).map_err(failed)?;
    if let Some(first) = entries.next().await {
      starts.insert(author.to_hex(), u64::from(first.map_err(failed)?.entry.header.seq_num));
    }
  }
  Ok(starts)
}

// Whether CarbonDB vouches for a log starting at an op past its first, when
// the node holds none of the log: only a space's application log, the one
// horizons prune; every other log a node holds starts at its first op.
pub(crate) fn starts_log(operation: &Operation, log: &LogId) -> bool {
  match &operation.header.extensions.variant {
    ExtensionsVariantV1::Space(SpaceExtensions { args: SpacesHeaderArgs::Application { space_id, .. }, .. }) => *log == application_log_id(*space_id),
    _ => false,
  }
}

// A seq in an author's log, as p2panda counts it.
fn seq_num(seq: u64) -> Result<SeqNum> {
  SeqNum::try_from(seq).map_err(|_| internal(format!("{seq} is past any seq p2panda counts")))
}

fn failed(error: impl std::fmt::Display) -> crate::ServiceError {
  internal(format!("p2panda's store failed: {error}"))
}
