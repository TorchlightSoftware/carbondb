# An op dated before its author's previous op should be refused

Status: backlog

## Why

An op's time is its author's word, and it decides the op's place in the channel's shared order ([internals.md](../../docs/internals.md#the-shared-order)). Receiving an op today checks its hash, that its device is its p2panda author, and that its identity lists the device (`crates/core/src/nodes/receive.rs`); admitting it checks only that its time is not too far ahead (`crates/core/src/ops/clock.rs`). Nothing checks a time against the author's earlier ops, so a modified device can date an op back, within the horizon's window ([services.md](../../docs/services.md#horizons)), to move ahead of another member's op. Holochain checks each action's time against its author's previous action ([comparisons.md](../../docs/comparisons.md#holochain)).

## Idea

Refuse an op whose time is earlier than its device's previous op in the same channel, on every replica alike.

- **Judged from the log alone.** Each op log row keeps its p2panda seq, and p2panda delivers a device's log in seq order, so the op before it from the same device is already in every replica's log when it arrives. Every replica gives the same verdict, whatever order other devices' ops arrived in.
- **Only modified devices fail it.** A device's hybrid clock only moves forward, past every time it has received, so an honest device never stamps an op earlier than its previous one.
- **Kept as evidence, like any message that fails a check,** as receiving keeps a message whose hash or author fails.

It does not stop a device's first op after a quiet spell from being dated back past other members' recent ops; that stays bounded by the window.

## To decide

- Whether the check runs when a message is received, beside the hash and author checks, or when the op applies, beside access.
- Whether an author also gets a budget on how many old ops it may send, or how much rewinding they cause. A budget that refuses ops must be counted from the log alone, or replicas that saw ops arrive in different orders would refuse different ops and diverge; delaying an op is always safe, refusing is not. Today a member who abuses old ops is removed by a manager, and their ops past the revocation are denied on every replica.
