# A removal cascades to teams, and a manager can delete a channel

Status: backlog

Removing a member, leaving and revoking a device are built ([docs/architecture.md](../../docs/architecture.md#removing-a-member-leaving-and-revoking-a-device)). What remains:

## To decide

- Removing someone from a company removes them from its teams, through `cascade`. Each team removal is a separate op with its own revocation, and the remover needs manage in every team, so a cascade is not atomic. What happens if a company-wide removal reaches only some teams?
- What deleting a channel does, on each device, given that p2panda has no per-space delete.

## Related

- [Replicas are proven to hold the same ops when a member is removed](verify-replica-op-sets.md)
