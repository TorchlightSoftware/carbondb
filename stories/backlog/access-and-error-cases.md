# Revocations, denials and errors should hold in every case

Status: backlog

[`[@error]`](../../docs/services.md#error), revocations and the [denial re-check](../../docs/internals.md#the-access-rule) are built; these questions remain about how they hold in every case.

## To decide

- **Ops the core records in other channels are acyclic only by construction.** Cycles among a channel's services are refused when a service is added: each declares the services it calls, and `[channel]` keeps them acyclic. The ops the core's own effects record in other channels (revoking a device across the channels an identity holds, pairing) are outside that check, and acyclic only because no handler they reach records more. Should those effects be declared and checked for cycles as service calls are?
- **Whether this device's own list entry converges at once is unverified.** A list's authors changing runs convergence on every device (`crate::nodes::lists`). Does an entry this device publishes to its own list reach that path, so its own convergence runs at once?
- **The denial re-check keeps a three-way rule.** It takes up an applied op now denied and a denied op no longer denied, while an error stands, so one replica can label an op error and another denied, though neither applies it. Taking up an error now denied too broke convergence when tried: a removal that failed only for arriving before the channel's origin is held an error while it re-runs, so it does not count meanwhile, and the removal it should deny applies first and denies it for good. Is the three-way rule acceptable, or should a rewind treat an op's error differently?
