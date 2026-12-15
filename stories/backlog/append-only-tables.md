# A table only ever appended to should be readable without coordination

Status: backlog

## Idea

Some tables only ever gain rows: the channel's op log is one. A row there never changes once written, so a read of it never goes stale, and a watch need not track it: `[@error]` joins the op log for the input of each op that did not apply on this ground ([services.md](../../docs/services.md#error)). Today the rule is implicit, applied case by case.

A tag on the table could state it, so the runtime knows which reads need no tracking and which tables may be read across a boundary without coordinating.

A tag on a call is a related promise: `append` on a POST would say no handler depends on the row it inserts being absent, so a late insert-only op applies in place even when a later op read its whole table. Today such an insert rewinds the later ops that read the table; inserts of rows no later op read already apply in place.

## To decide

- Should the rule that append-only tables are safe to read uncoordinated be formalized, and expressed as a tag on the table?
- Can the tag be enforced, updates and deletes refused with an error? Some writes remove rows from tables that are otherwise appended to: horizons and pruning drop old history.
- Whether calls carry an `append` tag, and whether a tagged op whose changeset holds anything but inserts fails on every replica alike.
- Whether a watch narrows from the tables it read to the rows, as an op's read set does for a row looked up by its whole key, so a write to another row runs it no more.
