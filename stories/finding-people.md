# A person should be able to find another by name

Status: draft

## Idea

Starting a conversation with someone should not require already holding their identity id or a code they sent. A person should be able to look someone up by a name they know, such as a username or an account their [public proofs](public-identity-proofs.md) claim, and reach the identity behind it: follow its list, check its proofs, and send it a sealed message or invitation ([encrypting for an identity](sign-and-verify.md#encrypting-for-an-identity)).

Proofs alone don't make an identity findable: they live on its list, and only someone who already knows the identity follows that list. Discovery needs a place everyone can reach.

- **Relay servers holding public channels.** An always-on server runs CarbonDB and holds public channels where identities post what they want found: a name, their identity id, their proofs. This is the role p2panda-sync gives a configured bootstrap, a well-known place to post invites, identities and cryptographic claims ([p2panda-sync](p2panda-sync.md#nodes-and-network)).
- **An identity chooses to be listed.** Nothing about an identity is posted until it posts it, and it can withdraw what it posted.

## To decide

- What a directory entry holds, and which service answers lookups in a public channel.
- How names stay unique within a directory, or whether they are claims a looker-up weighs by their proofs.
- Who may post to a public channel, and how its relay keeps out spam.
- How an app learns which relays to ask, and whether directories on different relays federate.
- What a lookup reveals to the relay: who is looking for whom.

## Related

- [Anyone should be able to verify an identity's public proofs](public-identity-proofs.md)
- [Identities outside a channel should read and write its services over HTTP](remote-access.md)
