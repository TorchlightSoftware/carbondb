# Sync: how devices carry ops over p2panda

This is for contributors working on how a channel's ops move between devices. How replicas then agree whatever order ops arrive in is [internals.md](internals.md); p2panda's terms are in [TERMS.md](TERMS.md#p2panda).

## p2panda and our fork

CarbonDB builds on p2panda 0.8.3, on iroh 1.6.0, from the `carbondb` branch of our fork, [TorchlightSoftware/p2panda](https://github.com/TorchlightSoftware/p2panda/tree/carbondb), patched in for every p2panda crate in the root `Cargo.toml`: the release plus the changes CarbonDB needs ahead of upstream, each also offered upstream as a pull request.

What CarbonDB relies on, and works around:

- **Each log in order, not a causal order across logs.** A sync session sends whole logs one author after another, by key, so an op can arrive before an earlier one by another author it depends on. So CarbonDB applies what a sync brings as one frame ([receiving](#receiving)), and its shared order and rewinds handle ops that arrive in different syncs.
- **Write access must be direct.** A device publishes into, or changes the members of, a space only as one of its direct members.
- **Acknowledgements** are a high-water mark per author log; with the explicit ack policy, operations not acknowledged are offered again when the stream reopens. A device's own published messages echo back.
- **No direct channel between two devices.** An ephemeral stream broadcasts signed, unstored messages to whoever subscribes to its topic; CarbonDB's nodes allow gossip messages up to 256 KiB.

## p2panda's pieces

| Piece | What it is | Starts | Ends |
|---|---|---|---|
| Node | One signing key, its SQLite store, its network stack | `spawn` | Dropped: p2panda has no shutdown call, so iroh closes its endpoint ungracefully ([p2panda#1268](https://github.com/p2panda/p2panda/issues/1268)) |
| Address book | Per node: every known node's id, its addresses, and which topics it holds | With the node | With the node |
| Discovery | Random walks over the address book, each step swapping addresses and privately comparing topics with one node; with our fork, a node whose topics grow also checks in at once with every node it can reach | With the node | With the node |
| Space | An encrypted topic with a member list of signing keys | Creator: `create_space`; others: `space(id)`, then wait to be added | `close` |
| Gossip overlay | Per topic: the neighbours this node exchanges with, seeded from address-book nodes known to hold the topic | When the node subscribes to the topic | When the node leaves the topic |
| Sync session | Per topic and neighbour: catches up on missing ops, then carries new ops live | When two nodes become gossip neighbours on the topic | When either leaves the overlay, or the connection fails (retried after 5s) |
| Ephemeral stream | An unlogged topic for short exchanges | `ephemeral_stream` | When dropped |

Two devices exchange a channel's ops only over a sync session for its space, which opens only once discovery has recorded in each node's address book that the other holds the space; knowing where a device is, from pairing, is not enough.

## Nodes

Each identity on a device runs one p2panda node, signing with its device key, with a store file of its own (`<device key>.p2panda.db`), since identities on one device must stay unlinkable. The key pair is generated as p2panda credentials and kept in the system database (`crate::keys`). A node runs for each identity the system database lists, started by a watch on `GET [@carbon]/identities`. A single-node CarbonDB (`mode = "none"`) runs no node.

Everything else of an identity sits in a directory named by its id: the log of each channel it holds and the store of each service there (`crate::channels`). Nodes run on a multi-threaded tokio runtime of their own (`crate::nodes::runtime`), never on the core's thread, which runs SQLite and handlers and would stall the network's timers.

## Network settings

CarbonDB fixes its own network id, the explicit ack policy and the bind addresses. The TOML file's `[sync]` section names the rest, each optional:

- `mode`: `ref`, the default, which loads channels by their refs ([loading channels](#loading-channels)), or `none`, single-node.
- `relays`: iroh relays every identity's node on this device uses, to open connections through NAT and forward encrypted traffic. One relay serves every identity on the device, so whoever runs it sees their nodes connect from the same address.
- `bootstrap`: nodes to begin discovery from, each a node id and the relay that reaches it.
- `mdns`: `active` (the default), `passive` or `off`.

CarbonDB names no relay or bootstrap of its own. On one LAN a code plus mDNS is enough; across networks a relay is needed. A pairing code stands in for bootstrap: it names the relay reaching the device that made it, and the bootstraps that device knows.

## Channels and their spaces

Each channel is one p2panda space, whose messages are the ops of the channel's one log, each as its log row holds it, with its recorded effects and its cause. A channel's members hold all its services. A synced channel's id is its space's; how `[@carbon]` creates channels and names them is in [internals.md](internals.md#channels-logs-and-stores). When a `[@carbon]` op fails on its first run, the spaces its `create` effects made are no longer followed. The system has no space.

## Lists

An identity's list says which devices act for it (`[list]`, [services.md](services.md#list)). Its entries are published to a p2panda stream on a topic the list's id names, signed and not encrypted, so anyone who knows the identity can follow it (`crate::nodes::lists`). Each node follows its own identity's list, which also serves it to others, and the lists of the identities whose ops it receives and of the members of channels it manages, reading each stream from the start when it opens. Each author entry carries the device's key bundle, which a manager needs to add the device to a space.

## Publishing

A channel's log is its outbox. After every commit in a synced channel, this device publishes, in the shared order, its own ops not yet published whose outcome here is applied and whose causes applied too (`crate::nodes::publish`). When p2panda echoes one back, the core records the seq it was given on its log row; an op with a seq is published. A crash in between publishes the op once more, and peers drop the duplicate by op hash.

## Receiving

Every message that arrives on a channel's space passes one check before its log (`crate::nodes::receive`): its op hash is recomputed, its device must be its p2panda author, and its device must act for its author identity as the identity's list names it. Then it takes the same path as every op, through `Carbon::receive`, and is acknowledged once logged and the log is on disk ([internals.md](internals.md#surviving-a-power-loss)), keeping the seq of its p2panda header, which revocations count. The p2panda signature covers the effects, which the op hash does not; the version is checked when the op applies.

- **A message that fails** is kept as evidence in `[@error]` as `400 PROTOCOL_ERROR` ([services.md](services.md#error)), keyed by its p2panda operation hash, never applied, and acknowledged with the messages logged, once the log is on disk.
- **A message whose device is not yet listed** is held and offered again after every commit and whenever a list changes, since the entry listing a new device can arrive later; after two hours it fails.
- **A message more than five minutes ahead** of this device's clock is held until the clock catches up. An author's later messages wait behind one that is held.

**What a sync brings is applied as one frame** (`crate::nodes::frames`). While any sync session of a channel is catching up, each op it brings is checked, logged and acknowledged as it arrives, but its store runs only once every such sync has ended, so the ops apply together in the shared order. While catching up goes on, the frame applies what it holds every frame limit: the channel's `frame_ms` (`PUT [channel]/frame`), 200 ms by default, or 5 s while the channel's origin has not applied here, as when it is joined. Ops that arrive live, and this device's own calls, apply at once.

## Loading channels

In the `ref` mode a node holds each identity's own channel and every channel the channels it holds point to, with every service they name, by watching `GET [channel]/refs` and `GET [channel]/services` on each (`crate::nodes::load`). A channel not held yet is created here and its space joined, which completes once a device of the identity adds this one; a service's store is opened and takes up what the log addresses to it.

## Joining

A device joins an identity, and an identity a channel, by pairing (`crate::nodes::pairing`): one side hands the other a code out of band, a JSON token the app shows as a QR code or text (`crate::nodes::codes`). Either the joining side asks, showing a request code that a device already in scans to welcome it; or a device already in invites, and the joining side accepts its code. Both sides must be online and reach each other, which the code says how to. Every code carries a pairing secret naming an ephemeral topic both sides meet on, every message sealed with it, and expires after two days.

A pairing takes one of three roles on a device, kept in the log of the channel it was made in (`carbon_pairing`), so it resumes after a restart until it ends or expires:

- **Asking**: the joining side asks on the topic until a device already in answers. A new device asks under a key pair of its own, on a node started under that key; once answered, it records the identity by `POST [@carbon]/identity` with `joining`, and its node becomes the identity's. An identity asks from one of its channels; once answered, it writes a ref to the joined channel there.
- **Inviting**: the device that made an invitation waits for the joining side to ask, once, then welcomes it with the invitation. An identity asking is welcomed only once its list names the device it asked from. Only that device answers an invitation, which keeps it to one use.
- **Answering**: a welcome's `welcome` effect answers the joining side with the identity or channel it joined. Welcoming a device also lists it in the identity's list; welcoming an identity records it as a member, and this device follows its list.

## Which devices hold which channels

A channel records its members as identities, never their devices, which are each identity's list's to say. p2panda adds devices to a space one by one, and only a device at `manage` adds any, so a device of a manager of the channel, whenever it is online, follows each member's list and adds the devices it names that the space lacks, at the member's access (`crate::nodes::members`): as the channel is followed, as its members change, and as a member's list changes. An identity's own and personal channels name the identity as their one member, at `manage`, so its devices add each other there. It adds no device its list revoked, and takes out the devices the channel's revocations cover. Each step is idempotent, so this also repairs what a crash cut short. It relies on a manager's device being online.
