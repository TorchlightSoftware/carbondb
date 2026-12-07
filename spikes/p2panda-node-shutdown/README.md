# p2panda comment: an awaitable Node::shutdown (#1268)

A ready-to-post comment on [p2panda/p2panda#1268](https://github.com/p2panda/p2panda/issues/1268), which asks for an awaitable graceful shutdown of `p2panda::Node`. The issue is open with no replies (checked 2026-12-06). The comment adds a second use case, nodes stopped while the process keeps running, confirms the behaviour on current `main`, and offers a PR.

- Checked against: p2panda `main` at `5c49a742e348af76040cb8ba7e7568a7d3f0d919` (2026-11-30).
- Nothing has been posted to GitHub.

## To post it

1. Post the comment below on #1268.
2. If maintainers want the PR, agree its shape with them first: it reaches every actor the node owns, not only the endpoint.

## Comment

We hit this too, in a second shape: our application starts and stops nodes inside one long-running process, so the runtime outlives every node, and the endpoint still isn't closed.

On current `main` (5c49a74), with the Tokio runtime alive throughout, two nodes share a space, then one node is dropped: iroh logs `Endpoint dropped without calling Endpoint::close. Aborting ungracefully.` right away. The close in `IrohEndpoint::post_stop` is spawned and detached, so nothing awaits it even when the runtime has all the time it needs.

Where that matters for us:

- **Restarting a node in the same process.** A node is dropped (say, setup failed, or the user signs out) and a new one is spawned for the same identity and the same store. With no signal that the old node has let go of its endpoint, its actors and its store, the two can overlap: two nodes with one node id. #1641 shows what one store shared by two live nodes can do.
- **Tests.** Every test drops its nodes while the test runtime goes on; the ungraceful-close error appears in each one, and there's no way to tell a clean teardown from a stuck one.

An `async fn shutdown(self) -> Result<(), ShutdownError>` on `Node`, as proposed above, would cover both, if it stops the node's actors and awaits `Endpoint::close` before returning. We'd be glad to open a PR for it; since it touches every actor the node owns, we'd like to hear how you'd want it shaped first, for example whether `p2panda_net::Endpoint` should gain its own awaitable close that `Node::shutdown` builds on.

## Evidence

[`../p2panda-gossip-receiver-stop/repro/ended_topics.rs`](../p2panda-gossip-receiver-stop/repro/ended_topics.rs), `dropping_a_node_leaves_the_process_idle`, run on the base commit with `RUST_LOG=iroh=warn` on 2026-12-06: the error is logged once, when penguin is dropped, while the test's runtime keeps running. `p2panda/src/node.rs` on `main` has no `shutdown` or `close`.
