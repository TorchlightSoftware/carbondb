# A person should be able to host services on heavy devices and reach them from light ones

Status: backlog

## Idea

A person may assign some of their devices to a "heavy" group and others to a "light" group.

- **Heavy devices** do the hosting, such as a dedicated server in the living room or a paid relay on Cloudflare.
- **Light devices**, such as a phone or laptop, keep access control enabled but reach the services remotely ([remote access](../remote-access.md)).

`heavy` and `light` could be device tags in `[identity]`, alongside `manage`, read by the identity's assignment policy ([p2panda-sync.md](../p2panda-sync.md#the-assignment-policy)), which places each service on suitable devices.

## To decide

- A device's own access policy: the most access it accepts in any channel, such as a pull-only device acting as a blind relay, so a device holds the lower of its identity's grant and its policy. Where a person sets it.
- Relay devices: a device whose host also runs an iroh relay, giving its identity a relay URL ([p2panda-sync.md](../p2panda-sync.md#nodes-and-network)).

## Related

- [An identity can replace the default assignment policy](assignment-policy-override.md)
- [An identity that is not a member reads and writes a channel's services, seeing only what its roles allow](../remote-access.md)
