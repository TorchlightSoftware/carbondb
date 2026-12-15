# Sync should be proven on simulated networks

Status: backlog

## Idea

Every test that syncs runs its devices in one process on localhost: over mDNS, or through an iroh relay on localhost (`crates/core/src/tests/milestone.rs`, `crates/core/src/testing/network.rs`). Nothing exercises NAT, latency, loss, a relay going away, a network that splits and heals, or a device changing networks.

p2panda is tested the same way: its CI runs `cargo test` on `ubuntu-latest`, its `TestNode` binds to localhost with passive mDNS, and discovery is tested against an in-memory address book. Its fuzz targets cover malformed messages, not networks. iroh is tested in depth below p2panda, with [patchbay](https://crates.io/crates/patchbay) on every pull request (NAT pairs, degraded links from good wifi to satellite, relay fallback, switching uplinks) and with n0's Mininet-based netsim. No one tests discovery, gossip and log sync, the layers between iroh and CarbonDB, on a degraded network.

That is where the p2panda defects found so far live ([docs/sync.md](../../docs/sync.md#p2panda-and-our-fork)): discovery restarting at a bootstrap, a gossip receiver polling its ended stream, and concurrent sync sessions delivering a log out of order so that ingest loses an operation, which stalls a new channel in about 1 run in 5 of the three-device milestone test on localhost. Each is a timing or concurrency defect, which loopback hides and slow, lossy links make more likely. The last threatens convergence: the shared order and rewind repair the order ops arrive in, but not an op that never arrives.

CarbonDB should test this itself, at its own level, with patchbay: a Rust crate that builds network topologies in Linux user namespaces, so the tests stay `cargo test`s with no root and no extra infrastructure. Tests that exercise p2panda alone are offered upstream.

## Acceptance

- The milestone flows run under patchbay: a second device joining an identity, and identities joining each other's channels with a member's new device following, each with devices on separate routers.
- Every device behind NAT, across the pairings patchbay offers, including one where only the relay connects them.
- Degraded links on either side, at patchbay's levels from good wifi to barely usable.
- The relay restarting mid-sync, and a device switching uplinks with ops in flight.
- A three-device channel split in two, each side writing, then healed.
- A member posts in a shared channel while another member's devices are offline; once they come back and sync, `GET [chat]/messages` there returns the message with its author.
- Each test asserts convergence, not timing: once the network heals, every device holds every op and the same state. Each runs many times in a loop, and its failure rate is recorded.

## To watch

- The sync session retry after 5s, and acknowledgements as a high-water mark per author log across reconnects: where an op could go missing without anyone noticing.
- How long a new device waits to join without a bootstrap (about 3s on localhost) on a slow link.

## To decide

- Whether devices also compare what they hold, such as each author log's height or hash per channel, and ask again for what is missing, so that a p2panda delivery defect cannot leave a channel stalled forever. Related: [replicas proven to hold the same ops](remove-member.md#testing).
- Whether CI runs these on every change, given patchbay needs Linux with unprivileged user namespaces, or on a schedule.
- Whether clock skew between devices is simulated too (time namespaces or libfaketime), for the hold on ops more than five minutes ahead and the two-hour expiry of unlisted devices.

## Later

- Mobile networks: emulators on Android, IPv6 only, wifi to cellular handover.
- Shadow, which runs real binaries on a simulated network with a simulated clock, if a race needs replaying exactly.
