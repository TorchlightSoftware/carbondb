# A manager should be able to remove a member and revert their recent changes

Status: draft — slated for 1.0

## Why

In a small group with some trust, the answer to a member who starts trashing the shared board is to remove them and undo the damage. Removal today stops what comes next: a revocation records, for each of the member's devices, the last op the remover held, and every replica denies their ops past it (`403 DENIED`), along with what depended on them ([internals.md](../docs/internals.md#revocations-and-access)). Their ops before that position stay applied.

## Idea

A removal that reverts names an earlier position for each of the member's devices: the point from which their ops are denied. The access rule already does the rest: it denies every op past a device's revocation, takes up again the ops whose outcome that contradicts, and every op that depended on a denied one runs again and fails where its rules no longer hold, the same on every replica.

- **Reverting reaches back to the last horizon.** Outcomes behind a horizon are final ([guarantees.md](../docs/guarantees.md#horizons-and-pruning)), so the member's older changes stay; a manager undoes those with new ops, as any write.
- **A manager picks the point by time,** such as "everything since Tuesday", and the removal records it as each device's seq at that time, since a removal is a position in the log, never a time.

## To decide

- How a manager chooses the point: by time, by the member's last op the manager trusts, or everything in the window.
- Whether a revert is part of `DELETE [channel]/members/:identity` or a call of its own, and who may make it: any manager, or more than one.
- What two managers reverting each other does, beside the existing rule that the later of two crossing removals wins.
- How an app shows the person what a revert undid, through `[@error]` ([rejected after merge](rejected-after-merge.md)).

## Testing

- A member's ops since the chosen point are denied on every replica, in every delivery order, and the ops of others that depended on them fail; the replay's convergence check holds ([scenario replay](scenario-replay.md)).
- A revert reaching behind the last horizon leaves the ops behind it applied.
