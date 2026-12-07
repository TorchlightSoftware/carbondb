# CarbonDB: notes for Claude

## Comparing builds of p2panda (or any workspace)

When measuring one version of a dependency against another (p2panda `main` against a patched branch, say), make sure each run really is the build you think it is.

- **Never point two copies of the same workspace at one `CARGO_TARGET_DIR`.** Cargo names a path crate's artifacts by a hash that ignores where the workspace sits, so both copies write to the same files. A copy extracted from an archive (`git archive`, a tarball) keeps its files' old mtimes, so cargo sees them as older than the last build and runs the other copy's binary without rebuilding or warning. On 2026-12-06 this made p2panda `main` and `main` with the discovery check-in measure the same, and a real delay was reported as gone.
- **Pick one of these instead:**
  - One checkout, switching branches with git (`spikes/p2panda-fork`): git rewrites the changed files with fresh mtimes, so cargo rebuilds what changed. Simple, but alternating builds run by run means a rebuild on every switch.
  - A copy per version, each with its own `CARGO_TARGET_DIR` (`target/p2panda-clean-main`, `target/p2panda-clean-checkin`, ...): each builds once, and runs can alternate freely. Best for timing comparisons.
  - `cargo clean -p <crate>` between swaps also works, but rebuilds every time and is easy to forget.
- **Check that the builds differ before trusting a comparison:** two builds of the same test print the same binary hash either way, so look for behaviour only one of them has (a log line, a test that only one passes).
