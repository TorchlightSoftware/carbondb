# p2panda should let a device write through a group it belongs to

Status: backlog

## Idea

p2panda's high-level `Space` API checks the calling device against a space's direct members before it publishes, adds, removes, promotes or demotes (p2panda 0.8.3, `p2panda/src/spaces/space.rs`). A device whose access comes only through a group it belongs to is refused before anything is sent, though receivers accept access held through a group.

p2panda's intended shape is an identity as a group of its devices: a channel adds the group once, and the identity adds its own new devices to its group, with no manager of the channel involved. Because write through a group is refused, CarbonDB adds each device to each channel's p2panda space directly: a device of a manager of the channel, whenever it is online, adds the devices each member's list names ([docs/sync.md](../../docs/sync.md#which-devices-hold-which-channels)). So a member's new device joins a shared channel only once a manager's device is online, and a manager's device must follow every member's list.

Our use case, to describe to p2panda with this working example: device membership is decided by the identity, not by the channels it belongs to. An identity's list, which it publishes on a stream of its own, says which devices act for it ([docs/services.md](../../docs/services.md#list)); a channel's members are identities, and its managers are identities too. Groups, with an identity as a group of its devices and a channel's members and managers as groups of identities, would let each identity change its own devices with no manager of any channel online.

Once group write works:

- A member's new device joins their channels with no manager online: the member adds the device to their own group.
- Welcoming an identity into a channel adds its group once, rather than each device its list names.

CarbonDB adds devices directly, behind its identity-level API, so it is free to adopt this when p2panda offers it.

## To decide

- Whether to ask p2panda to accept group-held access in the high-level API, or keep direct device membership.
- What to share upstream about the assignment policy and its device and service tags.
