# An app developer should be able to run CarbonDB in the browser and on mobile

Status: draft

## Idea

An app like a messenger has to reach people on every device they use. CarbonDB runs in Node today, through napi-rs bindings (`crates/node`) to the Rust core. The same core should run in the browser and inside iOS and Android apps, each with the API the Node binding offers: `carbon.call`, `watch`, identities and services.

- **Desktop:** the Node package, built for each platform ([native packaging](native-packaging-per-platform.md)).
- **iOS and Android:** the core as a native library the app links, with bindings for the app's language. iOS forbids JIT, so services there run interpreted unless shipped compiled ([ahead-of-time packages](ios-ahead-of-time-packages.md)).
- **Browser:** the core compiled to WebAssembly, with its storage in the browser and its network through what a page may open.

## To decide

- Which mobile frameworks come first: Swift and Kotlin, React Native, or Flutter; and how one binding serves several.
- In the browser: where SQLite lives (OPFS), how services run when the core is itself WebAssembly, and how p2panda's iroh transport reaches peers from a page, which can open no raw sockets.
- How a phone stays reachable and keeps syncing in the background, given each OS's limits on background work, and how push notifications wake it.
- Whether a browser tab is a full member device, or a light device reaching an identity's heavy ones ([remote access](remote-access.md)).
