# An Otto developer handles sync errors in the form Otto already uses

Status: backlog — `[@error]` is built ([services.md](../../docs/services.md#error)); how it meets Otto's error handling is not addressed

## Idea

Over p2p sync, a call can fail after the app was told it succeeded: an op refused when it merges with ops made elsewhere, or applied and then undone by a rewind. Services need not change for this: a refusal is still the service's own error. What changes is when and where the app hears of it.

An app hears of errors two ways: inline, from each call's own response; or by watching `[@error]`, which lists every error in the channel on this device whatever its source, like uncaught exceptions or an event emitter on the process. `[@error]` keeps both kinds sync adds in one table: ops that did not apply here, keyed by op hash, and messages that failed the receive check and never became ops, keyed by p2panda operation hash ([rejected after merge](rejected-after-merge.md) covers what a person does with them).

## To decide

- What responsibilities p2p sync adds for an app developer, compared with a request that fails at once.
- Whether those errors can take a form Otto developers already know (a failed request, an error handler), with more kinds of error, or need a separate channel such as watching `[@error]`.
- What gap remains, and what happens to an app that specifies, or does not specify, a handler for each new kind.
