# Horizons hold up in the cases they do not yet cover

Status: backlog — known limits of the horizons as built ([architecture.md](../../docs/architecture.md#horizons), [horizons](../horizons.md)); none is planned

Each caveat below is a case where a channel's horizons stall, stop the channel, or lock someone out. Each one says when it happens, what it costs, the approaches to discuss, and how a test would show it fixed.

## A split vote can stall forever

- **When:** two initiators propose at once, each gets endorsements, and nobody can break the tie. The easiest case is an electorate of two in which each device endorsed its own proposal; another is an even split with the remaining voters offline.
- **Why:** a promise is irrevocable (agreed: endorsing two proposals is double signing). Paxos avoids stalls only because a voter may accept a later ballot, and CarbonDB's rounds have no ballots.
- **Cost:** no horizon is minted after that predecessor until the managers exclude a device; history grows meanwhile.
- **How often:** rare, since devices propose in turn order and one that hears an initiator joins it.
- **Approaches:** ballots in the round, letting a voter endorse a later ballot's proposal only when no majority could have formed for the earlier one, with the double-signing rule changed to match; or an initiator that waits until it has heard from every voter before endorsing its own proposal; or leave it to exclusions plus the stall notice.
- **Test:** a scripted round with two initiators racing in an electorate of two, which ends in one minted horizon.

## A horizon can stop holding after a device pruned behind it

- **When:** an exclusion, or a policy change, placed before a horizon in the shared order arrives after the horizon was decided and a device pruned behind it. `[channel]` reads both as they stood at the horizon's place, so running the horizon op again can fail.
- **Cost:** that device stops the channel (503) until it can start again from a snapshot, which is not built.
- **Approaches:** read exclusions and the vote settings from the chain alone, fixed when the predecessor was decided, so nothing placed late can change a decided horizon; or refuse exclusion and policy ops placed before the last horizon, like any other late op.
- **Test:** scripted delivery orders in which the exclusion or policy change arrives after the horizon, each ending in the same chain and no stopped channel.

## A manager who never wrote cannot sign an exclusion

- **When:** a manager's devices have written nothing in the channel, so no horizon's heads show them, and an exclusion's signer is found through the heads.
- **Cost:** two thirds of the managers may be out of reach, so a stalled channel stays stalled.
- **Approaches:** have each proposal list the managers' devices too (from their lists, as membership already does); or take a signer's identity from the device's own ops.
- **Test:** a manager whose devices never wrote helps sign an exclusion that holds.

## p2panda's store must not be pruned before snapshots

- **Why:** a device joining today catches up because p2panda still holds every op from the origin and the horizons refuse the same ops on it. Prune p2panda's store first, and a new device can neither replay from the origin nor load a snapshot.
- **What to do:** build snapshots before pruning p2panda's store ([horizons](../horizons.md)).
- **Test:** a device joins a channel whose peers have pruned both stores, and ends with the same tables and cell hashes.

## The gossip limit is a constant of the network

- **What:** every node gossips messages up to 256 KiB, and p2panda expects every node of a network to use the same limit. A proposal and its endorsements grow by roughly 400 bytes a voter, so a few hundred voters fit.
- **Approaches:** gather endorsements in parts, or send them over a connection of CarbonDB's own, if channels grow past that.
- **Test:** a proposal sized for the largest electorate a channel allows fits in one message.
