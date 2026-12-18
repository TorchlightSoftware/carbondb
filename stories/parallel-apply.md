# A device should apply ops whose reads and writes do not overlap in parallel

Status: draft — slated for 1.0

## Why

A device uses one core to apply ops. The core runs on one thread (a current-thread tokio runtime with a `LocalSet`, `crates/core/src/app/runtime.rs`); a store applies its pending ops one at a time, one store, one writer (`crates/core/src/channels/service.rs`); and different services take turns on that thread rather than running side by side. Most of an op's time is the service's own work: at `synchronous = NORMAL`, about 40% in the JavaScript guest and 12% making its WebAssembly instance ([where an op's time goes](../docs/performance.md#where-an-ops-time-goes)). A busy channel, or a device catching up after a day offline, works through its ops on one core while the others idle.

## Idea

Run handlers in parallel and keep the outcome the shared order gives, as Calvin and Block-STM do ([prior work](../docs/prior-work.md#ordering-and-execution)).

- **Handlers run on worker threads.** Each run gets its fresh instance, as now, so a run's result and fuel stay the same whichever thread runs it.
- **Runs speculate, commits keep the order.** Several pending ops of a store run at once, each against the store as last committed. They commit in the shared order, each checked against the read and write sets of the ops committed since its run began, the same test that lets a late op apply in place ([a late op is tried in place first](../docs/internals.md#a-late-op-is-tried-in-place-first)); one that overlaps runs again. Block-STM shows this works when read and write sets are known only once an op has run, as CarbonDB's are.
- **The result is the serial one.** Parallel apply changes when ops run, never what they compute: every replica ends with the same results and cell hashes as applying one at a time.
- **Stores apply side by side,** each a file of its own, once handlers no longer share one thread.

## To decide

- How a speculative run writes while SQLite allows one writer per file: a connection of its own on a snapshot, recording its session changeset, with the writes applied from that changeset when its turn to commit comes; or something else.
- Whether parallel apply covers ops made here, whose first run makes their effects, or only ops received, whose effects replay from their rows.
- How `callsync` fits: a reader waits until the service it reads has applied every op before its place, and its writes apply while it runs.
- Whether an op's author sends its read set as a hint, checked by running, so ops are scheduled before they run, as Calvin's reconnaissance reads (OLLP) are. Read sets never travel today ([what stays on each device](../docs/internals.md#what-stays-on-each-device)).
- How many workers a phone gets, beside the app's own threads.

## Testing

- Every scenario in the scenario replay ends with the same ops, results and cell hashes applied in parallel as applied one at a time ([scenario replay](scenario-replay.md)).
- Loads report apply time, fuel and runs per op against the number of workers, for chat (few overlaps) and the game workload (many).
