# A service should be able to store files

Status: backlog

## Idea

Services keep more than rows: retained documents, images, exports. A `file` binding in `service.toml` gives a service object storage, the way `sql` gives it a database. The planned `wrangler.toml` generator ([packages](../packages.md#a-generator-ports-a-workers-wranglertoml)) would translate `r2_buckets` to it. Each instance of a service has its own file store, as it has its own SQLite store ([TERMS.md](../../docs/TERMS.md#channels-and-services)). Unlike `fetch`, which reaches the world outside and is recorded as an effect, a file store is the service's own state, replicated with it.

A service's statements make and read no value longer than 2,000,000 bytes, as in D1 ([lifecycle.md](../../docs/lifecycle.md#quota-and-timeouts)): SQLite holds communication, coordination and text. The direction for files is a content-addressed store apart from SQLite, each file kept and fetched by the hash of its bytes, with rows holding the hash.

## To decide

- How files replicate: inside ops, as blobs p2panda carries, or by hash with the bytes fetched separately.
- Whether a file write is part of the op's transaction, so a rewind removes it.
- Size limits, and what a device does while a file it needs hasn't arrived yet.
- The handle a handler gets: put, get, list and delete by key.
