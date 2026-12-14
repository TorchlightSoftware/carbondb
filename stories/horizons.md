# Horizons: pruning a channel's history by quorum

Status: agreed — built but for the open items below: the horizon op, its policy and refusal rule, the voting round and electorate, CarbonDB's own pruning and exclusions ([architecture.md](../docs/architecture.md#horizons), [services.md](../docs/services.md#horizons)). Next: catching up from a snapshot, once its transport is discussed and planned.

Horizons let a channel's devices agree, by a majority of its recent writers, on a line behind which every replica refuses the same late ops and every device may prune its history. The design, and why, is in [old ops](backlog/old-ops.md#one-horizon); how it is built, in [architecture.md](../docs/architecture.md#horizons).

## Open

1. **Pruning p2panda's store.** Behind a decided horizon each device prunes each device's log in its p2panda store to the cutline minus one (`prune_entries_tx`), keeping the cutline op. p2panda opens a node's store (`Node::store`) only with its `test_utils` feature, so this waits on our fork's `carbondb` branch opening it; CarbonDB's own prune runs without it.
2. **Catching up from a snapshot.** Before a device replaces its stores, its own ops a horizon refused go into `[@error]`. A serving peer builds a snapshot on request by undoing the changesets above the cutline into a temporary copy; the receiver checks each store against the endorsed hash, inserts the cutline ops into its p2panda store through p2panda's `ingest_operation`, its prune argument set so their backlinks go unchecked (a check on this device, not the op's prune flag), serves reads at once, and applies the ops after the horizon. A device that stopped a channel because a horizon it pruned behind no longer holds recovers this way. How the snapshot travels between devices is decided apart, and built in a commit of its own.
3. **Telling the managers when no horizon can be minted,** naming the devices that must come online or be excluded.
4. **An always-on initiator the policy names,** which any device takes over from once it has been silent for a grace period.

## Later

- **Caveats of the horizons as built:** split votes, horizons that stop holding after a prune, managers who never wrote, the order of p2panda pruning and snapshots, and the gossip limit ([horizon caveats](backlog/horizon-caveats.md)).

- **How a snapshot travels.** p2panda has no direct channel between devices; an iroh connection of CarbonDB's own, or something p2panda offers.
- **Holding each op once.** Backing p2panda's store with the channel's op log, which first needs p2panda's node to take a store other than its own ([old ops](backlog/old-ops.md#to-decide)).
- **Standard rebase methods** apps may use for refused ops ([rejected after merge](backlog/rejected-after-merge.md)).
