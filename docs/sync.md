# Sync: how devices carry ops over p2panda

This is for anyone working on how CarbonDB moves a channel's ops between devices: which p2panda node does what, how a channel's p2panda space comes to exist, what this device publishes and when, how lists publish which devices act for each identity, what it does with what arrives, how a device joins an identity and an identity a channel, and how a device comes to hold the channels it should. How replicas then reach the same state, whatever order ops arrive in, is [architecture.md](architecture.md).

What is built is the flow a person first takes: found an identity on one device, welcome a second device into it, add a service to the personal channel, and use it from both; and identities joining each other's channels, by invitation or by request, with each member's new devices following. The tests in `crates/core/src/tests/milestone.rs` run the first flow with two devices in one process, over mDNS alone, through a relay with mDNS off, and with a configured bootstrap, and the second with three devices through a relay. What comes next is planned in [stories/p2panda-sync.md](../stories/p2panda-sync.md).

## What p2panda gives, and what it does not

CarbonDB uses p2panda 0.8.2, on iroh 1.6.0, with one fix carried from a fork until p2panda releases it ([discovery](#discovery)):

- **Each log in order, not a causal order across logs.** Each device's log arrives in the order it was written, and an operation is held until the space's membership and key messages it depends on have arrived; nothing orders one author's operations after another's. A sync session sends whole logs one author after another, ordered by key, not by time, so an operation can arrive before an earlier one by another author that it depends on, moments later in the same sync. So CarbonDB frames what a sync brings ([receiving](#receiving)), and its shared order and rewind are still needed for operations that arrive in different syncs.
- **Space ids are p2panda's.** `Node::create_space()` picks the id itself.
- **Write access must be direct.** A device publishes into, or changes the members of, a space only as one of its direct members.
- **Acknowledgements.** With the explicit ack policy, operations not yet acknowledged are offered again when the stream reopens; an ack is a high-water mark per author log.
- **Own messages echo back**, marked as published here; publishing into a space answers no operation hash.
- **Credentials** are an Ed25519 signing key and an X25519 identity secret. They can be generated or deserialized, not built from keys given to p2panda.
- **No direct channel between two devices.** An ephemeral stream broadcasts signed, unstored messages to whoever subscribes to its topic, 4096 bytes by default.
- **Streams outside spaces.** A stream on a topic carries signed, unencrypted operations to whoever follows the topic, kept and synced like a space's, with no access control: each operation carries only its verified author.

## p2panda's pieces

| Piece | What it is | Starts | Ends |
|---|---|---|---|
| Node | One signing key, its SQLite store, its network stack | `spawn` | Dropped: p2panda has no shutdown call, so iroh closes its endpoint ungracefully ([p2panda#1268](https://github.com/p2panda/p2panda/issues/1268)) |
| Address book | Per node: every known node's id, its addresses, and which topics it holds | With the node | With the node |
| Discovery | Random walks over the address book; each step is a session with one node that swaps addresses and compares topics privately, revealing only topics both hold | With the node; walkers restart when this node adds a topic | With the node |
| Space | An encrypted topic with a member list (members are signing keys) | Creator: `create_space`; others: `space(id)` then wait to be added | `close` |
| Gossip overlay | Per topic: the neighbours this node exchanges with, seeded only from address-book nodes known to hold the topic | When the node subscribes to the topic, and again when the address book learns a new holder | When the node leaves the topic |
| Sync session | Per topic and neighbour: catches up on missing ops, then stays open and carries new ops live | When two nodes become gossip neighbours on the topic | When either leaves the overlay, or the connection fails (retried after 5s) |
| Ephemeral stream | An unlogged topic for short exchanges | `ephemeral_stream` | When dropped |

## Discovery

Two devices exchange a channel's ops only over a sync session for its space, and that session opens only once discovery has recorded, in each node's address book, that the other holds the space. Knowing where a device is, from pairing, is not enough. As released, a node that starts holding a space only restarts its discovery walkers, and a restarted walk begins at a bootstrap node; one that holds neither space teaches nothing, and the walker backs off 1–5s before it reaches the peer. With a bootstrap configured, a device waited 1–4s for each channel it newly held, and a new device's chain of channels (its identity's, then its personal channel) paid it each time.

CarbonDB builds against a fork carrying the fix, every p2panda crate patched in the root `Cargo.toml`: a node whose topics grow also runs a discovery session at once with every node in its address book it can reach, and each channel's first ops arrive in about 0.3s. It is proposed upstream as [p2panda#1643](https://github.com/p2panda/p2panda/pull/1643).

A new device without a bootstrap still waits several seconds to join an identity: its node is not reachable through its relay for about 3s after it starts, and a discovery session begun before then waits out its 3s timeout.

Other p2panda defects found while tracing this, proposed upstream and not carried: a gossip receiver that keeps polling its ended event stream ([p2panda#1644](https://github.com/p2panda/p2panda/pull/1644)), and a node starting one sync session per topic it holds with each new neighbour, whose concurrent sessions can deliver a log out of order so that ingest loses an operation ([p2panda#1645](https://github.com/p2panda/p2panda/pull/1645)); the second stalls a new channel in about 1 run in 5 of the three-device milestone test.

## Nodes

Each identity on a device runs one p2panda node, signing with its device key, with a store file of its own named by that key (`<device key>.p2panda.db`), since a device joining an identity starts its node before it knows which: a node takes one set of credentials, and identities on one device must stay unlinkable. A device's key pair is generated as p2panda credentials and kept, in p2panda's serialized form, as the device's secret in the system database, which no space ever holds (`crate::keys`). A node runs for each identity the system database lists, started by a watch on `GET [@carbon]/identities`, so at start and as identities are founded; an identity being founded starts its node first, since that node creates the p2panda spaces of its channels. A single-node CarbonDB (`mode = "none"`) runs no node.

Everything else of an identity sits in a directory of its own in the data directory, named by its id: the log of each channel it holds, and the store of each service there (`crate::channels`). Which channels this device holds is which logs are there.

Every node in the process runs on one multi-threaded tokio runtime of its own (`crate::nodes::runtime`), never on the core's thread, which runs SQLite, handlers and rewinds and would stall the network's timers and sync sessions. Whatever a node does reaches the core as a task on the core's thread awaiting it, the way any other thread's work wakes the core; the tests' task driver handles it the same way.

## Network settings

CarbonDB fixes its own network id, the explicit ack policy and the bind addresses. The TOML file's `[sync]` section names the rest, each optional:

- `relays`: iroh relays every identity's node on this device uses. An iroh relay helps open connections through NAT and forwards encrypted traffic; it holds no data and has no p2panda key. A relay named here serves every identity on the device, so whoever runs it sees their nodes connect from the same address and can link them.
- `bootstrap`: nodes to begin discovery from, each a node id and the relay that reaches it. Until an identity records a choice of its own, its node uses these.
- `mdns`: `active` (the default), `passive` or `off`.

CarbonDB names no relay or bootstrap of its own. Neither is needed on one LAN, where a code plus mDNS is enough; across networks a relay is, since without one a node is reachable only at an address its peer already knows. A pairing code stands in for bootstrap: it says where to reach the device that made it, through its relay, and names the bootstraps that device knows, which the device using it adds at once.

## Channels and their spaces

Each channel is one p2panda space, whose messages are the ops of the channel's one log, addressed to every service in it, `[channel]` and `[@carbon]` included: each as its log row holds it, with the effects its first run recorded and its cause. Each service keeps its own store, with its tables and a pointer to each op addressed to it (see [architecture.md](architecture.md)). A channel's members hold all its services.

A channel's id is its p2panda space's when this device syncs, and derives from the op that created it single-node; a service's store is named by an id derived from the op that created it. Only `[@carbon]` creates either, by its `create` effect, and then names what it created by the channel's own ops, `POST [channel]/services` or `POST [channel]/ref`, from which every replica reads the id. `[@carbon]`'s ops replay on every replica like any op, their effects' recorded outputs with them, so a replica creates nothing again: it holds what the channel's committed state names. When a `[@carbon]` op is refused on its first run, what its `create` effects made is deleted and its p2panda space no longer followed.

The system is a local channel, its log never published: it has no p2panda space.

## Lists

An identity's list says which devices act for it (`[list]`, [services.md](services.md#list)). Its entries are published to a p2panda stream on a topic the list's id names, signed by the device whose op wrote each and not encrypted, so anyone who knows the identity can follow it without being in any of its channels (`crate::nodes::lists`). Each node follows its own identity's list, which also serves it to others, and the lists of the identities it meets: whose ops it receives, and who are members of a channel it manages. It reads each stream from the start whenever it opens, and keeps what arrived in memory; a list's authors are read back from its entries in the channel's order, the origin first, each later author listed by one listed before it, so whatever else anyone publishes on the topic counts for nothing. Each author entry carries the device's p2panda key bundle, which a manager needs to add the device to a space. A single-node CarbonDB publishes nothing.

## Publishing

A channel's log is its outbox. After every commit in a synced channel, and when it is first followed, this device publishes its own ops that are publishable and not yet published, in the shared order (`crate::nodes::publish`): those whose outcome here is applied, and whose cause applied too, all the way up, so a failed cause's calls never leave the device. Once p2panda has published one, it hands it back to this device as its own, and the core records on its log row the seq p2panda gave it, its position in this device's p2panda log for the channel; an op with a seq is published. A rewind can make an op publishable late and out of log order, which the seq, given as p2panda publishes it, follows. A crash between publishing and recording publishes the op once more, and peers drop the duplicate by op hash.

## Receiving

Every message that arrives on a channel's space passes one check before its log, which decides whether it is an op at all (`crate::nodes::receive`); once it is, it takes the same path as every op, through `Carbon::receive`, and is acknowledged once its row is logged. One addressed to a service this channel does not name here yet waits in the log until it does, and the service's store takes it up when it opens. The check:

- recomputes the op's hash from its envelope and time;
- checks that its device is its p2panda author;
- checks that its device acts for its author identity, as the identity's list names it: its first device, whose key the identity's id derives from, or a device listed since. The receiving identity's node follows that list from then on.

Nothing more: the p2panda signature covers the effects, which the op's hash does not, and the version is checked when the op applies. What does not pass:

- A message that fails is kept as evidence in its channel's `[@error]` as a `400 PROTOCOL_ERROR`, a code only the core gives ([services.md](services.md#error)), never applied, and acknowledged once kept: keyed by its p2panda operation hash, since the op hash it claims is unproven and logging under it could block the genuine op, with the signed operation, its author, when it arrived and which check it failed.
- A message whose device is not yet listed is held, unacknowledged, and offered again after every commit and whenever a list's authors change, since the entry listing a newly welcomed device can arrive later; after two hours it fails as an unlisted device.
- A message more than five minutes ahead of this device's clock is held and offered again once the clock has caught up.

**What a sync brings is applied as one frame** (`crate::nodes::frames`). While any sync session of a channel is catching up, between p2panda's start and end of the sync, each op it brings is checked, logged and acknowledged as it arrives, but its store runs only once every such sync has ended, or ended failing, so the ops apply together, in the shared order, as a store always picks its pending ops, and none runs before an earlier op the same sync brings. p2panda hands on every operation a sync brought before its end. While the catching up goes on, the frame applies what it holds every frame limit, a budget for how stale the app's view may get: the channel's own, set with its origin or by a manager (`PUT [channel]/frame`, [services.md](services.md#channel)), 200 ms when none is set, and 5 s for a channel whose origin has not applied here yet, whose whole log is arriving as it is joined. Ops that arrive live, once the syncs have caught up, and this device's own calls apply at once; a call made during a frame applies what the frame holds so far, and what arrives after rewinds it at most once.

Each op logged from a message keeps the seq of its p2panda header, which revocations are counted in ([architecture.md](architecture.md#access)). An author's later messages wait behind one of theirs that is held, since an acknowledgement is a high-water mark per author log. A device's own published op that p2panda echoes back is already logged: its seq is recorded, and it is acknowledged at once.

## Loading channels

In the `ref` sync mode, the default, a node holds each identity's own channel, and every channel the channels it holds point to, with every service they name (`crate::nodes::load`). It watches `GET [channel]/refs` and `GET [channel]/services` on each channel it holds; a watch answers as soon as it is registered, so the same watches load everything at start and whatever appears later, as the ops naming it apply. A channel this device does not hold yet is created here and its p2panda space joined, which completes once a device of the identity adds this one; a service's store is opened, running the package registered under its name, and takes up what the channel's log addresses to it. The `all` and `manual` modes are not built.

## Joining

A device joins an identity, and an identity a channel, by pairing (`crate::nodes::pairing`): one side hands the other a code out of band, a JSON token the app shows as a QR code or text, and CarbonDB carries none itself (`crate::nodes::codes`). Either the joining side asks, showing a request code that a device already in scans to welcome it; or a device already in invites, and the joining side accepts its code. Both sides must be online and reach each other, which the code says how to: the node that made it, through its relay, and the bootstraps it knows. Every code carries a pairing secret, which names an ephemeral topic both sides then meet on, every message sealed with it; it expires after two days.

A pairing is one of three roles on a device, kept in the log of the channel it was made in (`carbon_pairing`), the system's for a device asking, so it runs again after a restart until it ends or expires:

- **Asking**: the joining side asks on the topic, again and again since nothing there is stored, until a device already in answers; then it records what it joined by an op. A new device asks under a key pair of its own, generated on its system handle by `POST [@carbon]/request` or `POST [@carbon]/accept`, on a node started under that key; once answered with the identity, its core records it by `POST [@carbon]/identity` with `joining`, its node becomes the identity's, and the `ref` sync mode loads the rest. An identity asks from one of its channels, by `POST [channel]/request` or `POST [channel]/accept`; once answered with the channel, its device writes a ref to it there by `POST [channel]/ref`, and the `ref` sync mode loads it.
- **Inviting**: the device that made an invitation, by `POST [identity]/invite` or `POST [channel]/invite`, waits on the topic for the joining side to ask, once, and then welcomes it by an op on the identity's or the channel's handle, `POST [identity]/welcome` or `POST [channel]/welcome` with the invitation, as though it had scanned a request code. A device asking says its p2panda member; an identity asking is welcomed only once its list names the device it asked from. Only that device answers an invitation, which keeps it to one use; cancelling it ends it there, and a welcome naming a cancelled or spent invitation is refused.
- **Answering**: `POST [identity]/welcome` or `POST [channel]/welcome`, by its `welcome` effect, has this device reach the joining side and answer its asks with the identity or the channel it joined. Welcoming a device also registers its key bundle with the identity's node and lists it in the identity's list; welcoming an identity records it as a member, and this device follows its list.

The effects these ops make (`invite`, `uninvite`, `welcome`, `request`, `unrequest`, `accept`, and `[list]`'s `publish`) only the builtin services may ask for. Each is made once, by the device that made the op, and replays with its output recorded.

## Which devices hold which channels

A channel records its members as identities, each at an access level, never their devices, which are each identity's list's to say. p2panda adds devices to a space one by one, and only a device at `manage` adds any, so a device of a manager of the channel, whenever it is online, follows each member's list and adds the devices it names that the channel's space lacks, at the member's access, registering each one's key bundle from the list first (`crate::nodes::members`): as the channel is followed, as its members change, and as a member's list changes. An identity's own and personal channels name the identity as their one member, at `manage`, so its devices add each other there the same way. It adds no device its list revoked, and takes out of the space the devices the channel's revocations cover ([architecture.md](architecture.md#removing-a-member-leaving-and-revoking-a-device)). Adding a device already added, or taking out one already out, changes nothing, so this also repairs what a crash cut short. It is best effort, relying on a manager's device being online, until p2panda lets an identity act as a group of its devices ([upstream group write](../stories/backlog/upstream-group-write.md)). The assignment policy that will place an identity's devices by their tags is planned in [stories/p2panda-sync.md](../stories/p2panda-sync.md).
