# p2panda PR: check in with known nodes on a new topic

**Ready to file.** Measured 2026-12-07 on p2panda `main` at `5c49a742e348af76040cb8ba7e7568a7d3f0d919` (0.8.2 plus two commits), each build in its own target directory: with a bootstrap node that holds neither space, a node waits 1–4s on main for a second space it shares with a peer it already syncs with, and about 0.45s with the change. CarbonDB builds against the change (root `Cargo.toml`, `[patch.crates-io]`) until p2panda releases it.

- Base: p2panda `main` at `5c49a742e348af76040cb8ba7e7568a7d3f0d919` (2026-11-30).
- Change: [`discovery-check-in.patch`](discovery-check-in.patch), the same as branch `discovery-check-in` of TorchlightSoftware/p2panda (pushed 2026-12-07, no PR opened): when a node's own topics grow, its discovery manager runs a session at once with every reachable, non-stale node in its address book, besides restarting the walkers as it does today. Touches `p2panda-net/src/discovery/actors/manager.rs`, `p2panda-net/src/discovery/tests.rs` and `CHANGELOG.md`.
- Reproduction: [`repro/second_space.rs`](repro/second_space.rs), a test for the `p2panda` crate's `tests/`, evidence only, not part of the PR.
- Nothing has been posted to GitHub besides the branch.

## Evidence

Run 2026-12-07 on the base commit and on the branch, alternating builds run by run:

| Check | main | main with the change |
|---|---|---|
| Unit test `discovery::tests::subscribing_to_a_topic_checks_in_with_known_nodes` (added by the change) | fails: Bob never learns Alice shares the topic, times out after 5s | passes in 0.17s |
| Reproduction, second space, with a bootstrap node | 0.38–4.12s, over 1s in 10 runs of 12 | 0.43–0.54s, 12 runs of 12 |
| Reproduction, first space, with a bootstrap node | 2.9–6.0s | 0.37–0.43s |
| Reproduction, second space, two nodes only | 0.37–0.51s | 0.35–0.48s |

Without a bootstrap node the first space takes 3–9s on both: the new node is not reachable through the relay for about 3s after it starts, which is iroh's, not discovery's.

In the application that motivated it, two devices and a bootstrap node behind a relay on localhost, a trace on 0.8.2 shows the same steps (below): the new device subscribes to a space at 47.272s, both its walkers visit the bootstrap node (47.283s, 47.287s) and learn nothing, and the session that finds the peer comes at 48.945s; the space's message arrives 4.7s after it was published. With the change, 0.29s.

An earlier measurement (2026-12-06) found no difference between main and the change. It was wrong: the copies of the source tree shared one `CARGO_TARGET_DIR`, cargo gives a path crate the same artifact hash wherever its workspace sits, and source files older than the last build count as fresh, so the "main" runs reused a binary built from the change. Each tree below gets its own target directory.

## Issue

**Title:** Subscribing to a topic waits for a random walk to reach peers already known

**Body:**

A node that already syncs a space with a peer, and then subscribes to a second space the peer also holds, waits for a discovery walker to happen upon that peer again before the second space syncs. With a bootstrap node that holds neither space, that's usually 1–4s, though the node knows where the peer is and is talking to it already.

Reproduction (test below, relay on localhost, mDNS off; panda holds two spaces with penguin a member of both; penguin syncs the first, the nodes run 3s more, then penguin subscribes to the second): on `main` (5c49a74), with a third node both use as a bootstrap, the second space's message reaches penguin after 0.38–4.12s, over 1s in 10 runs of 12; without the bootstrap node, 0.37–0.51s.

Why, from logs of each walker's steps and from the code:

1. **A reset walk starts at a bootstrap node.** Subscribing to a topic resets the walkers (`ResetWalkers`, from the topic watcher in `p2panda-net/src/discovery/actors/manager.rs`), and a reset walk asks for a random bootstrap node first (`p2panda-discovery/src/random_walk.rs`, `next_node` and `random_bootstrap_node`). A bootstrap node holding neither space returns no topic in common and nothing new, so each walker backs off a random 1–5s (`discovery/backoff.rs`) before its next step reaches the peer.
2. **A reset is missed unless a walker is waiting in its backoff.** `ResetWalkers` calls `Notify::notify_waiters`, which wakes only walkers parked on their backoff in `walker.rs`; a walker in its 2s sleep after finding no node (`NO_RESULTS_DELAY`), or waiting on a session, keeps its old schedule.

A fix we tried: when a node's own topics grow, its discovery manager also runs a session at once with every reachable, non-stale node in its address book, outside the walk. With it the second space syncs in 0.43–0.54s with the bootstrap node (12 runs of 12), and the first space in about 0.4s instead of 3–6s. It contacts every known node, which in a large address book is many sessions at once; limiting it to nodes already known to share a topic would cover this case too. Happy to open a PR with it and a unit test that fails without it, or to work on fixing the reset itself if you'd rather.

## Pull request

**Title:** Check in with known nodes when subscribing to a new topic

**Body:**

When a node's topics grow, the discovery manager now runs a session at once with every reachable, non-stale node in its address book. These sessions don't trigger any new walks.

Before, we were waiting for discovery even if one or more nodes was already in our address book. This would often introduce 1-4 seconds of unnecessary latency per new topic.

The new test `discovery::tests::subscribing_to_a_topic_checks_in_with_known_nodes` gives two nodes each other's addresses and no random walkers, so only a check-in can start a discovery session: without the change Bob never learns Alice shares the topic (it times out after 5s); with it, both learn within about 0.17s.

Closes #ISSUE

## 📋 Checklist

- [x] Add tests that cover your changes
- [x] Add this PR to the _Unreleased_ section in `CHANGELOG.md`
- [x] Link this PR to any issues it closes
- [x] New files contain a SPDX license header (no new files)

## To file it

1. Open the issue above, attaching `repro/second_space.rs`.
2. If maintainers want the PR, open it from `discovery-check-in`; replace `#PR` in its `CHANGELOG.md` line with the PR's number and `#ISSUE` in the PR text with the issue's.
3. `cargo fmt -- --check` and CI's `cargo clippy -p p2panda-net --all-features -- -D warnings --no-deps` were clean on 2026-12-06; the code has not changed since.

## The working tree

Copies of a commit live outside the repository. To rebuild one: `git archive <branch>` from a clone of the fork (or download `https://codeload.github.com/p2panda/p2panda/tar.gz/<commit>`) and extract it; give **each copy its own** `CARGO_TARGET_DIR` (see above). To run the reproduction, copy `repro/second_space.rs` into `p2panda/tests/`, add `iroh-relay = { version = "1.5.0", features = ["server"] }` to `p2panda/Cargo.toml`'s dev-dependencies, and run `cargo test -p p2panda --test second_space -- --nocapture --test-threads 1`.
