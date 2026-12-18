# CarbonDB guarantees for service authors

A service is written like an ordinary backend: it responds to REST calls in a response handler and reads and writes SQL tables. CarbonDB takes your services and replicates them amongst the peers in a channel. It keeps every copy in agreement (eventually consistent), provided the service follows a few [rules](#rules-for-service-authors).

This page documents the guarantees that CarbonDB provides to services. You may also be interested in:

- [services.md](services.md) for the standard services that ship with CarbonDB
- [lifecycle.md](lifecycle.md) for how a service starts, its states, its quota and its timeouts
- [wasm-services.md](wasm-services.md) for how a service is packaged and what it can reach
- [TERMS.md](TERMS.md) for a glossary
- [internals.md](internals.md) for how the state synchronization engine works

## Contents

- [Services](#services): a write becomes an op that every device in the channel runs; a read is answered from this device's state.
- [Channels and access](#channels-and-access): every member's device holds every service in its channel, and access is the channel's.
- [Call](#call): reaches another service as things stand, and the op keeps its first answer.
- [Callsync](#callsync): reaches another service consistently with the op's place in the shared order, on every replica.
- [Effects](#effects): what a handler does outside its own tables happens once, and every other run replays it.
- [Replication and consistency](#replication-and-consistency): every replica ends in the same state; a write answers at once and can fail later.
- [Horizons and pruning](#horizons-and-pruning): outcomes behind a horizon are final, and an op arriving behind one is refused everywhere.
- [Rules for service authors](#rules-for-service-authors): what keeps replicas in agreement, and which of it the core enforces.

## Services

Services are the building block for business logic.  Each service includes:

- a WebAssembly component carrying a `service.toml`
- owned SQLite tables on each peer
- a set of handlers (in WASM) answering calls by service key: `POST [chat]/messages`

- **Writes are replicated as Ops.** Any call but a GET is logged in its channel's log as an op, stamped with its author, device, time and the service's version, and synced to every device holding the channel over p2panda ([sync.md](sync.md)). Every device runs the service's handler on it, in one transaction, committed when the handler resolves and rolled back when it throws.
- **Reads are answered from local device state.** A GET is never an op and never replicates. It is not allowed to write SQLite, or make another call that writes.
- **Views stay current.** `watch` runs a GET, then again after every commit that wrote a table it read, including tables in other services it read through [`callsync`](#callsync).
- **`service.toml` declares service dependencies and side effects:** the services it calls, under `calls`, by the names its channel gives them; the effects it makes, under `[effects.<name>]`; and its `quota` of work per call ([lifecycle.md](lifecycle.md#quota-and-timeouts)). A call to a service `calls` does not name is refused with a 400, and a channel refuses with a 409 a service whose calls would close a cycle, so no call waits on itself.

## Channels and access

- **Every member's device holds every service in the channel,** so data that must stay partitioned goes in another channel.
- **A service reaches only services in its own channel.** Channels nest through refs, which only point and grant nothing; where a channel nests is set when it is created.
- **Read access is membership.** A channel travels encrypted under one group key (p2panda's data encryption scheme), which new members receive, so they read everything the channel holds, earlier data included. If you don't trust someone with the data, don't make them a member; [remote access](../stories/remote-access.md) is the route to roles over what a non-member reads.
- **Removing a member rotates the channel's key,** so they cannot decrypt what is written after; what their devices already received stays with them.
- **Access is per channel:** `pull`, `read`, `write` or `manage`, on every service in it. `manage` is what changing the channel takes: adding services, inviting, welcoming or removing members, and refs. An empty manage list means no one may change the channel.
- **Removal is a position in the oplog, never a time.** Removing a member, a member leaving, or revoking a lost device records, for each device covered, the last op of its log the remover held: ops up to it stay; ops past it are denied on every replica, `403 DENIED`, and what depended on them fails. Welcoming the identity again ends a removal from the welcome on; a revoked device never comes back, and rejoins under a new key.

## Call

`call(key, input)` executes once, and doesn't create any guarantee of consistency with the service you are calling.  It can be useful for fire-and-forget semantics such as "send a notification".

**Read consistency.** A GET through `call` reads the called service's local state when the op first runs, on the device that made it: the state at the op's time in the log, as far as that device has applied it. The caller records the call's first result, and every replica replays it, so replicas agree on that answer. It may change later through conflict resolution, such as a late op revoking a role on a device that was offline, and the caller is not notified. If you need consistency between calls, use [`callsync`](#callsync) instead.

**Write consistency.** A write through `call` becomes an op of the called service on the caller's first run, independent of the caller. The caller records the answer it gave there; the op's own outcome may change later, like any op's, and the caller is not notified. The write stays whatever becomes of the caller, even when the caller fails, so a step that must be undone with its caller takes a compensating call, as in a saga, or goes through `callsync`.

**Timing.** A `call`'s timeout counts from when the called service is ready to take it. Once it passes, a write still waiting there fails when its turn comes, and a running one rolls back, so it never applies after its caller was told it failed.

## Callsync

`callsync(key, input)` reaches another service in the channel consistently with the op's place in the shared order, the same on every replica and every run.

**Read consistency.** Inside a write, a GET through `callsync` reads one row as it stood at the op's place.

- **It waits** until the called service has applied every op this device holds before the caller's place. When the called service is stopped, the caller stops too ([lifecycle.md](lifecycle.md#states)).
- **Each statement looks up one row by its whole primary key;** a search is refused with a 400. Search through `call`, then read the rows found through `callsync`.
- **The caller runs again when that row changes:** the row read is recorded, and when an op placed before the caller applies or is undone and changes it, the caller is taken up again. A rule that guards a write, such as a role, a membership or an amount, holds on every replica.
- **From a GET,** which has no place, `callsync` reads the called service as it stands, and a watch on the GET runs again when a table it read there is written.

**Write consistency.** A write through `callsync` becomes an op of the called service bound to the caller, its cause.

- **It applies while its cause runs,** so the cause gets its answer.
- **It follows its cause:** when the cause fails, on its first run or later through a late op, the write is undone on every replica.
- **It is published only once its cause has applied,** so a failed cause's writes never leave the device.
- **The caller decides what a failed write means:** it fails its cause only when the caller's handler fails on it.

## Effects

An effect is what a handler does outside its own tables: a call to another service, through `call` or as a `callsync` write, or an HTTP request (`fetch`, which every HTTP library inside a service goes through, [wasm-services.md](wasm-services.md#http-through-the-core)).

- **Made once, replayed everywhere.** In a write, an effect is made on the op's first run, on the device that made the op. Its output, success or failure, is recorded on the op's log row and travels with it; every later run, on any replica or after a rewind, gets the recorded outputs in the order the handler asked for them. A run asking for an effect its first run never made gets an unreachable failure, the same on every replica.
- **Made every time where nothing replays:** in a GET, which no replica repeats, and for an effect its `service.toml` declares `replicate = "always"`.
- **Declared, or refused.** A service makes only the effects its `service.toml` declares; any other is refused with a 403.
- **Timed.** Each effect answers within the timeout its `service.toml` gives it, by default 200 ms for `call` and 2000 ms for `fetch`, or answers `504 TIMED_OUT`, recorded like any other output ([lifecycle.md](lifecycle.md#quota-and-timeouts)).

## Replication and consistency

- **Every replica ends in the same state.** Every device applies a channel's ops in one shared order, by time on a hybrid logical clock, then device, then op hash ([internals.md](internals.md#the-shared-order)), and runs the service's handler against the state at each op's place, so a business rule gives the same answer everywhere, whatever order the ops arrived in.
- **A write applies at once, and can fail later.** A call answers once it applied on this device and the watches its commit owes have run again, so a watched view already shows the write. An op from another device that sorts earlier, as when a device comes back online, is a late op: every replica runs again the later ops it affects ([internals.md](internals.md#otherwise-the-store-rewinds)), and one that no longer applies fails there. A write that fails on its first run is never published.
- **Every replica reaches the same outcome for each op:** `applied`, `error` (its handler or the core gave a reason) or `denied` (its device's access was revoked before it).
- **An app learns of later failures by watching `[@error]`** ([services.md](services.md#error)), which lists every op in the channel that did not apply on this device, and decides what each means for its domain: tell its user, drop it, or re-issue its input as a new op.
- **A view may pass through the states a rewind commits** before it settles, since each commit runs watches again.

## Horizons and pruning

A horizon is a line in a channel's shared order behind which every outcome is final. A channel's devices regularly agree on one, by default 48 hours (`window_ms`) behind now.

- **Behind a horizon, no late op rewinds anything,** and each device prunes the history it kept for rewinds. Tables stay.
- **An op written offline that arrives behind a horizon applies nowhere,** `410 BEHIND_HORIZON` on every replica. It stays in `[@error]` on the device that made it, so its user's work is not lost.
- **A device joining late catches up from a snapshot** of each store as of a horizon, rather than replaying from the channel's origin.
- **A manager sets the policy** with `PUT [channel]/horizons`: a longer window tolerates longer absences; a shorter one keeps less history and bounds how far back a rewind reaches. The settings are in [services.md](services.md#horizons); how devices agree on a horizon, in [internals.md](internals.md#horizons).

## Rules for service authors

These keep replicas in agreement; those marked *enforced* the core checks.

- **Take time, ids and randomness from the op.** `op.id()` and `op.random()` are the same on every replica; in a write, `Date.now()` is the op's time and `Math.random` draws from the op (*enforced*: in a write, WASI's clocks and randomness answer from the op).
- **A row's key comes from the op, never from SQLite,** whose keys depend on the rows already there and can move after a rewind. Use `op.id()`, or `DEFAULT (op_id())` in a `WITHOUT ROWID` table (*enforced*: a table keyed by SQLite's rowid, or with no primary key, is refused after `setup`).
- **Check uniqueness with a query, never a constraint.** A `UNIQUE` or foreign key constraint or `INSERT OR IGNORE` decides without a read CarbonDB can see, so a late op it refuses could leave replicas disagreeing. Constraints may stay as a backstop that never fires.
- **Look rows up by their whole primary key** where you can: CarbonDB then knows the op read just that row, and a concurrent change to another row re-runs nothing. Any other query reads the whole table, and any concurrent write to it re-runs the op.
- **Guard writes through `callsync`.** Keep data that must change together, and the rules across it, in one service, or read and write the other service through [`callsync`](#callsync).
- **Avoid a row every op reads,** such as one settings row: a late write to it re-runs every later op that read it. Version it: a change writes a new row under a new key, and ops name the version they act under.
- **Await every call** before the handler returns (*enforced*: a handler that returns first fails with a 500, since its calls' writes would land outside its op).
- **Keep GETs to reading** (*enforced*: a GET that writes, or calls a write, is refused with a 400).
- **Reach the outside world only through effects** (*enforced* by the WASM host, [wasm-services.md](wasm-services.md)), and **only through the effects their `service.toml` declares** (*enforced*: any other is refused with a 403, [crates/core/src/ops/effects.rs](../crates/core/src/ops/effects.rs)).
- **Stay within the quota,** counted the same on every device; values are at most 2,000,000 bytes ([lifecycle.md](lifecycle.md#quota-and-timeouts)).
