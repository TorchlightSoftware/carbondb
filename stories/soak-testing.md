# CarbonDB should be proven over weeks of running

Status: draft

## Idea

A chat runs for years on devices that stay up for weeks, but every test runs for seconds. Much of what CarbonDB does happens on timers measured in hours and days: horizons are proposed every hour over a 48-hour window ([internals.md](../docs/internals.md#horizons)), a message whose device is not yet listed fails after two hours, one more than five minutes ahead of the clock is held until it catches up ([sync.md](../docs/sync.md#receiving)), a pairing code expires after two days, and a device waits ten minutes for the revoker before revoking in each channel itself. A few devices should run a team's workload for weeks and show that what each holds stays bounded and that they keep converging.

## Acceptance

- **Bounded over time.** Memory, open files, tasks, the channel's log, p2panda's store, the SQLite files and their WAL, `[@error]` and the compiled-component cache each level off rather than grow with the days run.
- **History stays near the window.** Horizons are minted on schedule, and each device's history stays near what the window holds at the workload's rate.
- **Converging throughout.** At checkpoints along the way, every device holds the same ops and the same cell hash, and each timer's outcome (a held message released, an unlisted device's message failed, a code expired) is the same on every device.
- **With life's interruptions.** Devices restart, go offline for days, and rejoin from snapshots during the run, and members join and leave.

## To decide

- Real time or a faster clock: weeks of wall time find what only real time shows, such as leaks, while the injectable clock the convergence scenarios use can run months of horizons in hours.
- Where it runs: a dedicated machine, or devices on separate networks, and whether it runs continuously against each new build.
- Which workload: the team chat the load harness defines, or several promoted workloads at once.

## Related

- [Managers should hear when a voting round stalls](horizon-stalls.md): a soak in which most of a channel's writers leave should produce the notice.
- [Sync should be proven on simulated networks](network-testing.md).
- [CarbonDB should be proven on phones and across platforms](mobile-testing.md).
