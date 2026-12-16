# carbondb

Write a service the way you write an ordinary backend service, with named calls, SQL tables and handlers, and CarbonDB keeps its state on the devices of the people using it.

The example below runs **single-node** (`mode = "none"`): one device, no peers. The default mode, `ref`, syncs each channel with its members' devices over p2panda ([docs/sync.md](../../docs/sync.md)), with the same app interface. What CarbonDB guarantees a service is in [docs/guarantees.md](../../docs/guarantees.md).

## Use

```js
import {configure} from 'carbondb'
import {component as chat} from '@tlsft/carbondb-svc-chat'

const carbon = await configure('./carbondb.toml')
await carbon.services.add('chat', chat)   // once it has compiled

await carbon.call('POST [@carbon]/identity', {slug: 'alice', device: 'laptop'})
const personal = carbon.ref('identity:alice').ref('personal:alice')
await personal.call('POST [@carbon]/channel', {name: 'Lobby'})
const lobby = personal.ref('channel:lobby')
await lobby.call('POST [@carbon]/services', {name: 'chat'})

await lobby.call('POST [chat]/messages', {text: 'hello'})
const stop = lobby.watch('GET [chat]/messages', (messages) => render(messages))
```

```toml
# carbondb.toml
system = "data/system.db"   # each identity's channel logs and service stores sit beside it
# compiled = "data/compiled" # where compiled components are kept; beside the system database by default

[sync]
mode = "none"               # single-node
```

## Writing a service

A service is a module that exports `calls`, keyed by service key, each with a `handler`, and an optional `setup(db)`, which sets up the service's schema on every open, inside a transaction, and finishes before it returns; beside it, its `service.toml`. It runs as a WebAssembly component, not in Node: `carbondb-build <service.js> <service.toml> <out.wasm>`, or `buildService({source, manifest, out})` from `carbondb/build`, bundles it with its dependencies, compiles it with jco's QuickJS backend, and embeds its `service.toml` in the component, its package. jco (`@bytecodealliance/jco`) is the service's own build dependency. A `.sql` file imports as its text, so a service keeps D1-style migration files, and `carbondb/migrations` applies them from `setup`:

```js
import {applyMigrations} from 'carbondb/migrations'
import createMessage from './migrations/0001_create_message.sql'

const migrations = [{name: '0001_create_message', sql: createMessage}]
export const setup = (db) => applyMigrations(db, migrations)

export const calls = {
  'GET [chat]/messages': {handler: ({env: {db}}) => db.all('SELECT id, text FROM message')}
}
```

Inside the component, a service reaches only its binding, its calls, the effects its `service.toml` declares (`[effects.fetch]` for `fetch`), and a closed WASI: no files, sockets or environment. There is no Node inside the component: no `http`, `undici` or other built-ins, only the globals `carbondb/service` installs. `console` logs for whoever runs the device. In a write, `Date.now()` is the op's time and `Math.random()` draws from the op, so every replica's run sees the same; a GET sees this device's clock. `fetch` reaches the outside world as an effect: in a write, the request is made once and every replay gets its recorded response, read whole; in a GET, it is made every time. How the host runs components is in [docs/wasm-services.md](../../docs/wasm-services.md).

## The interface

- **`configure(path)`** loads CarbonDB from its TOML file and returns `carbon`, the system handle. The core runs on a thread of its own, and every service inside it as a component; this package hands it calls and hands the app its answers.
- **`carbon.services.add(name, package)`** registers a service on every start. `package` is a component carrying its `service.toml`, as `carbondb-build` builds one: a file URL, a path or its bytes. CarbonDB reads the `service.toml`, and refuses with a 400 what is not a component, a component without one, or one holding a field it does not know. The service runs under `name`, which overrides the name in its `service.toml`. Its version is the hash of the package's bytes. It returns a promise that resolves once the service has compiled, off the core's thread, and rejects a component that does not compile, leaving its name free. A JavaScript service is slow to compile the first time; its compiled code is kept on disk, so a restart loads it. Calls made to a service still compiling wait for it to start (see Lifecycle). A name already registered, CarbonDB's own included, is refused with a 409. Its `service.toml` may declare the effects it makes (see Handlers).
- **Schema:** a service keeps its tables in its store, a SQLite file of its own, beside CarbonDB's records there (pointers to its ops and their results, named `carbon_`), which the service may not touch, nor attach another file. It writes any SQL SQLite accepts, within the [rules for service authors](../../docs/guarantees.md#rules-for-service-authors): a row's key comes from the op (`op.id()`, or `id INTEGER PRIMARY KEY DEFAULT (op_id())` in a `WITHOUT ROWID` table), and after `setup` a table keyed by SQLite's rowid or with no primary key is refused; uniqueness is checked with a query, never a constraint; and a row looked up by its whole primary key (`SELECT ... FROM note WHERE id = ?`) counts as reading just that row, while any other query reads the whole table.
- **Handles** reach channels, one per channel: `carbon.ref('identity:alice').ref('personal:alice').ref('channel:lobby')`. A handle acts as the identity its ref chain passed through. `ref()` answers at once, read from the channel's refs as committed, and throws a 404 for a ref that is not there. A call on a channel's handle, `POST [chat]/messages`, reaches the service the channel names `[chat]`.
- **`call(key, input)`** resolves with the handler's result: a GET at once, and a write once this device has applied it and every watch its commit touched, or that was running when it landed, has run again. It rejects with a service error from [`@tlsft/service-error`](https://www.npmjs.com/package/@tlsft/service-error): status, code, message and details intact.
- **Quota and timeouts:** each call does as much work as the `quota` its `service.toml` names allows, 20 ms of reference work by default, counted the same on every device; over it, the call rejects with `422 QUOTA_EXCEEDED`. Each side effect answers within the `timeout` its `service.toml` names under `[effects.<name>]`, 200 ms for `call` and 2000 for `fetch` by default, or with `504 TIMED_OUT`. A value a statement makes or reads is at most 2,000,000 bytes ([docs/lifecycle.md](../../docs/lifecycle.md#quota-and-timeouts)).
- **`watch(key, fn)`** runs a GET, then again after each commit that wrote a table it read. `fn` gets each result, or `undefined` and the error when the GET fails. It returns a function that stops the watch.
- **Lifecycle:** before a service applies anything on this device it compiles, runs its `setup`, and passes its health check, if its `service.toml` names one (`health = "/health"`), within its `startup_timeout`, 10000 ms by default. Meanwhile its writes wait and its GETs are held; if it fails, every call and watch on it gets a `503 SERVICE_STOPPED` carrying why, such as `PACKAGE_UNAVAILABLE` or `STARTUP_TIMEOUT` ([docs/lifecycle.md](../../docs/lifecycle.md)).
- **Run state:** `runState(service)` on a channel handle answers `{state: 'initializing', services}`, `{state: 'idle'}`, `{state: 'applying', op}` or `{state: 'stopped', error}`, for a service the channel names, or the channel itself with no name; `watchRunState(service, fn)` calls `fn` with each change and returns a function that stops it. A service stopped by a system failure, such as a full disk, stays stopped until the problem is fixed and `resume(service)` is called, for example from a button; `resume` resolves once the watches on the service have run again ([docs/lifecycle.md](../../docs/lifecycle.md#states)).
- **Handlers** receive `{path, input, env, call, callsync, effect}`, and `op` when the call writes. `env` holds the service's `sql` binding under the name its `service.toml` gives it, as a Worker's `env` does: `({env: {db}}) => db.all(...)` for `binding = "db"`. A write runs in one transaction, committed when the handler resolves and rolled back when it throws. Each call runs in an instance of its own, so a service keeps nothing in memory between calls; a handler that computes past its deadline is stopped there. `call(key, input)` to the same service makes a call inside it: it sees the handler's writes so far, and when it fails only its own writes roll back and the error rejects the `call`. `call` to another service the channel names is a message to it (see Across services): on the op's first run it is made, and what it answered is recorded with the op; every later run, on another device or after a rewind, gets the recorded answer instead. When this device holds no copy of the other service it can run, the call fails as unreachable. `callsync(key, input)` reaches another service consistently with the op instead (see Consistent across services). `effect(name, input)` makes any other effect the same way: `[effects.<name>] replicate = "always"` in `service.toml` makes it again on every run instead, never recorded. A GET reads committed state, never waits for a write, and cannot call one. `op` carries the author, device and time, with `id()` and `random()` derived from the op, the same on every replica and never the same twice within one op. Validating input is the service's own business: throw `validationError`.
- **Across services:** `call` to another service the channel names is a message: on the op's first run it reaches that service's local state on this device, and its first answer is recorded and replayed, even when that service's state changes later; what it wrote stays when the caller later fails (undo it as a saga does, with a compensating call). `callsync` keeps the call consistent with the op: a write is bound to the op and undone when the op fails; a GET reads that service as of the op's place, each statement looking up one row by its whole key (a search is refused with a `400`), and the op runs again when that row changes. From a GET, which has no place, `callsync` reads what is there now. A service calls only the services its `service.toml` names in `calls` (`calls = ["roles"]`), or gets a `400`; a channel refuses with a `409` a service whose calls would close a cycle. Both are described in full in [docs/guarantees.md](../../docs/guarantees.md#call).
- **Builtin calls:** on `carbon`, `POST [@carbon]/identity` creates an identity, its first device, its own channel and its personal channel, and `GET [@carbon]/identities` lists them. On a channel, `GET [@carbon]/status` describes the channel, or one `service` it names, for the acting identity; `POST [@carbon]/channel` creates a channel nested in it and answers its ref, `POST [@carbon]/services` creates a service it names, and `GET [channel]/refs` and `GET [channel]/services` list them; on an identity, `GET [identity]/devices` lists its devices and `GET [list]/authors` the devices its list publishes. A device joins an identity by `POST [@carbon]/request` on `carbon`, whose code a device already in welcomes with `POST [identity]/welcome`, or by accepting with `POST [@carbon]/accept` an invitation `POST [identity]/invite` made; an identity joins a channel the same two ways, with `POST [channel]/request` and `POST [channel]/welcome`, or `POST [channel]/invite` and `POST [channel]/accept`. Each code is a JSON token for the app to carry out of band, such as in a QR code. Single-node, these reject with `501 SINGLE_NODE`. A handle has no methods beyond these calls: reach what a call created through `ref`. The whole interface is in [docs/services.md](../../docs/services.md); managers and sync modes are in [p2panda-sync](../../stories/p2panda-sync.md#todo).

HTTP access to a channel's services: see [remote access](../../stories/remote-access.md).

## Building

The core is Rust, loaded through napi-rs. `npm run build` compiles it with `cargo`, copies the module beside `src/`, and copies the WIT world services build against into `wit/`. `npm test` first builds the test services under `fixtures/` into components.
