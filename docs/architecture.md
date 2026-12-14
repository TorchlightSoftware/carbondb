# Architecture: channels, services, and how their replicas agree

This is for anyone who needs to know how CarbonDB is put together: what a channel is and how its services work together, how channels are created, reached and shared, and how every replica of a service reaches the same state whatever order its ops arrive in. The calls themselves are listed in [services.md](services.md); how a service starts and what a call waits for, in [lifecycle.md](lifecycle.md); how ops travel between devices over p2panda, in [sync.md](sync.md); how a service runs as a WebAssembly component, in [wasm-services.md](wasm-services.md).

## In brief

- **A channel names the services that work together, and holds the identities given access to them.** It keeps one log of the ops addressed to every service in it, which travels between devices as one p2panda space; each service keeps its own store, one SQLite file holding its tables, a pointer to each op addressed to it and its results, so an op and its transaction always cover one service's data.
- **Every replica applies every op in one shared order** and re-runs the service's own handler against the state at the op's place, so business rules give the same answer everywhere. An op that arrives late is tried in place first; only when it conflicts does the service rewind the ops after it and run them again in order.
- **What a handler does outside its own tables, an effect, is made once,** on the op's first run, and its output recorded on the op's log row, so every other run replays it.
- **Services call each other by message, through one of two bindings.** What each guarantees:

| A handler reaching | Through | What it gets |
|---|---|---|
| its own service | either | the call runs inside the op, under a savepoint |
| another service in the channel, to write | `call` | a message: logged as an op of that service on the op's first run, its answer recorded and replayed; bound to nothing, so it stays when the op is later refused |
| another service in the channel, to write | `callsync` | the same message bound to the op, its cause: it applies while the cause runs, is undone on every replica when what became of the cause changes, and is published only once the cause applied ([causes](#causes)) |
| another service in the channel, to read | `call` | what that service answered on this device at that moment, recorded and replayed |
| another service in the channel, to read | `callsync` | each row as it stood at the op's place, on every replica and every run: one row by its whole key, waiting only for that service to catch up, and read again when that row changes ([consistent reads](#consistent-reads)) |
| a service in another channel | either | delivery only |

- **No wait comes back around:** a service calls only the services its `service.toml` declares, and a channel's services and what they call form a graph with no cycle ([calls between services](#calls-between-services)).

## What a channel is

- **A channel** names its services, `[name]` to service, as candle-connect maps a name to a host in Otto, and holds the people given access to them. A call on a channel's handle resolves `[name]` through the channel. A service belongs to one channel, and a name the channel does not name gets a 404.
- **A service** is the code: a package, as an actor type or a Durable Object class is. Each service a channel names is one instance of it, with its own store on every device that holds the channel (`crates/core/src/channels/service.rs`); its ops sit in the channel's one log, beside every other service's. Many instances run the same package, such as a [chat] for a company and another for its marketing team; how many is a data custody decision made per use case.
- **`[channel]`** runs in every channel: its origin, the services it names, its refs, its members and invitations, and its manage list. A channel's id is the id of its `[channel]` service.
- **Names:** a channel is reached by its kind and a lowercase kebab-case slug, such as `identity:alice`, `company:foo-corp` and `team:sales`. **Kind** is a free label for apps and interfaces, `channel` by default; CarbonDB gives meaning only to `identity` and `personal`, the kinds it creates itself.
- **system** is the root: this device's own database, local and never replicated, holding what must be readable before any identity opens, such as the identities on this device and the services it holds. `carbon` is its handle, and only `[@carbon]` answers there.
- **`[@carbon]`** is the core's own service, marked `[@name]`, and runs in every channel like any other: its ops sit in the channel's log and replay on every replica, what it does once (creating a channel or a service's store, signing) recorded as effects. It founds and lists identities, creates channels and services, has a new device ask to join an identity, and reports the status of this device's copy of a channel or service. What it changes in a channel it changes through that channel's own calls, made as effects of its own op. The system is a local channel, never replicated, whose `[@carbon]` founds and lists the identities on this device.

## Creating channels and services

Only the core creates spaces, as steps of `[@carbon]`'s own ops, which run once, on this device, and are never replayed. A new space's id is p2panda's when this device syncs, and derived from the op single-node; peers read it from the channel's own ops that name it.

1. `POST [@carbon]/channel` runs on the handle of the channel the new one nests in. It takes a `name`, shared with members, and an optional `kind`. The core creates the new channel's space, then `POST [channel]/ref` points to it from this channel, deriving a slug from the name, adding `-N` when that slug is taken among refs of its kind (an optional `slug` overrides it), and `POST [channel]/origin` writes its kind, name and manage list as its first op. The origin repeats the ref's fields because the channel's members may not be able to read the channel it was created from. It answers the ref.
2. `POST [@carbon]/services` adds a service: `[name]`, running `package`, a package registered on this device, which defaults to the name. The core creates its space, then `POST [channel]/services` records the entry: name, space, package, version and the services its package says it calls, signed with the op's device key. `[channel]` names a service only with that signature, which only `[@carbon]` can make, since only the core holds device keys; every replica checks it against the op's device. A name the channel already uses, or `channel`, is refused with a 409, as is a service whose calls would close a cycle (see [calls between services](#calls-between-services)); a package this device has not registered, with a 404 naming it. A manager may add services at any time.

When a `[@carbon]` op creating a channel or a service fails, the core deletes the spaces it created and stops following their p2panda spaces. Once it has succeeded, the ops naming them stay like any other.

## Calls between services

A call to the same service runs inside the op, under a savepoint. A call to another service the channel names takes one of two bindings, `call` or `callsync`, whose guarantees the table [in brief](#in-brief) sums up: `call` makes the `call` effect ([effects are made once](#effects-are-made-once)); a `callsync` write is bound to its cause ([causes](#causes)), and a `callsync` read answers as of the op's place ([consistent reads](#consistent-reads)).

Through `call`, every replica replays the answer the op's first run recorded, so replicas agree, but on an answer that may be stale, such as a role revoked on an offline device that still lets a write stand, or made up by a modified device, and nothing checks it again: only an audit finds it. A rule that guards a write, such as a role, a membership or an amount, reads through `callsync`: each replica reads the row itself as of the op's place, and the op runs again when that row changes.

A service may wait on a service it calls: on the answer through `call`, or, through `callsync`, for it to catch up. So that no wait ever comes back around to the service waiting:

- **A service declares the services it calls,** reads and writes alike, in its `service.toml`: `calls = ["roles", "ledger"]`, by the names a channel gives them, which are the names its calls use. A call to any other is refused with a 400, the same on every device, since an op runs only with its own service's version. A service calls itself, inside its own op, without declaring it; `[@carbon]`, the core, calls and is called without, since it calls only the builtins and the stores it creates.
- **A channel's services and what they call form a graph with no cycle.** `[channel]` records each service's calls as it names it, and refuses with a 409 a service whose calls would close a cycle, naming it in `details.cycle`, such as `["audit", "books", "ledger", "audit"]`. A name the channel does not name yet adds nothing until it does; naming it then is checked the same way. Because it is a step of the shared order, every replica refuses the same service.

The core: `declares` in `crates/core/src/calls/service_call.rs`; the graph in `crates/services/channel/src/calls.rs`.

## Reaching channels: refs and handles

- **Hierarchy lives in refs and manage lists.** A ref only points and grants nothing; a channel may have many. Attaching an existing channel to another, so that it is visible from there, is `POST [channel]/ref` on that other channel, which needs `manage` there.
- **Parenthood is set at creation.** A channel a person creates for themselves nests in their personal channel, so its ref stays private. An employee reaches a team channel through its company, because that access comes through the company; only a direct relationship, such as a consultant, puts a team ref straight in a personal channel.
- **`cascade`** on a ref takes `remove`, where losing access to the parent removes access to the child, and `delete`, where deleting the parent deletes the child, given manage there.
- **Handles and channels are one to one.** `carbon` is the system handle, and every channel is reached through refs, which also sets the identity a handle acts as:

```js
const sales = carbon.ref('identity:alice').ref('personal:alice').ref('company:foo-corp').ref('team:sales')
await sales.call('POST [chat]/messages', {text: 'lunch?'})
sales.channel   // the channel's id
```

`carbon.ref('identity:alice')` reaches the identity's own channel from the system database; every later `ref` reads the channel's `[channel]` refs as committed, at once, and throws a 404 for one that is not there. An app needs only `configure`, `services.add`, `ref`, `call` and `watch`; everything else is a call, and what a call creates is reached through `ref`. No state lives in the module, so a test can open two devices in one process. `[@carbon]` answers on `carbon` and on every channel's handle, about that channel.

## Access and manage

- **Access is per channel:** `pull`, `read`, `write` or `manage`. A member has it on every service in the channel, so every peer of a service holds the same channel; data that must stay partitioned goes in another channel. A device's access is the lower of what its identity is granted and what its own policy accepts.
- **`manage`** is CarbonDB's own permission, per channel, set at creation on the origin op and extended with `POST [channel]/manage`. It defaults to the calling identity. An empty list means no one may change the channel: add services or members, or delete it.
- **Every POST to `[channel]` but its origin requires `manage`** on the channel, except `POST [channel]/leave`. An origin op can be written only once: `[channel]`'s once per channel, `[identity]`'s once per identity. `POST [channel]/seal` makes the channel refuse every later POST, the same on every replica.
- **Members are identities.** A manager invites an identity, or welcomes one that asked, with `[channel]`'s calls ([services.md](services.md#channel)); the channel records the identity at its access, and a manager's device adds the devices the identity's list names to the channel's space ([sync.md](sync.md#which-devices-hold-which-channels)). Joining needs peers: single-node, the creator is the only member, with `manage`.

## An identity's two channels

`POST [@carbon]/identity` creates two channels, like `/` and `/home`:

| Channel | Holds | Who reads it |
|---|---|---|
| `identity:alice` | `[channel]`: its origin and one ref, to the personal channel, sealed. `[list]`: the devices that act for the identity, each with its key bundle, published to anyone who knows the identity. `[identity]`: the identity's origin, the name and tags it gives each device, and its invitations to new devices | The identity's own devices; what `[list]` publishes, anyone who knows the identity |
| `personal:alice` | `[channel]`: refs to the channels the identity creates or joins, and the services it names; those services' personal data | The identity, plus anyone it adds |

- **The identity's own channel is never shared,** and nothing nests under it but the personal channel. It is founded as `POST [channel]/origin`, its ref to the personal channel, then `POST [channel]/seal`, after which its `[channel]` refuses every later POST.
- **Creating an identity creates its first device,** with keys generated on this machine by `POST [@carbon]/identity`, an op in the system log. The secret key stays in the system database and never appears in an op. `POST [identity]/origin` notes the device's name and tags (`manage`), and reaches `[list]` by `callsync` with `POST [list]/origin`, which names the device as the list's first author and publishes it. There is no identity key: the identity's id is its list's, the hash of that origin naming the first device's public key, so every replica recomputes it and it stays the same as devices come and go; every later device is listed by one already listed, so anyone holding the list traces each back to the first. A second identity on the same machine has device keys of its own, so the two cannot be linked.
- **What is private, and what is published.** The identity's own channel stays private to its devices; its list publishes only each device's key and key bundle, on a topic its id names, so knowing the identity is knowing where its list is, and its list reveals nothing of its channels. The names and tags `[identity]` gives its devices stay private.
- **Founding is one `[@carbon]` op:** the core creates the spaces of the own channel, its `[list]` and `[identity]`, the personal channel and its services, then sets each up by a call made as an effect of that op; the identity is recorded on this device only once all of them have applied, so it is listed only when whole, and if any fails, the spaces it created are deleted.
- **The personal channel** is where everything else of the person's nests: refs to the channels they create or join, and personal data. It runs `[channel]` and the services `POST [@carbon]/identity` names in `services`, each registered on this device (a 400 names those that are not), and more added later with `POST [@carbon]/services`. Others may join it later, such as a caretaker or someone holding power of attorney, without being conflated with the identity.
- **Both channels' manage lists** name the identity itself, whose id is known before its origin is written.
- **A display name** is the app's profile data, not part of the identity.
- **CarbonDB's system records** are migrations in `crates/core/migrations/system/`, applied by the core.

## The promise

Every replica of a service that holds the same ops ends in the same state, whatever order the ops arrived in. Each replica gets there by applying every op in one shared order and re-running the service's own handler, so business rules give the same answer everywhere, against the state at the op's place in that order. A device receives rows from other devices through `Carbon::receive`, and applies them in the shared order, whether p2panda carried them ([sync.md](sync.md)) or a test handed them over.

## Terms

- **Identity**: a person, or anyone else acting in CarbonDB, as the channels they belong to know them. An identity has no key: its id is its list's, the hash of the list's origin naming its first device, and it acts only through its devices ([an identity's two channels](#an-identitys-two-channels)). Channels' members and managers are identities, and every op names one as its author.
- **Device**: one identity on one machine: a key pair generated there for that identity, its secret kept in the system database. Its public key names the device. An op names the device that made it beside its author identity, and the device signs it in p2panda. A machine holding two identities holds two devices, which nothing links. An identity's list names the devices that act for it.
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

### p2panda terms

The p2panda abstractions CarbonDB builds on, in p2panda's own words; [sync.md](sync.md#p2pandas-pieces) gives when each starts and ends.

- **Node**: one running p2panda peer, with one signing key, its store and its network stack. CarbonDB runs one per device, signing with the device's key.
- **Store**: a node's own SQLite file (`<device key>.p2panda.db`), holding every operation the node has received or published, by author and log. A node syncs its peers from it, so it is this device's outbox and its relay for other devices' operations, besides CarbonDB's own copy in each channel's log.
- **Operation**: what p2panda carries: a signed header and a body. The header names its author, the signing key of the device that made it, its log and seq, and a backlink to the author's previous operation in that log. A channel's ops travel as the bodies of operations in its space. p2panda's author is a device key; CarbonDB's author is an identity.
- **Log** and **seq**: an author's operations on one topic, numbered from 0 in the order the author wrote them, each linked to the one before. A device's position in its log for a channel is the seq revocations are counted in.
- **Topic**: what peers gather around to exchange operations; a space, a stream and an ephemeral stream each have one.
- **Space**: an encrypted topic with a member list of signing keys. Each channel is one space, and its devices are its members.
- **Stream**: a topic outside any space, whose operations are signed but not encrypted, kept and synced like a space's, with no access control. Each identity's list publishes on one.
- **Ephemeral stream**: a topic for short exchanges, signed, never stored, reaching only nodes online at the time. Pairing a device uses one.
- **Sync session**: two nodes holding a topic catching each other up on the operations either lacks, then carrying new ones live.

## The shared order

Every replica applies ops sorted by time, then device, then op hash.

- **Time** comes from a hybrid logical clock, in milliseconds. A device's clock never repeats or goes backwards, and it takes in the time of every op the device receives, so every op it makes afterwards sorts after them. An op therefore always sorts after every op its author had seen.
- **Arrival is in no causal order across devices.** p2panda delivers each device's log in the order it was written, but nothing orders one device's ops after another's: a sync sends whole logs one device after another, by key. The clock's times give every replica the same total order regardless, consistent with causality, breaking the tie between concurrent ops by time, then device, then hash. The ops one sync brings apply together, in that order, once it ends, so they never rewind each other ([sync.md](sync.md#receiving)); an op arriving in a later sync than one placed after it is late, and rewinds.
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

An undone op that re-runs may now succeed where it was refused, or be refused where it applied: its result is replaced. Whoever made the call was answered when it first applied; a later failure is listed by `[@error]`, which an app watches ([services.md](services.md#error)). What became of each op is its outcome in the channel's log: applied, an error, or denied, as [access](#access) explains; why one did not apply is `[@error]`'s, written before the op's store keeps its result.

## Effects are made once

Every replica re-runs every op's handler, but what the handler does outside its own tables happens once: on the op's first run, on the device that made it.

- **Calls between services.** Through `call`, a call to another service is the `call` effect: it logs the call in the channel's log as an op addressed to that service, and records the answer that service gave on this device at that moment. A `callsync` write is the same effect bound to its cause; a `callsync` read is no effect, but made on every run ([calls between services](#calls-between-services)). The caller decides by its own logic what a failed call means for it.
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
- **Only the reader waits.** The read waits until the service it reads has applied every op it holds before the reader's place. A service that reads no other never waits. A reader of a stopped service stops too, its op still pending, and resumes with it ([lifecycle.md](lifecycle.md#states)); the wait itself counts against no quota. No wait comes back around: a service calls only the services its `service.toml` declares, and a channel's services and what they call form a graph with no cycle ([calls between services](#calls-between-services)), so the service read never waits, in turn, on the reader.
- **Read again when it changes.** The rows a read read are kept in the channel's log file, in a table of their own beside the op log (`carbon_read`), with the store read and the reader's op, place and store. Each is written as the read ends, whatever the store read is doing, so a crash never loses one; a reader later refused or undone leaves its record behind, costing a re-run at most. When an op placed before the reader is applied there, or undone, and changes one of those rows, the reader is taken up again in its own store, as a call is when its cause changes, and reads again as of its place.
- **Nested.** A `callsync` read made inside a `callsync` read is as of the first reader's place, and kept as read by its op.
- **A row every op reads re-runs them all.** When every handler reads one row, such as a settings row, a late write to it runs again every op after it that read it, in every service. A service avoids that with versioned rows: a change writes a new row under a new key, and ops name the version they act under, so a new version runs again nothing that named an older one.
- **The past stays readable as long as the changesets do.** Rewinds keep every op's changeset until a horizon prunes it ([horizons](#horizons)); no op placed behind a horizon runs again, so none reads there.

## Removing a member, leaving and revoking a device

A manager removes a member (`DELETE [channel]/members/:identity`), a member leaves (`POST [channel]/leave`), and an identity revokes a lost device (`DELETE [identity]/devices/:pubkey`, [services.md](services.md#identity)), which each of its channels then records as `POST [channel]/revoke`. Each is an op of the channel whose `revoke` effect records a revocation: for each device it covers, the highest position in that device's p2panda log for the channel that the device making it holds. The ops of each device it covers are denied past that point on every replica, whatever order the ops arrive in:

- **A revocation is a position in a device's own log, never a time.** A device's p2panda log for a channel only grows and cannot be backdated, while an op's time is the device's own word. Ops the revoking device held stay; ops it had not seen are denied, and what depended on them fails ([access](#access)).
- **A removal revokes every device of the identity,** its kind `member`: those its list names and those the channel's log holds ops from. The member also leaves the channel's members and its manage list.
- **Leaving is a removal made by the member itself,** and needs no manage. Once it is published, the leaver's devices stop following the channel, delete their copies and drop the refs their channels hold to it.
- **Revoking a device revokes it for good,** its kind `device`. The identity's list records it, so the device acts for the identity nowhere again, and each channel the identity holds records a revocation of its own ([revocations follow the list](#revocations-follow-the-list)). The list never names those channels, which would reveal them to anyone who knows the identity. A device re-added comes back under a new key.
- **A channel takes one revocation of a device.** A later one fails on its merits, so of two of the identity's devices revoking the same device at once, the earlier in the shared order decides which of its ops stay.
- **Welcoming the identity again ends a removal** from the welcome's place on, never a device's revocation.
- **A removal that fails on its merits revokes nothing,** and one not yet decided counts. So of two managers removing each other at once, the one later in the shared order wins on every replica: the earlier is decided while the later is still undecided, and counts against it.
- **Of two managers removing the same member at once, the earlier in the shared order decides.** Its remover's view of the member's log sets the revocation; the later finds the identity no longer a member, fails on its merits, and revokes nothing. So the ops only the later remover had seen are denied, and which view wins follows the ops' times, which each device states for itself.
- **p2panda follows.** A device of a manager of the channel takes the devices revoked out of the channel's space, as it adds members' devices ([sync.md](sync.md#which-devices-hold-which-channels)). A device it does not know of yet cannot be taken out, but its ops are denied all the same.

### Revocations follow the list

A device revoked on the identity's list is denied in a channel only once a revocation of it is in that channel's log, which is all the channel's peers read. Every device of the identity records the revocation in each channel it holds that lacks it, as `POST [channel]/revoke`, and waits first, so the channel gets one where it can (`crate::nodes::revocations`):

- **The revoking device records first.** It records the revocation in each channel it holds before the list's entry goes out, so a sync of the channel with it that begins after another device read the entry carries the revocation.
- **Every other device waits for a sync with the revoking device.** Once a sync of the channel with that device, begun after it read the entry, has ended, the channel has the revocation whenever the revoking device holds it; only where it still lacks one does this device record it. The sync's start and end are p2panda's own events for the channel, and p2panda hands over every op a sync brings before that sync's end.
- **Or until `WAIT_FOR_REVOKER` passes,** ten minutes, should the revoking device stay away.
- **A repeat costs nothing lasting.** Two devices that both record it, each before seeing the other's, cross: the later fails on its merits, since a channel takes one revocation of a device.

### Access

Every replica denies the same ops for a channel's revocations, whatever order they arrive in (`crate::ops::access`):

- **Read from the log.** A revocation is the output of the `revoke` effect on its op's row in the channel's log, which every replica holds alike: the identity, its kind, `member` or `device`, and the highest seq the device making it held from each device it covers, its position in that device's p2panda log. A table in `[channel]` would not do: a rewind of an earlier `[channel]` op would undo it with that op, and the ops it denied would have nothing left to deny them. Each op in the log keeps its seq, which a received op's p2panda header gives and an own op's echo from p2panda records.
- **The rule.** Before an op applies, the core denies it, its outcome `denied` and its error `403 DENIED`, a code only the core gives, when a revocation in the log whose op has not failed here covers its device past the op's seq, and no welcome of its identity sits between the revocation and the op. A removal not yet decided counts; one that failed on its merits does not; a device's revocation no welcome ends.
- **Reconsidered as access changes.** When an op carrying a revocation or a welcome is logged, or what became of one changes, the ops that settled otherwise than access now says, applied though denied now or denied though no longer, are taken up again in their stores, undone where they applied, and settle again in order, as a call does when its cause changes ([causes](#causes)). Each op's outcome in the channel's log says which, so no service's store is read. An op that failed on its own merits stands, even once a revocation covers it: it applies on no replica either way, and taking it up again would hold it an error while it runs, so a removal that failed only for arriving early would not count meanwhile.

## What stays on each device

The read set and changeset never travel with an op. Each replica works out both when it applies the op, keeps them with its result, and replaces them when a rewind re-runs it:

- **Redundant**: every replica computes them anyway.
- **Wrong after a rewind**: what an op reads and writes depends on the state at its place, which a rewind can change.
- **Untrusted**: a peer could send false ones.

What travels is the log row: the op, the effects its first run made, and its cause.

### Each store's cell hash

Each store keeps a 32-byte hash of every cell its service's tables hold, a cell being a table, a row's key, a column's place and the value there (`crate::store::cells`), so devices can compare stores, and check one sent to them, without sending or rebuilding them:

- **A multiset hash over ristretto255.** Each cell hashes to a point and the store's hash is their sum, so cells are added and taken away in any order. A null is no cell, so a column added later changes nothing.
- **Kept as changes, with each result.** An op's changeset gives the change it made: an insert adds the new row's cells, a delete takes away the old row's, an update swaps the cells of the columns it changed. Each result keeps that change, and the store keeps the hash its kept results start from (`carbon_base`): the change its service's setup made, plus the changes of the ops pruned behind a horizon. So the hash as of any place is that base plus the change of each op applied up to there, read off the results with no rebuild and no second copy (`crate::ops::results`).
- **Rewinds keep it right.** A late op applied in place changes no row a later op touched, so its change is the same as at its place; a rewind forgets the changes of the ops it undoes with their results, and records them again as they run again. Tests deliver ops in every order, rewinds included, and check the hash against the tables read whole, and the hash as of each place against a replica that received only the ops up to it.
- **Only replicated stores' hashes mean anything.** A local store, `[@error]` or `[@carbon]`, is never compared between devices nor pruned by a horizon, and `[@error]` is written outside ops, so its hash is not kept true.

## Horizons

A channel's op log, changesets and indexes would grow without bound, and every op's place stays open to a late op forever. Every interval its devices agree on a horizon, a line in the shared order behind which every outcome is final: every replica refuses the same late ops behind it, and each device prunes its history behind it. The design and why: [old ops](../stories/backlog/old-ops.md#one-horizon); the settings: [services.md](services.md#horizons).

- **The chain is `[channel]`'s.** The origin is the chain's first link; each horizon op, `POST [channel]/horizon`, names the last link and carries its proposal and the endorsements gathered for it. `[channel]` checks it in its handler: it follows the last link, moves `as_of` and every cutline forward, and a majority of its electorate signed it. The electorate is a pure function of the chain, the exclusions naming the last link and the double signers known, so every replica counts it alike, and a horizon arriving before the one it follows fails, then holds once a rewind runs it again in order (`carbondb_svc_channel::horizons`).
- **The core refuses what a horizon covers.** Before an op runs, after its cause and before access, the core refuses it when a decided horizon's `as_of` is past its time and its seq is above its device's cutline, or its device has none, or it has no seq yet: `410 BEHIND_HORIZON`, an error that never changes back. Only the device that made it notes it in `[@error]`. When the chain changes, the ops that applied though a horizon now refuses them are taken up again, undone, and refused at their turn, as access reconsiders denials (`crate::ops::horizons`, `crate::calls::horizons`). Ops with no device, the system's, are never refused.
- **The voting round is single-decree Paxos.** Each channel followed ticks every interval. A horizon is due when now less the window is past the last one's `as_of`, `min_ops` ops fall between them, and every op before it has settled here, this device's own published. A voter waits its turn in an order a hash of the last horizon and its key draws, unless it hears an initiator, then proposes what it holds before `as_of`: the cutline and heads from its log, each replicated store's cell hash as of `as_of`, the managers as `[channel]` stood there. Voters endorse a proposal only when it matches what they hold, and only one after each horizon, their promise, kept in the log before it goes out and handed to later initiators; initiators adopt the proposal endorsed most. Whoever gathers a majority mints the horizon op. Messages travel on an ephemeral p2panda topic of the channel's, signed by each node, never stored; an initiator asks again every turn while it gathers (`crate::nodes::voting`, `crate::nodes::horizons`). Nodes gossip messages up to 256 KiB, room for the endorsements of a few hundred devices.
- **Pruning removes history, not data.** Once the last horizon is decided, this device holds every log to its cutlines, every op there has settled and every store is idle, it drops, for the ops up to each cutline, the log rows, outcomes and recorded reads, and in each store their results, pointers and written-row indexes, folding their changes to the store's cell hash into its base (`carbon_base`); this device's own ops that did not apply stay, with their `[@error]` entries, and the other devices' entries go. The log goes first, in one transaction recording the horizon pruned behind (`carbon_pruned`); each store then drops the results of the ops before `as_of` the log no longer holds, so a prune a crash cut short finishes at the next tick (`crate::ops::prune`).
- **An exclusion gets a stalled channel out.** When a majority of the electorate never returns, two thirds of the last horizon's managers sign `POST [channel]/exclusion`, taking devices out of the next electorate. A horizon already decided after it whose electorate held one of them stops holding, with every one after it. A device that pruned behind a horizon that no longer holds stops the channel, `503`, since what it pruned is gone, until it can start again from a snapshot.
- **What is not final yet.** A horizon's validity reads the policy and the exclusions as `[channel]` stands at its place, so an exclusion or a policy change placed before it but arriving after can still undo it; on a device that pruned behind it, that stops the channel.
- **p2panda's store is pruned too.** Behind the horizon it pruned behind, each tick, a device prunes each device's log of the channel's space in its node's p2panda store to that device's cutline op, which stays. A device holding none of such a log takes it from the cutline op: CarbonDB's nodes vouch for where a space's application log starts (the fork's `NodeBuilder::log_start`), and keep application messages out of p2panda's causal order of a space's messages (`independent_application_messages`), so nothing waits on pruned ops; CarbonDB orders ops by its own shared order and judges a revoked device's ops by its own revocations. Each tick it also checks every log there starts no later than its cutline op, and stops the channel when one starts past it: a peer withheld the ops between. It checks p2panda's store, not its own log, since an op its receive check refused leaves a gap there that would let any member stop everyone's channel (`crate::nodes::store`).
- **A device catches up from a snapshot.** A device joining a channel holding nothing of it, or that stopped it because a horizon it pruned behind no longer holds, asks the channel's member devices for the last horizons they hold, on a connection of CarbonDB's own on the node's endpoint that proves each side's device key, answered only for member devices. It takes the newest horizon enough identities agree on: the policy's `verify_min`, at least the default, and no more than the member identities it can hear from. One of them builds the snapshot then, each replicated store as it stood at the horizon's `as_of`, and serves it as an iroh-blobs collection only that device may fetch, BLAKE3-verified and resumable. The device keeps it only when each store's cell hash is the one the endorsers signed and the horizon holds after the chain its `[channel]` keeps, counting member devices' endorsements only; when the policy that `[channel]` restores asks more identities to agree than did, it asks more devices first, so a policy can raise the bar and never lower it. It then replaces its replicated stores, drops the ops the cutlines cover from its log, runs the rest again, and records that it pruned behind the horizon. With no horizon decided yet, it replays from the origin (`crate::ops::snapshots`, `crate::nodes::snapshots`).
- **Not built:** telling the managers when no horizon can be minted; an always-on initiator a policy names.

## Watches

A watch re-runs its GET after every commit that wrote a table it read. Undoing ops in a rewind is such a commit, and so is every op that re-runs after it, so a watch may briefly show the state between them; once the rewind settles, it shows the settled state.

## Rules this depends on

- Handlers take time, ids and randomness from the op, never from the wall clock or a random source, so every replica draws the same values.
- No clock decides an op. A call does as much work as its service's quota allows, counted the same on every device, so an op over it is refused alike everywhere; only side effects are timed, and their answers, a timeout included, are recorded and replayed ([lifecycle.md](lifecycle.md#quota-and-timeouts)).
- A row's key comes from the op that creates it, never from SQLite, since a key SQLite assigns depends on the rows already there and can move after a rewind. The core refuses a service whose tables take their keys from SQLite.
- A handler that needs a value to be unique checks with a query, never with a constraint. A query is a read the in-place check sees; a unique key, a foreign key or `INSERT OR IGNORE` decides from rows already there without any read SQLite reports, and a write it refuses leaves nothing in the changeset, so a late op it refuses could keep a run that differs from its place and replicas would diverge. Constraints may stay as a backstop that never fires.
- All mutations go through the channel's log; each service's SQLite state is a fold of the ops addressed to it in the shared order.

## Not built yet

- What `cascade` does when a member is removed, and deleting a channel ([backlog](../stories/backlog/remove-member.md)).
- The paper key ([backlog](../stories/backlog/paper-key.md)) and proofs an identity publishes in its list ([backlog](../stories/backlog/public-identity-proofs.md)).
- Secure secret storage: dev and test keep keys in SQLite in plaintext, and production is meant to refuse to run without it.
- Moving a channel to another parent ([backlog](../stories/backlog/reassign-space-parent.md)), and a parent's rules on its children's members ([backlog](../stories/backlog/parent-rules-on-child-members.md)).
- Removing a service from a channel, and moving a service to a new version ([backlog](../stories/backlog/upgrade-package-version.md)).
- The `append` tag, with which a late insert-only op would apply in place even when a later op read its whole table; today an insert rewinds the later ops that read its whole table, such as a search by another column.
- Effects that need peers not built yet: changing the manage list, starting and stopping sync.
- Effects mediated by the WASM boundary for JS services; today a JS handler reaches effects through `effect` and `call`, and nothing stops it doing more.
- Consistent reads into sub-channels, whose members may not hold the parent: `callsync` reads stop at the channel's edge.
- Skipping the re-run of a reader for a change placed close in time before it.
