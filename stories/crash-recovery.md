# A call a crash interrupts should leave a consistent result

Status: draft — resuming multi-step calls and cleaning up after failed ones are still open

A crash can interrupt a call at two places: before its result commits, and after it commits but before the core finishes cleaning up what a failed run made. Both should leave the same state as a call that was never interrupted.

A crash or power loss that cuts a single op short is repaired as each store opens: an op's result commits with everything it depends on, ops a store lost are pointed to again from its channel's log, and every reason to reconsider an op is checked again ([internals.md](../docs/internals.md#surviving-a-power-loss)). What remains is a call that builds things outside its store in several steps.

## An interrupted op should resume to the same result

The op log records each op as it arrives, and an op without a result runs again when its service is next ready (`applies_an_op_left_without_a_result_once_its_service_is_registered_again` in `crates/core/src/tests/oplog_entries.rs`). Calls that build things in several steps aren't covered, and at least one fails: if the app crashes during `POST [@carbon]/identity` after the file of one of the identity's services is created but before the call's result commits, the call runs again on restart, creating that service fails with a `409` because its file exists (`ServiceStore::create` in `crates/core/src/channels/service.rs`), and the identity is left half made with an error as its outcome.

Each step of a multi-step call should find what an earlier run already built and carry on, rather than failing, so the result is the same whether or not the call was interrupted. A resumed run reaches the same ids where they derive from the op, as a store's does; a synced channel's id is its p2panda space's ([internals.md](../docs/internals.md#channels-logs-and-stores)), so a resumed run makes a new space and leaves the first behind.

## A failed op should leave nothing behind, even across a crash

When a `[@carbon]` op that created a channel or service fails on its first run, the core deletes what it created and stops following their p2panda spaces (`Carbon::unmake` in `crates/core/src/channels/mod.rs`). That cleanup runs after the op's error commits, so a crash between the two leaves the files behind: the op is settled and never runs again, so nothing deletes them.

What is left depends on where the service was recorded. One created inside the system's own op, such as founding an identity, is recorded in the system database in that op's transaction, so the failure rolls the record back and leaves only an unrecorded file. One created by a `[@carbon]` op on a channel's handle, such as `POST [@carbon]/services`, which runs in the channel, is recorded in the system database at once, outside that op's transaction, so it stays recorded as held by this device, though no channel names it. Retrying is not blocked: a new op derives new ids, so the leftovers are only wasted disk and, for a recorded one, a service opened on every start.

Cleanup could become something the device finishes on its next start rather than something it must finish before a crash: as each store opens it is already checked against its channel's log (`crate::calls::recovery`), and the same start could find what no settled op still accounts for and delete it, the same way whichever op created it.

## To decide

- How a step tells a service it already built from one that belongs to someone else.
- Whether a resumed op's calls into other services, which may have committed before the crash, run twice.
- How the core tells a leftover from a service still in use: a file with no record in the system database, or a record no channel names.
- Whether recording a new service in the system database should commit with the op that created it, so a failure rolls back the record wherever the op ran.

## Testing

Data-driven crash tests, without mocks: for each step of a call that builds things (`POST [@carbon]/identity`, `POST [@carbon]/channel`, `POST [@carbon]/services`), leave the files and records as they would be after that step, reopen CarbonDB, and check that the call finishes, or is cleaned up, with the same result and state as an uninterrupted one. The power-loss tests' helpers fit: a file copied as it stood and put back once the device is off (`crate::testing::FileCopy`, `turn_off`).
