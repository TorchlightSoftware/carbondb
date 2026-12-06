# An op dated before its author's previous op is refused

Status: backlog

## Why

An op's time is its author's word, and it decides the op's place in the channel's shared order ([architecture.md](../../docs/architecture.md#the-shared-order)). Receiving an op today checks its hash, that its device is its p2panda author, and that its identity lists the device (`crates/core/src/nodes/receive.rs`); admitting it checks only that its time is not too far ahead (`crates/core/src/ops/clock.rs`). Nothing checks a time against the author's earlier ops, so a modified device can date an op back, within the window of [old ops](old-ops.md), to move ahead of another member's op. Holochain checks each action's time against its author's previous action ([holochain.md](../../docs/holochain.md#time-and-trust)).

## Idea

Refuse an op whose time is earlier than its device's previous op in the same channel, on every replica alike.

- **Judged from the log alone.** Each op log row keeps its p2panda seq, and p2panda delivers a device's log in seq order, so the op before it from the same device is already in every replica's log when it arrives. Every replica gives the same verdict, whatever order other devices' ops arrived in.
- **Only modified devices fail it.** A device's hybrid clock only moves forward, past every time it has received, so an honest device never stamps an op earlier than its previous one.
- **Refused like any op that fails a check:** kept as evidence, as receiving keeps a message whose hash or author fails.

It does not stop a device's first op after a quiet spell from being dated back past other members' recent ops; that stays bounded by the window.

## To decide

- Whether the check runs when a message is received, beside the hash and author checks, or when the op applies, beside cutoffs.
