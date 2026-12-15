# Services should ship as hashed packages that declare their bindings

Status: agreed

Packages are built: every service but `[@carbon]` is a WebAssembly component carrying its `service.toml`, versioned by the hash of its bytes ([docs/wasm-services.md](../docs/wasm-services.md), [docs/lifecycle.md](../docs/lifecycle.md)). The items below come next.

## `version` and `vars` in service.toml

The runtime should accept both; it takes only the `service.toml` fields it knows (`crates/service-bindings/src/manifest.rs`):

- `version`: the version the package declares, semver canonically. It is advisory: CarbonDB records it beside the hash and never trusts it, since only the hash says which code ran ([moving a service to a new version](backlog/upgrade-package-version.md)).
- `vars`: constants the handlers read.

## A generator ports a Worker's wrangler.toml

A generator writes `service.toml` from a `wrangler.toml` for services ported from Cloudflare Workers. It runs in one mode, such as production, and emits only that environment, without environment sections. `d1_databases` become `sql`, `vars` carry over, and every field it drops is reported as a warning. `r2_buckets` are left for [file bindings](backlog/file-bindings.md); D1's query API is [D1 compatibility](backlog/d1-compatibility.md).

Tests: a `wrangler.toml` with several environments yields only the chosen one, and every dropped field is warned.

## A package is identified across devices

A channel's `[channel]` names each of its services with the package that runs it and its version (`GET [channel]/services`, [services.md](../docs/services.md#channel)). Today that is the name the package is registered under on the device that created the service, and its hash. A peer needs more to find the same package: a name unique across packages, as npm scopes give (`@acme/roles`, `@other/roles`), or its version hash, which changes on every upgrade ([package names](backlog/package-names.md)).

Fetching a package's bytes from peers, so a device can join a channel whose packages it lacks, is planned in [p2panda-sync.md](p2panda-sync.md#fetching-packages).
