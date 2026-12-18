# CarbonDB compared

Most systems on this page either rely on a central server as the single source of truth, or ask developers to model their data as commutative ops or CRDTs, an architecture that can be difficult to build apps around. CarbonDB keeps the model most developers already know: services that read and write SQL tables, with business rules checked inside transactions, without needing a central server.

## Firebase and Supabase

Hosted backends: the data lives on the provider's servers, or a database the developer runs, and rules or row-level security run there. They win on maturity, managed operations, queries across all of an app's data, built-in auth and storage for files, and apps open to anyone. The cost is that the operator can read every user's data, and a device that cannot reach the server can only work from its cache. CarbonDB has no server: each member's device is a full replica, a channel's ops travel encrypted between its members' devices, and a relay only forwards encrypted traffic.

## PowerSync and ElectricSQL

These sync a central Postgres, the source of truth, to local storage on each device, so an app reads locally and works offline, while the server decides what a write becomes. They win when there already is a Postgres, when one authority should settle conflicts, and when the data is too large for every device to hold. CarbonDB has no central database: the shared order and each service's handler, run on every replica, decide what a write becomes, so the data never has to pass through anyone else's server.

## Automerge and Yjs

CRDT libraries: concurrent changes merge automatically, in any order, with no server and no rewinding, however long a device was offline. They win on co-editing text and rich documents, where every edit should survive and no rule decides between them. They do not enforce business rules: any change that is valid on its own merges, so a rule over shared state, such as a name claimed once or a balance that never goes negative, cannot refuse it. CarbonDB keeps such rules by ordering every write and re-running the rules, at the cost of rewinds when an op arrives late and of refusing ops older than its window.

## TinyBase

A reactive object store for local-first apps: JavaScript objects held in memory, queried through its own API rather than SQL, and synced as a CRDT in which the last write to each value wins ([TinyBase](https://tinybase.org/)). It is designed for reactive UIs in the browser: a fast working copy of an app's data, which persisters save to storage chosen elsewhere, such as IndexedDB or SQLite. Middleware can check or reshape each row as it is written, locally or by sync. It does not offer SQL, and does not keep rules across rows consistent between peers.

## Holochain

Like CarbonDB, it lets a group share data without a server, each device validating the data it holds. Unlike CarbonDB, Holochain's ops are commutative. This has advantages for throughput, but means it can't support SQL like semantics:

> Rules over current shared state cannot be kept without an order or coordination (invariant confluence: Bailis et al., *Coordination Avoidance in Database Systems*, 2014).

Holochain elects not to support such rules; CarbonDB supports them through SQL, and pays with rewinds and a window.

Other consequences of the Holochain design:

- a valid action stays valid forever, and late data is always accepted
- data is spread across a DHT, which suits large, open networks
- conflicting actions stand unresolved by the protocol: the app sorts them out

## Freenet

A global peer-to-peer network: a contract's state is held by whichever peers sit near its key, strangers included. In contrast CarbonDB keeps a channel's data only on its members' devices, encrypted end to end between them. Freenet is more suited for open data anyone can find by key.

Like Holochain, Freenet makes its ops commute: each contract is a WebAssembly program whose state merges in any order, as a CRDT does ([contracts](https://freenet.org/build/manual/components/contracts/), [whitepaper](https://freenet.org/pdf/freenet-whitepaper.pdf)). That rules out SQL transactions whose writes depend on what they read. CarbonDB's services are WebAssembly too, but each one queries and updates SQL tables, with business rules enforced inside transactions.

## p2panda

p2panda is the networking library CarbonDB builds on ([sync.md](sync.md)).  It provides discovery, encrypted group spaces, signed append-only logs per device, and sync between peers.  We chose p2panda because it implements the CRDT transport primitives we need, while leaving us free to define our own state model.  CarbonDB adds services with SQL tables and handlers, a shared order across devices with rewinds when ops arrive late, effects made once and replayed, identities and channels with access and revocation, and horizons that bound history.
