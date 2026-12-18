# How CarbonDB works

This is for contributors: how replicas keep the [guarantees](guarantees.md) whatever order ops arrive in, and where each mechanism lives in `crates/core/src/`. Terms are as [TERMS.md](TERMS.md) defines them; how ops travel is [sync.md](sync.md).

## Channels, logs and stores

- **One log per channel.** Every op addressed to any service in a channel, `[channel]` and `[@carbon]` included, sits in the channel's log, one SQLite file (`crate::ops::oplog`), beside the channel's horizon and pairing state (`crates/core/migrations/log/`).
- **One store per service.** Each service a channel names has a store on every device holding the channel: its tables; one row for each op addressed to it, pending from when the op is logged until a run settles it, then holding its outcome and result with its read set and changeset (`carbon_result`); the rows each op wrote by place (`carbon_write`); the rows each op read in the channel's other stores through `callsync` (`carbon_read`); and its cell hash's base (`carbon_base`). An op's transaction covers one store, and what became of it is read from there.
- **Only the core creates channels and stores,** by `[@carbon]`'s `create` effect, then names them through the channel's own calls: `POST [channel]/ref` and the new channel's `POST [channel]/origin`, or `POST [channel]/services`, signed with the op's device key (`sign`), which every replica checks. A synced channel's id is its p2panda space's; otherwise it derives from the op. A `[@carbon]` op that fails on its first run deletes what it created (`crate::services::carbon::spaces`).
- **`[@carbon]`'s ops replicate** like any op, with their recorded effects, so a replica never creates anything again: it loads what the channel's committed state names ([sync.md](sync.md#loading-channels)). The system's log never replicates.

### An identity's two channels

`POST [@carbon]/identity` is one op in the system log. It generates the first device's keys, keeps the secret in the system database, and sets up two channels by calls made as its effects; the identity is listed only once all of them applied, and if any fails, what it created is deleted (`crate::services::carbon::identities`).

| Channel | Holds | Who reads it |
|---|---|---|
| `identity:alice` | `[channel]`: its origin and one ref, to the personal channel, then sealed. `[list]`: the devices that act for the identity, with their key bundles. `[identity]`: its origin, each device's name and tags, and invitations to new devices | The identity's own devices; what `[list]` publishes, anyone who knows the identity |
| `personal:alice` | `[channel]`: refs to the channels the identity creates or joins, and the services it names; their data | The identity, and anyone it adds |

The identity's id is its list's, the hash of the list's origin naming the first device, so every replica recomputes it and it stays the same as devices come and go; each later device is listed by one already listed. Both channels' manage lists name the identity.

## The shared order

Every replica applies a channel's ops sorted by time, then device, then op hash (`crate::ops::clock`). Time comes from a hybrid logical clock in milliseconds that never goes backwards and takes in the time of every op received, so an op sorts after every op its author had seen. A received time at or above 2^53 ms is refused for good; one more than five minutes ahead of this device's wall clock is held until the clock catches up, so a peer's fast clock cannot drag every replica forward. p2panda's causal graph would not do instead: it still needs a tie-break, handlers need a real timestamp, and the order must work single-node and in tests.

## Applying an op

A store applies its first pending op in the shared order in a transaction of its own; when the handler settles, the core records the result, read set and changeset and commits, or rolls back and records the error with its read set (`crate::calls::dispatch`). An op is late when there are results for ops after it, as when a device comes back online or two devices write concurrently.

### A late op is tried in place first

The late op runs on today's state, and before it commits, the core compares its read and write sets with those of every op after it. It keeps the run when no later op wrote a row it read, read a row it wrote, or wrote a row it wrote: then applying it in place gives the same state as in order. Two people posting messages apply in place.

### Reading one row by its key

SQLite's authorizer reports tables read, never rows, so the core works out whether a statement reads just one (`crate::sql::lookup`, the only place sqlparser is used); whatever it cannot confirm counts as the whole table, so a mistake costs a rewind, never a wrong state. A statement reads one row only when it is one SELECT, UPDATE or DELETE of one table, with no join, subquery or CTE, whose WHERE clause is `column = value` terms joined by AND naming every primary key column; SQLite plans it as one search by the whole key, compared with BINARY collation; the table has no triggers; each bound value has its key column's type; and the authorizer saw the run read only that table.

### Otherwise the store rewinds

When the check fails, the run rolls back and the store rewinds (`crate::ops::rewind`): every later op in the store that read or wrote any of its tables is undone in one transaction, its changeset inverted, newest first, and its result and outcome forgotten; then the late op runs at its place and the undone ops after it, each checked in place again. Effects the late op's in-place run made stay on its row. A rewind stays within its store; other stores follow through [causes](#causes) and [consistent reads](#consistent-reads).

## Effects

Every replica re-runs every handler, but what a handler does outside its own tables happens once, on the op's first run (`crate::ops::effects`).

- **Recorded on the row.** Each effect's output, success or failure, is kept on the op's log row in the order the handler asked, when the first run settles, whatever its outcome; one still out then is recorded as unfinished. Every later run gets the recorded outputs in order; a run asking for more than the first run made gets an unreachable failure, the same on every replica. An effect declared `replicate = "always"` is made on every run instead.
- **Who may ask.** A package makes only the effects its `service.toml` declares under `[effects.<name>]`, and `call`, whose targets `calls` names; any other is refused with a 403. Of those, any service may make `call` and `fetch`; only `[@carbon]`, `create` and `sign`; only the builtins, `publish`, `invite`, `uninvite`, `welcome`, `request`, `unrequest`, `accept` and `revoke`. The `manage` and `sync` effects are in [p2panda-sync](../stories/p2panda-sync.md#todo).
- **`call`** logs an op addressed to the other service and records the answer it gave on this device. A `callsync` write is the same effect bound to its cause; a `callsync` read is no effect.

## Causes

A `callsync` write is logged bound to the caller's op, its cause, and follows it on every replica (`crate::ops::rewind`). It applies while its cause is still running, since the cause needs its answer. When what became of an op changes, each op its calls made is taken up again in its store, undone with every later op there that touched its tables, and run again at its place, where it fails while its cause has failed. A failed call fails its cause only if the caller's handler fails on it. An op is published only once it and every cause above it applied, so a failed cause's calls never leave the device.

## Consistent reads

A `callsync` read inside an op answers as of the op's place, on every replica (`crate::ops::reads`, `crate::store::as_of`).

- **Each row as it stood.** A store applies ops in arrival order, so no commit holds every row as it stood at a place; but one row's history is in order, since an op writing a row a later op already touched never fits in place. So each statement must look up one row by its whole key, and the core reads that row now and undoes, newest first, the changes of the ops placed after the reader, found through `carbon_write`. The statement runs unchanged against that row alone on a scratch connection declaring its table as the store does (`crate::store::scratch`). Why not a kept WAL: [decisions/wal-vs-changesets.md](decisions/wal-vs-changesets.md).
- **Only the reader waits,** until the service read has applied every op it holds before the reader's place; a reader of a stopped service stops too ([lifecycle.md](lifecycle.md#states)). A channel's call graph has no cycle, so the service read never waits on the reader.
- **Read again when it changes.** Each row read is recorded in the reader's own store (`carbon_read`), with a hash of the row as it stood, in the transaction that keeps the reader's result; when an op placed before the reader is applied or undone and changes one of them, the reader is taken up again, as a call is when its cause changes. Nested reads are as of the first reader's place.

## Revocations and access

Removing a member, leaving and revoking a device are `[channel]` ops whose `revoke` effect records a revocation: the identity, its kind, `member` or `device`, and for each device covered the highest seq of its p2panda log for the channel that the revoking device holds (`crate::nodes::removals`). A seq, not a time: a device's log only grows and cannot be backdated, but an op's time is its device's own word.

- **A removal covers every device of the identity,** those its list names and those the log holds ops from, and takes it off the members and manage list. Once a leave is published, the leaver's devices stop following the channel and delete their copies.
- **A channel takes one revocation of a device;** a later one fails. Of two managers removing each other, a removal not yet decided counts, so the later in the shared order wins everywhere.
- **p2panda follows:** a manager's device takes the revoked devices out of the space ([sync.md](sync.md#which-devices-hold-which-channels)); one it does not know of yet is denied all the same.

### The access rule

Revocations are read from the `revoke` outputs on log rows, which every replica holds alike; a table in `[channel]` would be undone by a rewind of an earlier `[channel]` op (`crate::ops::access`). Before an op applies, after its cause, the core denies it, `403 DENIED`, when a revocation whose op has not failed here covers its device past the op's seq and no welcome of its identity sits between them. When an op carrying a revocation or a welcome is logged, or what became of one changes, the ops whose outcome access now contradicts are taken up again (`crate::calls::access`). An op that failed on its own merits stands.

### Revocations follow the list

`DELETE [identity]/devices/:pubkey` revokes a device in the identity's list, which never names the identity's channels; each channel denies the device only once its own log has a revocation. So every device of the identity records `POST [channel]/revoke` in each channel it holds that lacks one (`crate::nodes::revocations`): the revoking device first, before the list's entry goes out; the others only after a sync with it, begun after reading the entry, has ended, or after ten minutes (`WAIT_FOR_REVOKER`). Two crossing cost nothing: the later fails.

## What stays on each device

An op's read set and changeset never travel: every replica computes them, a rewind changes them, and a peer could send false ones. What travels is the log row: the op, its first run's effects, and its cause.

### Each store's cell hash

Each store keeps a 32-byte multiset hash over ristretto255 of every cell its tables hold (table, row key, column, value), so devices can compare stores without rebuilding them (`crate::store::cells`): each cell hashes to a point and the hash is their sum, so cells are added and removed in any order. Each result keeps its op's change to the hash, and `carbon_base` holds setup's plus those of ops pruned, so the hash as of any place is read off the results (`crate::ops::results`). Local stores' hashes are never compared.

### Surviving a power loss

Logs and stores commit at `synchronous = NORMAL` by default, as `[sqlite] synchronous` in `carbondb.toml` says (`"normal"` or `"full"`): a commit is not synced to disk, so a power loss may take each file's last commits, each file on its own, though it never leaves one torn (`crate::store::Store::open`). The system database commits at `FULL`, as does every commit of what the device tells someone else, through `Store::on_disk`: an op made here, logged before its call is answered; its seq once published; the effects its first run made, on its row (a first run that made none records its empty list as other commits do); a horizon's promise and evidence, its pruning and a snapshot taken in; and a pairing's secret before its code is shown.

- **A result commits with what it depends on.** An op's outcome, result and `callsync` reads sit in its store and commit in one transaction, so a power loss keeps all of them or none.
- **An op received is acknowledged once its log is on disk.** Its p2panda message is acknowledged only after SQLite's WAL checkpoint of the log completes, at a frame's end or within half a second, which puts every earlier commit of the log in its database file (`crate::nodes::receive`); p2panda offers every message not acknowledged again when the device starts. An acknowledgement covers every earlier message of its author's log, so each release acknowledges only the newest message of each author, and a message that failed the check, kept as evidence, waits for the same release. A store may keep the result of an op its log lost; the op is logged again as it arrives, its result already at its place, so nothing runs again ([decisions/lost-log-rows.md](decisions/lost-log-rows.md)).
- **Each store is checked as it opens,** on every start (`crate::calls::recovery`): it prunes what its log was pruned behind; points again to the ops its log holds that it lost; and reconsiders an op whose outcome disagrees with its cause's, and a `callsync` reader whose row, read again as of its place, no longer hashes as it read it. As a channel's `[channel]` becomes ready, its access and horizons are checked again. Reconsidering is kept in memory between turns, so these checks also cover a crash.
- **What is on disk is checked on a simulated power loss.** A device writes on [LazyFS](https://github.com/dsrhaslab/lazyfs), a FUSE file system that loses every write not synced when it stops, until it is killed mid-write; every call it answered is there after it starts again (`crates/core/src/tests/lazyfs.rs`, a tool test run with a LazyFS build). The scenario replays lose each file's last commits by putting back copies of the files, to check what recovery makes of each loss (`crate::testing::scenarios`).

## Horizons

Without a bound, a channel's log, changesets and indexes grow forever and every op's place stays open to a late op. A horizon is a line in the shared order behind which every outcome is final and each device prunes its history.

### Why it works this way

- **Pruning must be agreed.** Once a device prunes below a point, an older op can no longer be applied there, so every replica must refuse it alike.
- **A position per device, not an arrival time.** One op reaches two replicas at different times, and clocks differ, so a bound by arrival would accept an op on one replica and refuse it on another. A horizon names, per device, the seq of the last op it covers, its cutline.
- **The writers vote.** A device that only reads has no vote, and an offline one writes nothing, so it can neither stall a vote nor be padded in.
- **At most one horizon after each,** since the losing side of two would already have pruned what it needs: agreement is single-decree Paxos, its rules adopted rather than invented.
- **Prior art.** Causal stability prunes once every member has seen an op, which one offline member halts; Cassandra's `gc_grace_seconds` rebuilds a node away longer than a grace period. A horizon is a grace period every replica agrees on through the log, making the order final as Bayou (Terry et al., 1995) did without its primary server.

### The mechanism

- **The chain is `[channel]`'s.** The origin is its first link, whose cutline covers the origin's device, so no horizon can refuse the origin it follows; `[channel]` takes a `POST [channel]/horizon` only when it follows the last link, moves `as_of` and every cutline forward, and carries a majority of its electorate, a pure function of the chain, the exclusions and the double signers known (`carbondb_svc_channel::horizons`).
- **Refusal.** Before an op runs, after its cause and before access, the core refuses it with `410 BEHIND_HORIZON` when a decided horizon's `as_of` is past its time and it comes after its device's cutline op, or the horizon names none for its device. An op that arrives again after this device pruned behind a horizon, at or before its device's cutline op there, is already part of this device's state: it is dropped, never logged or run (`crate::ops::prune::pruned_past`). Only a device that started from a snapshot receives one, from a peer that has not pruned yet. When the chain changes, ops it now refuses are taken up again (`crate::ops::horizons`).
- **Voting.** Each followed channel ticks every interval. A horizon is due when now less the window is past the last `as_of`, `min_ops` ops fall between, and every op before it has settled here. An initiator, in an order a hash of the last horizon draws, proposes cutlines and heads from its log over the last link's, so a device that wrote nothing since keeps its place though pruning dropped its ops (`crate::ops::horizons::held_after`), each store's cell hash as of `as_of`, and the managers. Voters endorse only a proposal matching what they hold, and only one per round, their promise, which later initiators adopt. Whoever gathers a majority mints the horizon. Messages travel signed on an ephemeral topic (`crate::nodes::voting`).
- **Pruning.** Once a horizon is decided, this device holds every log to its cutlines (or pruned it there already) and those ops have settled, it drops their log rows, outcomes, reads, results, pointers and `carbon_write` rows, folding their cell-hash changes into `carbon_base`; its own ops that did not apply stay, with their `[@error]` entries (`crate::ops::prune`).
- **Exclusion.** When a majority of the electorate never returns, two thirds of the last horizon's managers sign `POST [channel]/exclusion`, taking devices out of the next electorate; any later horizon whose electorate held one of them stops holding. A device that pruned behind it stops the channel, `503`, until it starts again from a snapshot.
- **p2panda's store** is pruned to each device's cutline op, which stays (`crate::nodes::store`). A device holding none of such a log takes it from the cutline op, since CarbonDB's nodes vouch for where a space's application log starts (the fork's `NodeBuilder::log_start`) and keep application messages out of the space's causal order (`independent_application_messages`). A log starting past its cutline op means a peer withheld ops, and stops the channel.
- **Snapshots.** A device joining, or one that stopped as above, asks member devices for their last horizons over a connection that proves each side's device key, takes the newest one at least `verify_min` identities agree on, and fetches each store as it stood at `as_of` as an iroh-blobs collection. It keeps the snapshot only when each store's cell hash is the one the endorsers signed, then runs the ops after the cutlines (`crate::ops::snapshots`, `crate::nodes::snapshots`).

## Op log examples

Each block is one channel's log in the order its ops run, whichever service each addresses. `->` notes an op's effects and the ops they log.

Alice founds her identity:

```
system
  POST [@carbon]/identity {slug:'alice', device:'laptop', services:['chat']}   # -> each op below

identity:alice
  POST [channel]/origin {kind:'identity', name:'alice', manage:[alice], horizons}
  POST [@carbon]/services {name:'list'}          # -> create, sign, callsync:
  POST [channel]/services {name:'list', service, package:'list', version, calls:[], signature}
  POST [@carbon]/services {name:'identity'}      # -> likewise names [identity], calls:['list']
  POST [identity]/origin {device:K1, name:'laptop', tags:['manage'], bundle}   # -> callsync:
  POST [list]/origin {device:K1, bundle}         # cause: the op above; alice's id is this list's
  POST [@carbon]/channel {kind:'personal', name:'alice', slug:'alice'}   # -> create, callsync:
  POST [channel]/ref {channel:personal:alice, kind:'personal', name:'alice', slug:'alice'}
  POST [channel]/seal

personal:alice
  POST [channel]/origin {kind:'personal', name:'alice', manage:[alice], horizons}
  POST [@carbon]/services {name:'chat'}          # -> names [chat]
```

Tom's laptop was offline when Alice removed him. His message sorts after the removal and past his laptop's seq in it, so every replica denies it, Tom's included once the removal reaches it:

```
channel:lobby
  DELETE [channel]/members/tom      # -> revoke {identity:tom, kind:'member', devices:{K7:41}}   applied
  POST [chat]/messages {text:'hi'}  # tom, from K7 at seq 42                                     denied, 403 DENIED
```
