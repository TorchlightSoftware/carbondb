# Replication: how every replica of a service reaches the same state

This is for anyone who needs to know how CarbonDB keeps the copies of a service on different devices identical: what decides the order ops apply in, what happens when an op arrives late, what is undone and re-run, what a handler does outside its own tables, and why.

Each service runs in a channel. The channel keeps one log of the ops addressed to every service in it; each service keeps its own store, one SQLite file holding its tables, a pointer to each op addressed to it and its results, so an op and its transaction always cover one service's data. Services call each other by message. A write made through `callsync` within a channel is bound to the op that made it, its cause, whose fate it follows (see [causes](#causes)); a read made through `callsync` answers as of the reader's place in the shared order, and runs again when that changes (see [consistent reads](#consistent-reads)).

Rewind and replay are built and tested on a single device: a device receives rows from other devices through `Carbon::receive`, and applies them in the shared order. p2panda carries a channel's rows between devices, one p2panda space per channel, as [sync.md](sync.md) tells.

## The promise

Every replica of a service that holds the same ops ends in the same state, whatever order the ops arrived in. Each replica gets there by applying every op in one shared order and re-running the service's own handler, so business rules give the same answer everywhere, against the state at the op's place in that order.

## Terms

- **Op**: a service call that writes, stamped with its author, its device, its time, the version of the service that handles it, and a hash over all of these that names it on every replica.
- **Log row**: an op as its channel's log holds it and as it travels between devices: the op, once its first run has settled the effects it made, and its cause, if another op's call made it.
- **Cause**: the op whose call made an op, within one channel. An op follows its cause: it is refused once its cause has failed, and published only once its cause has applied.
- **Effect**: what a handler does outside its own service's tables, such as calling another service: made on the op's first run, its output recorded on the log row.
- **Result**: what this device did with an op: applied with its output, or refused with its error; with the op's read set and changeset. Results never leave the device.
- **Pending op**: an op addressed to a service, which its store points to, with no result there yet.
- **Outcome**: what became of an op, applied or refused, as its channel's log keeps it beside the log row, for its calls and for publishing; the full result stays with its service.
- **Read set**: what an op's statements read: one row, when a statement looks it up by its whole primary key, and otherwise every table a statement read, as SQLite's authorizer reports them. See [reading one row](#reading-one-row-by-its-key).
- **Changeset**: the rows an op's transaction changed, with their old and new values, as a SQLite session records them. It is the op's undo record, and the rows it holds, each named by its table and primary key, are the op's **write set**.
- **Late op**: an op that sorts before ops this device has already applied.

## The shared order

Every replica applies ops sorted by time, then device, then op hash.

- **Time** comes from a hybrid logical clock, in milliseconds. A device's clock never repeats or goes backwards, and it takes in the time of every op the device receives, so every op it makes afterwards sorts after them. An op therefore always sorts after every op its author had seen.
- **Delivery** comes from p2panda, which delivers ops in causal order: an op arrives only after the ops it depends on. Causal order is partial: two ops made concurrently, neither having seen the other, are left unordered. The clock flattens it into one total order consistent with it, and breaks the tie between concurrent ops by time, then device, then hash.
- **Received times are admitted first.** A time at or above 2^53 ms is refused for good, the same on every replica. A time more than five minutes ahead of this device's wall clock is refused only for now, since another device's wall clock may already have reached it: its sender offers it again later. Only an admitted time enters the clock, so one peer's fast clock cannot drag every replica's times forward.
- **Why not order by p2panda's causal graph instead**: it would still need a tie-break for concurrent ops, the clock already respects it, handlers need a real timestamp, and the order must work without p2panda, in single-node mode and in tests.

## Applying an op

The next op to apply is the first pending op in the shared order. It runs in a transaction of its own; when its handler settles, the core records its result, read set and changeset and commits, or, when the handler refused, rolls back and records the refusal with its read set.

An op is late when there are results for ops after it. The clock decides that, never the read set. Ops arrive late when a device that was offline comes back, or when two devices write concurrently.

## A late op is tried in place first

The late op runs on today's state, in its own transaction. Before it commits, the core compares its read set and write set with those of every op after it. Writes are known by row, from the changeset; reads by row when a statement looked one row up by its key, and otherwise by table, which reads every row of it. It keeps the run when:

1. no later op wrote a row the late op read, so it saw exactly the state at its own place;
2. no later op read a row the late op wrote, so nothing after it would have behaved differently; and
3. no later op wrote a row the late op wrote, so neither overwrote the other.

When all three hold, applying it in place gives the same state as applying it in order, so it commits and nothing re-runs. Ops that only read the same tables, ops that insert different rows into one table, such as two people posting messages, and an insert before an edit that looked up another row by its key apply in place.

## Reading one row by its key

SQLite's authorizer reports which tables a statement reads, never which rows, so the core works out whether a statement reads just one row. Finding that row may only narrow a read, never widen what is trusted: whatever the core cannot confirm counts as reading the whole table, so a mistake costs a rewind, never a wrong state. A statement reads one row only when:

- it is one SELECT, UPDATE or DELETE of one table, with no join, subquery or CTE, whose WHERE clause holds `column = value` terms joined by AND that name every primary key column, each value a literal or a parameter;
- SQLite's query planner plans it as one search of that table by its whole primary key, which rules out a view, an OR, a range and a key compared under another collation;
- the key compares its values exactly (SQLite's BINARY collation), so the value looked up names the one row found;
- the table has no triggers, whose reads the authorizer reports as the table's own;
- at each run, every key value bound already has the type its key column stores, text for a TEXT key and an integer for an INTEGER key, so it names the row as the changeset does;
- and the authorizer saw that run read only that table.

Each statement is worked out once per text and kept in memory per service, until SQLite's schema version changes; after a restart each is worked out again. Only the core's first look at a statement asks the planner, and every run is still compiled once, so the authorizer checks it.

Everything CarbonDB reads in a service's SQL lives in `crates/core/src/sql/`. A service's statements run as written; sqlparser is used in one place, `lookup.rs`, which parses a statement, and reads its tokens to number its parameters, to find the row it looks up. A statement sqlparser cannot read, such as SQLite's `x IN table`, runs all the same and reads its whole tables. A better way to read SQL would replace that one file.

## Otherwise the service rewinds

When the check fails, the late op's run rolls back and the service rewinds:

1. **Choose what to undo.** Every later op that read or wrote any of the service's tables. An op that touched nothing neither depended on the late op nor changed what it sees, so it stays. The rewind itself stays within the service; another service is reached only through causes and readers: when an op's outcome changes, the ops its calls made follow it ([causes](#causes)), and when an op is undone, the ops of other services that read a row it wrote run again ([consistent reads](#consistent-reads)).
2. **Undo them.** In one transaction, the chosen ops' changesets are inverted and applied, newest first, and their results are forgotten. They are pending again. So are their outcomes in the channel's log, since they will now see what the late op changed: until each settles again, nothing reads what became of it before. Effects the late op's in-place run made are kept on its row, so its run at its place replays them.
3. **Apply in order.** The late op is now the first pending op, so it applies at its place, then the undone ops re-run after it, in order. Each is checked in place like any late op, against the ops still applied after it.

An undone op that re-runs may now succeed where it was refused, or be refused where it applied: its result is replaced. Whoever made the call was answered when it first applied; a later change of outcome is reported through [rejected after merge](../stories/backlog/rejected-after-merge.md), not built yet.

## Effects are made once

Every replica re-runs every op's handler, but what the handler does outside its own tables happens once: on the op's first run, on the device that made it.

- **Calls between services.** A call to the same service runs inside the op, under a savepoint, whichever binding makes it. Through `call`, a call to another service is a message: the `call` effect logs it in the channel's log as an op addressed to that service, and the answer is recorded; the answer is what the other service answered on this device at that moment, and a write is bound to nothing. Through `callsync`, a write is the same message bound to the caller's op, its cause, within the caller's channel; a read is no effect, but made on every run ([consistent reads](#consistent-reads)). A call into another channel is bound to nothing, and only its delivery is guaranteed. The caller decides by its own logic what a failed call means for it.
- **Recorded on the row.** Each effect's output, success or failure, is kept on the op's log row in the order the handler asked for it, whatever order the outputs came back in, when its first run settles, whatever its outcome, and travels with the op. An effect still out when the row is written is recorded as unfinished. The core never interprets an output; the service decides what is a failure.
- **Replayed after.** Every later run, on another device or after a rewind here, gets the recorded outputs in order instead of making the effects again, even when the handler now asks for something else. A run asking for more effects than the first run made gets an unreachable failure, the same on every replica.
- **Made again when declared.** A service may declare an effect `replicate = "always"` in its `service.toml`; it is made on every run on every replica and never recorded.
- **Requests to the outside world.** Every HTTP request a service sends is the `fetch` effect, its whole response recorded (see [wasm-services.md](wasm-services.md#http-through-the-core)).
- **Who may ask.** Any service may make `call` and `fetch`. Only `[@carbon]` may make `create` (a channel, or a service's store) and `sign` (what a service records only on its word). Only the builtin services, `[channel]`, `[identity]` and `[list]`, may make the effects by which devices join identities and identities channels, and by which a list publishes ([sync.md](sync.md#joining)). An effect this device has no handler for, such as changing the manage list, fails as unreachable.

`[@carbon]` runs in every channel, its ops in the channel's log like any service's, so they replay on every replica with their effects recorded: a replica never creates anything again, and a welcome or an invitation replayed on another device pairs with no one. The system is a local channel whose log never replicates.

## Causes

A write one service makes to another in its channel through `callsync` is logged as an op bound to the caller's op, its cause, and follows it on every replica:

- **Optimistic.** A call applies while its cause is still running, as though the cause will apply; the cause's handler needs its answer.
- **Undone with its cause.** When what became of an op changes, from applied to refused or back, each op its calls made is taken up again in its service: undone, with every later op there that touched a table, and run again at its place, where it is refused while its cause has failed. So when a late op makes the cause refused at its place, as a late revocation does, every replica undoes its calls the same way. An op taken up again, and those undone with it, keep their outcomes until they settle again: nothing before them changed.
- **The caller judges.** A call that fails fails its cause only if the caller's handler fails on it; a caller may tolerate a failed call, such as a chat message that could not be sent.
- **Published only after.** An op is published only once it applied here and so did every cause above it, so a failed cause's calls never leave the device.
- **Within a channel.** A call into another channel carries no cause: across channels only delivery is guaranteed.
- **Not through `call`.** A write made through `call` carries no cause, and stays when its caller is later refused; undoing it takes a compensating call, as in a saga.

## Consistent reads

A read one service makes of another in its channel through `callsync`, inside an op, answers as of that op's place in the shared order, on every replica, rather than from whatever the other service holds on the author's device:

- **Each row as it stood at the reader's place.** A store applies ops in the order they reach it, not in their places, so no one commit need hold every row as it stood at a place. One row's history is in order, though: an op that writes a row a later op already read or wrote never fits in place. So each statement, which must look up one row by its whole key, reads that row as it is now with the changes of the ops placed after the reader undone, newest first, from the changesets their results keep; each store indexes the rows its ops wrote by place (`carbon_write`). The statement runs unchanged against that row alone, on a scratch connection where its table is declared as the store declares it. Why not a kept WAL: [wal-vs-changesets.md](wal-vs-changesets.md). A statement that reads anything more, such as a search, is refused, the same on every replica; a service searches through `call`, then reads the ids it chose through `callsync`.
- **Only the reader waits.** The read waits until the service it reads has applied every op it holds before the reader's place. A service that reads no other never waits. A reader of a stopped service stops too, its op still pending, and resumes with it ([lifecycle.md](lifecycle.md#states)); the wait itself counts against no quota. No wait comes back around: a service calls only the services its `service.toml` declares, and a channel's services and what they call form a graph with no cycle ([channels.md](channels.md#calls-between-services)), so the service read never waits, in turn, on the reader.
- **Read again when it changes.** The rows a read read are kept in the channel's log file, in a table of their own beside the op log (`carbon_read`), with the store read and the reader's op, place and store. Each is written as the read ends, whatever the store read is doing, so a crash never loses one; a reader later refused or undone leaves its record behind, costing a re-run at most. When an op placed before the reader is applied there, or undone, and changes one of those rows, the reader is taken up again in its own store, as a call is when its cause changes, and reads again as of its place.
- **Nested.** A `callsync` read made inside a `callsync` read is as of the first reader's place, and kept as read by its op.
- **The past stays readable as long as the changesets do.** Rewinds keep every op's changeset; nothing prunes them yet.

## Cutoffs

Removing a member, leaving and revoking a device cut devices off ([channels.md](channels.md#removing-a-member-leaving-and-revoking-a-device)). Every replica refuses the same ops for it, whatever order they arrive in (`crate::ops::cutoffs`):

- **Read from the log.** A cutoff is the output of the `cutoff` effect on its op's row in the channel's log, which every replica holds alike: the identity, whether it was removed or one device revoked, and the highest seq the device making it held from each device, its position in that device's p2panda log. A table in `[channel]` would not do: a rewind of an earlier `[channel]` op would undo it with that op, and the ops it refused would have nothing left to refuse them. Each op in the log keeps its seq, which a received op's p2panda header gives and an own op's echo from p2panda records.
- **The rule.** Before an op applies, it is refused with `403 CUT_OFF` when a cutoff in the log that is not refused here cuts its device off past the op's seq, and no welcome of its identity sits between the cutoff and the op. A removal not yet decided counts; one refused on its merits does not; a revocation no welcome ends.
- **Settled again as cutoffs change.** When an op carrying a cutoff or a welcome is logged, or what became of one changes, the ops of the identities it names that settled otherwise than the cutoffs now say, applied though cut off or refused as cut off though no longer, are taken up again in their stores, undone where they applied, and settle again in order, as a call does when its cause changes ([causes](#causes)).

## What stays on each device

The read set and changeset never travel with an op. Each replica works out both when it applies the op, keeps them with its result, and replaces them when a rewind re-runs it:

- **Redundant**: every replica computes them anyway.
- **Wrong after a rewind**: what an op reads and writes depends on the state at its place, which a rewind can change.
- **Untrusted**: a peer could send false ones.

What travels is the log row: the op, the effects its first run made, and its cause.

## Watches

A watch re-runs its GET after every commit that wrote a table it read. Undoing ops in a rewind is such a commit, and so is every op that re-runs after it, so a watch may briefly show the state between them; once the rewind settles, it shows the settled state.

## Rules this depends on

- Handlers take time, ids and randomness from the op, never from the wall clock or a random source, so every replica draws the same values.
- No clock decides an op. A call does as much work as its service's quota allows, counted the same on every device, so an op over it is refused alike everywhere; only side effects are timed, and their answers, a timeout included, are recorded and replayed ([lifecycle.md](lifecycle.md#quota-and-timeouts)).
- A row's key comes from the op that creates it, never from SQLite, since a key SQLite assigns depends on the rows already there and can move after a rewind. The core refuses a service whose tables take their keys from SQLite.
- A handler that needs a value to be unique checks with a query, never with a constraint. A query is a read the in-place check sees; a unique key, a foreign key or `INSERT OR IGNORE` decides from rows already there without any read SQLite reports, and a write it refuses leaves nothing in the changeset, so a late op it refuses could keep a run that differs from its place and replicas would diverge. Constraints may stay as a backstop that never fires.
- All mutations go through the channel's log; each service's SQLite state is a fold of the ops addressed to it in the shared order.

## Not built yet

- The `append` tag, with which a late insert-only op would apply in place even when a later op read its whole table; today an insert rewinds the later ops that read its whole table, such as a search by another column.
- Effects that need peers not built yet: changing the manage list, starting and stopping sync.
- Effects mediated by the WASM boundary for JS services; today a JS handler reaches effects through `effect` and `call`, and nothing stops it doing more.
- Pruning old changesets, and a window bounding how far back a rewind reaches (see [old ops](../stories/backlog/old-ops.md)).
