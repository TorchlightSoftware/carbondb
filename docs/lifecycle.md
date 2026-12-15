# A service's lifecycle

This page follows a service on one device: how its package is registered and compiled, how its store starts, its states, and the work and time each call may take. How its component runs is in [wasm-services.md](wasm-services.md).

## Registering a package

- **An app registers its packages on every start,** in `main()`: `await carbon.services.add('chat', chat)`. Nothing is stored in the database. A package is a WebAssembly component carrying its `service.toml`, given as a file URL, a path or its bytes.
- **It is registered at once,** under the name the app gives it, which overrides the name in its `service.toml`, so ops on it carry its version, the hash of its bytes. `services.add` resolves once it has compiled; awaiting it is optional, since calls to its stores meanwhile wait for them to start.
- **What is refused:** what is not a component, or a component without a `service.toml` or declaring a field CarbonDB does not know, with a 400; a name already registered, including CarbonDB's own (`carbon`, `error`, `channel`, `identity`, `list`), with a 409; and a component that does not compile, once it has tried, which leaves its name free and stops the stores waiting on it with why.

The core: `Carbon::add` and `Carbon::register` in `crates/core/src/carbon.rs`, and the registry in `crates/core/src/services/mod.rs`.

## Compiling

Before a component runs, wasmtime compiles it to this machine's code, off the core's thread: two threads only compile, each compile spread across cores, so the core keeps answering meanwhile (`crates/core/src/wasm/compile.rs`). The builtins, `[channel]`, `[identity]` and `[list]`, compile as CarbonDB opens, which waits for them; an app's package starts compiling as it is registered.

Each version compiles once per process, and compiled code is cached in `compiled` beside the system database (configurable in `carbondb.toml`), so a restart loads it instead; the first CarbonDB a process opens chooses the directory for all. Whoever can write that directory can run code in the process, as whoever can write the data directory can already read the device's keys.

## Starting

Each service a channel names has a store of its own on each device that holds the channel. Before it applies anything here, it starts, in three steps:

1. **Its package.** It waits while this device compiles it. The package must be registered on this device, or the store stops with `PACKAGE_UNAVAILABLE` ([fetching packages from peers](../stories/p2panda-sync.md#fetching-packages)).
2. **Its setup,** the service's `setup`, run on its `sql` binding in a transaction of its own, then the check that every table takes its keys from the op.
3. **Its health check,** when its `service.toml` names one: `health = "/health"`, a GET tried every 100 ms until it answers without an error. A service naming none is ready once set up.

Each store has the `startup_timeout` its `service.toml` names, 10000 ms by default, to become ready, or stops with `STARTUP_TIMEOUT` and the last failure its health check met. It starts again when a package it waited for is registered or it is resumed (`crates/core/src/channels/lifecycle.rs`).

## States

A store is in one state at a time:

| State | What it does |
|---|---|
| `initializing` | It is starting. Its writes wait in the log and its GETs are held. |
| `idle` | It is ready, with nothing to apply. |
| `applying` | It is applying one op; others wait their turn, since a store applies one op at a time. |
| `stopped` | A start step failed, its startup ran out, a system failure stopped it (a full disk, an I/O error, another process holding its file), or a service its op reads through `callsync` is stopped. Every call and watch on it gets `503 SERVICE_STOPPED` carrying why; nothing is logged or applied, and the op it was applying stays pending. |

`resume(service)` on a channel handle resumes a stopped store once its cause is fixed: one never set up starts again; any other applies its pending ops from the first, and `resume` resolves once its watches have run again. A stop spreads through `callsync`, with the stopped store's id in `details.stopped`, and resuming the store that stopped first resumes those that stopped because of it. A full disk is a fault of this device, not of the op, so the op is neither refused nor applied. An op logged without a result, as after a crash, applies when its store is next ready.

`runState(service)` on a channel handle reads a store's state, and `watchRunState(service, fn)` hears each change; `GET [@carbon]/status` reports the same ([services.md](services.md#carbon)).

## Quota and timeouts

No clock decides what becomes of an op, so a slow device applies what a fast one did. What a call may do is counted instead, and only side effects are timed.

- **Each call does as much work as its service's `quota` allows,** in milliseconds of work on a reference machine, 20 by default: what its component computes, counted by wasmtime as fuel, and what its statements do, counted by SQLite as VM steps; a millisecond is 5 million fuel or 100,000 steps on an Intel i7-7700HQ ([op-budgets spike](https://github.com/TorchlightSoftware/carbondb/blob/efff10cfa0affe5548d4d983d20aa26cadcedb48/spikes/op-budgets/README.md)). Side effects cost nothing. The count is the same on every device, so a call over its quota fails with `422 QUOTA_EXCEEDED` everywhere, with nothing it wrote.
- **A call and the calls it makes inside its op share one quota,** to its own service or as a `callsync` read; a `call` to another service is an op there, under that service's quota. `[@carbon]` has none.
- **Each value a statement makes or reads is at most 2,000,000 bytes,** as Cloudflare D1 allows, which bounds the work one VM step does. Files belong in a store of their own ([file bindings](../stories/backlog/file-bindings.md)).
- **A component that computes without yielding** is made to yield every 10 ms (wasmtime's epoch interruption), so the core goes on with other work.
- **Each side effect answers within its timeout,** the milliseconds its `service.toml` names under `[effects.<name>]`, or 200 for `call` and 2000 for `fetch`; the builtins' p2panda effects and `[@carbon]`'s `create` get 2000. Past it, the effect answers `504 TIMED_OUT`, recorded like any output.
- **A `call`'s timeout counts from when the store it calls is ready to take it.** When it passes, a write still waiting there fails when its turn comes, and a running one rolls back, so it never applies after its caller was told it failed.

The core: `crates/core/src/services/quota.rs`; VM steps and the longest value in `crates/core/src/sql/call_window.rs`; fuel in `crates/core/src/wasm/host.rs`; a call's timeout in `crates/core/src/calls/deadline.rs`; every other effect's in `timed`, `crates/core/src/ops/effects.rs`.
