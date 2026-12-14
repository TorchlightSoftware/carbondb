# Channels and services

The goal is to make setting up a project planning board, a CRM, or bookkeeping, as easy as starting a group chat.

To accomplish this, CarbonDB runs services, which implement an application's functionality. Services live together in channels, where they can call each other, and any member of a channel can call its services. How channels nest, reach each other and grant access is in [architecture.md](architecture.md); how a service starts and what a call waits for, in [lifecycle.md](lifecycle.md).

## Concepts

- **Identity**: a person, held privately by their own devices. It is a channel of its own, running `[list]`, which publishes the devices that act for it, and `[identity]`, and points to one other channel, the person's **personal channel**; it is never shared, and nothing else nests under it.
- **Personal channel**: where everything else of the person's nests by default. It can be shared, for a caretaker or a power of attorney.
- **Device**: one of a person's devices, acting for their identity, as the identity's list names it.
- **List**: facts a channel publishes, signed and readable by anyone who knows where to look, unlike the channel itself. An identity's list names the devices that act for it; its id is the identity's.
- **Channel**: a group of services, each named by a pet name such as `[chat]`, and the people given access to them.
- **Service**: a replicated app, complete with an API, a UI and SQLite storage.
- **Access**: an invitation to a channel carries `pull`, `read`, `write` or `manage` access, and a member has that access to every service in the channel. An identity can also set the most access each of its devices accepts.

## Making calls

A handle acts on a specific channel through a specific identity. `carbon` is the root system; an identity and its channels are reached through refs:

```js
const foocorp = carbon.ref('identity:alice').ref('personal:alice').ref('channel:foocorp')
await foocorp.call('POST [chat]/messages', {text: 'hi'})
```

A call on a handle reaches the service the channel names `[name]`; a name the channel does not name gets a 404. A GET is answered from this device's copy and never becomes an op. A write runs in one transaction in its service's own file: its queries answer at once, and its writes commit when the handler resolves or roll back when it fails. A call it makes to another service in the channel through `call` is a message, made once and recorded, and what that service did stays even when this call then fails; through `callsync`, a write follows this call and a read answers as of its place ([architecture.md](architecture.md#in-brief)). A write that fails on this device is never published.

### Watching

```js
const stop = foocorp.watch('GET [chat]/messages', render)
```

- An app renders tables through GETs, never ops. `watch` runs the GET, then again whenever a committed op writes a table the GET read. CarbonDB knows what a GET reads (SQLite's authorizer) and what an op writes (its session changeset), so any GET can be watched.
- A GET that reads another service through `callsync` chains: what that service reads, and any it reads in turn, joins the watch's read set, each table with its service's store, so a commit there runs the watch again. The watched service never sees the other's tables, and a table named `note` in one service is not `note` in another.
- A write's caller hears back once the watches its commit owes a run have run again, so a watched view already shows the write: those that read a table it wrote, and those in flight anywhere in its channel when it landed, which `callsync` may yet take to what it wrote, judged when they answer.
- When the GET fails, the listener receives `undefined` and the error, and the watch runs again after the next commit that writes what it read.
- Identity-level changes are GETs too, such as `GET [identity]/devices` on the identity's own channel; there is no separate event API.
- Not built: watches on the system handle, such as `GET [@carbon]/identities`; narrowing a watch from tables to rows; and re-running a watch once for a batch of synced ops, which needs replication.

## [@carbon]

A builtin service that manages cryptographic identities and system calls. On the system handle it runs in the system, a local channel; on a channel's handle, in that channel, as the handle's identity, its ops replaying on every replica of the channel with their effects recorded. It alone creates channels and services; what it records in a channel goes through that channel's own calls. On the system handle it is also where a new device asks to join an identity, since such a device holds no identity yet.

| Call | Input | Output |
|---|---|---|
| `POST [@carbon]/identity` | `slug`, `device` (this device's name), `services` (the personal channel's) | `{slug, id, channel, personal, device}`: a new identity, its first device, which its list names, its own and personal channels, and this device's public key |
| `POST [@carbon]/request` | | `{code, device, expires}`: on the system handle, this device asks to join an identity under a new key pair, and the code shows it, for a device already in the identity to scan with `POST [identity]/welcome`. Once welcomed, this device records the identity and loads it ([docs/sync.md](sync.md#joining)); single-node, `501 SINGLE_NODE` |
| `POST [@carbon]/accept` | `code` | `{device, expires}`: on the system handle, this device accepts an invitation `POST [identity]/invite` made, under a new key pair, asking the device that made it; single-node, `501 SINGLE_NODE` |
| `DELETE [@carbon]/requests/:device` | | `{}`: this device stops asking to join an identity |
| `POST [@carbon]/channel` | `kind`, `name`, `manage` (default: you), `slug`, `cascade`, `frame_ms` | `{channel, kind, name, slug, cascade}`: a new channel inside this one, which this one points to; `frame_ms` sets its frame limit, as `PUT [channel]/frame` does. Its horizons are on, under the default policy ([horizons](#horizons)), as they are in an identity's own channel |
| `POST [@carbon]/services` | `name`, `package` (default: the name) | `{name, service, version}`: a new service running the package, named `[name]` in this channel |
| `GET [@carbon]/identities` | | `[{slug, id, channel, personal, device}]`: the identities on this device |
| `GET [@carbon]/status` | `service` (optional) | `{name, access, sync, peers, state}` for a service, and `error` once stopped; for the channel, its own `state` and also `services: [{name, access, sync, state}]`. `state` is `initializing`, `idle`, `applying` or `stopped`. `access` is the acting identity's. `sync` is always `off` and `peers` always empty for now, whether or not this device syncs |
| `POST [@carbon]/sync/start`, `/sync/stop` | `service` (optional) | Not built: `503 UNREACHABLE` |

A code is a JSON token for the app to carry out of band, as a QR code or a copied text; CarbonDB carries none itself. Every code expires two days after it was made, and the device that made it must be online, and reachable where the code says, when the other side uses it.

## [@error]

A builtin local service in every channel holding every error on this device in that channel, in a store of its own. An app handles errors two ways: inline, from each call's own answer, or by watching `[@error]`, every error in the channel wherever it came from, as it would listen for uncaught exceptions.

Two kinds of entry land here, each written by the core as it happens:

- **An op that did not apply here** (`kind: "op"`): an error, its service or the core giving why, or denied, the channel having taken its device's access away before it (`403 DENIED`). An op of this device's a horizon refused, written offline past the channel's window, is listed as `410 BEHIND_HORIZON`, here only: the other devices drop theirs ([horizons](#horizons)). Such an op may have applied on its author's device and failed once other devices' ops landed ahead of it in the shared order, or failed on its first run. Every replica running the same version decides the same ops alike, the author's device included once its rewind re-runs them, so each finds them here. An op a later run applies stays listed, `reverted` the time this device applied it, until it fails again; an entry still standing has `reverted: null`.
- **A message that failed the check** every received op passes (`kind: "message"`, `400 PROTOCOL_ERROR`), which never became an op ([sync.md](sync.md#receiving)): kept as evidence, keyed by its p2panda operation hash, with its p2panda author, when it arrived, the signed operation, and which check it failed (`details.failed`).

Each entry says who made it, `by`: `"core"`, which refused an op before or instead of its handler (a denial, a cause that failed, a deadline that passed, a service version this device lacks) or failed a message, or the service whose handler failed the op, named as the channel names it (`"[notes]"`, `"[@carbon]"`). A service cannot fail with a code only the core gives, `DENIED`, `BEHIND_HORIZON` or `PROTOCOL_ERROR`: its call fails with a `500 INTERNAL_ERROR` saying so, and that is what this lists. Entries are this device's own record and never leave it. A watch on `[@error]` runs again whenever an entry is written, as on any service. The app decides what to do with each entry, since that depends on its domain and schema: tell its user, drop it, or re-issue an op's input as a new op. It answers GETs only; a write to it is refused, as any unknown call is.

| Call | Input | Output |
|---|---|---|
| `GET [@error]/all` | | `[{kind: "op", hash, key, input, author, device, version, time, service, cause, by, error: {status, code, message, details}, reverted} \| {kind: "message", hash, author, arrived, signed, by, error}]`: every entry, the ops in the shared order with their log rows, then the messages as they arrived |
| `GET [@error]/service/:name` | | The ops' entries for the service the channel names `[name]` (`@carbon` for `[@carbon]`) |

Not built: `GET [@error]/search`, naming the op whose arrival caused a refusal, and clearing a refusal once dealt with ([rejected after merge](../stories/backlog/rejected-after-merge.md)).

## [list]

A builtin service that publishes facts about its channel to anyone who knows where to look. Its ops record each fact in the channel, which stays private to its members, and publish it once, signed by the device whose op wrote it, to the list's stream: a p2panda stream, not encrypted, on a topic its id names. Its origin names its first author, and its id is the hash of that origin, so knowing a list reveals nothing of its channel. Every later author is listed by one already listed, so a reader traces each back to the origin and ignores whatever else anyone publishes on the topic.

In an identity's own channel it names the devices that act for the identity, each with its p2panda key bundle, and the identity's id is its list's: whoever receives an op from a device checks it against the list of the identity the op names, and a manager of a channel adds each member's devices as their lists name them ([docs/sync.md](sync.md#which-devices-hold-which-channels)). `[identity]` reaches it by `callsync`.

| Call | Input | Output |
|---|---|---|
| `POST [list]/origin` | `device`, `bundle` | `{id, device}`: written once, by the device it names |
| `POST [list]/authors` | `device`, `bundle` | `{device}`: an author, listed by an author already listed and not revoked |
| `POST [list]/revoke` | `device` | `{device, revoked: true}`: the device no longer acts for the list, as revoked by an author listed and not revoked; it is never listed again, so a device re-added comes back under a new key |
| `GET [list]/origin` | | `{id, device}` |
| `GET [list]/authors` | | `[{device, bundle, revoked_by}]`, in the order they were listed, each with the device that revoked it, if one did |

## [identity]

A replicated service shared between all the devices that belong to an identity: what it notes privately of each device its list names, and its invitations to new devices. Only the identity itself makes its POST, PUT and DELETE calls. Joining needs peers: single-node, inviting and welcoming fail with `501 SINGLE_NODE`.

| Call | Input | Output |
|---|---|---|
| `GET [identity]/origin` | | `{id, device}`: the identity's id, its list's, and its first device's public key, written when it was founded |
| `POST [identity]/invite` | `name`, `tags` | `{invitation, code, expires}`: an invitation for a new device to accept with `POST [@carbon]/accept`, noted with the name and tags the device will have. Only this device answers it, once |
| `GET [identity]/invitations` | | `[{invitation, name, tags, by, expires}]`: invitations not yet accepted, `by` the device that made each |
| `DELETE [identity]/invitations/:invitation` | | `{}`: cancels an invitation; its code no longer joins |
| `POST [identity]/welcome` | `code`, `name`, `tags` | `{pubkey, name, tags}`: welcomes the device a request code shows, noted with its name and tags and listed in the identity's list, and answers it with the identity. An accepted invitation becomes a welcome on the device that made it, with its `invitation` in place of the name and tags |
| `PUT [identity]/devices/:pubkey` | `name`, `tags` | `{pubkey, name, tags}` |
| `GET [identity]/devices` | | `[{pubkey, name, tags}]` |
| `DELETE [identity]/devices/:pubkey` | | `{pubkey, revoked: true}`: revokes a device lost or stolen: forgets its name and tags, and revokes it in the identity's list, once each channel the identity holds on this device has recorded `POST [channel]/revoke`; the identity's other devices record it in the channels they hold ([architecture.md](architecture.md#revocations-follow-the-list)). Single-node, `501 SINGLE_NODE` |

## [channel]

A channel mediates access to its services. `[channel]` is itself a replicated service, running in every channel, offering the controls and information that belong to that channel. Its members are identities, each at an access level; their devices are each identity's list's to say. Every POST but the origin, leaving and revoking one's own device needs `manage`, and a sealed channel refuses them all but revoking, which an identity's own channel takes too. Joining and parting need peers: single-node, inviting, accepting, requesting, welcoming, removing, leaving and revoking fail with `501 SINGLE_NODE`.

| Call | Input | Output |
|---|---|---|
| `GET [channel]/origin` | | `{kind, name, manage, frame_ms, horizons}`: what the channel is, written when it was created; `frame_ms` only once set; `horizons`, its horizon policy, only while it mints horizons |
| `PUT [channel]/frame` | `frame_ms` | `{frame_ms}`: the channel's frame limit, from 1 to 1000 ms, how long at most what a sync brings waits before it applies ([sync.md](sync.md#receiving)); 200 ms when none is set. Needs `manage` |
| `GET [channel]/horizons` | | `{policy, last: {hash, as_of, electorate}}`: the channel's horizon policy, null when it mints none, and the last link of its chain that holds, the origin before any horizon |
| `PUT [channel]/horizons` | a policy, or null | `{horizons}`: sets the channel's horizon policy, or turns horizons off. Every setting is above zero, and `interval_ms` under `window_ms`. Needs `manage` |
| `POST [channel]/horizon` | a proposal, `endorsements` | `{horizon, electorate}`: records a horizon its electorate decided, named by its proposal's hash; its voting round mints it. A `409` unless it follows the chain's last link; a `400` unless its `as_of` and every cutline move forward; a `403` unless a majority of its electorate endorsed it, each signature verified, or its evidence of double signing verifies. Needs no `manage` |
| `POST [channel]/exclusion` | `last_horizon`, `devices`, `signatures` | `{excluded, undone}`: takes devices out of the electorate of the horizon after a decided one, signed by two thirds of that horizon's managers, each through a device its heads show as theirs; a horizon already decided there whose electorate held one of them no longer holds, nor does any after it. Needs no `manage` |
| `POST [channel]/seal` | | `{sealed: true}`: the channel refuses every later POST |
| `POST [channel]/services` | `name`, `space`, `package`, `version`, `calls`, `signature` | `{name, service, version}`: names a service `[@carbon]` created, with the services it calls; only with the op's device key's signature over what it names, which only `[@carbon]` makes; a 409 when its calls would close a cycle among the channel's services ([architecture.md](architecture.md#calls-between-services)) |
| `GET [channel]/services` | | `[{name, service, package, version, calls}]` |
| `POST [channel]/invite` | `contact` (a label, optional), `access` (default `write`) | `{invitation, code, expires}`: an invitation for an identity to accept with `POST [channel]/accept`. Only this device answers it, once |
| `GET [channel]/invitations` | | `[{invitation, contact, access, by, expires}]`: invitations not yet accepted, visible to every member |
| `DELETE [channel]/invitations/:invitation` | | `{}`: cancels an invitation; its code no longer joins |
| `POST [channel]/accept` | `code` | `{request, expires}`: on the channel that will point to the one joined, by default the personal channel, accepts an invitation's code, asking the device that made it; once answered, a ref to the joined channel is written here |
| `POST [channel]/request` | | `{request, code, expires}`: on the channel that will point to the one joined, asks to join a channel, the code showing this identity for a manager to scan with `POST [channel]/welcome`; once welcomed, a ref to the joined channel is written here |
| `DELETE [channel]/requests/:request` | | `{}`: stops asking, whether by a request or an acceptance |
| `POST [channel]/welcome` | `code`, `access` (default `write`) | `{identity, access}`: welcomes the identity a request code shows as a member, and answers it with this channel. An accepted invitation becomes a welcome on the device that made it, with its `invitation` in place of the access |
| `GET [channel]/members` | | `[{identity, access}]` |
| `DELETE [channel]/members/:identity` | | `{identity, kind: "member", devices}`: removes a member from the channel and every service in it, and from its manage list: what its devices wrote up to what this device holds of each stays, and what they write past it is refused, until the identity is welcomed again ([architecture.md](architecture.md#removing-a-member-leaving-and-revoking-a-device)) |
| `POST [channel]/leave` | | `{identity, kind: "member", devices}`: you leave the channel, as removed by yourself; once it is published, your devices stop following the channel, delete their copies, and drop the refs your channels hold to it. Needs no `manage` |
| `POST [channel]/revoke` | `device` | `{identity, kind: "device", devices}`: revokes one of your own devices in this channel, past what this device holds of it, for good. The channel takes one revocation of a device: a second fails with `409 CONFLICT`. Your devices make it as your list revokes the device ([architecture.md](architecture.md#revocations-follow-the-list)). Needs no `manage` |
| `POST [channel]/manage` | `add` | Not built: `503 UNREACHABLE`. To add to the channel's manage list |
| `GET [channel]/manage` | | The channel's manage list |
| `POST [channel]/ref` | `channel`, `kind`, `name`, `slug`, `cascade` | `{channel, kind, name, slug, cascade}`: a pointer to another channel from this one. It grants nothing; a second ref to the same channel replaces the first |
| `GET [channel]/refs` | | `[{channel, kind, name, slug, cascade}]` |
| `GET [channel]/ref` | `kind`, `slug` | `{channel, kind, name, slug, cascade}`, or a 404 |
| `DELETE [channel]/refs/:channel` | | `{}`: drops this channel's ref to another |

`cascade` takes `remove`, where losing access to this channel removes access to the one it points to, and `delete`, where deleting this channel deletes that one, given `manage` there.

### Horizons

A channel's devices agree, every interval, on a horizon: a line behind which every outcome is final, which every replica refuses the same late ops behind, and each device prunes its history behind ([architecture.md](architecture.md#horizons)). Its policy, set at the origin and changed with `PUT [channel]/horizons`:

| Setting | Default | What it sets |
|---|---|---|
| `window_ms` | 48 hours | How far behind now a horizon's `as_of` sits: how long an op written offline may arrive late and still apply |
| `interval_ms` | 1 hour | How often a device looks whether a horizon is due |
| `min_ops` | 1000 | How many ops a horizon must cover that the last one did not |
| `vote_period_ms` | 7 days | How far back from the last horizon the horizons counted for the electorate reach |
| `vote_min_intervals` | 1 | In how many of those horizons a device's log must have grown for it to vote |
| `vote_min_writers` | 3 | How many such devices there must be before the managers' devices vote instead |
| `verify_min` | 3 | How many identities must agree on a horizon before a device catching up takes its snapshot, or every member identity it can hear from when there are fewer. A value below the default counts as the default |

An op made before a horizon's `as_of` that its device's log holds past the horizon's cutline is refused, `410 BEHIND_HORIZON`, by the core, on every replica, whichever arrived first; it was written offline past the window. It never changes back. Only the device that made it lists it in `[@error]`, for its app to drop or re-issue.

A device joining the channel, or one whose pruned history a late op undid, catches up from a snapshot of the stores at a horizon its peers hold, rather than replaying from the origin ([architecture.md](architecture.md#horizons)).

Not built: telling the managers when no horizon can be minted; naming an always-on device as the initiator.

## Not yet defined

- Upgrading a service to a new version ([upgrade package version](../stories/backlog/upgrade-package-version.md)).
- Where a person sets a device's policy, the most access it accepts.
- How an app's own service, such as a roles service, learns that a channel's members changed.
- What a contact holds, and links, directories or a relay registry for passing codes; for now a code is a JSON token the app carries out of band.
- Deleting a channel or a service, and what `cascade` does when a member is removed ([backlog](../stories/backlog/remove-member.md)).
