# Reading the past from changesets

This is for anyone changing how CarbonDB reads a service's rows as they stood earlier, or tempted to use SQLite's WAL snapshots for it.

**The decision:** a read through `callsync` rebuilds each row it reads from the changesets every store already keeps for rewinds, and runs its statement against that row on a scratch connection in memory. SQLite checkpoints each store's WAL as usual, so each device keeps the channel's log, each service's tables and the changesets, until a horizon prunes the log and changesets behind it (`crates/core/src/ops/prune.rs`).

## The two options

A `callsync` read answers as of the reader's place in the shared order ([internals.md](../internals.md#consistent-reads)). A store applies ops in arrival order, so no single commit holds every row as it stood at a place; but one row's history is in order, so each statement looks up one row by its whole key, and that row is read as it stood.

- **A kept WAL.** Each op records the SQLite snapshot it started from, and the store never checkpoints, so every commit stays readable (`sqlite3_snapshot_open`). The row is read at the snapshot of the first op after the reader's place that wrote it.
- **Changesets.** Each op's result keeps its changeset, which holds a deleted row whole and an update's old values, so undoing, newest first, the changes the ops after the reader's place made to the row gives the row as it stood.

## What we measured

The [changeset-reads spike](https://github.com/TorchlightSoftware/carbondb/tree/efff10cfa0affe5548d4d983d20aa26cadcedb48/spikes/changeset-reads) keeps a store as the core does: 10,000 ops, each writing one busy row and one other row. Measured on one laptop (Intel i7-7700HQ); the spike's [README](https://github.com/TorchlightSoftware/carbondb/blob/efff10cfa0affe5548d4d983d20aa26cadcedb48/spikes/changeset-reads/README.md) has every number.

| Kept on disk | Per op |
|---|---|
| WAL, never checkpointed | 43,655 bytes |
| Changesets | 84 bytes |
| Start snapshots | 48 bytes |

The WAL keeps whole 4 KB pages. At one op a second, 48 hours of kept WAL is about 7.5 GB per service; the changesets for the same ops are about 15 MB, and rewinds need them anyway.

Median time to read one row as of a place, by how many ops after the reader wrote that row, in µs:

| Later writes | Kept WAL | Rebuilt |
|---|---|---|
| 0 | 21 | 12 |
| 1 | 53 | 17 |
| 10 | 54 | 37 |
| 100 | 54 | 253 |
| 1,000 | 54 | 2,437 |
| 10,000 | 77 | 24,335 |

A rebuild costs about 2.4 µs per later write to the row; the kept WAL costs the same at any depth. They break even near twenty later writes to the one row; how far behind the reader is overall does not matter.

## Where each wins

Rebuilding wins for **roles and membership**, the main thing `callsync` reads, which change rarely; on **every op**, since the kept WAL costs 44 KB per write whether anyone reads the past or not; with **many services**, each keeping its own WAL; and on **phones**, where a busy chat at 50,000 messages a day would keep about 2 GB of WAL a day per service.

The kept WAL wins for **a busy row read from far back**, such as an inventory count every sale writes and checks: 10,000 sales later, 24 ms rebuilt against 77 µs; and for **many readers of that row re-run at once**, where rebuilding grows with the square of their number. Those workloads are slow already, since a late write to such a row rewinds every later op that touched it. If they come to matter, two remedies stay within our own tables: keep each row's old values beside its `carbon_write` entry, or keep a whole copy of a row every so many writes.

## Running the statement against the rebuilt row

The reader's statement runs unchanged on a scratch connection in memory, kept per store (`crates/core/src/store/scratch.rs`), where each table is declared from the store's own `CREATE TABLE` text and holds only the row being read. A column added since the reader's place keeps its current value, or its default for a row deleted since. Rejected: a `WITH` clause named for the table, whose columns lack type affinity and collation, so `name = 'ANN'` stops matching `Ann` under `COLLATE NOCASE`; and a temporary table on the reader's connection, about 90 µs per read against the scratch connection's 5 µs.

`carbon_write` and `carbon_read` in each store are keyed by table, row key, then place (for reads, the store read first), so the writes or reads of a row after a place are one index range.

## What would reopen this

Measurements on phones, or busy rows read from far back becoming common.
