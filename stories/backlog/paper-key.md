# A person should get a paper key when they create an identity

Status: backlog

## Idea

`POST [@carbon]/identity` should return a paper key once and never store it, once recovery is designed. A paper key is an offline device: in Keybase's device chain it is a full-powered device key, and it is the usual way back in when every device is lost.

Already agreed: the paper key is an `[identity]` entry only, and stays out of p2panda until recovery is designed.

## To decide

- Whether to generate and return it now as an `[identity]` entry, or wait until recovery is designed.
- Whether it is a full-powered device, as in Keybase (see [device constellation](../../perspectives/brandon/components/device-constellation.md)).
- Whether a paper key must authorize device changes, such as revoking a device (see the [security review](security-review.md)).
