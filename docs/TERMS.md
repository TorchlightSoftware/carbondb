# Terms

The words CarbonDB's code, docs and plans use, each with one meaning.

## People and devices

- **Identity**: a person, or anyone else acting in CarbonDB. It has no key of its own: its id is its list's, the hash of the list's origin naming its first device ([internals.md](internals.md#an-identitys-two-channels)).
- **Device**: one identity on one machine: a key pair generated there, its secret kept in the system database; its public key names it. A machine holding two identities holds two devices, which nothing links.
- **Personal channel**: where everything else of the person's nests, created with the identity, like `/home` beside `/`. Others, such as a caretaker, may join it without being conflated with the identity.

## Channels and services

- **Channel**: a group of services, each named by a pet name such as `[chat]`, and the identities given access to them; one p2panda space with one log. It is reached by its kind and a kebab-case slug, such as `team:sales`; kind is a free label, `channel` by default, meaningful to CarbonDB only as `identity` or `personal`.
- **Service**: a module of tables and calls keyed by service key (`POST [chat]/messages`), one instance of a package in one channel, with its own store. Many instances may run the same package.
- **Package**: a WebAssembly component carrying its `service.toml`, registered under a name on every start with `carbon.services.add(name, package)`; its version is the hash of its bytes. A device applies ops only for services whose package it has registered.
- **Store**: a service's own SQLite file on a device: its tables, a row for each op addressed to it, pending until it settles with its outcome and result, and the rows each op wrote or read through `callsync`. The ops sit in the channel's log.
- **system**: the root, this device's local database and log, holding what must be readable before any identity opens, such as the identities here. It never replicates. `carbon` is its handle.
- **Builtin service**: `[channel]`, `[identity]` and `[list]`, which CarbonDB ships as components; only a builtin may make the effects that change who is in a channel or an identity.
- **Local service**: `[@carbon]` or `[@error]`, the core's own, in every channel without being named. Their stores are never compared or pruned.
- **[@carbon]**: the core's own service, host code, answering on `carbon` and every channel's handle: it founds and lists identities, creates channels and services, pairs new devices, and reports status. Its ops replicate like any op, what it does once recorded as effects.
- **[@error]**: the local service listing every op in its channel that did not apply on this device, and every message that failed the receive check. The core writes it outside ops; it answers GETs only ([services.md](services.md#error)).
- **[channel]**: the builtin in every channel holding its origin, services, refs, members, invitations, manage list, seal, frame limit and horizon chain.
- **[identity]**: the builtin in an identity's own channel holding its origin, its devices' names and tags, and its invitations to new devices. Names resolve per channel, so an app may name its own service `[identity]` elsewhere.
- **[list]**: the builtin publishing a channel's facts, signed, to anyone who knows where to look: in an identity's own channel, its devices.
- **Origin op**: a channel's first op, `POST [channel]/origin`: its kind, name, manage list and horizon policy.
- **Ref**: a pointer from a channel to another. It grants nothing; access does. A device finds channels by walking refs from its identity's own channel.

## Ops

- **Op**: a service call that writes, stamped with its author identity, device, time and service version, and named by a hash over these. Every op of a channel sits in its one log.
- **Log row**: an op as the log holds it and as it travels: the op, the effects its first run made, and its cause.
- **Shared order**: the order every replica applies a channel's ops in: time on the hybrid logical clock, then device, then hash.
- **Run**: one application of an op's handler. The first run makes its effects; later runs replay them.
- **Result**: what this device did with an op, kept in its store with its read set and changeset; never leaves the device.
- **Read set**: what an op read: one row when a statement looks it up by its whole primary key, otherwise each table read.
- **Changeset**: the rows an op changed, with old and new values, as a SQLite session records them: its undo record. Its rows are the op's write set.
- **Late op**: an op that sorts before ops this device already applied.
- **Rewind**: what a conflicting late op does to a store: the later ops that touched its tables are undone, newest first, and run again after it ([internals.md](internals.md#otherwise-the-store-rewinds)).
- **Cause**: the op whose `callsync` write made another op in the same channel; that op follows it.
- **Reconsider**: taking an op up again because its cause, its access, a horizon or a row it read through `callsync` changed: undone where it applied, and run again in order.
- **Effect**: what a handler does outside its own tables, such as calling another service or an HTTP request, declared in its `service.toml`: made on the first run, recorded on the log row, replayed after; or, declared `replicate = "always"`, made on every run.
- **Frame**: the ops a channel's syncs bring while they catch up, applied together in the shared order once the syncs end, or every frame limit (`frame_ms`, 200 ms by default, 5 s while the channel is joined) ([sync.md](sync.md#receiving)).
- **Watch**: a GET the core runs again whenever a commit writes a table it read, here or through `callsync`.
- **Run state**: what a store is doing: `initializing`, `idle`, `applying` or `stopped` ([lifecycle.md](lifecycle.md#states)).

## Access

- **Access**: `pull`, `read`, `write` or `manage`, given per channel; a member has it on every service in the channel.
- **Manage**: the access that changing a channel takes, listed on its origin. With an empty list, no one may change the channel.
- **Grant**: giving an identity access as a member, by a welcome. Welcoming it back ends its removal from the welcome on.
- **Revoke**: taking access away: removing a member, a member leaving, or revoking one device. Each records a revocation.
- **Revocation**: what a revoking op records on its log row: the identity, its kind, `member` or `device`, and for each device it covers the last seq the revoking device held.
- **Denied**: the outcome of an op made past its device's revocation, error `403 DENIED`.

## Errors

- **Outcome**: what became of an op on this device, kept with its result in the store it is addressed to: `applied`, `error` or `denied`.
- **Error**: why an op did not apply, as `[@error]` keeps it: status, code, message, details, and who made it (`by`), the core or the service.
- **Reserved code**: `DENIED`, `BEHIND_HORIZON` or `PROTOCOL_ERROR`, which only the core gives; a service failing with one fails as an internal error.
- **Receive check**: the check of a message from another device before it becomes an op: its hash, its author, and that its device is listed.
- **Reverted**: said of an error whose op a later run applied.
- **Re-issued op**: a new op made from the input of one that did not apply, with nothing tying the two.

## Horizons

How they work: [internals.md](internals.md#horizons); settings: [services.md](services.md#horizons).

- **Horizon**: an op endorsed by a majority of a channel's electorate, behind which every outcome is final and history may be pruned; named by its proposal's hash.
- **Horizon policy**: a channel's horizon settings, on by default, changed by a manager.
- **Window**: how far back ops stay live, 48 hours by default; a horizon's `as_of` is now less the window.
- **Chain**: the horizons a channel decided, each naming the one before it, from the origin.
- **Proposal**: what a horizon covers: the last horizon, `as_of`, cutlines, heads, each replicated store's cell hash, the managers, and evidence of double signing.
- **Cutline**: per device, the seq of the last op a horizon covers.
- **Heads**: per device, the latest seq the initiator held; the next electorate is counted from them.
- **Electorate**: the devices whose heads advanced in enough recent horizons, or the managers' devices when too few did; never one excluded or found signing twice.
- **Voting round**: single-decree Paxos among the electorate, one round after each horizon.
- **Initiator**: a device that proposes and gathers endorsements; whoever gathers a majority mints the horizon.
- **Endorsement**: a device's signature over a proposal's hash and the horizon it follows.
- **Promise**: the one proposal a device endorses after a horizon, kept before it goes out.
- **Double signer**: a device found endorsing two proposals after one horizon; it votes no more.
- **Exclusion**: an op signed by two thirds of the managers taking devices out of the electorate when a majority never returns.
- **Prune**: dropping history behind a decided horizon: log rows, outcomes, results and indexes. Tables stay.
- **Snapshot**: a channel's replicated stores as of a horizon, from which a device catches up instead of replaying from the origin.
- **Cell hash**: a store's 32-byte multiset hash of every cell its tables hold, readable as of any place.

## p2panda

- **Node**: one running p2panda peer with one signing key; CarbonDB runs one per identity on a device ([sync.md](sync.md#p2pandas-pieces)).
- **Log** and **seq**: an author's operations on one topic, numbered from 0. A device's seq in a channel is what revocations and cutlines count.
- **Space**: an encrypted topic whose members are signing keys. Each channel is one space.
- **Stream**: a signed, unencrypted topic outside any space. Each identity's list publishes on one.
- **Ephemeral stream**: a topic for signed messages never stored. Pairing and horizon voting use them.
