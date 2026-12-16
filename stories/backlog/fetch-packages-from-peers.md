# A device should fetch a package it lacks from its peers

Status: backlog

## Idea

A device joining a channel should be able to run its services even when its app never registered their packages. Fetching the package from peers should be the first step of a service's start whenever this device lacks it, bounded by its startup timeout like the rest, in place of `PACKAGE_UNAVAILABLE` ([docs/lifecycle.md](../../docs/lifecycle.md)).

- A package's version is the hash of its bytes, and every op carries the version that handles it, so fetched bytes can be checked against the ops they will run.
- p2panda-blobs moves large files between peers.
- When every device runs the same app, each registers the same packages, and none needs to fetch one.

## To decide

- How a device learns which package a service runs: this rests on how a package is identified across devices ([package names](../package-names.md)).
- How it fetches the bytes from peers, and checks them against the version the service's ops carry.
- Where a fetched package is kept, since an app registers its packages on every start and none is stored in the database.
