# Horizons: pruning a channel's history by quorum

Status: agreed — the horizons are built, snapshots and p2panda's own store included ([architecture.md](../docs/architecture.md#horizons), [services.md](../docs/services.md#horizons)); the two items below are not

Horizons let a channel's devices agree, by a majority of its recent writers, on a line behind which every replica refuses the same late ops and every device may prune its history. The design, and why, is in [old ops](backlog/old-ops.md#one-horizon); how it is built, in [architecture.md](../docs/architecture.md#horizons).

## Open

1. **Telling the managers when no horizon can be minted,** naming the devices that must come online or be excluded.
2. **An always-on initiator the policy names,** which any device takes over from once it has been silent for a grace period.

## Later

- **Caveats of the horizons as built:** split votes, horizons that stop holding after a prune, managers who never wrote, and the gossip limit ([horizon caveats](backlog/horizon-caveats.md)).
- **Holding each op once.** Backing p2panda's store with the channel's op log, which first needs p2panda's node to take a store other than its own ([old ops](backlog/old-ops.md#to-decide)).
- **Standard rebase methods** apps may use for refused ops ([rejected after merge](backlog/rejected-after-merge.md)).
