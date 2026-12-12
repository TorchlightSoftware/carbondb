# A table only ever appended to can be read without coordination

Status: backlog — not addressed now

## Idea

Some tables only ever gain rows: the channel's op log is one. A row there never changes once written, so a read of it never goes stale, and a watch need not track it: `[@error]` joins the op log for each refused op's input on this ground ([services.md](../../docs/services.md#error)). Today the rule is implicit, applied case by case.

A tag on the table could state it, so the runtime knows which reads need no tracking and which tables may be read across a boundary without coordinating.

## To decide

- Should the rule that append-only tables are safe to read uncoordinated be formalized, and expressed as a tag on the table?
- Can the tag be enforced, updates and deletes refused with an error? Some writes remove rows from tables that are otherwise appended to: horizons and pruning drop old history.
