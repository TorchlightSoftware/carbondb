# Anyone should be able to verify an identity's public proofs

Status: backlog

## Idea

Keybase's sigchain was public, so anyone could check which devices belong to a person and the proofs that bolster their trust and reputation, such as ownership of social media accounts. An identity's list now publishes its devices that way: each device's key and key bundle, signed, on a stream its id names, each listed by a device already listed, so anyone who knows the identity traces each device back to the first ([docs/services.md](../../docs/services.md#list)). The identity's own channel stays private, and the names and tags `[identity]` gives its devices with it. Proofs are what remains.

## Agreed

- A proof is a fact the identity's list publishes, signed by a device the list names, so a verifier traces it back to the origin as it does a device. The list reveals how many devices the identity has.
- People who share a channel with the identity already follow its list.

## To decide

- What a proof is: its call on `[list]`, its fields, and how a verifier checks the external claim.
- Whether a list can be exported, its signed entries posted where its stream does not reach, such as a website or nostr, and verified offline from the origin.

## Related

- [CarbonDB gets a security and privacy review after the prototype](security-review.md)
