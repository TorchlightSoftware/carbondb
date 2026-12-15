# CarbonDB

A database for p2p apps that care about data custody and privacy.

## Guarantees

- **REST and SQL.** You write REST-compatible services that talk to SQLite. SQL transactional semantics are available across all services running in a channel. This allows traditional RBAC and business logic to be applied.
- **Your backend runs on your users' devices.** Devices sync peer to peer and encrypted end to end. Servers are optional to increase throughput and availability, but they can't read your data.
- **Your rules hold everywhere.** Every replica applies the same writes in the same order, re-running your handlers, so they reach the same state, offline included.
- **Explicit side effects.** Service code is executed in a WASM sandbox; all side effects are declared up front  Each runs once, and only its result is synchronized to peers.

## Our purpose

- To make p2p apps as easy and familiar to build as traditional client/server software.
- To promote free speech, personal autonomy, and private custody of data.
- To promote an economic model that serves the individual rather than selling their attention and data to the highest bidder.

## Code

A service is a WebAssembly component built from Rust or JavaScript: a `setup` that makes its tables, and handlers keyed by [service key](https://www.npmjs.com/package/@tlsft/service-key) that run SQLite queries and return JSON. A call from the `[chat]` service in [packages/services/chat/src/index.js](packages/services/chat/src/index.js):

```js
'POST [chat]/messages': {
  handler: ({input, op, env: {db}}) => {
    const {text} = parse(MessageInput, input)
    const id = op.id()
    db.run('INSERT INTO message (id, author, text, sent_at) VALUES (?, ?, ?, ?)', [id, op.author, text, op.time])
    return {id}
  }
},
```

An app calls it on a channel, and watches what it reads ([the full setup](packages/services/chat/test/chat.test.js)):

```js
await lobby.call('POST [chat]/messages', {text: 'hello'})
lobby.watch('GET [chat]/messages', render)
```

## Is it right for you?

We're looking for entheusiasts in the decentralized/p2p space who care about personal autonomy, privacy, and censorship resistant tools.  If that's you:

- Please join our [Signal Chat](https://signal.group/#CjQKIACgKLa3LVwTbQhXnqITifbLykFn0E2bYGvAfNEQNuisEhB9N-TvaQxxUlSmgTy-pnhB) and tell us why you're interested in CarbonDB, and how we can support your goals and needs.
- Please take it for a spin, see if it's appropriate for the kinds of apps you want to build.
- We welcome feedback, pull requests, and links to apps you've built!
- Introductions to funding, partnerships, and companies and communities who find this work valuable.
- Anyone who wants to organize events, work on marketing & promotion, or hack on the code with us.

This is the early phase of CarbonDB: we're still working out the API footprint, running through performance testing, and making sure it fulfills its core promises.  **Please don't build put sensitive production data in CarbonDB until we are further along in our quality testing.**

**CarbonDB is not designed for:**

- **Large files.** A value is at most 2 MB, and every member device holds its channel's data. For large files, consider keeping them in a content-addressed store and putting the hash in a CarbonDB row.  We may add further support for blobs as the system evolves.
- **A write that must never conflict,** such as a seat booking or the last item in stock. These writes should still be hosted on traditional server software. Writes in CarbonDB happen optimistically, and a write can fail after merging changes, such as when a manager has revoked your position but wasn't online to sync it at the time.
- **Big Data** This is not an efficient or desirable architecture for aggregating a billion customers into a single store, or running machine learning algorithms on them.
- **Character-level co-editing of text.** A text focused CRDT such as Yjs or Automerge fits that better; see [how CarbonDB compares](docs/comparisons.md).

**One trade-off to set per channel:** a channel's window (48 hours by default) is how late a write made offline may arrive and still apply. A longer window serves devices that stay offline longer, and keeps more history before it's pruned.

## Road to 1.0

- [x] Identities that span devices: add a device by scanning a code from one you already have, and revoke a lost one.
- [x] Channels shared between identities, by invitation or by request, each member at an access level (pull, read, write or manage), with revocation and sealing.
- [x] Services written in Rust or JavaScript, run as WebAssembly components on every member's device.
- [x] Every replica applies the same ops in the same order and reaches the same state, rewinding when a late op arrives.
- [x] Effects (`call`, `callsync`, `fetch`) made once and replayed, and watches that re-run a read when what it read changes.
- [x] History kept bounded: horizons, snapshots and pruning.
- [x] Sync over [p2panda](https://p2panda.org), and Node bindings for apps.
- [ ] HTTP access for identities outside a channel, each seeing what its roles allow ([remote access](stories/backlog/remote-access.md)).
- [ ] Keys kept in each platform's secure storage.
- [ ] An independent security review.
- [ ] Larger groups and harsh networks measured ([network testing](stories/backlog/network-testing.md)).
- [ ] More app bindings: the browser and mobile.

The API may still change before 1.0, and each release before it starts from fresh data.

## Learn more

- [docs/guarantees.md](docs/guarantees.md): what your services can rely on, and the rules they follow.
- [packages/carbondb/README.md](packages/carbondb/README.md): the JavaScript API apps use.
- [docs/services.md](docs/services.md): every builtin call, and the settings of a channel.
- [docs/wasm-services.md](docs/wasm-services.md) and [docs/lifecycle.md](docs/lifecycle.md): building a service, and how it is registered, started and bounded.
- [docs/comparisons.md](docs/comparisons.md): CarbonDB beside Firebase, PowerSync, Automerge, Holochain and p2panda.
- [docs/internals.md](docs/internals.md) and [docs/sync.md](docs/sync.md): how replicas order, rewind and prune ops, and how ops travel over p2panda.
- [docs/TERMS.md](docs/TERMS.md): the glossary.

## Development

`npm test` runs everything: the Rust tests, a native build, the JS services built into components, and the JS and end-to-end tests. It needs Rust and Node 22. After changing a builtin service, ServiceBindings or the `[chat]` package, `scripts/build-components` rebuilds the committed components; it needs the `wasm32-wasip2` target (`rustup target add wasm32-wasip2`), and Node to rebuild `[chat]`.

## Repository

- [crates/core/](crates/core/): the `carbondb` crate, the Rust core: `calls/` (the one path every call takes, deadlines, watches), `channels/` (each channel's one log and its services' stores), `ops/` (the shared order, rewind, effects, horizons, pruning), `store/` and `sql/` (SQLite), `nodes/` (p2panda), `wasm/` (the host every service runs on), `app/` (how an app reaches the core), and `services/` (the registry, `[@carbon]` and `[@error]`). The builtins it embeds are committed in `builtins/`.
- [crates/service-bindings/](crates/service-bindings/): ServiceBindings, the toolkit a Rust service builds with, and the `carbondb:service` WIT world every service exports.
- [crates/services/](crates/services/): the builtin services `[channel]`, `[identity]` and `[list]`, built as components by [scripts/build-components](scripts/build-components).
- [crates/node/](crates/node/): the core's Node bindings, through napi-rs.
- [packages/carbondb/](packages/carbondb/README.md): `carbondb`, the JS runtime apps use.
- [packages/services/chat/](packages/services/chat/): `@tlsft/carbondb-svc-chat`, the `[chat]` service.
- [docs/](docs/): how what is built works. [stories/](stories/): what comes next, one file per story; [stories/backlog/](stories/backlog/) for later.
- [perspectives/](perspectives/): reviews and position notes from contributors.

Terminology follows the [Vision for Decentralized Web](https://github.com/bitmage/vision-for-decentralized-web) wiki.
