# A person can revoke a lost device

Status: backlog

## Idea

A device that is lost or stolen is revoked from its identity: recorded in the identity's list, so everyone who follows the list stops accepting its ops, and removed from the space of every channel its identity belongs to in p2panda, which rotates each one's secrets, by the identity's own devices and by a manager's device in each shared channel, as they add devices now ([docs/sync.md](../../docs/sync.md#which-devices-hold-which-channels)).

## To decide

- The call, and the fact it writes in the identity's list.
- What happens to the revoked device's ops above the point of revocation, by analogy with a member's removal cutoff.
- Two devices that revoke each other concurrently are both removed by p2panda, and nothing keeps a last manager. Whether a paper key or a hardware key must authorize device changes (see the [security review](security-review.md)).

## Related

- [A manager can remove a member, and a member can leave or delete a channel](remove-member.md)
