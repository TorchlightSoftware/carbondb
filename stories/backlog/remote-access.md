# Identities outside a channel should read and write its services over HTTP, seeing what their roles allow

Status: backlog — promised for 1.0

## Idea

Data custody is CarbonDB's first goal: whoever holds a channel decides who sees what in it. Membership is the way into a service today, and it hands over the whole channel: every member's device holds every service in it, and p2panda's access levels are ordered, so a device that can write a space can read and decrypt all of it.

An identity outside a channel should read and write its services through a member's device over HTTP. Services already have REST semantics (`POST [chat]/messages`, `GET [chat]/messages`), so HTTP is the well-trodden route. Granular role-based access decides what the caller sees: it sees only what its roles allow, never the channel's whole state. A customer placing an order, or a stranger asking to join, can write to a service without being able to read it.

The same route lets a light client use CarbonDB without holding the whole channel, such as a phone reaching services its owner's heavy devices hold ([heavy and light devices](heavy-and-light-devices.md)).

## What we know

- Access is per channel, `pull`, `read`, `write` or `manage`, on every service in it ([guarantees.md](../../docs/guarantees.md#channels-and-access)). Peers enforce write limits by re-running handlers, but cannot enforce read limits on one another, so a partial read needs a device that serves it.
- A pull-only member gets no keys: it carries ciphertext it cannot read.
- p2panda attaches application-defined conditions to access (`Access<C>`), worth examining as a way to narrow write.

## To decide

- Who serves the endpoint: a member's always-on device, a relay, or a host the channel chooses; and how a caller finds it, since a channel has no network address.
- How the serving device authenticates the caller: for example, a request signed by one of the caller's devices, checked against its identity's list ([services.md](../../docs/services.md#list)).
- Where roles live and who checks them: the core, or a role service in the channel; and how a GET's answer is narrowed to what the caller's roles allow, rows as well as calls.
- How a role service learns that a channel's members changed.
- Whose op a remote write becomes: an op of the serving device, with the caller's identity in its input, or an op the caller signs.
- How the caller learns a write's outcome, since a write can fail after it applied ([guarantees.md](../../docs/guarantees.md#how-an-app-learns-a-writes-final-outcome)).
- How a service key whose method is not HTTP's is reached.
