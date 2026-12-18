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

This is the early phase of CarbonDB: we're still working out the API footprint, running through [performance testing](docs/performance.md), and making sure it fulfills its core promises.  **Please don't build put sensitive production data in CarbonDB until we are further along in our quality testing.**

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
- [ ] A manager removes a member and reverts their recent changes ([reverting a member](stories/revert-member.md)).
- [ ] Files shared in a channel ([file bindings](stories/file-bindings.md)).
- [ ] An app hears when a write fails after merge, in a form it already handles ([rejected after merge](stories/rejected-after-merge.md)).
- [ ] HTTP access for identities outside a channel, each seeing what its roles allow ([remote access](stories/remote-access.md)).
- [ ] Apps and CarbonDB upgrade without losing data: services move to new package versions ([upgrades](stories/upgrade-package-version.md)), packages are named across devices ([package names](stories/package-names.md)), and every release counts quotas alike ([runtime upgrades](stories/runtime-upgrades.md)).
- [ ] Every replica agrees in every case: backdated ops refused ([backdated ops](stories/backdated-ops.md)), crashes resumed ([crash recovery](stories/crash-recovery.md)), revocations and errors settled ([access and error cases](stories/access-and-error-cases.md)), stalled horizon votes reported ([horizon stalls](stories/horizon-stalls.md)), and calls only by the names a channel gives ([call by id](stories/call-by-id.md)).
- [ ] Keys kept in each platform's secure storage ([secure key storage](stories/secure-key-storage.md)).
- [ ] An independent security review ([security review](stories/security-review.md)).
- [ ] Each op held once on a device, shared by the op log and p2panda ([consolidate op storage](stories/consolidate-op-storage.md)).
- [ ] A device applies ops whose reads and writes do not overlap in parallel, on every core ([parallel apply](stories/parallel-apply.md)).
- [ ] Larger groups and harsh networks measured ([network testing](stories/network-testing.md)), on phones and across platforms ([mobile testing](stories/mobile-testing.md)), and over weeks of running ([soak testing](stories/soak-testing.md)).
- [ ] Apps in the browser, on mobile and on every desktop platform ([app bindings](stories/app-bindings.md)).

The API is currently in flux, and we don't have any support for data migrations from version to version.  Right now this should be considered experimental.  By the time we get to 1.0 we will have the proper facilities for data continuity.

## Learn more

- [docs/guarantees.md](docs/guarantees.md): what your services can rely on, and the rules they follow.
- [packages/carbondb/README.md](packages/carbondb/README.md): the JavaScript API apps use.
- [docs/services.md](docs/services.md): every builtin call, and the settings of a channel.
- [docs/wasm-services.md](docs/wasm-services.md) and [docs/lifecycle.md](docs/lifecycle.md): building a service, and how it is registered, started and bounded.
- [docs/comparisons.md](docs/comparisons.md): CarbonDB beside Firebase, PowerSync, Automerge, TinyBase, Holochain, Freenet and p2panda.
- [docs/internals.md](docs/internals.md) and [docs/sync.md](docs/sync.md): how replicas order, rewind and prune ops, and how ops travel over p2panda.
- [docs/prior-work.md](docs/prior-work.md): the papers and tools CarbonDB builds on, from Calvin to DCGKA.
- [docs/TERMS.md](docs/TERMS.md): the glossary.

## Development

`npm install` at the root installs the pre-commit hook (husky, from `.husky/`): a commit that changes `crates/core` measures the light performance loads into [docs/performance.md](docs/performance.md), a few minutes, and one that changes the workspace version in `Cargo.toml` measures the release-scale loads too, an hour or more. `HUSKY=0 git commit` skips it.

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

## FAQ

**How can SQL converge without CRDTs?** Every device applies a channel's writes in one total order, by a hybrid logical clock, and re-runs the same deterministic handlers on them, so each device's state is a function of the writes it holds ([the shared order](docs/internals.md#the-shared-order)). Nothing searches for a merge: a write's place in the order is fixed the moment it is made.

**What happens to writes I make offline?** Within the channel's window, CarbonDB resolves them automatically: each takes its place in the order and your service's rules run on it there, on every device alike. A write that arrives after the window is refused, and the app can rebase it: re-issue it at the present time ([horizons and pruning](docs/guarantees.md#horizons-and-pruning)).

**Why a 48-hour window?** It's a default, not a limit of the design. A longer window lets devices stay offline longer; a shorter one keeps less history and bounds how far back a late write can reach. A window closes only once its devices agree on a horizon and enough writes have gathered, so a quiet channel holds it open longer ([horizons](docs/internals.md#horizons)).

**Can merging blow up, as Darcs' patch merging could?** A late write re-runs at most the later writes in its own service, back to the last horizon, so the window bounds the cost. Devices coming back online are measured in [performance](docs/performance.md#devices-that-come-back-online), and the game workload stress-tests deep rewinds across services ([scenario replay](stories/scenario-replay.md)).

**Does it need a server or coordination?** No. Rules over shared state, such as a name claimed once or a balance that never goes negative, hold without coordination because every device orders the writes and re-runs the rules; the price is rewinds and a window ([invariant confluence](docs/comparisons.md#holochain)). Writes that must never conflict belong on a server.

**What stops a member from abusing a channel?** Every write runs within a quota of work counted alike on every device ([quota and timeouts](docs/lifecycle.md#quota-and-timeouts)), and a manager can remove a member, denying everything they write afterwards ([removal](docs/guarantees.md#channels-and-access)); reverting their recent changes is on the way to 1.0 ([reverting a member](stories/revert-member.md)).

**How much disk does it take?** Each write's history is kept for the window so late writes can rewind; after a horizon, devices prune it and keep only your services' tables ([performance](docs/performance.md#how-much-disk-a-channel-takes-over-time)).

**What do new members see?** Everything the channel holds now, as in a shared board: they join from a snapshot and can decrypt earlier data. Removing a member rotates the channel's key, so they read nothing written after; what they already received stays with them ([channels and access](docs/guarantees.md#channels-and-access)).

**Can I limit what a member reads?** Read access is membership: every member's device holds the whole channel. If you don't trust someone with the data, don't make them a member; give them HTTP access to just what their roles allow ([remote access](stories/remote-access.md)).

**How does it compare with other systems?** See [CarbonDB compared](docs/comparisons.md): Firebase, PowerSync, Automerge, TinyBase, Holochain, Freenet and p2panda. The research it builds on is in [prior work](docs/prior-work.md).
