# Old ops are refused or re-run safely across versions and time

Status: backlog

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

### Cutoffs

- App releases form a natural cutoff for old offline ops: a version may refuse ops from versions it no longer supports.
- A time window bounds old ops too: how far back a rewind can reach, and how much history each device keeps. Past it, a horizon decides which ops every replica refuses and what each device prunes (below).

### One horizon

Everything a device keeps besides its service tables is history: the channel's op log, which replicates, and, local to each device, each op's changeset in `carbon_result` and the `carbon_write` and `carbon_read` rows that index what each op wrote and read ([architecture.md](../../docs/architecture.md#consistent-reads)). Today all of it grows without bound, and a new device replays a channel's whole log. Tables hold current state only, so reads do not slow as history grows, but storage does.

A rewind needs that history, so it cannot be dropped by each device on its own: once a device prunes below some point, an op older than that point can no longer be applied there, so every replica must refuse it alike. The window cannot be measured by each receiver's clock either: clocks differ by up to the five minutes the hybrid clock allows ([clock.rs](../../crates/core/src/ops/clock.rs)), and even with equal clocks one op reaches two replicas at different times, so a cutoff by arrival would accept an op on one replica and refuse it on another.

- **A window, 48 hours by default.** A manager of the channel changes it through an op. A device keeps every op and changeset younger than the window plus the clock offset.
- **A horizon is an op in the channel.** A manager sets the horizon policy, and any member device may publish a horizon under it.
- **A horizon names positions, not times.** For each member device it names the last op before its cutoff that its publisher witnessed. A device's log is a prefix that only grows, so one op per device covers every op before it, as a member cutoff's position in a device's log does ([architecture.md](../../docs/architecture.md#cutoffs)).
- **What it refuses, it refuses everywhere.** A device offline longer than the window has its ops from before the cutoff that no horizon covers refused, on every replica alike. In a split, an op is refused if any horizon refuses it: both sides lose their uncovered ops from before a cutoff.
- **The device whose ops were cut off decides what to do with them,** when the horizon reaches it: drop them, re-issue them as new ops, or ask the user. That is an application choice; no other device re-places them.
- **Pruning removes history, not data.** Below a horizon nothing is undone or re-run again, so each device drops the op log rows, changesets, `carbon_write` and `carbon_read` rows below its cutoff and keeps its current tables. A chat's messages are rows in `[chat]`'s SQLite store and stay; what goes is the log of ops every device has already seen and synced, which is safe to delete.
- **Only once the history is held.** A device prunes below a horizon's cutoff only once it holds each device's log up to that horizon's position for it; never by its wall clock, and never without a horizon.
- **Catching up after a prune.** A device that joins after peers have pruned cannot replay the channel from its origin. It catches up from a snapshot of each service's SQLite store at the horizon, then the ops after it. A device that returns after peers pruned what it missed is in the same place.
- **No voting protocol** built only for ops near the edge, unless nothing simpler works.

A case to measure once the window is built: Sarah's laptop was offline for a week, its first op that week removed Ann's role, and Ann has written hundreds of entries across `[books]` and `[worklog]` since, reading her role through `callsync`. Measure the ops each service runs again, the time each spends rewinding, how long each accepts no new ops, and how many intermediate states watches show. Besides the window, which bounds how far back the rewind reaches, rewinding in batches would keep the interface responsive, and reporting what changed as one summary would spare a refusal per op.

Yjs, Automerge, Holochain and Freenet never refuse an old update and keep forever what a late update needs; CarbonDB cannot, since a rewind re-runs handlers over the history it keeps. Known answers elsewhere are causal stability (prune once every member has seen an op, which one offline member halts) and a grace period (Cassandra's `gc_grace_seconds`, after which a node away longer is rebuilt); a horizon is a grace period every replica agrees on through the log.

## To decide

### Horizons

- **The refusal rule.** Is an op refused on every replica exactly when it sorts before a horizon's cutoff and comes after its device's position in that horizon, or its device has none?
- **Built as member cutoffs are?** Should a horizon be recorded and enforced the way member cutoffs are: the output of an effect on its op's row in the channel's log, refusing by device seq, settled again when a horizon changes, reusing `crate::ops::cutoffs`?
- **Who may publish.** Is it a device connected to at least its usual share of the channel's devices, judged by a trend it keeps of the devices it sees (total, min, max, average)? A device cannot judge its own absence: two devices on one LAN cut off from the internet each see a peer, and neither thinks it is away.
- **When.** Does a connected device publish a horizon once none has arrived for a period, each horizon naming the one before it so concurrent ones resolve by place, in place of a rotation?
- **Validity.** Is a horizon valid only when its cutoff is at least the window before its own time, so a member cannot refuse recent ops by publishing one?
- **Cut-off ops that depend on each other** across devices, such as a reply to a cut-off message: is ordering the re-issued ops the application's concern, or does the core hand over cut-off ops with what they caused?
- **Handing cut-off ops to the application:** an event when the horizon arrives, a list it asks for, or both?
- **Trusting a snapshot.** How does a device catching up trust the snapshot a peer gives it: for example, a hash of each store at the horizon published in the horizon op, checked against several members?
- **p2panda's prune flag.** p2panda 0.8.1 ships a `PruneFlag` header extension and a `log_prune` processor: an author flags an op, and every earlier op in that author's log may be deleted network-wide. CarbonDB sets none today. Does a horizon decide where each device's prune flag goes?

### Versions and reporting

- Whether a service that migrates an old op's input can guarantee its effect is identical, byte for byte, to what the old handler would have written. If not, migration risks the same drift it is meant to prevent.
- How a refused op or rewind is reported (see [rejected after merge](rejected-after-merge.md)).
