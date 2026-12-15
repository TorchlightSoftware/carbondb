# Services should sync over p2panda

Status: agreed — next, fetching packages from peers

Syncing channels between devices and identities is built, as [docs/sync.md](../docs/sync.md) describes: one node per identity, publishing from the channel's log, the receive check, frames, loading in the `ref` sync mode, joining an identity or a channel by a code, and each identity's list; removals, horizons and snapshots are in [docs/internals.md](../docs/internals.md). What follows comes next.

## TODO

### Nodes and network

- A node's iroh relays should also come from its identity's relay devices: a relay device is a pull-only device of the identity whose host also runs an iroh relay, so adding it gives the identity both at one address, and it serves only its own identity.
- An identity should choose its own bootstraps, from those the TOML file offers or others, and use them to fill its address book and find public channels. A configured bootstrap is also a well-known place to post invites, identities and cryptographic claims; to hold what is posted, it runs CarbonDB and holds the spaces it is posted in. Where an identity records its choice is to decide; its node uses the bootstraps the TOML file offers.

### Receiving

- If an identity's list later names a device whose messages failed the receive check as an unlisted device, they should be offered again from the signed operations its channel's `[@error]` keeps. That needs a way to decode a kept operation's body again, which p2panda encrypts towards the space's members.

### Managers

- `POST [channel]/manage` should add managers through the `manage` effect, making each managing device a direct Manage member of the channel's space.

### Sync modes

- `manual`: the app should load channels itself, with `POST [@carbon]/sync/start` and `/sync/stop`, through the `sync` effect. `all`: to define. `ref` is the mode built today.
- Unloading should remove this device's copy of a channel or a service, the reverse of loading it, with full cleanup: its log and its services' stores, its node no longer following its space, and its sync bookkeeping. p2panda has no per-space delete, so its store would keep the encrypted ops.

## Open

### The assignment policy

- Where a service declares its tags: in its `service.toml`, or elsewhere.
- What the default policy assigns, such as the access a device without matching tags gets.
- When else the policy runs (a tag changed, a channel joined) and which device carries out those p2panda changes, once.
- Whether the existing `manage` device tag becomes one input to the policy, or stays separate.

### Checking received ops

- How a channel policy turns the evidence `[@error]` keeps into consequences, squelching or banning a device or identity past a threshold, and who carries them out. A failed hash or author check is the same on every replica, which receives the same signed operation, so such a policy can act on the same evidence everywhere.

### A sync API of CarbonDB's own

- Whether CarbonDB keeps a sync API of its own, independent of the transport, with p2panda one transport over it ([manual sync](backlog/manual-sync.md)).

### Fetching packages

- How a device learns which package a service runs and fetches its bytes from peers, and how it checks them against the version the service's ops carry. Fetching a package from peers should be the first step of a service's start whenever this device hasn't registered it, bounded by its startup timeout like the rest, in place of `PACKAGE_UNAVAILABLE`.

### Contacts

- What a contact holds, and links, directories or a relay registry for passing pairing codes, beside the JSON token an app carries out of band.

### Status

`GET [@carbon]/status` should report, without waiting on the network, in place of the fixed `sync: "off"` and `peers: []` and the access it reads from `[channel]`'s manage list (`crates/core/src/services/carbon/mod.rs`):

- `sync`: `off` when this node does not follow the channel, `waiting` when it follows it and nothing has arrived, `on` once it has.
- `access` as the acting identity holds it, now that p2panda access is per device and CarbonDB speaks in identities.
- `peers`: the devices this one has synced the channel with, and when. It cannot know peers it has never met.

## Build order

1. Fetching packages from peers.
2. The assignment policy in full.
3. Status and peers.
