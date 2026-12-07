# p2panda PR: stop the gossip receiver when its event stream ends

A ready-to-file issue and pull request for p2panda: p2panda-net's gossip receiver actor keeps polling iroh-gossip's event stream after it has ended. On p2panda main (iroh-gossip 0.103) that is a busy loop; on 0.8.1 (iroh-gossip 0.102) it was a panic. The fix stops the actor when the stream ends; a new test fails without it.

- Base: p2panda `main` at `5c49a742e348af76040cb8ba7e7568a7d3f0d919` (2026-11-30), after the 0.8.2 release.
- Change: [`gossip-receiver-stop.patch`](gossip-receiver-stop.patch), touching `p2panda-net/src/gossip/actors/receiver.rs` (fix and test) and `CHANGELOG.md`.
- Reproduction with whole nodes: [`repro/ended_topics.rs`](repro/ended_topics.rs), evidence only, not part of the PR.
- Fork branch: `gossip-receiver-stop` of TorchlightSoftware/p2panda, local only, not pushed.
- Nothing has been posted to GitHub.

## To file it

1. Open the issue below on p2panda/p2panda.
2. In a fork of p2panda at the base commit (or rebased onto current `main`): `git apply gossip-receiver-stop.patch`, commit, push, and open the PR below.
3. Replace both `#PR` placeholders in the `CHANGELOG.md` line with the PR's number, and `#ISSUE` in the PR text with the issue's.

## Issue

**Title:** Gossip receiver actor keeps polling its event stream after it ended

**Body:**

In `p2panda-net/src/gossip/actors/receiver.rs`, `ToGossipReceiver::WaitForEvent` handles `Some(Ok(event))` and `Some(Err(_))`, but when `receiver.next().await` returns `None` it falls through and casts `WaitForEvent` to itself again, so the actor polls the ended stream once more, and again after that.

What that does depends on the iroh-gossip version:

- With iroh-gossip 0.103 (p2panda 0.8.2 and `main`), `GossipReceiver` wraps an mpsc receiver that answers `None` on every poll once closed, so the actor loops without pause: one core at 100% for as long as the actor lives.
- With iroh-gossip 0.102 (p2panda 0.8.1), the stream was an unfused `unfold`, so the second poll panicked: `` `Unfold` must not be polled after it returned `Poll::Ready(None)` `` (futures-lite stream.rs). ractor contained it, failing the actor. We saw it about once in 20 runs while dropping nodes still subscribed to topics.

It only bites while the receiver outlives its stream. In the flows we tried on `main`, closing a space a peer shares and dropping a node, the receiver is stopped soon after, and we measured no lasting load. So it is latent rather than something we can point to in a running app, but any path where iroh-gossip ends a topic before the session stops its receiver will spin.

The fix is to stop the actor when the stream ends, as `GossipListener` already does when its channel closes. Happy to open a PR with the fix and a test that reproduces it deterministically.

## Pull request

**Title:** Stop gossip receiver actor when its event stream ends

**Body:**

When iroh-gossip's event stream for a topic ended, `GossipReceiver` cast `WaitForEvent` to itself again and polled the ended stream in a loop: a busy loop with iroh-gossip 0.103, a panic with 0.102's unfused stream. It now stops itself when the stream ends, as `GossipListener` does when its channel closes, and as #1598 does for sync actors on completion.

The new test `gossip::actors::receiver::tests::stops_when_the_gossip_event_stream_ends` joins two iroh gossip instances on one topic, gives one side's receiver to a `GossipReceiver` supervised by a stand-in session actor, shuts that side's iroh gossip down, and asserts the receiver terminates. Without the fix the receiver never stops: the test times out after 10s, with one core busy throughout.

Closes #ISSUE

## 📋 Checklist

- [x] Add tests that cover your changes
- [x] Add this PR to the _Unreleased_ section in `CHANGELOG.md`
- [x] Link this PR to any issues it closes
- [x] New files contain a SPDX license header (no new files)

## Evidence

Run in a copy of the base commit with `cargo test -p p2panda-net --all-features`, 2026-12-06:

| Check | Result |
|---|---|
| New test, without the fix | fails 3 runs of 3: times out waiting for the receiver to stop; 10.09s wall, 10.10s user CPU |
| New test, with the fix | passes 5 runs of 5; 0.09s wall, 0.16s user CPU |
| p2panda-net's whole suite, with the fix | passes (55 passed, 1 ignored, plus integration and doc tests) |
| `cargo fmt -- --check` | clean |
| `cargo clippy -p p2panda-net --all-features -- -D warnings --no-deps` (as CI runs it) | clean |

On 2026-11-18, against `b290910` with iroh-gossip 0.102, the same test failed every time without the fix with the receiver failed by the `Unfold` panic, and passed with it.

### With whole nodes

[`repro/ended_topics.rs`](repro/ended_topics.rs): panda and penguin share a space through a relay on localhost; then penguin closes the space, or penguin is dropped; the process's CPU time is measured over the two seconds before and after. Two runs each, 2026-12-07, alternating builds, each in its own target directory:

| Flow | main | main with the fix |
|---|---|---|
| Penguin closes the space | 22–31% of a core before, 6–13% after | 25–37% before, 0–21% after |
| Penguin is dropped | 22–35% before, 3–4% after | 22–35% before, 3% after |

Neither flow leaves a receiver spinning on main, so the defect stays latent there; the numbers before are the nodes' own background work in a debug build. (The single runs recorded on 2026-12-06 shared one target directory between the two trees, which can make cargo reuse one tree's binary for the other; these replace them.)

## The working tree

Copies of the base commit live outside the repository. To rebuild one: download `https://codeload.github.com/p2panda/p2panda/tar.gz/5c49a742e348af76040cb8ba7e7568a7d3f0d919`, extract it, and `git apply gossip-receiver-stop.patch` inside it; build each copy with a `CARGO_TARGET_DIR` of its own: cargo gives a path crate the same artifact hash wherever its workspace sits, so copies sharing one can run each other's binaries. To run the reproduction, copy `repro/ended_topics.rs` into `p2panda/tests/`, add `iroh-relay = { version = "1.5.0", features = ["server"] }` to `p2panda/Cargo.toml`'s dev-dependencies, and run `cargo test -p p2panda --test ended_topics -- --nocapture --test-threads 1`.
