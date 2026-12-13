# Old ops are refused or re-run safely across versions and time

Status: backlog — horizons are agreed and planned in [horizons.md](../horizons.md); versions and reporting remain

## Idea

Two things make an old op dangerous to apply or re-run: the handler code has changed since it first ran, or its device has been offline so long that merging it would rewind too far.

### Handler versions

A rewind re-runs later ops with the handler code a replica has now. If that code changed since the ops first ran, a replica that rewinds gets different results from one that never did, and replicas drift.

CarbonDB's side of the contract stays simple:

- A device runs one version of each service at a time. It never keeps an old version around to apply old ops, or to re-run them in a rewind.
- Every op records the version it was written under: the hash of its package's bytes, and later the version the package declares.
- The handler receives that version and decides: it supports the op, migrating its input to the current shape when needed, or refuses it. The same holds for an offline op arriving late and for ops a rewind re-runs across an upgrade.
- A package declares its version in its `service.toml`, semver canonically. CarbonDB records it but does not trust it: a breaking change labelled as a patch shows up as ops the handler refuses, not through its label.
- Service code and schema only move forward. CarbonDB never reverts a schema to replay old ops under old code, since any gap in a service's migrations would turn into data loss.

Services may grow richer on their side, for example a package that ships several versions sharing a tree of call and model implementations. CarbonDB does not need to know.

For example, peers A, B and C run version 0.2.0 of a service, and C goes offline with ops it has not yet published. A upgrades to 0.2.1, whose schema renames a column, and writes an op; B upgrades and applies it. C comes back, upgrades, and applies A's op without trouble. A and B now receive C's ops, written under 0.2.0. Version 0.2.1 decides for each one whether to migrate its input to the new column or refuse it.

### Established practice

Handling old writes after a schema change is a solved problem in neighbouring fields, and services can follow the same patterns:

- **Upcasting.** Event-sourced systems keep old events exactly as they were and translate them into the current shape when they are read (Greg Young, *Versioning in an Event Sourced System*). A handler migrating an old op's input is the same move.
- **Lenses.** Ink & Switch's Cambria project translates data between schema versions with small two-way lenses, so local-first peers on different versions keep working together.
- **Expand, then contract** (also called parallel change). A breaking change is split in two: first add the new shape and keep the old one working, so writers on the previous version still succeed; remove the old shape only once no writer uses it. In a service, that is once no member still runs the old version.

One caution is particular to CarbonDB: an op is a call re-run through current code, not a recorded fact, so a migrated input has to lead to the same writes on every replica (see below).

### Bounds on old ops

- App releases form a natural bound on old offline ops: a version may refuse ops from versions it no longer supports.
- A time window bounds old ops too: how far back a rewind can reach, and how much history each device keeps. Past it, a horizon decides which ops every replica refuses and what each device prunes (below).

### One horizon

Everything a device keeps besides its service tables is history: the channel's op log, which replicates, and, local to each device, each op's changeset in `carbon_result` and the `carbon_write` and `carbon_read` rows that index what each op wrote and read ([architecture.md](../../docs/architecture.md#consistent-reads)). Today all of it grows without bound, and a new device replays a channel's whole log. Tables hold current state only, so reads do not slow as history grows, but storage does.

A rewind needs that history, so it cannot be dropped by each device on its own: once a device prunes below some point, an op older than that point can no longer be applied there, so every replica must refuse it alike. The window cannot be measured by each receiver's clock either: clocks differ by up to the five minutes the hybrid clock allows ([clock.rs](../../crates/core/src/ops/clock.rs)), and even with equal clocks one op reaches two replicas at different times, so a bound by arrival would accept an op on one replica and refuse it on another.

- **A window, 48 hours by default.** A manager of the channel changes it through an op, to what the peer group needs. A device keeps every op and changeset younger than the window plus the clock offset. A shorter window saves disk, keeps rewinds from reaching far back, speeds up a new or returning device's catching up, and forgets deleted data sooner, since a deleted row lingers in its op and in changesets until they are pruned. A longer one lets a device stay offline longer and still have its writes accepted.
- **A horizon is an op in the channel, and takes effect only once a quorum endorses it.** Writes stay free, offline or not; deleting history is coordinated. The quorum is a majority of the electorate (below).
- **A horizon policy, set by the origin.** The channel's origin sets the policy, and a horizon op follows it at once; the origin carries no other horizon fields. The policy is off, or names the interval between horizons, the distance (the window above), the lookback, `min_ops` and `min_writers`. A manager changes it through an op. The interval is much shorter than the window, so voters stay close to the present while devices may still stay offline for the whole window. The defaults start at 2 hours and a lookback of 12 horizons (a day), to be settled by measuring.
- **The writers vote.** Each horizon records every device's head, the latest position its initiator gathered, beside its cutlines. A horizon's electorate is the devices whose heads advanced within the lookback, counted from decided horizons only, so competing initiators count against the same set. Members who only read have no vote, nor does a device a revocation covers or an exclusion excludesd; an offline device writes nothing, so it can neither stall a vote nor be padded in. Each writing device has one vote; weight is not split per identity. The horizon op that follows the origin names the managers' devices as the electorate for the first interval, and every horizon records the managers' devices as of its making: when the electorate drawn from decided horizons has fewer than `min_writers` devices, those devices vote instead.
- **Only when there is something to prune.** A horizon is minted only when it covers at least `min_ops` ops its predecessor did not, so a quiet channel mints none and no electorate is empty.
- **A horizon cuts each device's log at a position, not a time.** "Revocation" stays the word for what a removal or a device's revocation records; a horizon has a cutline. Its op carries:
  - `last_horizon`: the hash of the horizon before it.
  - `as_of`: a time, a u64 of milliseconds since the Unix epoch on the shared op clock, as an op's time is: the distance before the horizon was proposed.
  - `cutline`: per device, the seq of the last op before `as_of` its initiator holds. A device's log is a prefix that only grows, so one seq per device names every op before it, as a revocation's does ([architecture.md](../../docs/architecture.md#access)). The initiator proposes its own cutlines, the only ones it can vouch for; exactly where a horizon lands matters less than that horizons come on a regular interval.
  - `heads`: per device, the latest seq its initiator holds. Heads prune nothing; they pick the next electorate.
  - `stores`: per store, keyed by service name, a 32-byte ristretto255 multiset hash (ECMH) of its cells at the cutline.
  - `endorsements`: each a device key and an ed25519 signature over the proposal's hash, 96 bytes, carrying nothing else; a horizon's endorsements are batch-verified. Endorsements are votes only and never change what a horizon covers.
- **Three bands per device.** Ops up to its cutline lose their op log rows and keep their effects in the tables. Ops above it timed before `as_of` are refused on every replica alike, as are a device's ops before `as_of` when the horizon has no cutline for it. Ops from `as_of` on stay live and can still be rewound, since late ops from offline devices may sort among them.
- **What an endorser checks.** It votes yes only when its own cutlines match the proposal's exactly: holding less, it could not vouch for the stores or prune; holding more, the horizon would refuse ops it holds. Otherwise it answers with what differs, both sides sync as best they can, and the initiator proposes again. It also accepts a proposal only when its `as_of` is no later than its own clock's now, minus the distance, plus the five minutes of drift the clock allows ([clock.rs](../../crates/core/src/ops/clock.rs)): the distance itself is the grace period.
- **Agreeing is single-decree Paxos, one round per horizon,** with its rules adopted rather than invented. At most one horizon is ever minted after each predecessor; two minted horizons are never resolved after the fact, since the losing side would already have pruned what it needs to rebase.
  - **The preflight.** An initiator gathers endorsements on p2panda ephemeral streams, as pairing does, before minting the horizon op, and holds the signatures as devices come and go. A horizon is named by the hash of its proposal, so any device holding a majority of signatures for it mints the same one.
  - **Adoption.** A device that already endorsed a proposal says so to a second initiator, which adopts that proposal and gathers for it, as a Paxos proposer adopts the value already accepted: a split vote does not stall, and an initiator going offline loses no work, since each endorser keeps its signature and hands it to the next.
  - **The minted op carries every signed endorsement gathered,** so every replica checks the majority from the op alone and the initiator cannot leave any out.
  - **Who starts.** The policy may name an always-on device as the initiator; any device takes over once it has been silent for a grace period. With none named, devices start in an order drawn from the last horizon, each ranked by a hash of the last horizon's hash and its key, waiting its turn and joining any proposal it hears first. The order only says who starts, never who votes.
  - **Double signing.** Each device saves its promise before sending it. A device found signing two proposals for one predecessor, whether by a stolen key, a bug or promise state lost to a crash or a restored backup, has both signatures kept as evidence and is excluded from the electorate. The quorum stays a majority, not two thirds.
- **When the electorate stalls.** If a majority of the electorate never comes back, no horizon can be minted: safe, since history only grows, but it never recovers on its own, and devices that start writing again never join the electorate, since no horizon records their heads. A quiet channel is no stall: below `min_ops` no horizon is due.
  - **The managers are told.** History could not be pruned, and these devices must come online or be excluded from the channel.
  - **Exclusion gets the channel out without a horizon.** An exclusion is an op naming the last horizon and the devices it excludes, signed by two thirds of the manager identities, any device of each: an authorization check against misuse, not a consistency guarantee, and it relies on no majority of anyone's devices, since a manager's own devices may be the dormant ones.
  - **A horizon is valid only when its electorate is its predecessor's minus every exclusion naming that predecessor.** Every peer eventually sees every exclusion, so a horizon minted with an excluded device in its electorate is invalid, whether the excluded devices minted it while partitioned away or an initiator had not yet seen a concurrent exclusion. The devices that took it discard their state, resync from a snapshot, and offer their users to re-issue their refused ops.
- **Ops a horizon refuses go into `[@error]` on the device that made them,** as errors under a code only the core gives ([services.md](../../docs/services.md#error)); peers drop them. Only that device ever applied them: it wrote them offline past the window. Before it replaces its stores with a snapshot, its own refused ops, with their inputs, go into `[@error]`, which a snapshot never replaces, since the ops stay in the channel's op log and CarbonDB's prune keeps them, so the user's offline work is never lost.
- **The app decides what to do with them,** since that depends on its domain and schema: drop them, or re-issue them as new ops in their original order. A re-issued op is an op like any other, with nothing tying it to the one it replaces, which is pruned; peers check only that it is valid now. Ops that depended on each other across devices are its concern; no other device re-places them. Standard rebase methods an app may use stay in the backlog.
- **Pruning removes history, not data.** Below a horizon nothing is undone or re-run again, so each device drops the op log rows, changesets, `carbon_write` and `carbon_read` rows up to its cutlines and keeps its current tables. Of the ops there that did not apply, each device keeps only its own, with their `[@error]` entries, for its app to drop or re-issue; the other devices' go with their entries, since only their authors can act on them. A chat's messages are rows in `[chat]`'s SQLite store and stay; what goes is the log of ops every device has already seen and synced, which is safe to delete.
- **Only once the history is held.** A device prunes behind a horizon only once it holds each device's log up to that horizon's cutline for it; never by its wall clock, and never without a horizon.
- **p2panda's store is pruned too, by this device.** Each node's p2panda store keeps every author's log it holds and serves peers from it. A device prunes each device's log there to its cutline minus one (p2panda's `prune_entries_tx`, reached through `Node::store`), keeping the cutline op itself. p2panda's prune flag is not used: an author sets it on a new op to let every earlier op in its own log be deleted everywhere, which would also delete live ops past the cutline that peers may still need.
- **Each store keeps a running hash of its cells.** Built ([architecture.md](../../docs/architecture.md#each-stores-cell-hash)): a multiset hash over (table, key, column, value); each op's result keeps the change its changeset made, which holds a deleted row whole and an updated row's changed cells with their old values, and a rewind forgets and records them with the results. An endorser reads the hash at the cutline as setup's plus the changes of the ops up to it, with no rebuild and no second copy of the store.
- **Catching up after a prune.** A device that joins after peers have pruned cannot replay the channel from its origin. It catches up from a snapshot of each service's SQLite store at the horizon, then the ops after it, and can serve reads as soon as the snapshot loads, its watches updating as the later ops apply. A device that returns after peers pruned what it missed is in the same place.
  - **Built on request.** A serving peer builds a snapshot only when asked, undoing the changesets above the cutline into a temporary copy; the receiver checks each store against the hash the horizon's endorsers signed. A snapshot is usually less data than the log it replaces.
  - **With the cutline ops.** p2panda refuses an op whose backlink names a header it lacks, unless the op carries a prune flag (`validate_prunable_backlink`), so the snapshot carries each device's cutline op, and the receiver inserts them into its p2panda store before syncing, through `ingest_operation` with its prune argument set, which skips the backlink check on this device only; the ops after them then validate, and a peer pruned to its cutline ops syncs them (`tests::pruning`).

A case to measure once the window is built: Sarah's laptop was offline for a week, its first op that week removed Ann's role, and Ann has written hundreds of entries across `[books]` and `[worklog]` since, reading her role through `callsync`. Measure the ops each service runs again, the time each spends rewinding, how long each accepts no new ops, and how many intermediate states watches show. Besides the window, which bounds how far back the rewind reaches, rewinding in batches would keep the interface responsive, and reporting what changed as one summary would spare a refusal per op.

Yjs, Automerge, Holochain and Freenet never refuse an old update and keep forever what a late update needs; CarbonDB cannot, since a rewind re-runs handlers over the history it keeps. Known answers elsewhere are causal stability (prune once every member has seen an op, which one offline member halts) and a grace period (Cassandra's `gc_grace_seconds`, after which a node away longer is rebuilt); a horizon is a grace period every replica agrees on through the log.

## To decide

### Horizons

- **Holding each op once.** Every op is held twice, in p2panda's store and in the channel's op log. Backing p2panda's store with the op log needs p2panda changed first: its node is built on its own SQLite store, not on its store traits, so it takes no store of CarbonDB's. Whether that change is worth making, and whether one node's store, spanning every channel of its identity and holding p2panda's own space messages, can be routed to each channel's file is open.

### Versions and reporting

- Whether a service that migrates an old op's input can guarantee its effect is identical, byte for byte, to what the old handler would have written. If not, migration risks the same drift it is meant to prevent.
