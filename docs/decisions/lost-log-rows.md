# Ops a log lost to a power loss

This is for anyone changing how a device recovers from a power loss, or tempted to make a store match its channel's log on start.

**The decision:** a store keeps the result of an op its channel's log lost to a power loss. Nothing on start compares the two. p2panda offers the op again, it is logged again, and its result is already at its place in the store, so nothing runs again.

## How a log loses an op its store holds

Logs and stores commit at `synchronous = NORMAL`, so a power loss may take each file's last commits, each file on its own ([internals.md](../internals.md#surviving-a-power-loss)). An op received is logged, then applied in its store, in separate files: the store's commit can survive while the log's is lost.

## Why the op always comes back

- **p2panda keeps every op it hands over.** Its store commits at SQLite's default, `FULL`, so a message it delivered survives the power loss.
- **p2panda counts a message as acknowledged only once the log holding it is on disk.** Acknowledgements wait for SQLite's WAL checkpoint of the log (`crate::nodes::receive`), and p2panda offers every message not acknowledged again when the device starts.
- **An acknowledgement never covers an earlier op the log lost.** p2panda's acknowledgement moves a cursor over each author's log, a high-water mark. An author's later messages wait behind any earlier one held, so they are logged in their order, and the checkpoint that lets a later one through puts every earlier one on disk with it.
- **This device's own ops commit at `FULL`** before their calls are answered (`Store::on_disk`), so the log never loses them.

## What was built, then removed

Recovery first forgot such ops on start: it compared every op hash a store held with its log's, and undid each one the log lacked, with every later op that touched the store's tables, as a rewind does, so they ran again once the op arrived. Switching that step off left the power-loss scenario replays converging with the replica online throughout (`crates/core/src/tests/scenarios.rs`): the op arrives again, and its kept result is the one it would have had. It cost a read of every op hash in the store and the log on every start, and a rewind for an op that needed none.

## What would change this

An op that is never offered again: one p2panda lost too, or pruned before this device logged it again. Neither happens while p2panda's store commits at `FULL` and acknowledgements wait for the log. If either guarantee changes, a store can hold a result no log here names, and the horizon check, which compares stores' cell hashes, is what would catch it.
