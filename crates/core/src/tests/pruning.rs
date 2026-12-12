//! What CarbonDB relies on p2panda's logs for when a horizon prunes them:
//! each device prunes its p2panda store to just before each author's cutline
//! op, and a device catching up from a snapshot inserts the cutline ops into
//! its own, so the ops after them are taken without a prune flag. p2panda
//! takes an op only when its store holds the one before it in the author's
//! log, or the op carries a prune flag, which CarbonDB does not set.

use std::time::Duration;

use p2panda::operation::{Extensions, LogId, Operation};
use p2panda::streams::{StreamEvent, StreamPublisher, StreamSubscription};
use p2panda::{Hash, Node, Topic};
use p2panda_core::{OperationError, SeqNum};
use p2panda_store::logs::LogStore;
use p2panda_store::operations::OperationStore;
use p2panda_store::{SqliteStore, Transaction};
use p2panda_stream::ingest::{IngestError, IngestResult, OooBuffer, ingest_operation};
use tokio_stream::StreamExt;

use crate::nodes::runtime;
use crate::testing::{relay, relayed};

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

// Insert a cutline op into a node's store, as a device catching up from a
// snapshot does: its history is behind the horizon, so its backlink goes unchecked.
fn insert_cutline(node: &Node, topic: Topic, cutline: &Operation) {
  let log = LogId::from_topic(topic);
  let inserted = runtime().block_on(ingest_operation(&node.store(), None::<&OooBuffer<LogId, Extensions>>, cutline, &log, &topic, true));
  assert_eq!(inserted, Ok(IngestResult::Inserted));
}

// Whether a node's store takes an op as one received from a peer, without a prune flag.
fn received(node: &Node, topic: Topic, op: &Operation) -> Result<IngestResult<Extensions>, IngestError> {
  let log = LogId::from_topic(topic);
  runtime().block_on(ingest_operation(&node.store(), None::<&OooBuffer<LogId, Extensions>>, op, &log, &topic, false))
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
fn a_store_takes_the_op_after_a_cutline_op_inserted_without_its_history_and_refuses_it_without_the_cutline_op() {
  let (_relay, url) = relay();
  let topic = Topic::random();
  let author = relayed(&url, None);
  let (log, _joined) = published(&author, topic, &[0, 1, 2, 3]);
  let after = &log[CUTLINE as usize + 1];

  let bare = relayed(&url, None);
  assert_eq!(received(&bare, topic, after), Err(IngestError::InvalidOperation(OperationError::BacklinkMissing)), "holding nothing of the log, the op after the cutline is refused");
  assert_eq!(seqs(&bare, &author, topic), Vec::<SeqNum>::new());

  let caught_up = relayed(&url, None);
  insert_cutline(&caught_up, topic, &log[CUTLINE as usize]);
  assert_eq!(received(&caught_up, topic, after), Ok(IngestResult::Inserted), "holding the cutline op alone, the op after it is taken");
  assert_eq!(seqs(&caught_up, &author, topic), vec![CUTLINE, CUTLINE + 1]);
}

// How a device comes to an author's log: whether the author pruned it to
// just before its cutline op, whether the device holds the cutline op, and
// the seqs of the log the device holds once the author's last op has synced.
struct Sync {
  pruned: bool,
  holding_cutline: bool,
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
  let device = relayed(&url, Some(&author));
  if case.holding_cutline {
    insert_cutline(&device, topic, &log[CUTLINE as usize]);
  }
  assert!(arrives(&device, topic, log[CUTLINE as usize + 1].hash), "the author's last op arrives by sync and is processed");
  seqs(&device, &author, topic)
}

#[test]
fn an_author_pruned_to_its_cutline_op_syncs_the_ops_after_it_to_a_device_holding_only_the_cutline_op() {
  let cases = [
    ("unpruned, to a device holding nothing", Sync { pruned: false, holding_cutline: false, holds: &[0, 1, 2, 3] }),
    ("pruned, to a device holding the cutline op", Sync { pruned: true, holding_cutline: true, holds: &[CUTLINE, CUTLINE + 1] }),
  ];
  for (name, case) in &cases {
    assert_eq!(synced(case), case.holds, "{name}");
  }
}
