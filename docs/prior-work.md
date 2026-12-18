# Prior work CarbonDB builds on

Here you will find the computer science behind CarbonDB's implementation.

See also:

- [internals.md](internals.md): how it works
- [comparisons.md](comparisons.md) how it compares to other systems

## The approach

CarbonDB is a deterministic database run peer to peer. Every write is an op, and every device holding a channel runs the channel's ops in one shared order through the same deterministic handlers, so devices that hold the same ops reach the same state with no commit protocol between them. Calvin showed that a database built this way needs no coordination at commit. CarbonDB takes the order from a hybrid logical clock that each device stamps as it writes, offline included, so a device applies an op as soon as it has one. When an op arrives that sorts before ops already applied, the store rewinds: it undoes the later ops through their SQLite changesets and runs them again after it.

That order is what lets a service keep any rule over shared state. Invariant confluence names which rules survive concurrent writes on their own and which need the writes ordered; CarbonDB orders every write, so every rule a handler can state holds on every replica, and a late op whose rows no later op touched applies in place without a rewind. CRDTs and local-first software set the goals: data on its users' devices, writes that work offline, and replicas that converge without a server.

Rewinds reach back only so far. A channel's writers agree on horizons by single-decree Paxos; behind one, every outcome is final and devices prune their history. Devices compare their stores through a multiset hash of every cell, which each write and each undo updates on its own. Ops travel over [p2panda](https://p2panda.org/learn), built on [iroh](https://www.iroh.computer/design) for connections, encrypted by a group key agreed through DCGKA.

## Ordering and execution

- **[Calvin: Fast Distributed Transactions for Partitioned Database Systems](https://cs.yale.edu/homes/thomson/publications/calvin-sigmod12.pdf)** (Thomson, Diamond, Weng, Ren, Shao, Abadi; SIGMOD 2012). A sequencing layer fixes the order of each 10 ms epoch of transactions before any replica runs them, and every replica then runs them deterministically, so replicas agree without two-phase commit. Its pieces map onto CarbonDB's:
  - Deterministic execution in an agreed order is how every CarbonDB replica reaches the same state ([the shared order](internals.md#the-shared-order)).
  - Epochs are CarbonDB's frames: what a sync brings is logged and then run together.
  - Calvin's lock manager runs transactions whose read and write sets do not overlap at once; [parallel apply](../stories/parallel-apply.md) brings that to a store.
  - Calvin logs only its inputs and recovers by replaying them from a checkpoint. CarbonDB's log holds inputs and their effects; the read sets and changesets beside them exist for rewinds, and each device computes its own.
  - Calvin fixes its order before execution, in one datacenter, with data partitioned across machines; CarbonDB executes before its order is final, so devices can write offline, and every device holds a whole channel.
- **[Logical Physical Clocks and Consistent Snapshots in Globally Distributed Databases](https://www.cse.buffalo.edu/~demirbas/publications/hlc.pdf)** (Kulkarni, Demirbas, Madappa, Avva, Leone; OPODIS 2014). The hybrid logical clock: physical time that never goes backwards and takes in every time received, so an event sorts after everything its author had seen. CarbonDB orders ops by it, then by device and op hash, and holds an op stamped more than five minutes ahead of the local clock until the clock catches up ([the shared order](internals.md#the-shared-order)).
- **[Block-STM: Scaling Blockchain Execution by Turning Ordering Curse to a Performance Blessing](https://arxiv.org/abs/2203.06871)** (Gelashvili et al.; PPoPP 2023). Runs transactions in parallel against a preset order, validates each run against those before it, and runs again what a conflict invalidated. CarbonDB's read and write sets are known only once an op has run, as Block-STM's are, so [parallel apply](../stories/parallel-apply.md) follows it.

## Consistency

- **[Conflict-free Replicated Data Types](https://hal.archives-ouvertes.fr/inria-00609399v1)** (Shapiro, Preguiça, Baquero, Zawirski; SSS 2011). Defines strong eventual consistency: replicas that received the same updates are in the same state. CarbonDB gives that guarantee for whole SQL stores, checked by comparing their cell hashes, reaching it by ordering ops rather than by making them commute.
- **[Local-first software](https://www.inkandswitch.com/local-first/)** (Kleppmann, Wiggins, van Hardenberg, McGranaghan; Onward! 2019). The ideals CarbonDB serves: fast because local, multi-device, offline, collaborative, long-lived, private, and owned by its users.
- **[Coordination Avoidance in Database Systems](https://www.vldb.org/pvldb/vol8/p185-bailis.pdf)** (Bailis, Fekete, Franklin, Ghodsi, Hellerstein, Stoica; PVLDB 2014). Invariant confluence: a rule holds without coordination when merging any two states that each keep it yields a state that keeps it. Inserting rows under generated ids, or raising a value above a floor, is confluent; claiming a chosen name once, or spending below a floor, is not. CarbonDB orders every write so that the second kind holds too ([rules for service authors](guarantees.md#rules-for-service-authors)), and the paper's classes are the candidates for tags that let the core skip a rewind ([append-only tables](../stories/backlog/append-only-tables.md)).

## Agreement

- **[Paxos Made Simple](https://lamport.azurewebsites.net/pubs/paxos-simple.pdf)** (Lamport, 2001). Horizons are agreed by single-decree Paxos, one decree per horizon: a voter promises one proposal a round, later initiators adopt the proposal already promised, and a majority of the electorate decides. The electorate is the channel's writers, read from the chain of horizons ([horizons](internals.md#horizons)).

## Integrity

- **[Incremental Multiset Hash Functions and Their Application to Memory Integrity Checking](https://dspace.mit.edu/handle/1721.1/149987)** (Clarke, Devadas, van Dijk, Gassend, Suh; ASIACRYPT 2003). A hash of a multiset that updates as elements are added or removed, in any order.
- **[Elliptic Curve Multiset Hash](https://arxiv.org/abs/1601.06502)** (Maitin-Shepard, Tibouchi, Aranha; The Computer Journal, 2017). The elliptic-curve form: each element hashes to a curve point and the multiset's hash is their sum. CarbonDB hashes each cell (table, row key, column, value) with blake3 to a point on ristretto255 and sums them, so each op's result records its change to the hash and devices compare stores without rebuilding them ([each store's cell hash](internals.md#each-stores-cell-hash)).

## Storage

- **[The SQLite session extension](https://www.sqlite.org/sessionintro.html).** Records the changes a transaction made as a changeset, which can be inverted and applied. Each op's run records one: inverted, newest first, it undoes later ops in a rewind ([the store rewinds](internals.md#otherwise-the-store-rewinds)) and rolls one row back to its place for a consistent read ([consistent reads](internals.md#consistent-reads)); read through, it gives the rows an op wrote and its change to the cell hash.

## Encryption

- **[Key Agreement for Decentralized Secure Group Messaging with Strong Security Guarantees](https://eprint.iacr.org/2020/1281)** (Weidner, Kleppmann, Hugenroth, Beresford; CCS 2021). Decentralized continuous group key agreement (DCGKA): a group agrees on keys without a server, with forward secrecy and post-compromise security. Each channel is a p2panda space encrypted under p2panda's data scheme, built on it ([p2panda's group encryption](https://p2panda.org/2025/02/24/group-encryption.html)). What follows for CarbonDB:
  - **New members read earlier data.** The data scheme keeps earlier group secrets and hands them to new members, so a member joining a channel sees everything it holds ([channels and access](guarantees.md#channels-and-access)).
  - **A removal rotates the key.** A removed member cannot decrypt what is written after it, and keeps what its devices already received.
  - **The group is the channel's devices,** each with its own keys, and each removal or key update sends a message to every other device: the cost of a membership change grows with the devices in the channel.
  - **A device is added by its key bundle,** which every device publishes in its identity's `[list]` ([sync.md](sync.md)).
  - **p2panda orders membership changes by its own causal order,** apart from CarbonDB's shared order, so CarbonDB denies a revoked device by its position in the log, whether or not p2panda has removed it yet ([revocations and access](internals.md#revocations-and-access)).
  - **Encryption guards the channel from relays and outsiders.** Every member device holds the channel's data in SQLite to run it, so reading is trusted to every member's device.

## Testing

- **[LazyFS](https://github.com/dsrhaslab/lazyfs)** (INESC TEC and University of Minho; used by Jepsen). A FUSE file system that keeps unsynced writes in its own cache and drops them on command, as a power loss does. CarbonDB's LazyFS test kills a device mid-write and checks that every call it answered is on disk after it starts again (`crates/core/src/tests/lazyfs.rs`, [surviving a power loss](internals.md#surviving-a-power-loss)).
