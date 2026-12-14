# CarbonDB: notes for Claude

## Changing p2panda: one pull request branch per change, cherry-picked into `carbondb`

CarbonDB builds against the `carbondb` branch of our p2panda fork (`p2panda-fork/`, https://github.com/TorchlightSoftware/p2panda), which carries every p2panda change CarbonDB needs ahead of upstream. Every change to p2panda goes in twice, so upstream gets atomic pull requests and CarbonDB never waits on them:

1. **A pull request branch off upstream's `main`** (`git switch -c <name> upstream/main`), holding that one change in one commit and nothing else: its code, its tests, and its own CHANGELOG entry under Unreleased, written to be submitted to https://github.com/p2panda/p2panda as it stands. Run p2panda's tests and clippy on it. Write the change here first, never on `carbondb`: changes flow from pull request branches into `carbondb`, never back.
2. **Its CHANGELOG checked before pushing:** `git diff upstream/main -- CHANGELOG.md` shows that branch's own entry and no other pull request's, so upstream can accept each on its own.
3. **Cherry-picked into `carbondb`**, which sits on the p2panda release CarbonDB builds against. CHANGELOG conflicts there are resolved by keeping every entry.
4. **Both branches pushed to the fork** (`origin`); then `cargo update -p p2panda` in CarbonDB picks up the new `carbondb` commit. A pull request branch that needs fixing after it was pushed is amended back to one commit and force-pushed (`--force-with-lease`), never left with fix-up commits.

Branches so far, one per pull request: `discovery-check-in`, `relay-config`, `gossip-receiver-stop`, `sync-session-duplicates`, `node-store-endpoint`, `log-start`, `space-application-order`. Opening the pull requests upstream is Brandon's call.

## Comparing builds of p2panda (or any workspace)

When measuring one version of a dependency against another (p2panda `main` against a patched branch, say), make sure each run really is the build you think it is.

- **Never point two copies of the same workspace at one `CARGO_TARGET_DIR`.** Cargo names a path crate's artifacts by a hash that ignores where the workspace sits, so both copies write to the same files. A copy extracted from an archive (`git archive`, a tarball) keeps its files' old mtimes, so cargo sees them as older than the last build and runs the other copy's binary without rebuilding or warning. On 2026-12-06 this made p2panda `main` and `main` with the discovery check-in measure the same, and a real delay was reported as gone.
- **Pick one of these instead:**
  - One checkout, switching branches with git (`p2panda-fork/`): git rewrites the changed files with fresh mtimes, so cargo rebuilds what changed. Simple, but alternating builds run by run means a rebuild on every switch.
  - A copy per version, each with its own `CARGO_TARGET_DIR` (`target/p2panda-clean-main`, `target/p2panda-clean-checkin`, ...): each builds once, and runs can alternate freely. Best for timing comparisons.
  - `cargo clean -p <crate>` between swaps also works, but rebuilds every time and is easy to forget.
- **Check that the builds differ before trusting a comparison:** two builds of the same test print the same binary hash either way, so look for behaviour only one of them has (a log line, a test that only one passes).
