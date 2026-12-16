# Each op should be held once, the channel's op log backing p2panda's store

Status: draft

## Idea

Every op is held twice: in the node's p2panda store, which p2panda syncs peers from, and in the channel's op log. p2panda's store cannot be the op log, which keeps the shared order, effects, causes, outcomes, and the results committed with them; the op log can back p2panda's store instead.

The op log steps into p2panda's layer only through dependency injection: it fulfils p2panda's store interface, so p2panda keeps working unchanged, with extended fields for CarbonDB's own needs. Besides dropping the second copy of every op, one store can keep select ops when pruning (a channel's origin, its horizons, its policy), which pruning p2panda's store by prefix cannot.

The copy dropped is large: for a 100-byte chat message, p2panda's row is estimated at about 600 bytes and the op log's at about 500, of roughly 2.2 KB of history per op (estimated from the schemas; the [scenario replay](scenario-replay.md) measures it).

## The encrypted body

The one row holds the op as p2panda signed it: the body encrypted with the space's group secret, since the signature covers that ciphertext and peers syncing from this device must receive the same bytes. Beside it sit the op log's own fields: the shared order, the effects, the cause, the outcome and the seq.

- **A reader decrypts the body** whenever the core needs the op: to apply it, to rewind it, to answer a read. p2panda's data encryption scheme keeps every group secret unless the app drops them for forward secrecy (`p2panda-encryption/src/data_scheme`), so every op still in the log can be decrypted. It needs a p2panda-spaces call that decrypts with the space's group secrets without publishing, the counterpart of the encrypting call horizon votes need ([security review](security-review.md)).
- **Decrypted bodies are cached for a frame,** so a rewind that runs the same ops again does not decrypt each one again.
- **An op with no ciphertext yet keeps its plaintext:** this device's own ops until p2panda has published them, and every op of a channel that is not synced, which has no space.

## Obstacles

- **p2panda takes no store of CarbonDB's.** Its `Node` is built on its concrete SQLite store, not on its store traits, and 16 files of the p2panda crate name that store; its node builder takes only a database URL or a connection pool. p2panda has to be made generic over its store first, in our fork and as an upstream pull request ([CLAUDE.md](../CLAUDE.md)).
- **One node's store spans channels.** It holds every channel its identity holds, and p2panda's own space messages (membership, key agreement), which are not ops.

## To decide

- Can routing each p2panda message to its channel's file handle a store that spans every channel, and p2panda's own space messages, or is that an incompatibility?
- Is holding each op once worth making p2panda's `Node` generic over its store?
