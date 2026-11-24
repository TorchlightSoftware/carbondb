# A device can see and bound how long a callsync read waits for the service it reads

Status: backlog

## Why

A `callsync` read inside an op waits until the service it reads has applied every op this device holds placed before the reader ([architecture.md](../../docs/architecture.md#consistent-reads)). That wait is this device's own processing, not the op's work: it counts against no quota, and no clock ends it, so a device never refuses an op because it was slow to catch up. A service read that stops stops its readers with it, and they resume together ([lifecycle.md](../../docs/lifecycle.md#states)).

What is left unmeasured is a service read that is slow but running: one far behind after a long time offline, or busy applying a long run of ops. Its readers wait as long as it takes, holding their own stores' write transactions meanwhile, and nobody sees why.

## To decide


- What to measure: how long reads wait, by the service read, reported in `GET [@carbon]/status` or a run state of its own.
- Whether a wait past some bound should pause the reader's service, as a stop does, so its other callers hear why, rather than leave its op applying.
- Whether a reader could let go of its store while it waits, so the reader's other ops are not held behind it.
