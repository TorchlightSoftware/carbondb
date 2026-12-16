# A JavaScript test should deliver an op late and see a write's fetch replayed

Status: backlog

## Idea

Rust tests replay a write's recorded `fetch` after a rewind through `[probe]`, over WASI 0.2. JavaScript's `fetch` goes through WASI 0.3, into the same host hook and the same `fetch` effect, and a JavaScript test should prove the same: a write that fetches on one device, an earlier op delivered from another, and a replay that gets the recorded response and sends nothing.

Ops travel between devices as signed p2panda operations, admitted by the receive check (`crates/core/src/nodes/receive.rs`) whatever carried them. The test needs a way, from JavaScript, to hold back one device's operations and deliver them to another later, such as two Node processes whose sync the test pauses and resumes.

## To decide

- Whether the test pauses p2panda sync between two devices, or hands a device's signed operations to the other through the receive check.
