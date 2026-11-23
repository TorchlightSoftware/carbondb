# A device keeps syncing after a topic it left receives a message

Status: backlog

## Idea

In p2panda-net 0.8.1, a node's gossip manager stops for good when a message arrives on a topic it still has a session for but whose subscriptions have all dropped. In `src/gossip/actors/manager.rs` (about line 302), `ToGossipManager::ReceivedMessage` forwards the bytes with `from_gossip_tx.send(bytes)?`. A broadcast channel with no receivers returns an error, the `?` ends the actor, and the node's sync manager and every space it follows stop with it, with nothing logged. The node then neither sends nor receives ops on any channel until it restarts.

CarbonDB triggers it through pairing ([docs/sync.md](../../docs/sync.md#joining)). Each pairing uses an ephemeral topic that the asking and answering devices both subscribe to. When one side has its answer it drops its subscription (`nodes/pairing.rs`, `end_pairing` aborting the pairing's task), but the other side may still be asking or answering on that topic for one more round. That late message stops the first device's gossip and sync. Seen in `identities_join_channels_both_ways_and_a_members_new_device_follows_its_list` (`crates/core/src/tests/milestone.rs`), which fails about 1 run in 8. It is probably also what caused the earlier intermittent milestone failures, where a 60 s wait for a device to hold an op never finished, but that is not confirmed.

The fix upstream is one line: drop a message that has no subscriber instead of ending the actor.

## To decide

- Patch p2panda-net with a `[patch.crates-io]` fork carrying the one-line fix and offer it upstream, or work around it in CarbonDB by keeping each pairing topic subscribed until its node stops.
- Once fixed, rerun the networked milestone tests in a loop to confirm the intermittent failures are gone, including the older 60 s wait.
- A second cause may be at work. In one failing run, a device's p2panda ingest rejected another device's op with "expected backlink but none was given", because it arrived before the op before it in that log. Nothing retried it, so every later op in that log stayed out of reach. Whether this follows from the gossip failure, or happens on its own, is not known.
