# Replicas should converge on every generated scenario, and each run should be measured

Status: agreed — first commit implemented (scenario format, replay, chat generator, shrinking, probes, and docs/performance.md written from them); the game workload and the read and write checks are next

## Why

We need numbers to decide whether CarbonDB is in the ballpark of acceptable performance for the use cases it promotes, whether tuning gets it there, or whether the architecture limits what is possible. The quickest way to them runs every replica in one process with no network: the same replay that proves replicas converge can measure what each run cost.

`crates/core/src/tests/replicas.rs` already does this by hand: ops written out with their time and device, delivered to fresh replicas in every order, each replica checked against the one that received them in the shared order. The scenario replay generalizes it: scenarios are generated, kept as files, delivered in frames, and measured.

## The check

Every replica ends holding the same ops, and each store the same cell hash ([internals.md](../docs/internals.md#each-stores-cell-hash)). Every other kind of test (simulated networks, load, adversarial peers) asserts this same check.

## Scenario files

- **JSON,** since an op's input already is, in `crates/core/fixtures/scenarios/`, beside the core's other fixtures.
- **What a file pins:** the replicas; each op's time, device and call with its input; and for each replica its delivery plan: the order ops arrive in, where frames break, and which ops a partition keeps from it until it heals. Nothing is random at test time.
- **Replay** delivers each replica's plan through `Carbon::receive` on one thread, with no p2panda. A frame logs its ops and then runs the stores they were logged to, the path frames take on a synced device (`crate::nodes::frames`).
- **The generator** writes scenario files from a workload, its parameters and a seed. A scenario that fails is shrunk to the smallest that still fails, and that file is committed as a regression, so it never needs the generator that made it.
- **Load scenarios** with millions of ops are committed as their workload, parameters and seed, not as files, and are re-baselined when the generator changes. `crates/core/fixtures/workloads.json` names them, beside the specs the corpus was written from.
- **When a service's API or the op format changes,** generated scenarios are generated again and the few shrunk by hand are fixed by hand; nothing is kept compatible before 1.0.

## Probes

Each run reports, per replica:

- **Bytes per op,** by table and index, read from SQLite's `dbstat` virtual table, which the bundled SQLite includes; reported as a fixed part per op and a part per payload byte, so it holds across message sizes. p2panda's share is measured separately, from a run with nodes, since the replay has none.
- **Apply time per op.**
- **Rewinds:** how many, and how many ops each one undid and ran again; and how many late ops applied in place without one.
- **What a device keeps over time,** for a steady chat whose channel decides a horizon every hour of its ops' time and prunes behind it: ops applied and still in the log, the services' data, and the history beside it.

Beside the chat, a hot row (one message edited over and over, its edits arriving newest first or in blocks) makes rewinds of a known size, and a device offline for a stretch receives the others' ops from it together. The doc names catching up Optimistic, Typical and Worst case, and the measuring tool checks each load keeps the promise its name makes before it writes.

A release run writes these numbers into the tables of [docs/performance.md](../docs/performance.md), between markers in its prose, so git history compares runs over time: the light loads before each commit that changes `crates/core`, and the heavy ones when a release is stamped, through the pre-commit hook in `.husky/`. Each load's raw numbers are also kept as JSON in `target/scenario-reports`.

## First commit

1. The scenario format and the replay, with the convergence check, replaying every file in `crates/core/fixtures/scenarios/`.
2. A generator for a chat workload on the chat service (`crates/core/fixtures/chat.wasm`): members posting, each replica receiving in random orders and frames, with shrinking.
3. The probes above, run over chat scenarios at a few sizes.

These three give the first real numbers.

## Second commit

4. **The game workload,** a stress test, not an intended use: actors as rows with X, Y and 20 health, sending waves of 1 to 4 heal or damage within a radius, under partitions. The radius reads the whole table, so every late wave rewinds what came after it. It cascades across stores too: a kill records a score in a second service by `callsync`, a heal reads the healer's buffs from another service as a consistent read, a watch follows a health bar, and a player is removed mid-partition.
5. **Read and write checks** on every scenario, independent of the authorizer and sqlparser: reads by changing rows outside an op's claimed read set and confirming its result holds; writes by diffing each table before and after against the op's recorded changeset.

## Open

- Wall-clock behaviour (voting on horizons, the five-minute hold, the two-hour expiry of unlisted devices) is out of these scenarios until the clock is injectable behind a test flag; horizons themselves are decided in the replay by the managers' device, signed by hand.
- Which tests gate 1.0 waits for these numbers.

## Related

- [Sync should be proven on simulated networks](network-testing.md), which asserts the same check over real networks.
- [Each op should be held once](consolidate-op-storage.md), whose savings the bytes-per-op probe measures.
