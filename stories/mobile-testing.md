# CarbonDB should be proven on phones and across platforms

Status: draft

## Idea

CarbonDB is meant to run on every device a person uses ([app bindings](app-bindings.md)), and every replica must reach the same state from the same ops whatever it runs on. Its tests run on Linux x86 desktops, where memory is plentiful, the process is never suspended, and every replica shares one architecture. Phones differ on each count, so CarbonDB should be measured on them, and replicas on different architectures should be checked against each other.

## Acceptance

- **Same state on every architecture.** The scenarios that prove convergence on one machine replay on x86 and ARM, on Linux, macOS, Windows, Android and iOS, and every replica ends with the same cell hash and the same outcome for every op, `422 QUOTA_EXCEEDED` included.
- **Within a phone's memory.** A device holding a busy channel, catching up after a long time offline, or joining from a large snapshot stays within the memory an OS allows a foreground app, and within what it allows in the background.
- **Killed and resumed.** The OS suspending or killing the app mid-sync, mid-rewind or mid-snapshot leaves a device that resumes and converges ([crash recovery](crash-recovery.md)).
- **Compiling services.** The time to compile each built-in service on a mid-range ARM phone, at first start and after an upgrade, and the time services take where they run interpreted ([iOS ahead-of-time packages](ios-ahead-of-time-packages.md)).
- **Battery and data.** What a device spends keeping its channels synced through a day of a team's chat.

## To watch

- Fuel and VM steps must count the same on every platform, or an op near its quota passes on one device and fails on another ([runtime upgrades](runtime-upgrades.md)). An interpreter on iOS may count differently from wasmtime's compiled code.
- wasmtime makes floating point deterministic across architectures only when asked: NaN canonicalization and deterministic relaxed SIMD are options the engine does not set today (`engine` in `crates/core/src/wasm/compile.rs`).
- A component's memory is bounded by what WebAssembly addresses, not by a limit CarbonDB sets; the engine has no resource limiter today.

## To decide

- Which devices make the reference set: a mid-range Android phone and an iPhone at least, and whether a device farm runs them.
- Whether cross-architecture checks run in CI under emulation (QEMU) or on real ARM machines.
- What memory ceiling a device holds itself to, and what it does as it nears it: refuse to follow more channels, pause catching up, or stop a service.

## Related

- [Sync should be proven on simulated networks](network-testing.md), whose later section covers mobile networks: IPv6 only, and wifi to cellular handover.
- [CarbonDB should be proven over weeks of running](soak-testing.md).
