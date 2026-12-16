# CarbonDB should get a security and privacy review

Status: draft

## Idea

Finish the initial prototype first, then carefully consider and revise its security and privacy.

## To review

- What publishing an identity reveals: its device public keys and proofs still show how many devices it has ([public identity proofs](public-identity-proofs.md)).
- What follows from having no server to order changes, such as two devices revoking each other concurrently, and defences such as a paper key or a hardware key required for device changes.
- Whether the paper key can stay outside p2panda, given that members above Pull need current key bundles.
- p2panda's group encryption, which is a custom protocol with no audit found.
- Dev and test mode, which keep keys in SQLite in plaintext, and the [secure key storage](secure-key-storage.md) that production requires.
- War-gaming adversarial members against the design.
- Creating a channel or a service cannot be undone, and if a rewind refuses the op that created it, it stays, unattached. Who can create channels and services that outlive their attachment, and what that leaves behind.
- Loading compiled components from the cache directory runs them as native code, so whoever can write that directory can run code in the process ([docs/wasm-services.md](../docs/wasm-services.md)).
- What knowing a channel's id reveals:
  - Horizon votes travel signed but unencrypted on an ephemeral topic named from the channel id (`topic` in `crates/core/src/nodes/horizons.rs`), carrying device keys and op counts (the cutlines), the managers, each store's cell hash and `as_of`, so anyone online who knows the id can read who is in the channel and which devices they use.
  - Encrypting them needs a p2panda-spaces call that encrypts bytes with the space's current group secret without storing a message: `Space` offers only `publish`, which encrypts and stores (`p2panda-fork/p2panda-spaces/src/space.rs`). It would be a pull request to our fork, made as the repository's [CLAUDE.md](../CLAUDE.md) describes.
  - Even encrypted, gossip neighbours see each other's node ids, which are device keys.
  - A channel's sync topic is its space id, and p2panda leaves access control on sync to the transport ("Access Control" in `p2panda-fork/p2panda-sync/src/api.rs`), so anyone who knows the id may sync its op headers.

## Other Questions

We now have a multi-threaded app, which compiles and caches WASM on the fly, and runs potentially untrusted service code.  This was meant to run on mobile phones, among other things.  What do we need to do to thoroughly test, so that there are no performance or security bugs that would compromise the environments we run in?
