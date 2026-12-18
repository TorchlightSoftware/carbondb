# Tags should tell the core which writes keep their rules without being ordered, starting with tables only ever appended to

Status: backlog

## Idea

Some tables only ever gain rows: the channel's op log is one. A row there never changes once written, so a read of it never goes stale, and a watch need not track it: `[@error]` joins the op log for the input of each op that did not apply on this ground ([services.md](../../docs/services.md#error)). Today the rule is implicit, applied case by case.

A tag on the table could state it, so the runtime knows which reads need no tracking and which tables may be read across a boundary without coordinating.

A tag on a call is a related promise: `append` on a POST would say no handler depends on the row it inserts being absent, so a late insert-only op applies in place even when a later op read its whole table. Today such an insert rewinds the later ops that read the table; inserts of rows no later op read already apply in place.

## Tags from invariant confluence

`append` is one of a family. Bailis et al. classify which rules hold however writes interleave, invariant confluence, by the kind of rule and the kind of write ([Coordination Avoidance in Database Systems](https://www.vldb.org/pvldb/vol8/p185-bailis.pdf), [prior work](../../docs/prior-work.md#consistency)). Each confluent pair is a candidate tag: a promise a service author makes, letting a late op apply in place where today it rewinds.

| Rule | Write | Confluent | What a tag would promise |
|---|---|---|---|
| Unique key | insert under a generated id (`op.id()`) | yes | `append`: the op only inserts, and no handler depends on its rows being absent |
| Unique key | insert under a chosen value, such as a name | no | nothing: ordered, as today |
| Sequential key | auto-increment | no | nothing: refused today, keys come from the op |
| Value above a floor | increment | yes | the op only raises the value, so a check against the floor holds |
| Value above a floor | decrement | no | nothing: ordered, as today |
| Value below a ceiling | decrement | yes | the op only lowers the value |
| Reference to another row | insert | yes | as `append`, while the row referred to is never deleted |
| Reference to another row | delete of the row referred to | no | nothing: ordered, as today |
| Rule over one row | any write to that row | yes | nothing needed: a lookup by the whole key already reads one row |
| Derived data, such as a count or an index | any write | yes | the table is derived from others, so its readers follow those |

## To decide

- Which of these tags CarbonDB offers, what each is named, and on what: a call, a table, or a column.
- How each is enforced, so a wrongly tagged op fails alike on every replica rather than splitting them, as `append` would by refusing a changeset holding anything but inserts.
- Should the rule that append-only tables are safe to read uncoordinated be formalized, and expressed as a tag on the table?
- Can the tag be enforced, updates and deletes refused with an error? Some writes remove rows from tables that are otherwise appended to: horizons and pruning drop old history.
- Whether calls carry an `append` tag, and whether a tagged op whose changeset holds anything but inserts fails on every replica alike.
- Whether a watch narrows from the tables it read to the rows, as an op's read set does for a row looked up by its whole key, so a write to another row runs it no more.
