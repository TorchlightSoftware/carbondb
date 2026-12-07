# Devices count an op's quota the same across CarbonDB releases

Status: backlog

## Why

An op is refused on every device when its handler does more work than its service's quota allows: wasmtime fuel for what the component computes, and SQLite VM steps for what its statements do ([lifecycle.md](../../docs/lifecycle.md#quota-and-timeouts)). Both count the same on every device running the same wasmtime and SQLite ([op-budgets spike](https://github.com/TorchlightSoftware/carbondb/blob/efff10cfa0affe5548d4d983d20aa26cadcedb48/spikes/op-budgets/README.md)). The core pins both (`wasmtime = "=50.0.1"` in `crates/core/Cargo.toml`, `rusqlite = "=0.39.0"` with its bundled SQLite in `Cargo.toml`), but a release that upgrades either may count differently: wasmtime may charge an instruction differently, and SQLite may plan a statement differently. An op near its quota could then pass on a device on one release and be refused on a device on the next, and the two would diverge.

A service's own statistics change SQLite's plans too: a service may run `ANALYZE` on its own tables, which writes `sqlite_stat1`.

## To decide

- Whether devices sharing a channel must agree on the release that counts quotas, as they agree on a package's version, moving to a new one at a place in the shared order.
- Or whether an op records the fuel and steps its author counted, for a device that counts differently to trust.
- Whether `ANALYZE` stays open to services, and whether `sqlite_stat1` replicates like their tables.

## Related

- [Upgrading a package's version](upgrade-package-version.md), the same question for a service's own code.
