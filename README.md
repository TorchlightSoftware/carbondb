# CarbonDB

A database for p2p apps that care about data custody and privacy.

## Guarantees

- **REST and SQL.** You write REST-compatible services that talk to SQLite. SQL transactional semantics are available across all services running in a channel. This allows traditional RBAC and business logic to be applied.
- **Your backend runs on your users' devices.** Devices sync peer to peer and encrypted end to end. Servers are optional to increase throughput and availability, but they can't read your data.
- **Your rules hold everywhere.** Every replica applies the same writes in the same order, re-running your handlers, so they reach the same state, offline included.
- **Explicit side effects.** Service code is executed in a WASM sandbox; all side effects are declared up front. Each runs once, and only its result is synchronized to peers.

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

We're looking for enthusiasts in the decentralized/p2p space who care about personal autonomy, privacy, and censorship resistant tools.  If that's you:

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

1.0 will target an app with Keybase's basics: identities across devices, finding people, private messages and team chat, shared files, and proofs of who someone is.

- [x] Identities that span devices: add a device by scanning a code from one you already have, and revoke a lost one.
- [x] Channels shared between identities, by invitation or by request, each member at an access level (pull, read, write or manage), with revocation and sealing.
- [x] Services written in Rust or JavaScript, run as WebAssembly components on every member's device.
- [x] Every replica applies the same ops in the same order and reaches the same state, rewinding when a late op arrives.
- [x] Effects (`call`, `callsync`, `fetch`) made once and replayed, and watches that re-run a read when what it read changes.
- [x] History kept bounded: horizons, snapshots and pruning.
- [x] Sync over [p2panda](https://p2panda.org), and Node bindings for apps.
- [ ] Find a person by name, through relay servers that hold public directories ([finding people](stories/finding-people.md)).
- [ ] Send a private message or an invitation to someone you share no channel with, and sign and verify as an identity ([sign, verify and encrypt](stories/sign-and-verify.md)).
- [ ] Proofs that an identity owns its accounts elsewhere ([public proofs](stories/public-identity-proofs.md)), and a paper key to recover it ([paper key](stories/paper-key.md)).
- [ ] Messages reach people who were offline, made reliable by always-on relay devices ([p2panda sync](stories/p2panda-sync.md#nodes-and-network)).
- [ ] Teams within companies: a removal reaches every team, and a manager deletes a channel or a service ([removing members](stories/remove-member.md)).
- [ ] Files shared in a channel ([file bindings](stories/file-bindings.md)).
- [ ] An app hears when a write fails after merge, in a form it already handles ([rejected after merge](stories/rejected-after-merge.md)).
- [ ] HTTP access for identities outside a channel, each seeing what its roles allow ([remote access](stories/remote-access.md)).
- [ ] Apps and CarbonDB upgrade without losing data: services move to new package versions ([upgrades](stories/upgrade-package-version.md)), packages are named across devices ([package names](stories/package-names.md)), and every release counts quotas alike ([runtime upgrades](stories/runtime-upgrades.md)).
- [ ] Every replica agrees in every case: backdated ops refused ([backdated ops](stories/backdated-ops.md)), crashes resumed ([crash recovery](stories/crash-recovery.md)), revocations and errors settled ([access and error cases](stories/access-and-error-cases.md)), stalled horizon votes reported ([horizon stalls](stories/horizon-stalls.md)), and calls only by the names a channel gives ([call by id](stories/call-by-id.md)).
- [ ] Keys kept in each platform's secure storage ([secure key storage](stories/secure-key-storage.md)).
- [ ] An independent security review ([security review](stories/security-review.md)).
- [ ] Each op held once on a device, shared by the op log and p2panda ([consolidate op storage](stories/consolidate-op-storage.md)).
- [ ] Larger groups and harsh networks measured ([network testing](stories/network-testing.md)), on phones and across platforms ([mobile testing](stories/mobile-testing.md)), and over weeks of running ([soak testing](stories/soak-testing.md)).
- [ ] Apps in the browser, on mobile and on every desktop platform ([app bindings](stories/app-bindings.md)).

The API is currently in flux, and we don't have any support for data migrations from version to version.  Right now this should be considered experimental.  By the time we get to 1.0 we will have the proper facilities for data continuity.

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
- [docs/](docs/): how what is built works. [stories/](stories/): what 1.0 needs, one file per story; [stories/backlog/](stories/backlog/) for after.
- [perspectives/](perspectives/): reviews and position notes from contributors.

Terminology follows the [Vision for Decentralized Web](https://github.com/bitmage/vision-for-decentralized-web) wiki.
