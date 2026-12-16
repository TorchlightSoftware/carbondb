# Services run as WebAssembly components

Every service a channel names runs as a WebAssembly component on the core's WASM host; services are written in Rust or JavaScript. Only `[@carbon]`, the core's own service, is host code. This page covers how a service is packaged, what it may ask of the core, and what it can reach. How a package is registered, compiled and metered is in [lifecycle.md](lifecycle.md).

## Why components

- **One boundary for every language.** A service sees the core only through one WIT world, `carbondb:service` ([crates/service-bindings/wit/service.wit](../crates/service-bindings/wit/service.wit)).
- **The host decides what a service reaches.** A component reaches only the imports its host links, so making effects once and replaying them is enforced, not asked for.
- **A package is its bytes.** Its version is the hash of the component, so every replica runs exactly the code an op was made for.

## A package

A package is one component carrying its `service.toml` in a custom section, `carbondb:service.toml`. Packaging appends the section to a component a toolchain built ([package.rs](../crates/service-bindings/src/package.rs)); registering reads it back and versions the package by the hash of its bytes.

- **Rust:** a service crate written against ServiceBindings exports itself with `carbondb_service_bindings::serve!(PACKAGE)`, built for `wasm32-wasip2` with the `guest` feature; `carbondb-package` embeds its `service.toml`. [scripts/build-components](../scripts/build-components) does both for the builtins, `[channel]`, `[identity]` and `[list]`, and for the core's test fixture `[probe]`. A Rust builtin is about 300–600 KB.
- **JavaScript:** `carbondb-build <service.js> <service.toml> <out.wasm>`, or `buildService` from `carbondb/build`, bundles the service with its dependencies into one module with Rolldown, compiles it with jco's QuickJS backend (componentize-qjs), and embeds its `service.toml`. A `.sql` file imports as its text, so a service keeps D1-style migration files. The module exports `calls` and an optional `setup`; `carbondb/service` turns them into the world's exports. A JavaScript component is about 3 MB, mostly QuickJS. componentize-qjs reserves the name `init`, so a service's schema export is `setup`.

The builtins are committed under [crates/core/builtins/](../crates/core/builtins/) and embedded in the core, so devices on different releases agree whenever a builtin is unchanged; the JS `[chat]` package the core's tests run is committed under [crates/core/fixtures/](../crates/core/fixtures/). Beside each `.wasm`, a `.source` file holds the hash of the sources it was built from; a core test fails while a component is older than its sources, so run `scripts/build-components` and commit what it writes. JavaScript builds are not byte-for-byte reproducible, so the script rebuilds `[chat]` only when its sources changed; devices run the bytes shipped and never rebuild them.

## The world

What a service may ask of the core, all for the call it is handling:

| Import | What it does |
|---|---|
| `run(sql, params)` | a statement on its `sql` binding, inside the op's transaction; never in a GET |
| `all(sql, params)` | the rows a query answers, from the op's transaction or the GET's snapshot |
| `draw()` | the next value drawn from the op: ids and randomness, the same on every replica, never twice within one op |
| `call(key, input)` | a call by service key: inside the op to the same service, or a message (the `call` effect) to another the channel names |
| `callsync(key, input)` | a call consistent with the op's place: a write bound to the op, or a read as of its place ([guarantees.md](guarantees.md#in-brief)) |
| `effect(name, input)` | an effect, made on the op's first run and replayed after ([internals.md](internals.md#effects)) |
| `log(level, message)` | a message for whoever runs the device, never part of the op |

What the core calls: `setup`, which sets up the schema inside a transaction on every open; and `handle`, async, once per call, with the request as JSON (`{method, resource, input, actor, op, binding}`), answering the call's value or a service error. Values cross as JSON text, failures as a service error's JSON.

## How a call runs

- **One instance per call.** Each call, a call inside an op included, runs in a fresh instance, as a task on the core's thread (`carbondb::Runtime`, a single-threaded tokio runtime). A service keeps nothing in its instance between calls: its state is its `sql` binding, as a Worker's is its bindings.
- **Metered.** What an instance computes is counted as fuel and charged to its call's quota at each import; running out traps it with `422 QUOTA_EXCEEDED` ([lifecycle.md](lifecycle.md#quota-and-timeouts)). A handler that awaits nothing the host can answer traps too.
- **Traps.** A trap fails the call with a 500, and its op with it; the next call runs in a fresh instance.

## What a service reaches outside the world

WASI is linked closed: no environment, arguments, files, sockets or standard input, and standard output goes nowhere. A call that writes sees the op's time on every clock and draws its randomness from the op, so every replica's run sees the same; a GET, which no replica repeats, sees this device's clocks and randomness. Inside a JavaScript component, `Date.now()` reads that clock and `console` logs through `log`.

`carbondb/service` also replaces JavaScript's `Math.random` at the start of every call: in a write it draws from the op, as `op.random()` does; in a GET, from a generator seeded by this device's clock. A value a module draws while it loads, such as a library seeding itself at import, is drawn once, at build time, inside the snapshot componentize-qjs builds the component from, so it is fixed per build and the same in every instance.

### HTTP, through the core

A service reaches the outside world over `wasi:http`, 0.2's outgoing handler or 0.3's async client, the only interfaces beyond the core's own that the world imports. Every outgoing request is the core's `fetch` effect ([crates/core/src/ops/fetch.rs](../crates/core/src/ops/fetch.rs)), whatever library sent it, which the service declares as `[effects.fetch]` in its `service.toml`: in a write it is made once, on the op's first run, and every replay gets the recorded response; in a GET it is made every time. Requests sent together are recorded in the order sent, whatever order they answer in ([crates/core/src/wasm/http.rs](../crates/core/src/wasm/http.rs)).

- **Rust** and any other language with a `wasi:http` library send requests as they would anywhere; ServiceBindings' world shares the `wasip2` crate's bindings.
- **JavaScript** calls the global `fetch`, which `carbondb/service` installs over WASI 0.3's async client ([packages/carbondb/src/service/fetch.js](../packages/carbondb/src/service/fetch.js)), with small `Headers` and `Response`, since QuickJS has no web APIs. A failed request rejects with a `TypeError`, as `fetch` does.
- **A response is read whole before it is answered,** since a write records all of it.
- **HTTPS** verifies a server against the Mozilla root certificates bundled into wasmtime's TLS (`webpki-roots`), not the system's: a server whose certificate chains only to a private or corporate root is refused. A core test that reaches a server on the internet is opt-in: `cargo test -p carbondb -- --ignored`.
- **Recorded failures replay too.** A request that fails is recorded failing, and every replay meets the same failure; a replay sending a request its first run never made finds it unreachable.
