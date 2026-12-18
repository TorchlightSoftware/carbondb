# Should a channel be able to keep forward secrecy, as Signal does?

Status: backlog

## Why

Channels serve collaboration: a member who joins sees what the group already has, so everyone works from the same picture. Some groups want the opposite, as Signal does: a newcomer sees nothing from before they arrived, and messages disappear once read.

## What we know

- Every channel's p2panda space uses p2panda's data encryption scheme (`p2panda_encryption::data_scheme`, in `p2panda-spaces/src/types.rs`): one group secret, replaced when the group changes, such as on a removal; members keep earlier secrets, so a new member can read earlier data.
- p2panda's message encryption scheme ratchets a key per member and per message, dropping each key once used: forward secrecy, at the cost of never sharing earlier data with a newcomer ([p2panda-encryption](https://github.com/p2panda/p2panda/tree/main/p2panda-encryption)).
- A channel's ops, and the scheme they travel under, keep their meaning for the channel's life.
- `[list]` already runs on a different p2panda primitive: a signed, unencrypted stream per identity ([sync.md](../../docs/sync.md)).

## To decide

- Whether an ephemeral kind of channel, such as a private chat, runs on the message scheme, as `[list]` runs on its own stream.
- What its services can rely on that a channel's can: a shared order, rewinds and horizons need every member to hold the ops, while forward secrecy drops them.
- Whether disappearing messages fit in such a channel, and only for append-only data such as a chat transcript.
