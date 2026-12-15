# Horizons should stay sound in every channel

Status: backlog

Each section below names a state the [horizons](../../docs/internals.md#horizons) should reach: when the case arises, what it costs, the approaches to discuss, and how a test would show it reached.

## Managers should hear when a voting round stalls

- **When:** a majority of the electorate never comes back. Devices that start writing again never join the electorate, since no horizon records their heads.
- **Cost:** history grows without bound until two thirds of the managers sign an exclusion; they should learn when to sign one, and which devices to exclude.
- **Idea:** tell the managers, naming the devices that must come online or be excluded.
- **Test:** an electorate whose majority goes offline produces a notice naming those devices.

## A channel should be able to name an always-on device to start voting rounds

- **What:** with no initiator named, devices start in an order drawn from the last horizon, each waiting its turn.
- **Idea:** the horizon policy names an always-on device as the initiator, and any device takes over from it once it has been silent for a grace period.
- **Test:** with the named initiator online, every horizon is proposed by it; with it silent past the grace period, another device mints the next one.

## Every vote should reach a decision

- **When:** two initiators propose at once, each gets endorsements, and nobody can break the tie. The easiest case is an electorate of two in which each device endorsed its own proposal; another is an even split with the remaining voters offline.
- **Why:** a promise is irrevocable (agreed: endorsing two proposals is double signing). Paxos avoids stalls only because a voter may accept a later ballot, and CarbonDB's rounds have no ballots.
- **Cost:** no horizon is minted after that predecessor until the managers exclude a device; history grows meanwhile.
- **How often:** rare, since devices propose in turn order and one that hears an initiator joins it.
- **Approaches:** ballots in the round, letting a voter endorse a later ballot's proposal only when no majority could have formed for the earlier one, with the double-signing rule changed to match; or an initiator that waits until it has heard from every voter before endorsing its own proposal; or leave it to exclusions plus the stall notice.
- **Test:** a scripted round with two initiators racing in an electorate of two, which ends in one minted horizon.

## A horizon should hold after devices prune behind it

- **When:** an exclusion, or a policy change, placed before a horizon in the shared order arrives after the horizon was decided and a device pruned behind it. `[channel]` reads both as they stood at the horizon's place, so running the horizon op again can fail.
- **Cost:** that device stops the channel (503) until it starts again from a snapshot, a transfer of every replicated store.
- **Approaches:** read exclusions and the vote settings from the chain alone, fixed when the predecessor was decided, so nothing placed late can change a decided horizon; or refuse exclusion and policy ops placed before the last horizon, like any other late op.
- **Test:** scripted delivery orders in which the exclusion or policy change arrives after the horizon, each ending in the same chain and no stopped channel.

## A partitioned majority's horizon should be weighed against the managers'

- **When:** managers exclude devices that block a horizon, but those devices were partitioned rather than gone, and mint a horizon of their own from the same predecessor.
- **Cost:** a horizon whose electorate still holds an excluded device stops holding, so the returning majority's devices that pruned behind it stop the channel (503) until they start again from a snapshot.
- **Idea:** a channel setting choosing the other winner, `majority wins`: the horizon a majority of the predecessor's electorate minted beats the managers' one, so a partitioned majority that comes back keeps its history and the managers' side starts again from a snapshot instead.
- **To decide:** which channels want it, since every horizon minted after an exclusion becomes provisional while the excluded devices may still return with one of their own; and whether the managers' trust model still holds when writers can overrule an exclusion.

## Every manager should be able to sign an exclusion

- **When:** a manager's devices have written nothing in the channel, so no horizon's heads show them, and an exclusion's signer is found through the heads.
- **Cost:** two thirds of the managers may be out of reach, so a stalled channel stays stalled.
- **Approaches:** have each proposal list the managers' devices too (from their lists, as membership already does); or take a signer's identity from the device's own ops.
- **Test:** a manager whose devices never wrote helps sign an exclusion that holds.

## The gossip limit should fit each channel

- **What:** every node gossips messages up to 256 KiB, and p2panda expects every node of a network to use the same limit. A proposal and its endorsements grow by roughly 400 bytes a voter, so a few hundred voters fit.
- **Approaches:** gather endorsements in parts, or send them over a connection of CarbonDB's own, if channels grow past that.
- **Test:** a proposal sized for the largest electorate a channel allows fits in one message.
