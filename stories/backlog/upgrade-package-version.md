# A manager should be able to move a service to a new version of its package

Status: backlog

## Idea

Every op records the hash of the package that handled it, and later the version the package declares ([packages](../packages.md)). When an app ships a new version of a package, each service a channel names with it has to move to it, and every replica has to agree from which op onward the new version applies. One shape: a package names the versions it supersedes, and moving a service is an op on `[channel]`, so it lands in the shared order like any other.

A rewind re-runs later ops with the handler code a replica has now; if that code changed since they first ran, a replica that rewinds gets different results from one that never did. So CarbonDB's side of the contract stays simple:

- A device runs one version of each service at a time. It never keeps an old version around to apply old ops, or to re-run them in a rewind.
- Today the core refuses an op made for another version than the one this device runs, with a `409` (`same_version` in `crates/core/src/calls/dispatch.rs`).
- After a move, the new version decides about ops written under older ones, whether they arrive late or a rewind re-runs them: it supports each one, migrating its input to the current shape when needed, or refuses it. A version the package declares is recorded, never trusted: a breaking change labelled as a patch shows up as ops the handler refuses.
- Service code and schema only move forward. CarbonDB never reverts a schema to replay old ops under old code, since any gap in a service's migrations would turn into data loss.

For example, peers A, B and C run version 0.2.0 of a service, and C goes offline with ops it has not yet published. A upgrades to 0.2.1, whose schema renames a column, and writes an op; B upgrades and applies it. C comes back, upgrades, and applies A's op. A and B now receive C's ops, written under 0.2.0, and 0.2.1 decides for each one whether to migrate its input to the new column or refuse it.

Established practice services can follow: upcasting, as event-sourced systems translate old events into the current shape when read (Greg Young, *Versioning in an Event Sourced System*); lenses, as Ink & Switch's Cambria translates data between schema versions; and expand, then contract, keeping the old shape working until no member still runs the old version. App releases also bound old offline ops: a version may refuse ops from versions it no longer supports.

## To decide

- Whether a package names the versions it supersedes, or the upgrade op names both.
- What a device that lacks the new version does with ops from it: hold the service at that op until the app upgrades, or refuse them, as it refuses an op made for another version today.
- How migrations run across versions.
- Whether a service that migrates an old op's input can guarantee its writes are identical, byte for byte, to what the old handler would have written. An op is a call re-run through current code, not a recorded fact, so if it cannot, migration risks the same drift it is meant to prevent.
- Where a migration that changes cells already in a store (a column with a non-null default, a backfill) takes effect. A service's migrations run in its setup, outside the shared order, whose change the store's cell hash records apart from any op ([internals.md](../../docs/internals.md#each-stores-cell-hash)): the hash now stays true, but its value as of a place before the migration counts the migrated cells, and devices on different versions hash the same ops differently, so horizons compared across the move would not match. Taking effect at the move's place in the shared order, with its change recorded there, would keep both right.

## Related

- `POST [channel]/services`, which `POST [@carbon]/services` changes a channel's services through, the same kind of op ([services.md](../../docs/services.md#channel)).
- [Devices count an op's quota the same across CarbonDB releases](runtime-upgrades.md), the same question for CarbonDB's own runtime.
