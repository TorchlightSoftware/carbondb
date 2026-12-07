# p2panda issue and PR: duplicated sync sessions, and operations lost when they arrive out of order

A ready-to-file issue naming two defects, and a PR fixing the first. p2panda-net starts one sync session per topic the node holds, instead of one, with each new neighbour; concurrent sessions can deliver a log's operations out of order, and the node's ingest then rejects and discards the later one, which no session fetches again. In an application with three nodes this stalled a space about 1 run in 5.

- Base: p2panda `main` at `5c49a742e348af76040cb8ba7e7568a7d3f0d919` (2026-11-30).
- Change: [`sync-session-duplicates.patch`](sync-session-duplicates.patch), the same as branch `sync-session-duplicates` of the fork (`spikes/p2panda-fork`, local only, not pushed): each membership task acts only on its own gossip overlay's events, and the map they shared is removed. Touches `p2panda-net/src/sync/actors/manager.rs`, `p2panda-net/src/sync/actors/mod.rs` (a test-only re-export), `p2panda-net/src/sync/tests.rs` and `CHANGELOG.md`.
- Nothing has been posted to GitHub.

## Evidence

Run 2026-12-07 in the fork, with its own `CARGO_TARGET_DIR`:

| Check | Result |
|---|---|
| New test `sync::tests::one_session_per_node_and_topic`, on main | fails: Alice runs 6 sessions with Bob over one topic (3 topics × 2 directions) |
| The same test, with the fix | passes 5 runs of 5: 2 sessions (one each direction) |
| p2panda-net's whole suite, with the fix | passes (55 passed, 1 ignored, plus integration and doc tests) |
| `cargo fmt -- --check` | clean |
| `cargo clippy -p p2panda-net --all-features -- -D warnings --no-deps` (as CI runs it) | clean |

Whether the fix alone ends the stall in the application that found it is not yet measured: that needs CarbonDB built against a branch carrying both this fix and the discovery check-in.

## Issue

**Title:** Sync sessions are duplicated per topic, and operations they deliver out of order are lost

**Body:**

We're seeing two related defects in p2panda-net on 0.8.2 and `main` (5c49a74). We can fix either or both; how would you like to proceed?

**1. A node starts one sync session per topic it holds, instead of one, with each new neighbour.** `SyncManagerState::spawn_membership_task` spawns a task per sync topic, and each task receives every gossip overlay's events (`self.gossip.events()`). Each looks the event's topic up in `gossip_topics`, a map shared by all of them, so every task forwards every overlay's `Joined` and `NeighbourUp` events, not only its own. A node holding N topics therefore sends N `InitiateSync` messages for each topic and neighbour, and `TopicManager` starts a session for each (its `Initiate` arm doesn't check for a running session, unlike `Retry`). With three topics, two nodes run six sessions over one topic instead of two.

**2. Operations that then arrive out of order are lost.** Concurrent sessions over one topic can deliver an author's log out of order. The node runs ingest without its out-of-order buffer (`p2panda-stream/src/ingest/processor.rs`, `ingest_operation(&self.store, None, ...)`), so the later operation is rejected with `expected backlink but none was given`, the pipeline logs the failure and discards it, and once its predecessor arrives no live session fetches it again. The space stays incomplete until a later session happens to sync that log. This is next to #1523 (failures in post-pipeline re-ordering) but happens earlier, at ingest.

In our application, three nodes sharing a new space, this stalls the space past 60s in about 1 run in 5.

We have a fix for 1 with a test that fails without it: each membership task ignores events for other overlays, and the shared map goes. It would make 2 much rarer but not impossible, since a pair of nodes still runs a session in each direction. For 2, using the `OooBuffer` in the node's ingest, or fetching again an operation rejected this way, would close it.

## Pull request

**Title:** Start one sync session per node and topic

**Body:**

Each sync topic's membership task now only acts on its own gossip overlay's events, so a node that joins one topic's overlay starts one sync session for that topic.

Before, every membership task received every overlay's events and looked their topic up in a map shared by all tasks, so each forwarded them too: a node holding N topics started N sessions with a new neighbour for each topic. Concurrent sessions can deliver a log's operations out of order, which ingest then rejects.

The new test `sync::tests::one_session_per_node_and_topic` gives two nodes three topics in common and counts the sessions one runs with the other over the first: six without the fix (three topics, two directions), two with it.

Part of #ISSUE

## 📋 Checklist

- [x] Add tests that cover your changes
- [x] Add this PR to the _Unreleased_ section in `CHANGELOG.md`
- [x] Link this PR to any issues it closes
- [x] New files contain a SPDX license header (no new files)

## To file it

1. Open the issue above.
2. Push `sync-session-duplicates` from `spikes/p2panda-fork` and open the PR from it; replace `#PR` in its `CHANGELOG.md` line with the PR's number and `#ISSUE` in the PR text with the issue's.
