# A company should be able to allow or prevent adding a member to its team

Status: backlog

## Idea

Adding someone to a child channel does not add them to its parent. A parent may still want a say, for example a company that allows only its employees or approved consultants into its teams. Those rules would come from RBAC in the parent, such as an app's role service, which CarbonDB does not know about.

## To decide

- Where the parent's rules live, and what form they take.
- Who checks them when a member is added to the child. A handler cannot read another channel deterministically, so a child's replicas cannot consult the parent's state while applying an op.
- Whether the rule is enforced on every replica or only on the adding device.
- Whether a `manage` entry may name a channel, such as a company, standing for its managers, recorded in the child as the identities it expands to. Manage lists name identities only today.
- Whether `callsync` reads may reach into a sub-channel, whose members may not hold the parent. Today they stop at the channel's edge.
- Whether a channel can tell that a local service wrote an op, for a company that wants to ban unapproved local services. Peers see only a signed op from a member device, so today a channel can only apply its rules to the op itself.

## Related

- [A manager can move a channel to a different parent](reassign-space-parent.md)
