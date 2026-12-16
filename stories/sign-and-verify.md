# An app should be able to sign, verify and encrypt as an identity

Status: draft

## Idea

Signing needs this device's private key, which only the system database holds, so signing is a `[@carbon]` call: a replicated service never sees a key and never calls `[@carbon]`. Verifying needs only public keys, which `[identity]` lists in the identity's own channel.

- `POST [@carbon]/sign`, on an identity's handle, signs a payload with this device's key, and answers the signature with the device's public key.
- `POST [@carbon]/verify` checks a signature against a device key, and that key against the devices the identity's list names.

## Encrypting for an identity

A person should be able to reach someone they share no channel with: send them a private message, or an invitation to a channel. An identity's list publishes each of its devices' key bundles ([docs/services.md](../docs/services.md#list)), so anyone who follows the list can encrypt for every device the identity has, and only those devices can read it.

- `POST [@carbon]/encrypt` seals a payload for an identity's devices, as its list names them; `POST [@carbon]/decrypt` opens one sealed for this device.
- An invitation sealed this way carries its code to the invitee, in place of passing the code out of band.
- Where a sealed message waits for an invitee who is offline, and how they find it, rests on [finding people](finding-people.md) and the relay devices in [p2panda-sync](p2panda-sync.md#nodes-and-network).

## To decide

- Whether verifying belongs in `[@carbon]` at all, or is a plain function an app runs, since it needs no private key.
- Whether a signature names the identity or only the device, and how a verifier treats a device revoked after it signed.
- Whether a signature is a GET, since it changes nothing, or a POST kept in the op log, as a record of what this device signed.
- What the payload is: bytes, or JSON in a canonical form, and what the signature is over besides it, such as a purpose, to keep a signature for one use from being replayed in another.
- How this relates to public proofs, which are signed by a device and verified offline from the origin (see [the public identity proofs story](public-identity-proofs.md)).
- Which scheme seals a payload for many devices at once, such as a key bundle's prekeys as p2panda's group encryption uses them, or an HPKE-style seal per device; and whether a sealed payload is also signed, so the recipient knows who sent it.
- What a device added to the identity after a payload was sealed can read: nothing, as with a message sent before it joined.

## Related

- [Anyone can verify an identity's public proofs](public-identity-proofs.md)
- [A person should be able to find another by name](finding-people.md)
