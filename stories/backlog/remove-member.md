# A removal should cascade to teams, and a manager should be able to delete a channel or a service

Status: backlog

Removing a member, leaving and revoking a device are built ([internals.md](../../docs/internals.md#revocations-and-access)); this story extends them.

## To decide

- **Cascades.** A channel's refs store `cascade` (`remove`, `delete`), which a removal should act on. Removing someone from a company should remove them from its teams: each team removal is a separate op with its own revocation, and the remover needs manage in every team, so a cascade is not atomic. What happens if a company-wide removal reaches only some teams?
- **Deleting a channel:** what it does on each device, given that p2panda has no per-space delete; and whether a channel dissolves when all its members leave.
- **Removing a service from a channel, and deleting a service:** what becomes of its store and of the ops addressed to it in the channel's log.

## Testing

A removal carries a revocation, and every replica denies the removed member's ops past it. Every delivery order converging is tested on one machine (`crates/core/src/tests/access.rs`), and our p2panda fork hands a removed member's messages on to the application rather than dropping them (`independent_application_messages`, `crates/core/src/nodes/mod.rs`). What is left is the same on real nodes:

- With three nodes, a message and its author's removal are delivered in both orders, and every replica ends with the same ops and the same state.
- Ops at or below the revocation reach every replica, even one that has already processed the p2panda removal.
