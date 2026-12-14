//! What CarbonDB relies on p2panda's logs for when a horizon prunes them:
//! each device prunes its p2panda store to just before each author's cutline
//! op, which stays, and a device holding none of such a log takes it from
//! the cutline op because its node vouches for where the log starts, as
//! CarbonDB's nodes do for a space's application log
//! (`crate::nodes::store::starts_log`). Without that, p2panda takes an op
//! only when its store holds the one before it in the author's log, or the
//! op carries a prune flag, which CarbonDB does not set. Topics stand in for
//! spaces here: the check is the same.

use std::time::Duration;

use p2panda::operation::{Extensions, LogId, Operation};
use p2panda::streams::{StreamEvent, StreamPublisher, StreamSubscription};
use p2panda::{Hash, Node, Topic};
use p2panda_core::{OperationError, SeqNum};
use p2panda_store::logs::LogStore;
use p2panda_store::operations::OperationStore;
use p2panda_store::{SqliteStore, Transaction};
use p2panda_stream::ingest::{IngestError, IngestResult, LogStart, OooBuffer, ingest_operation};
use tokio_stream::StreamExt;

use crate::nodes::runtime;
use crate::nodes::store::starts_log;
use crate::testing::{relay, relayed, relayed_with};

// How long two nodes may take to find each other and sync.
const NETWORK: Duration = Duration::from_secs(60);

// The seq of the author's cutline op in its four-op log.
const CUTLINE: SeqNum = 2;

// A node's stream on a topic, which keeps it on the topic, syncing, while held.
type Joined = (StreamPublisher<u8>, StreamSubscription<u8>);

// An author's log on a topic: the ops it published, in order, as its store
// holds them, and its stream, still on the topic.
fn published(author: &Node, topic: Topic, messages: &[u8]) -> (Vec<Operation>, Joined) {
  runtime().block_on(async {
    let (publisher, subscription) = author.stream::<u8>(topic).await.unwrap();
    let mut log = Vec::new();
    for message in messages {
      let publishing = publisher.publish(*message).await.unwrap();
      let hash = publishing.hash();
      publishing.await.unwrap();
      log.push(held(author, hash).await.expect("the author holds what it published"));
    }
    (log, (publisher, subscription))
  })
}

// An op a node's store holds, by its hash.
async fn held(node: &Node, hash: Hash) -> Option<Operation> {
  <SqliteStore as OperationStore<Operation, Hash>>::get_operation(&node.store(), &hash).await.unwrap()
}

// Whether a node's store takes an op as one received from a peer, without
// a prune flag, its node vouching for where logs start or not.
fn received(node: &Node, topic: Topic, op: &Operation, vouching: bool) -> Result<IngestResult<Extensions>, IngestError> {
  let log = LogId::from_topic(topic);
  let start = LogStart::new(move |_: &Operation, _: &LogId| vouching);
  runtime().block_on(ingest_operation(&node.store(), None::<&OooBuffer<LogId, Extensions>>, op, &log, &topic, false, Some(&start)))
}

// The seqs of an author's log on a topic a node's store holds.
fn seqs(node: &Node, author: &Node, topic: Topic) -> Vec<SeqNum> {
  let log = LogId::from_topic(topic);
  runtime().block_on(async {
    let entries = node.store().log_entries(&author.id(), &log, None, None).unwrap();
    entries.map(|entry| entry.unwrap().entry.header.seq_num).collect().await
  })
}

// Prune an author's log in a node's store up to the op at a seq, keeping that op.
fn prune_before(node: &Node, author: &Node, topic: Topic, seq: SeqNum) -> u64 {
  let log = LogId::from_topic(topic);
  let store = node.store();
  runtime().block_on(async {
    let permit = store.begin().await.unwrap();
    let pruned = store.prune_entries_tx(&author.id(), &log, &seq).await.unwrap();
    store.commit(permit).await.unwrap();
    pruned
  })
}

#[test]
fn a_store_holding_none_of_a_log_takes_it_from_its_cutline_op_only_where_its_node_vouches_for_the_start() {
  let (_relay, url) = relay();
  let topic = Topic::random();
  let author = relayed(&url, None);
  let (log, _joined) = published(&author, topic, &[0, 1, 2, 3]);
  let (cutline, after) = (&log[CUTLINE as usize], &log[CUTLINE as usize + 1]);

  let strict = relayed(&url, None);
  assert_eq!(received(&strict, topic, cutline, false), Err(IngestError::InvalidOperation(OperationError::BacklinkMissing)), "not vouching, a log starting at its cutline op is refused");
  assert_eq!(seqs(&strict, &author, topic), Vec::<SeqNum>::new());

  let vouching = relayed(&url, None);
  assert_eq!(received(&vouching, topic, cutline, true), Ok(IngestResult::Inserted), "vouching, the log starts at its cutline op");
  assert_eq!(received(&vouching, topic, after, true), Ok(IngestResult::Inserted), "and the op after it links back to it");
  assert_eq!(seqs(&vouching, &author, topic), vec![CUTLINE, CUTLINE + 1]);
  assert!(!starts_log(cutline, &LogId::from_topic(topic)), "CarbonDB vouches for a space's application log only, not a topic's");
}

// How a device comes to an author's log: whether the author pruned it to
// just before its cutline op, and the seqs of the log the device, its node
// vouching for where logs start, holds once the author's last op has synced.
struct Sync {
  pruned: bool,
  holds: &'static [SeqNum],
}

// Whether the op given arrives at a node by sync and is processed, within NETWORK.
fn arrives(node: &Node, topic: Topic, hash: Hash) -> bool {
  runtime().block_on(async {
    let (_publisher, mut subscription) = node.stream::<u8>(topic).await.unwrap();
    let processed = tokio::time::timeout(NETWORK, async {
      while let Some(event) = subscription.next().await {
        if let StreamEvent::Processed { operation, .. } = event && operation.id() == hash {
          return operation.processed().is_completed() && !operation.processed().is_failed();
        }
      }
      false
    });
    processed.await == Ok(true)
  })
}

// A device syncing an author's four-op log, as the case says.
fn synced(case: &Sync) -> Vec<SeqNum> {
  let (_relay, url) = relay();
  let topic = Topic::random();
  let author = relayed(&url, None);
  let (log, _joined) = published(&author, topic, &[0, 1, 2, 3]);
  if case.pruned {
    assert_eq!(prune_before(&author, &author, topic, CUTLINE), u64::from(CUTLINE), "the ops before the cutline op are pruned");
    assert_eq!(seqs(&author, &author, topic), vec![CUTLINE, CUTLINE + 1]);
  }
  let device = relayed_with(&url, Some(&author), |builder| builder.log_start(|_, _| true));
  assert!(arrives(&device, topic, log[CUTLINE as usize + 1].hash), "the author's last op arrives by sync and is processed");
  seqs(&device, &author, topic)
}

#[test]
fn an_author_pruned_to_its_cutline_op_syncs_its_log_from_there_to_a_device_whose_node_vouches_for_the_start() {
  let cases = [
    ("unpruned: the whole log", Sync { pruned: false, holds: &[0, 1, 2, 3] }),
    ("pruned: the log from its cutline op", Sync { pruned: true, holds: &[CUTLINE, CUTLINE + 1] }),
  ];
  for (name, case) in &cases {
    assert_eq!(synced(case), case.holds, "{name}");
  }
}
