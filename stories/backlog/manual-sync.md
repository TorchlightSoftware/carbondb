# Ops should travel between devices by any transport

Status: backlog

## Idea

A log row from another device reaches a channel through `Carbon::receive` (`crates/core/src/channels/mod.rs`), which the p2panda receive path calls once a message passes the receive check (`crates/core/src/nodes/receive.rs`) and the core's tests call directly. Exposing it as a sync API of its own, independent of any transport, would make a single device more useful: a tester could play any sequence of ops between two devices from JavaScript, and someone could sync over a transport of their own. p2panda would then be one transport over the same API.

The API would export a channel's log rows after a cursor on one device and import them on another. Rows that arrive over p2panda are already signed and checked: their hash, that their device is their p2panda author, and that their identity lists the device; access is checked when each op applies (`crates/core/src/ops/access.rs`). Rows delivered by hand have none of that:

- **Signed rows.** An op's author and device are plain fields, so a row delivered by hand could claim any author. Each row would be signed with its device's key and pass the receive check when it arrives.
- **Joining a channel from its rows.** A device holds a channel only by creating it or joining it over p2panda.

## Waiting on it

- **A JavaScript write's `fetch`, replayed.** Rust tests replay a write's recorded `fetch` after a rewind through `[probe]`, over WASI 0.2. JavaScript's `fetch` goes through WASI 0.3, into the same host hook and the same `fetch` effect, but no test replays one: the JavaScript API cannot deliver a late op. Once rows travel between devices from JavaScript, a test makes a write that fetches on one device, delivers an earlier op from another, and checks the replay gets the recorded response and sends nothing.

## To decide

- Whether the sync API is CarbonDB's own, with p2panda one transport over it, or p2panda's API is the one apps reach ([p2panda-sync.md](../p2panda-sync.md#a-sync-api-of-carbondbs-own)).
- What a row is signed with and what the signature covers: the op alone, or the op and the effects its first run recorded.
- What a device needs to join a channel from rows another device sent: its origin, its packages, and the members' keys.
