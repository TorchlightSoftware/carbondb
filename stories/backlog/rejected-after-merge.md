# A person should learn when a call they made fails after merge

Status: backlog

[`[@error]`](../../docs/services.md#error) lists every op in a channel that did not apply on this device, with whether the core or the service gave the error, and an app watches it. This story builds on it.

## Idea

Over sync, a write can fail after the app was told it succeeded: an op that errors or is denied once ops made elsewhere merge before it, or one a horizon refuses because its device was offline past the window. Services need not change for this: the error is still the service's own, or one only the core gives. What changes is when and where the app hears of it: inline, from the call's own answer, or later, by watching `[@error]`, which lists every error in the channel on this device whatever its source, like uncaught exceptions on a process.

An app developer should hear of these failures in a form they already know, such as a failed request or an error handler, and the person should be able to work through them. CarbonDB may offer standard rebase methods an app can use where they fit: re-issuing failed ops as new ops in their original order, for one; ops that depended on each other across devices stay the app's concern. A re-issued op is an op like any other: it carries nothing tying it to the op it replaces, which a horizon may since have pruned, and peers check only that it is valid now.

## To decide

- What responsibilities sync adds for an app developer, compared with a request that fails at once, and whether those failures can reach the app in a form it already handles, with more kinds of error, or need watching `[@error]`. What happens to an app that handles none of them.
- How an error is cleared once the person has dealt with it: `[@error]` answers GETs only.
- Whether an entry names the late op whose arrival made its op fail. Entries carry `cause` today, which is the op whose `callsync` write made this one, not the op that changed its outcome.
- Whether `[@error]` needs a search beyond `GET [@error]/all` and `GET [@error]/service/:name`.
- An op history for finding a culprit op, such as a destructive offline edit, and reverting it with a new compensating op.
- Which standard rebase methods CarbonDB offers.
- Whether services share one set of error codes in `@tlsft/service-error`, onto which the codes of the runtimes services are ported from map.
