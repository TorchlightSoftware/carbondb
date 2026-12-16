# What CarbonDB guarantees a service author

A service is written like an ordinary backend: named calls, SQL tables and handlers. CarbonDB runs it on the devices of everyone in its channel and keeps every copy in agreement, provided the service follows a few [rules](#rules-for-service-authors). This page says what a service and the app over it can rely on; the calls are in [services.md](services.md), the words in [TERMS.md](TERMS.md), and how it works in [internals.md](internals.md).

## The promise

- **A write is a service call carried to every member.** A call that writes, such as `POST [chat]/messages`, becomes an op in its channel's log, and every device holding the channel receives it over p2panda ([sync.md](sync.md)).
- **Every replica ends in the same state.** Each device applies a channel's ops in one shared order and re-runs the service's own handler against the state at each op's place, so a business rule gives the same answer everywhere, whatever order the ops arrived in.
- **Effects happen once.** What a handler does outside its own tables, such as calling another service or sending an HTTP request, happens on the op's first run, on the device that made it; its output is recorded with the op and replayed everywhere else.
- **Writes apply at once, and can fail later.** A call answers as soon as it applied on this device. An op from another device that sorts earlier can change what becomes of it: every replica re-runs the ops it affects, and an op that no longer applies is listed in the channel's `[@error]`. A write that fails on this device is never published.
- **Views stay current.** `watch` runs a GET again after every commit that wrote a table it read, including tables in other services it read through `callsync`.
- **Access is the channel's.** Removing a member, leaving, or revoking a lost device denies that device's later ops on every replica, `403 DENIED`.
- **Old offline writes have a limit.** A channel's devices regularly agree on a horizon, by default 48 hours (`window_ms`) behind now. An op written offline that arrives behind it is refused on every replica, `410 BEHIND_HORIZON`.

## In brief

How a handler's calls behave depends on what they reach and through which binding:

| A handler reaching | Through | What it gets |
|---|---|---|
| its own service | either | the call runs inside the op, under a savepoint |
| another service in the channel, to write | `call` | a message: logged as an op of that service on the op's first run, its answer recorded and replayed; it stays even when the calling op later fails |
| another service in the channel, to write | `callsync` | the same message bound to the op, its cause: undone on every replica when the cause fails, and published only once the cause applied |
| another service in the channel, to read | `call` | what that service answered on this device at that moment, recorded and replayed |
| another service in the channel, to read | `callsync` | the row as it stood at the op's place, on every replica and every run; the op runs again when that row changes there |
| a service in another channel | either | delivery only |

- **Through `call`, replicas agree on an answer that may be stale,** such as a role revoked on a device that was offline. A rule that guards a write, such as a role, a membership or an amount, reads through `callsync`.
- **A `callsync` read looks up one row by its whole primary key;** a search through it is refused with a `400`, so search through `call`, then read the rows found through `callsync`. The read waits until the service read has applied every op it holds before the reader's place.
- **No call waits on itself.** A service calls only the services its `service.toml` names in `calls`, by the names its channel gives them, and itself; any other call is refused with a `400`. A channel refuses with a `409` a service whose calls would close a cycle.

## How an app learns a write's final outcome

An op's outcome on each device is `applied`, `error` (its handler or the core gave a reason) or `denied` (its device's access was revoked before it), and a late op can change it, on every replica alike. The caller was answered when the op first applied, so the app learns of later failures by watching `[@error]` ([services.md](services.md#error)), and decides what each means for its domain: tell its user, drop it, or re-issue its input as a new op. A rewind's commits re-run watches too, so a view may briefly show the state between them before it settles. A write's caller hears back only once the watches its commit owes a run have run again, so a watched view already shows the write.

## Channels and access

- **Every member's device holds every service in the channel,** so data that must stay partitioned goes in another channel. Channels nest through refs, which only point and grant nothing; where a channel nests is set when it is created.
- **Access is per channel:** `pull`, `read`, `write` or `manage`. `manage` is what changing the channel takes: adding services, inviting, welcoming or removing members, and refs. An empty manage list means no one may change the channel.
- **Removal is a position, never a time.** A removal records, for each device covered, the last op of its log the remover held: ops it held stay; ops past it are denied, and what depended on them fails. Welcoming the identity again ends a removal from the welcome on; a revoked device never comes back, and rejoins under a new key.

## Horizons and the window

A horizon is a line in a channel's shared order behind which every outcome is final. Devices agree on one every `interval_ms` (an hour by default) once enough new ops have accumulated, `window_ms` (48 hours by default) behind now. Behind it, no late op rewinds anything, and each device prunes the history it kept for rewinds; tables stay. An op made before a horizon that arrives after it, because its device was offline longer than the window, applies nowhere and is kept in `[@error]` on the device that made it, so its user's work is not lost. A manager sets the policy with `PUT [channel]/horizons` ([services.md](services.md#horizons)): a longer window tolerates longer absences; a shorter one keeps less history and bounds how far back a rewind reaches. A device joining late catches up from a snapshot rather than replaying from the channel's origin.

## Rules for service authors

These keep replicas in agreement; those marked *enforced* the core checks.

- **Take time, ids and randomness from the op.** `op.id()` and `op.random()` are the same on every replica; in a write, `Date.now()` is the op's time and `Math.random` draws from the op (*enforced*: in a write, WASI's clocks and randomness answer from the op).
- **A row's key comes from the op, never from SQLite,** whose keys depend on the rows already there and can move after a rewind. Use `op.id()`, or `DEFAULT (op_id())` in a `WITHOUT ROWID` table (*enforced*: a table keyed by SQLite's rowid, or with no primary key, is refused after `setup`).
- **Check uniqueness with a query, never a constraint.** A `UNIQUE` or foreign key constraint or `INSERT OR IGNORE` decides without a read CarbonDB can see, so a late op it refuses could leave replicas disagreeing. Constraints may stay as a backstop that never fires.
- **Look rows up by their whole primary key** where you can: CarbonDB then knows the op read just that row, and a concurrent change to another row re-runs nothing. Any other query reads the whole table, and any concurrent write to it re-runs the op.
- **Keep data that must change together, and the rules across it, in one service,** or reach the other service through `callsync`. A step made through `call` that must be undone takes a compensating call, as in a saga.
- **Avoid a row every op reads,** such as one settings row: a late write to it re-runs every later op that read it. Version it: a change writes a new row under a new key, and ops name the version they act under.
- **Reach the outside world only through effects** (*enforced* by the WASM host, [wasm-services.md](wasm-services.md)), and **only through the effects their `service.toml` declares** (*enforced*: any other is refused with a 403, [crates/core/src/ops/effects.rs](../crates/core/src/ops/effects.rs)).
- **Stay within the quota,** counted the same on every device; values are at most 2,000,000 bytes ([lifecycle.md](lifecycle.md#quota-and-timeouts)).
