# Calls: the API reference

Every call an app or a service makes to CarbonDB's own services, and how an app reaches channels. What these calls guarantee is in [guarantees.md](guarantees.md); the words, in [TERMS.md](TERMS.md); how a service starts and what a call waits for, in [lifecycle.md](lifecycle.md).

## Making calls

A handle acts on one channel as one identity. `carbon` is the system handle; an identity's channels, and every channel nested in them, are reached through refs:

```js
const sales = carbon.ref('identity:alice').ref('personal:alice').ref('company:foo-corp').ref('team:sales')
await sales.call('POST [chat]/messages', {text: 'lunch?'})
sales.channel   // the channel's id
```

- **`ref(kind:slug)`** reads the channel's refs as committed, at once, and throws a 404 for a ref that is not there. The first `ref` from `carbon` sets the identity the handle acts as.
- **`call(key, input)`** reaches the service the channel names `[name]`, or a 404. A GET is answered from this device's copy and never becomes an op. A write resolves once applied here and once the watches it owes have run again.
- **`watch(key, fn)`** runs a GET, then again after every commit that wrote a table it read, here or through `callsync`; `fn` gets each answer, or `undefined` and the error. Any GET on any handle can be watched, such as `GET [@carbon]/identities` on `carbon`, `GET [identity]/devices` or `GET [@error]/all`; there is no separate event API.

An app needs only `configure`, `services.add`, `ref`, `call` and `watch`; everything else is a call, and what a call creates is reached through `ref`.

## [@carbon]

The core's own service, answering on `carbon` and on every channel's handle, about that channel, as the handle's identity. A code is a JSON token for the app to carry out of band, as a QR code or text; it expires after two days, and the device that made it must be online when it is used.

| Call | Input | Output |
|---|---|---|
| `POST [@carbon]/identity` | `slug`, `device` (this device's name), `services` (the personal channel's, each registered here, or a 400) | `{slug, id, channel, personal, device}`: a new identity, its first device, its own and personal channels, and this device's public key |
| `POST [@carbon]/request` | | `{code, device, expires}`: on `carbon`, asks to join an identity under a new key pair, for a device already in to scan with `POST [identity]/welcome` ([sync.md](sync.md#joining)) |
| `POST [@carbon]/accept` | `code` | `{device, expires}`: on `carbon`, accepts an invitation `POST [identity]/invite` made, under a new key pair |
| `DELETE [@carbon]/requests/:device` | | `{}`: this device stops asking to join an identity |
| `POST [@carbon]/channel` | `kind`, `name`, `manage` (default: you), `slug`, `cascade`, `frame_ms` | `{channel, kind, name, slug, cascade}`: a new channel nested in this one, which this one points to; needs `manage` here. Its horizons are on under the default policy |
| `POST [@carbon]/services` | `name`, `package` (default: the name) | `{name, service, version}`: a new service running a package registered on this device, named `[name]` in this channel; needs `manage`. A name already used, or `channel`, is refused with a 409, as is one whose calls would close a cycle; an unregistered package, with a 404 |
| `GET [@carbon]/identities` | | `[{slug, id, channel, personal, device}]`: the identities on this device |
| `GET [@carbon]/status` | `service` (optional) | `{name, access, sync, peers, state}` for a service, `error` once stopped; for the channel, its `state` and `services: [{name, access, sync, state}]`. `access` is the acting identity's; `sync` and `peers`: see [status](../stories/p2panda-sync.md#status) |
| `POST [@carbon]/sync/start`, `/sync/stop` | | See [sync modes](../stories/p2panda-sync.md#sync-modes) |

Single-node, `POST [@carbon]/request` and `POST [@carbon]/accept` fail with `501 SINGLE_NODE`.

## [@error]

A local service in every channel listing every error on this device in that channel, written by the core as each happens, for the app to watch as it would listen for uncaught exceptions ([guarantees.md](guarantees.md#how-an-app-learns-a-writes-final-outcome)). Entries never leave the device; it answers GETs only.

- **An op that did not apply here** (`kind: "op"`): an error, or `403 DENIED`. An op this device made that a horizon refused is listed as `410 BEHIND_HORIZON`, on this device only. An op a later run applies stays listed, `reverted` the time it applied, until it fails again; a standing entry has `reverted: null`.
- **A message that failed the receive check** (`kind: "message"`, `400 PROTOCOL_ERROR`) ([sync.md](sync.md#receiving)): kept as evidence, keyed by its p2panda operation hash, with which check failed in `details.failed`.
- **`by`** is `"core"`, which refused an op before or instead of its handler (a denial, a failed cause, a horizon, a deadline, a version this device lacks) or failed a message, or the service whose handler failed, as the channel names it (`"[notes]"`). A service failing with a reserved code fails with `500 INTERNAL_ERROR` instead.

| Call | Input | Output |
|---|---|---|
| `GET [@error]/all` | | `[{kind: "op", hash, key, input, author, device, version, time, service, cause, by, error: {status, code, message, details}, reverted} \| {kind: "message", hash, author, arrived, signed, by, error}]`: the ops in the shared order, then the messages as they arrived |
| `GET [@error]/service/:name` | | The ops' entries for the service the channel names `[name]` (`@carbon` for `[@carbon]`) |

## [list]

A builtin service that publishes facts about its channel, signed, on a p2panda stream its id names, for anyone who knows the id ([sync.md](sync.md#lists)). Its id is the hash of its origin, so knowing a list reveals nothing of its channel; every later author is listed by one already listed. In an identity's own channel it names the devices that act for the identity, with their key bundles, and its id is the identity's; `[identity]` writes it through `callsync`.

| Call | Input | Output |
|---|---|---|
| `POST [list]/origin` | `device`, `bundle` | `{id, device}`: written once, by the device it names |
| `POST [list]/authors` | `device`, `bundle` | `{device}`: an author, listed by an author already listed and not revoked |
| `POST [list]/revoke` | `device` | `{device, revoked: true}`: revoked by a listed author; never listed again, so a device re-added comes back under a new key |
| `GET [list]/origin` | | `{id, device}` |
| `GET [list]/authors` | | `[{device, bundle, revoked_by}]`, in the order listed |

## [identity]

A builtin service in an identity's own channel, shared by its devices: the name and tags it gives each device its list names, and its invitations to new devices. Only the identity itself makes its POST, PUT and DELETE calls. Single-node, inviting, welcoming and revoking fail with `501 SINGLE_NODE`.

| Call | Input | Output |
|---|---|---|
| `GET [identity]/origin` | | `{id, device}`: the identity's id and its first device's public key |
| `POST [identity]/invite` | `name`, `tags` | `{invitation, code, expires}`: an invitation for a new device to accept with `POST [@carbon]/accept`, noted with the name and tags it will have. Only this device answers it, once |
| `GET [identity]/invitations` | | `[{invitation, name, tags, by, expires}]`: invitations not yet accepted, `by` the device that made each |
| `DELETE [identity]/invitations/:invitation` | | `{}`: cancels an invitation |
| `POST [identity]/welcome` | `code`, `name`, `tags` | `{pubkey, name, tags}`: welcomes the device a request code shows and lists it. An accepted invitation becomes a welcome on the device that made it, with its `invitation` in place of the name and tags |
| `PUT [identity]/devices/:pubkey` | `name`, `tags` | `{pubkey, name, tags}` |
| `GET [identity]/devices` | | `[{pubkey, name, tags}]` |
| `DELETE [identity]/devices/:pubkey` | | `{pubkey, revoked: true}`: revokes a lost or stolen device in the list, once each channel the identity holds here has recorded `POST [channel]/revoke` ([internals.md](internals.md#revocations-follow-the-list)) |

## [channel]

The builtin service in every channel, holding what the channel is, the services it names, its refs, members, invitations and manage list. Every POST, PUT and DELETE needs `manage`, except the origin, `/leave`, `/revoke`, `/horizon` and `/exclusion`. A sealed channel refuses all of these but `/revoke`, `/horizon` and `/exclusion`. Single-node, inviting, accepting, requesting, welcoming, removing, leaving and revoking fail with `501 SINGLE_NODE`.

| Call | Input | Output |
|---|---|---|
| `GET [channel]/origin` | | `{kind, name, manage, frame_ms, horizons}`: what the channel is; `frame_ms` only once set; `horizons`, its policy, only while it mints horizons |
| `PUT [channel]/frame` | `frame_ms` | `{frame_ms}`: the channel's frame limit, from 1 to 1000 ms, how long at most what a sync brings waits before it applies ([sync.md](sync.md#receiving)); 200 ms when none is set |
| `GET [channel]/horizons` | | `{policy, last: {hash, as_of, electorate}}`: the horizon policy, null when it mints none, and the last link of its chain that holds |
| `PUT [channel]/horizons` | a policy, or null | `{horizons}`: sets the horizon policy, or turns horizons off. Every setting is above zero, and `interval_ms` under `window_ms` |
| `POST [channel]/horizon` | a proposal, `endorsements` | `{horizon, electorate}`: records a horizon its voting round decided. A `409` unless it follows the chain's last link; a `400` unless its `as_of` and every cutline move forward; a `403` unless a majority of its electorate endorsed it |
| `POST [channel]/exclusion` | `last_horizon`, `devices`, `signatures` | `{excluded, undone}`: takes devices out of the next horizon's electorate, signed by two thirds of the last horizon's managers; any horizon already decided after it whose electorate held one of them no longer holds |
| `POST [channel]/seal` | | `{sealed: true}` |
| `POST [channel]/services` | `name`, `space`, `package`, `version`, `calls`, `signature` | `{name, service, version}`: names a service `[@carbon]` created, only with the signature only `[@carbon]` makes; a 409 when its calls would close a cycle |
| `GET [channel]/services` | | `[{name, service, package, version, calls}]` |
| `POST [channel]/invite` | `contact` (a label, optional), `access` (default `write`) | `{invitation, code, expires}`: an invitation for an identity to accept with `POST [channel]/accept`. Only this device answers it, once |
| `GET [channel]/invitations` | | `[{invitation, contact, access, by, expires}]`: invitations not yet accepted |
| `DELETE [channel]/invitations/:invitation` | | `{}`: cancels an invitation |
| `POST [channel]/accept` | `code` | `{request, expires}`: accepts an invitation, on the channel that will point to the one joined, usually the personal channel; once answered, a ref is written here |
| `POST [channel]/request` | | `{request, code, expires}`: asks to join, on the channel that will point to the one joined, the code for a manager to scan with `POST [channel]/welcome`; once welcomed, a ref is written here |
| `DELETE [channel]/requests/:request` | | `{}`: stops asking, by a request or an acceptance |
| `POST [channel]/welcome` | `code`, `access` (default `write`) | `{identity, access}`: welcomes the identity a request code shows as a member, and answers it with this channel. An accepted invitation becomes a welcome on the device that made it |
| `GET [channel]/members` | | `[{identity, access}]` |
| `DELETE [channel]/members/:identity` | | `{identity, kind: "member", devices}`: removes a member, also from the manage list: what its devices wrote up to what this device holds stays; what they write past it is denied, until the identity is welcomed again |
| `POST [channel]/leave` | | `{identity, kind: "member", devices}`: you leave, as removed by yourself; once published, your devices stop following the channel and delete their copies |
| `POST [channel]/revoke` | `device` | `{identity, kind: "device", devices}`: revokes one of your own devices here, for good, as your list revokes it; a second revocation fails with `409 CONFLICT` |
| `POST [channel]/manage` | | See [managers](../stories/p2panda-sync.md#managers) |
| `GET [channel]/manage` | | The channel's manage list |
| `POST [channel]/ref` | `channel`, `kind`, `name`, `slug`, `cascade` | `{channel, kind, name, slug, cascade}`: a pointer to another channel. It grants nothing; a second ref to the same channel replaces the first. A slug is derived from the name when none is given, with `-N` added when taken among refs of its kind |
| `GET [channel]/refs` | | `[{channel, kind, name, slug, cascade}]` |
| `GET [channel]/ref` | `kind`, `slug` | `{channel, kind, name, slug, cascade}`, or a 404 |
| `DELETE [channel]/refs/:channel` | | `{}`: drops this channel's ref to another |

`cascade` takes `remove` and `delete`: how a removal or deletion reaches the channel a ref points to ([cascades](../stories/backlog/remove-member.md)).

### Horizons

A channel's horizon policy, set at its origin and changed with `PUT [channel]/horizons` ([guarantees.md](guarantees.md#horizons-and-the-window), [internals.md](internals.md#horizons)).

| Setting | Default | What it sets |
|---|---|---|
| `window_ms` | 48 hours | How far behind now a horizon's `as_of` sits: how long an op written offline may arrive late and still apply |
| `interval_ms` | 1 hour | How often a device looks whether a horizon is due |
| `min_ops` | 1000 | How many ops a horizon must cover that the last one did not |
| `vote_period_ms` | 7 days | How far back from the last horizon the horizons counted for the electorate reach |
| `vote_min_intervals` | 1 | In how many of those horizons a device's log must have grown for it to vote |
| `vote_min_writers` | 3 | How many such devices there must be before the managers' devices vote instead |
| `verify_min` | 3 | How many identities must agree on a horizon before a device catching up takes its snapshot, or every member identity it can hear from when there are fewer. A value below the default counts as the default |
