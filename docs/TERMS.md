# Terms

The words CarbonDB's code, docs and plans use, each with one meaning. A term marked *not built* is agreed but the code still says otherwise.

## People and devices

- **Identity**: a person, logically. Its list records the device keys added to it, each listed by a device already listed, from the first, whose key its id is the hash of (Keybase's model): `[list]`, in the identity's own channel, publishes it, signed and readable by anyone who knows the identity, and the identity's id is its list's. `[identity]`, beside it, keeps what stays private: each device's name and tags, and invitations to new devices. The identity's own channel is shared by its own devices only, and points to its personal channel.
- **Device**: a physical machine acting for one identity, as its list names it. It generates its own keys, which never leave it; it signs, and authorizes subkeys. One machine holding several identities has separate device keys for each, so they cannot be linked. Its metadata (name, tags) is self-declared and kept privately in `[identity]`; no fingerprinting. Its own policy caps the access it takes on, so a pull-only device is a blind relay; when its host also runs an iroh relay, it is a relay device, giving its identity a relay URL too ([p2panda-sync.md](p2panda-sync.md#nodes-and-network)). A paper key is an offline device.
- **Personal channel**: where everything else of the person's nests, created with the identity, like `/home` beside `/`. It holds refs to the channels the identity creates or joins, and personal data. Others, such as a caretaker or someone holding power of attorney, may join it without being conflated with the identity.

## Channels and services

- **Channel**: a group of services, each named by a pet name such as `[chat]`, and the people given access to them. A call on a channel's handle resolves `[name]` through the channel, as candle-connect maps a name to a host. Channels nest through refs. A channel is not a tenant: a tenant holds many channels.
- **Service**: a module of tables and calls keyed by service key (`POST [chat]/messages`), shipped as a package with its `service.toml`. Its version is the hash of its package. Each service a channel names is one instance of a package, with its own SQLite file, its store; its ops sit in the channel's one log; many instances may run the same package. A service belongs to one channel.
- **Store**: a service's own SQLite file in its channel, holding its tables, each op's result, and the indexes of what each op wrote and read.
- **Registered services**: the packages an app registers in `main()` on every start with `carbon.services.add(name, impl)`. A device applies ops only for services whose package it has registered.
- **system**: the root, this device's local database and op log, holding what must be readable before any identity opens, such as the identities on this device and the spaces it holds. It is never replicated. Every channel is reached from it through refs, and `carbon` is its handle. Each channel has one handle.
- **Local service**: a service marked `[@name]`, the core's own, `[@carbon]` and `[@error]`, each running in every channel like any other, its ops replaying with their effects recorded; in the system, a local channel, it never replicates.
- **Builtin service**: a service CarbonDB ships with, `[channel]`, `[identity]` and `[list]`; only a builtin may ask for the effects that change who is in a channel or an identity.
- **[@carbon]**: the local service for this device's own CarbonDB, answering on `carbon` and on every channel's handle. It does what must happen once, on one device, with its keys or settings: founding and listing identities, creating channels and services, which only the core does, a new device asking to join an identity, and the status of this device's copy of a channel or service.
- **[@error]**: the local service holding every error on this device in a channel, in a store of its own: each op that did not apply here, with its log row, why, and who made the error, the core or the service; and each message that failed the receive check. The app watches it, as it would listen for uncaught exceptions, to tell its user and re-issue; it answers GETs only.
- **[channel]**: the core service running in every channel's own space, holding its origin, its services, refs, members, invitations and manage list, and the seal.
- **[identity]**: CarbonDB's own service for an identity's origin, the names and tags it gives its devices, and its invitations to new ones, running only in an identity's own channel. An app may name its own service `[identity]`, such as one holding roles, in another channel, since names resolve per channel; it registers the package under another name.
- **[list]**: CarbonDB's own service for facts a channel publishes to anyone who knows where to look: in an identity's own channel, the devices that act for it.
- **Origin op**: a channel's first op, `POST [channel]/origin`, carrying what the channel is: its kind, name and manage list. An identity's `POST [identity]/origin` names its first device.
- **Ref**: a pointer from a channel to another, written with `POST [channel]/ref`, or by creating or joining a channel. It grants nothing; access does. A channel has many refs, and a device finds channels by walking them from its identity's own channel, through its personal channel.

## Ops

- **Op**: a service call carried in a service's log, applied by every replica of the service in one shared order. Every op of a channel's services sits in the channel's one log; one made by another op's call is bound to it, its cause, and follows it. The system is a local channel, whose log never replicates.
- **Shared order**: the one order every replica applies a channel's ops in, by each op's place: its time on the shared op clock, its device, and its hash.
- **Run**: one application of an op's handler. Its first run makes its effects; every later run, a replay, gets their recorded outputs.
- **Cause**: the op whose call made another op in the same channel through `callsync`; the op it made is bound to it and follows it, undone when it is.
- **Frame**: the ops the syncs of a channel bring while they catch up, logged as they arrive and applied together, in the shared order, once every such sync has ended, or every frame limit while they go on: a budget for how stale a device's view may get, the channel's `frame_ms`, 200 ms by default and 5 s while the channel is joined.
- **Rewind**: what a late op, one that sorts before ops already applied, does to a store: the ops after it that touched the same tables are undone, newest first, and run again after it, each forgetting its outcome until it settles again.
- **Reconsider**: taking one op up again whose cause, or whose denial, changed: undone where it applied, with the later ops that touched its tables, and run again in order, keeping its last outcome until it settles again.
- **Effect**: what a handler does outside its own service's tables, such as calling another service or sending a request to the world outside. Made on the op's first run and recorded on its log row; replays get the recorded output. A service declares its effects in `service.toml`, `replicate = "never"` (the default) or `"always"`. Effects that need peers fail as unreachable until p2panda.
- **Watch**: a GET the core runs again whenever a commit writes a table it read, in its own service or in another it read through `callsync`, delivering each new answer.
- **Run state**: what a store is doing: initializing, idle, applying an op, or stopped by a local fault such as a full disk, which answers `503` and leaves ops pending until the store resumes.

## Access

- **Access**: `pull`, `read`, `write` or `manage`, given per channel; a member has it on every service in the channel. A device takes the lower of its identity's grant and its own policy.
- **Manage**: CarbonDB's own permission, per channel, listed on the origin op. CarbonDB maps it onto p2panda's Manage, which p2panda grants only to individual devices. With an empty list, no one may change the channel, and it dissolves when all its members leave.
- **Grant**: giving an identity access to a channel at a level, as a member. Welcoming an identity back ends a revocation of it as a member from the welcome's place on; a revoked device never comes back.
- **Revoke**: taking access away, by an op of the channel: removing a member, a member leaving, or revoking one device. Each makes a revocation.
- **Revocation**: what a revoking op records on its row in the channel's log, read alike by every replica: the identity, its kind, `member` or `device`, and for each device it covers the last seq of that device's log the revoking device held.
- **Denied**: what becomes of an op made past its device's revocation: it does not apply, and its error is `403 DENIED`. The core decides it again whenever the channel's revocations or welcomes change.

## Errors

- **Outcome**: what became of an op on this device: `applied`; `error`, its service or the core giving why in `[@error]`; or `denied`, the channel having taken its device's access away before it, which the core decides again whenever membership changes. Kept in the channel's log.
- **Error**: why an op did not apply, as `[@error]` keeps it: its status, code, message and details, and who made it (`by`), the core or the service whose handler failed the op, named as the channel names it (`[notes]`, `[@carbon]`).
- **Reserved code**: an error code only the core gives, `DENIED`, `BEHIND_HORIZON` or `PROTOCOL_ERROR`; a service failing with one fails as an internal error instead.
- **Receive check**: the check every message from another device passes before it becomes an op: its hash, its author, and that its device is listed. A message that fails it is kept in `[@error]` as a `PROTOCOL_ERROR` and never applies.
- **Reverted**: said of an error whose op a later run applied; `[@error]` keeps the entry with the time it was reverted, until the op fails again.
- **Re-issued op**: an op a person makes again from the input of one that did not apply. It is an op like any other, with nothing tying it to the one it replaces.

## Horizons

Built ([architecture.md](architecture.md#horizons)); what is not, in [horizons](../stories/horizons.md).

- **Horizon**: an op in a channel, endorsed by a majority of its electorate, behind which every outcome is final and history may be pruned. Named by the hash of its proposal.
- **Horizon policy**: a channel's settings for horizons, set at its origin, on by default, changed by a manager: `window_ms`, `interval_ms`, `min_ops`, `vote_period_ms`, `vote_min_intervals`, `vote_min_writers`, `verify_min` ([services.md](services.md#horizons)).
- **Window**: how far back ops stay live, 48 hours by default; a horizon's `as_of` is now less the window.
- **Chain**: the horizons a channel decided, each naming the one before it, starting at the origin, its first link.
- **Proposal**: what a horizon covers, fixed before anyone votes: the last horizon, `as_of`, the cutline, the heads, each replicated store's cell hash, the managers, and evidence of double signing.
- **Cutline**: per device, the seq of the last op a horizon covers. Ops above it timed before the horizon's `as_of` are refused alike on every replica.
- **Heads**: per device, the latest seq a proposal's initiator held, with the identity its ops carry; the electorate is counted from them.
- **Electorate**: the devices whose heads advanced in at least `vote_min_intervals` of the horizons within `vote_period_ms` of the last one, or the managers' devices when fewer than `vote_min_writers` did; never a device excluded or found signing twice. They endorse horizons.
- **Voting round**: single-decree Paxos among the electorate, one round after each horizon, on an ephemeral p2panda topic of the channel's.
- **Initiator**: a device that proposes in a voting round, in an order a hash of the last horizon draws, and gathers endorsements; whoever gathers a majority mints the horizon op.
- **Endorsement**: a device's signature over a proposal's hash and the horizon it follows.
- **Promise**: the one proposal a device endorses after a horizon, kept before its endorsement goes out; it hands that one to any later initiator.
- **Double signer**: a device found endorsing two proposals after one horizon; its two signatures are evidence a later horizon carries, and it votes no more.
- **Exclusion**: an op, signed by two thirds of the managers, taking devices out of a horizon's electorate when a majority never returns.
- **Prune**: dropping history behind a decided horizon: op log rows, changesets, and the indexes of what each op wrote and read. Tables stay. Each device keeps only its own ops that did not apply.
- **Snapshot**: a channel's replicated stores as they stood at a horizon's `as_of`, built by a device that holds them on request, from which a device catches up instead of replaying from the origin; kept only when each store's cell hash is the one the horizon's endorsers signed.
- **Cell hash**: a store's 32-byte multiset hash of every cell its tables hold (table, key, column, value), kept as each op's change to it, so its value at any place, a horizon's cutline included, is read off the results. Built ([architecture.md](architecture.md#each-stores-cell-hash)).
