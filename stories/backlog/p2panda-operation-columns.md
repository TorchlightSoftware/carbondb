# p2panda's store should keep each operation's header once

Status: backlog

## Idea

p2panda's `operations_v1` table keeps each operation's header as a blob, and again, field by field, as hex text: its hash, verifying key, signature and payload hash (`p2panda-fork/p2panda-store/migrations/20250928132835_create_operations.sql`). Hex doubles each field's size, so the copies come to about 320 bytes per operation, kept until pruning, for every op of every synced channel.

The store reads operations back by hash and by verifying key (`p2panda-store/src/operations/sqlite.rs`, `p2panda-store/src/logs/sqlite/mod.rs`); it writes the signature and payload hash but never filters on them, so the header blob alone can hold them. The hash and verifying key stay as columns, stored as 32-byte blobs.

It is a change to p2panda alone, so it goes in as a pull request branch off upstream's `main` and is cherry-picked into our `carbondb` branch ([CLAUDE.md](../../CLAUDE.md)).

## To decide

- Whether upstream accepts a migration that changes the column types of an existing table, or prefers a new table version.

## Related

- [Each op should be held once](../consolidate-op-storage.md), which would drop the larger copy: the op's body held both here and in the channel's log.
