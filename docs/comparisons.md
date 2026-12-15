# CarbonDB compared

This is for developers choosing between CarbonDB and systems they already know. CarbonDB fits a group, such as a team, a company or a family, that shares data and business rules with no server that can read the data: every member's device holds the whole channel, applies every write in one shared order and re-runs the service's own rules ([guarantees.md](guarantees.md)). It fits less well where the data is large or public, the group is open-ended, or devices stay offline longer than the channel's window.

## Firebase and Supabase

Hosted backends: the data lives on the provider's servers, or a database the developer runs, and rules or row-level security run there. They win on maturity, managed operations, queries across all of an app's data, built-in auth and storage for files, and apps open to anyone. The cost is that the operator can read every user's data, and a device that cannot reach the server can only work from its cache. CarbonDB has no server: each member's device is a full replica, a channel's ops travel encrypted between its members' devices, and a relay only forwards encrypted traffic.

## PowerSync and ElectricSQL

These sync a central Postgres, the source of truth, to local storage on each device, so an app reads locally and works offline, while the server decides what a write becomes. They win when there already is a Postgres, when one authority should settle conflicts, and when the data is too large for every device to hold. CarbonDB has no central database: the shared order and each service's handler, run on every replica, decide what a write becomes, so the data never has to pass through anyone else's server.

## Automerge and Yjs

CRDT libraries: concurrent changes merge automatically, in any order, with no server and no rewinding, however long a device was offline. They win on co-editing text and rich documents, where every edit should survive and no rule decides between them. They do not enforce business rules: any change that is valid on its own merges, so a rule over shared state, such as a name claimed once or a balance that never goes negative, cannot refuse it. CarbonDB keeps such rules by ordering every write and re-running the rules, at the cost of rewinds when an op arrives late and of refusing ops older than its window.

## Holochain

Both let a group share data without a server, each device validating what it accepts. Holochain checks an action only against what it names by hash and its author's own chain, so a valid action stays valid forever and late data is always accepted; CarbonDB checks an op against the state at its place in a shared order, so a rule can read anything in its service's tables, and an op can be refused when an earlier one arrives late.

| Rule | Holochain | CarbonDB |
|---|---|---|
| A post is by its author | yes | yes |
| Only a bookkeeper may post | as the author saw it | as of the post's place |
| A name is claimed once | no | yes |
| A balance never goes negative | no | yes |

Rules over current shared state cannot be kept without an order or coordination (invariant confluence: Bailis et al., *Coordination Avoidance in Database Systems*, 2014). Holochain gives them up to keep every check timeless; CarbonDB keeps them, and pays with rewinds and a window. Holochain wins on large, open networks, where it shards data across a DHT, and on late data, which costs the same whenever it arrives. CarbonDB wins in steady state, where a write is one local SQLite transaction and a read is a table read rather than a query built from links, and on rules over current state.

## p2panda

p2panda is the networking CarbonDB builds on ([sync.md](sync.md)): discovery, encrypted group spaces, signed append-only logs per device, and sync between peers. It leaves the data model to the application. CarbonDB adds services with SQL tables and handlers, a shared order across devices with rewinds when ops arrive late, effects made once and replayed, identities and channels with access and revocation, and horizons that bound history. p2panda wins when an application wants its own data model, such as a CRDT, or a smaller footprint than a database.
