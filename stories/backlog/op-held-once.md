# Each op is held once, the channel's op log backing p2panda's store

Status: backlog — every op is held twice today; not addressed now

## Idea

Every op is held twice: in the node's p2panda store, which p2panda syncs peers from, and in the channel's op log. p2panda's store cannot be the op log, which keeps the shared order, effects, causes, outcomes, and the results committed with them; the op log can back p2panda's store instead.

The op log steps into p2panda's layer only through dependency injection: it fulfils p2panda's store interface, so p2panda keeps working unchanged, with extended fields for CarbonDB's own needs. Besides dropping the second copy of every op, one store can keep select ops when pruning (a channel's origin, its horizons, its policy), which pruning p2panda's store by prefix cannot.

## Obstacles

- **p2panda takes no store of CarbonDB's.** Its `Node` is built on its concrete SQLite store, not on its store traits, and 16 files of the p2panda crate name that store; its node builder takes only a database URL or a connection pool. p2panda has to be made generic over its store first, in our fork and as an upstream pull request ([CLAUDE.md](../../CLAUDE.md)).
- **One node's store spans channels.** It holds every channel its identity holds, and p2panda's own space messages (membership, key agreement), which are not ops.

## To decide

- Can routing each p2panda message to its channel's file handle a store that spans every channel, and p2panda's own space messages, or is that an incompatibility?
- Is holding each op once worth making p2panda's `Node` generic over its store?
