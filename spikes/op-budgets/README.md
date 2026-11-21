# op-budgets spike

The core now meters calls this way, as a service's quota; what was decided is in [docs/lifecycle.md](../../docs/lifecycle.md#quota-and-timeouts).

What should refuse an op the same way on every device? Count work, not time: wasmtime fuel for what a component computes, SQLite VM steps for what its statements do. Each counts the same on every run of the same call, stops a handler that would never end, and grows with the work done. Honest handlers use a small fraction of what this laptop spends in 200 ms, the time a call is meant to take: about 1.3 billion fuel and 17 million steps. One gap remains: a single SQLite step can build a value up to SQLite's length limit, a gigabyte by default, so steps alone do not bound what SQL can do.

```
cargo test                      # whether fuel and steps count the same everywhere, and stop what they should
cargo run --release -- [runs]   # what calls use, how fast each is spent, what metering costs; 21 runs a call by default
```

## How it measures

A host of the `carbondb:service` world, kept to what a handler reading and writing its binding needs, runs the repository's built components: the chat service and the JavaScript fixtures (`notes`, `roles`), and the Rust builtins and fixtures (`identity`, `probe`). It configures wasmtime as the core does (`crates/core/src/wasm`), with epoch interruption and an instance per call, and adds fuel metering. Each statement's VM steps come from `SQLITE_STMTSTATUS_VM_STEP`, and a step budget is enforced by a progress handler. `call`, `callsync` and effects are left out: their answers are recorded on the author and replayed elsewhere, so they cost a replay nothing. Host calls cost no fuel, so fuel and steps together are a replay's whole work.

## Result

Measured 2026-11-20 on one laptop (Intel i7-7700HQ), wasmtime 50.0.1 and rusqlite 0.39.0 with its bundled SQLite, as the core pins them.

What a call uses, median of 21 runs:

| Service | Language | Call | Fuel | VM steps | µs metered | µs unmetered |
|---|---|---|---|---|---|---|
| chat | JavaScript | POST /messages | 2,168,492 | 26 | 1,272 | 1,186 |
| chat | JavaScript | PUT /messages/m1 | 2,205,919 | 42 | 1,340 | 1,206 |
| notes | JavaScript | POST /notes | 795,497 | 44 | 601 | 595 |
| roles | JavaScript | POST /grants | 492,827 | 32 | 528 | 506 |
| roles | JavaScript | GET /roles/bob | 344,734 | 9 | 490 | 480 |
| chat | JavaScript | GET /messages, 10 held | 813,085 | 189 | 755 | 735 |
| chat | JavaScript | GET /messages, 100 held | 7,445,120 | 1,809 | 2,661 | 2,394 |
| chat | JavaScript | GET /messages, 1,000 held | 51,870,814 | 18,009 | 12,085 | 10,606 |
| probe | Rust | POST /note | 45,314 | 16 | 100 | 98 |
| identity | Rust | GET /devices | 20,771 | 9 | 87 | 84 |
| probe | Rust | GET /notes, 10 held | 76,373 | 89 | 110 | 107 |
| probe | Rust | GET /notes, 100 held | 556,129 | 809 | 311 | 276 |
| probe | Rust | GET /notes, 1,000 held | 5,391,887 | 8,009 | 2,000 | 1,769 |

Fuel includes instantiating the call's instance: about 1,000 for a JavaScript component, whose engine is snapshotted at build, and under 40 for a Rust one.

How fast this laptop spends each:

| Work | Rate |
|---|---|
| JavaScript computing in a loop | 6.4 million fuel a ms |
| chat listing 1,000 messages | 4.4 million fuel a ms |
| SQLite scanning, filtering, sorting or writing rows | 78,000–105,000 steps a ms |
| SQLite grouping by an unindexed column | 37,000 steps a ms |
| SQLite looking one row up, statement and all | 13,000–21,000 steps a ms |

VM steps for one statement, on a table of 1,000 and of 100,000 rows:

| Statement | 1,000 rows | 100,000 rows |
|---|---|---|
| lookup by key | 9 | 9 |
| range of an index, 10 rows | 70 | 70 |
| filter on an unindexed column | 3,009 | 300,207 |
| sort of an unindexed column, first 10 | 6,109 | 600,105 |
| group by an unindexed column | 12,150 | 1,200,150 |
| copy the 1% of rows a filter finds | 3,091 | 308,011 |

## What it found

- **Fuel and steps count the same on every run.** Every call above, run five times on each of two fresh services, used the same fuel to instantiate, the same fuel to handle and the same steps, though heavier runs yielded to the epoch partway (`a_call_counts_the_same_fuel_and_steps_on_every_run`). Fuel's stopping point is not exact to one unit, since wasmtime checks fuel at loop heads and calls, but it is the same on every run.
- **Fuel stops a handler that never ends, and steps a statement that scans too far.** `notes`' `POST /spin` stops after exactly its fuel; a call given the fuel it needs answers, and one given half stops (`fuel_stops_a_handler_that_never_ends`). Listing 10,000 messages under 50,000 steps stops; under 10 million it answers (`steps_stop_a_statement_that_scans_too_far`). A progress handler called every step is called once for each step a statement reports, so the budget counts what is measured here (`a_progress_handler_counts_the_steps_a_statement_reports`).
- **Steps grow with the rows a statement visits, not the rows a table holds.** A lookup by key or index costs the same steps at 1,000 rows and at 100,000; a filter, sort or group on an unindexed column costs steps for every row (`steps_grow_with_the_rows_a_statement_visits_not_the_rows_it_holds`). So an index changes the count, as it changes the work.
- **Fuel counts all of a component's work; one step does not count all of SQLite's.** Filling memory is one WebAssembly instruction, yet wasmtime charges a fuel for every byte (`filling_memory_costs_a_fuel_for_every_byte_it_fills`). In SQLite, `count(*)` walks a table in one step (`a_count_of_every_row_is_one_step_however_many_rows_it_walks`), though cheaply: 0.4 ms for a million rows. A function building a value is one step too: a 20 MB text built in 13 steps took 86 ms, and a 200 MB one 942 ms. A statement calling one for each of many rows does that much work for each row's few steps. SQLite's length limit bounds each such value, a gigabyte by default; a lower one refuses a longer value the same on every device (`a_length_limit_bounds_the_work_one_step_does_on_a_value`).
- **Honest handlers use little of a budget sized to the 200 ms default timeout.** A JavaScript write uses 0.5–2.2 million fuel and under 50 steps; a Rust one about 45,000 fuel. Listing 1,000 messages in JavaScript is the heaviest call here, at 52 million fuel and 18,000 steps. Against 1 billion fuel and 20 million steps, that listing uses 5% and 0.1%, so a JavaScript service could list about 20,000 rows at once before its fuel ran out.
- **Metering costs little.** Fuel adds 0–14% to a call, most on the calls that compute most. A progress handler checking every 1,000 steps adds nothing measurable to a scan of a million rows; one checking every step adds 34%.

## The default chosen

A quota is named in milliseconds of work on this laptop: 5 million fuel and 100,000 steps a millisecond, rounded from the rates above, so a step costs 50 fuel and both are charged to one account. The default is 20 ms, a tenth of the 200 ms a call is meant to take, since services mostly wait on I/O: 100 million fuel and 2 million steps. Against it, a JavaScript write uses about 2%, and listing 1,000 messages in JavaScript about half. A service that needs more names its own quota in its `service.toml`.

## What it leaves open

- **Work inside one SQLite step.** The core caps a service's values at 2,000,000 bytes, as D1 does, which bounds the work any one step does to a fixed multiple of a normal step's; how large a multiple is not measured here.
- **Phones.** These numbers are from one laptop; the counts are the same everywhere, the rates are not.
- **Upgrading wasmtime or SQLite** may change the counts; a [backlog story](../../stories/backlog/runtime-upgrades.md) holds it.
