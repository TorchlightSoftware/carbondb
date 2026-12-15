# A device should see and bound how long a callsync read waits for the service it reads

Status: backlog

## Why

A `callsync` read inside an op waits until the service it reads has applied every op this device holds placed before the reader ([internals.md](../../docs/internals.md#consistent-reads)). That wait is this device's own processing, not the op's work: it counts against no quota, and no clock ends it, so a device never refuses an op because it was slow to catch up. A service read that stops stops its readers with it, and they resume together ([lifecycle.md](../../docs/lifecycle.md#states)).

What is left unmeasured is a service read that is slow but running: one far behind after a long time offline, or busy applying a long run of ops. Its readers wait as long as it takes, holding their own stores' write transactions meanwhile, and nobody sees why.

## To decide

- What to measure: how long reads wait, by the service read, reported in `GET [@carbon]/status` or a run state of its own.
- Whether a wait past some bound should pause the reader's service, as a stop does, so its other callers hear why, rather than leave its op applying.
- Whether a reader could let go of its store while it waits, so the reader's other ops are not held behind it.
- Whether a reader skips running again for a change placed only just before it.

## To measure

Rewind costs are measured, not estimated:

- **A late op that reaches far back.** Sarah's laptop was offline for most of the window, its first op in that time removed Ann's role, and Ann has written hundreds of entries across `[books]` and `[worklog]` since, reading her role through `callsync`. Measure the ops each service runs again, the time each spends rewinding, how long each accepts no new ops, and how many intermediate states watches show. Rewinding in batches would keep the interface responsive, and reporting what changed as one summary would spare an error per op.
- **Rewind cost under realistic load:** ops per service, how deep a late op lands, changeset storage and apply latency.
- **The session every op records,** in single-node mode too: old values, and each changed table's columns read once per op.
