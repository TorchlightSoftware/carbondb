# Devices should count an op's quota the same across CarbonDB releases

Status: backlog

## Why

An op fails on every device, `422 QUOTA_EXCEEDED`, when its handler does more work than its service's quota allows: wasmtime fuel for what the component computes, and SQLite VM steps for what its statements do ([lifecycle.md](../../docs/lifecycle.md#quota-and-timeouts)). Both count the same on every device running the same wasmtime and SQLite ([op-budgets spike](https://github.com/TorchlightSoftware/carbondb/blob/efff10cfa0affe5548d4d983d20aa26cadcedb48/spikes/op-budgets/README.md)). The core pins both (`wasmtime = "=50.0.1"` in `crates/core/Cargo.toml`, `rusqlite = "=0.39.0"` with its bundled SQLite in `Cargo.toml`), but a release that upgrades either may count differently: wasmtime may charge an instruction differently, and SQLite may plan a statement differently. An op near its quota could then pass on a device on one release and fail on a device on the next, and the two would diverge.

A service's own statistics change SQLite's plans too: a service may run `ANALYZE` on its own tables, which writes `sqlite_stat1`.

## To decide

- Whether devices sharing a channel must agree on the release that counts quotas, as they agree on a package's version, moving to a new one at a place in the shared order.
- Or whether an op records the fuel and steps its author counted, for a device that counts differently to trust.
- Whether `ANALYZE` stays open to services, and whether `sqlite_stat1` replicates like their tables.

## To watch

Upgrades of the toolchain services build with, which change what a release runs:

- componentize-qjs: async import issues ([#101](https://github.com/andreiltd/componentize-qjs/issues/101), [#112](https://github.com/andreiltd/componentize-qjs/issues/112)), and no `fetch` or `console` of its own ([#104](https://github.com/andreiltd/componentize-qjs/issues/104)); `carbondb/service` supplies both. jco 1.42 ships componentize-qjs 0.5 while 0.6 is out.
- ComponentizeJS (StarlingMonkey) as another JavaScript engine once its imports can be async: faster, about 8 MB per component.
- WASI 0.3 in wasmtime: wasmtime-wasi-http 50 calls its 0.3 module experimental and ships 0.3.0's WIT while 0.3.2 is out, so a guest built against a newer 0.3 may need a newer wasmtime.
- Rust services on WASI 0.3, once Rust has a stable `wasm32-wasip3` target and its HTTP libraries move.
- JavaScript builds are not deterministic: componentize-qjs runs Wizer itself and offers no way to fix the clock or randomness it sees, so two builds of one source give different bytes, and so different versions (two builds of the counter fixture differed in 160 bytes).

## Related

- [Upgrading a package's version](upgrade-package-version.md), the same question for a service's own code.
