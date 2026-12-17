
Can you restate what the final system landed in terms of ops and database locks?  In terms of:

- local services
- replicated services
- side effects
- errors and results

Is this already documented somewhere?  I propose to document it in docs/runtime.md.

---

Can you restate where we landed in terms of cryptographic primitives, and how we mediate access to them?  Walk me through what happens in our identity creation, device enrollment, chat scenario in terms of cryptographic key creation and signing/verification.

Is this already documented somewhere?  I propose to document it in docs/crypto.md.

---

Can you discuss gaps between our notion of identity, devices, channels and membership, and p2panda's notion of devices, spaces, groups, and membership?  What does this reveal?  Are there opportunities to more closely embrace p2panda and eliminate complexity on our end?  Is there justification for us requesting changes upstream to p2panda that would make our implementation more seamless without digressing too far from their stated architectural goals?

Is this already documented somewhere?  I propose to document it in docs/p2panda-gaps.md.

---

    Where old-ops.md says something different:
    - A device offline too long
    - Who publishes

Agreed, these are both refinements of our earlier discussion, and the document can be updated to that effect.

    What gets pruned (:44): the doc asks "when old ops can be pruned, such as old chat messages". That's deleting application data.

No.  Application data is stored in SQLite, as will be said "chat messages".  Deleting an oplog that everyone has already seen and synced is safe to do.  It does mean however that newcomers to the chat will need SQLite snapshot + ops in order to catch up with their peers.

Please update the doc with this as well as the remaining open questions, and any other updates you are suggesting.

Then mark this agenda item as planned.

---

1: I agree, you can put it in the backlog.
2, 3, 4: set aside, don't build

And update the docs/holochain.md document as needed.  Then mark this as planned, and let's talk about the tests.

---

Reviewing docs/architecture.md:

1) the overall document is very verbose and I don't think it's fluently written for a person to be able to quickly understand and navigate it.  Suggest a better overall layout for this.  Your audience is a person who's evaluating CarbonDB and deciding whether they want to build an app on it.  You should give them enough understanding of the underlying architecture to know what they're dealing with, and to evaluate whether it's appropriate for their workload and use case.  Accomplishing this goal is more important than pedantic completeness.  If you want to be pedantic, backload it to the end.

    - **A service declares the services it calls,** reads and writes alike in its `service.toml`: `calls = ["roles", "ledger"]`

2) I know it should apply to `callsync`, but I think not to `call`?

    A channel's services and what they call form a graph with no cycle

3) again, should apply only to `callsync`

    A late op is tried in place first
    Reading one row by its key
    Otherwise the service rewinds

4) This is very key information.  It can probably be stated more succinctly, and should have some mention of how callsync extends the same semantics to a tree of ops and applies them in a single transaction.

    Effects are made once

5) Side effects probably deserve their own section in the document.

Removing a member, leaving and revoking a device

---

I deleted stories/README.md.  It's just duplicating the stories themselves and creating a maintenance burden for us whenever they change.  It doesn't add enough value to justify existing in this form.

    Agreed, to build

Just say TODO.

    │ No one is told when no horizon  │ Managers hear when a voting round │
    │ can be minted                   │  stalls                           │

That's good, but I'd like you to use "should" language and point to the desired state.

---

    An endpoint that always answers 503 isn't a feature yet

Link to the story instead.

    To serve a channel over HTTP today, write an adapter

Again, link to the story which will describe how we will do this properly.  Don't describe workarounds for a situation that is rapidly evolving.  You're just wasting your time and creating more text that needs to then be updated.

I agree with everything else.  Give it another edit round.

---

    1. A one-line definition, then a quick start

A database for p2p apps that care about data custody and privacy.

    2. Guarantees

Do this second.

    3. Code

Do this third.

---

Here, use this:

Guarantees

- You write REST-compatible services that talk to SQLite.  SQL transactional semantics are available across all services running in a channel.  This allows traditional RBAC and business logic to be applied.
- Your backend runs on your users' devices.  Devices sync peer to peer and encrypted end to end. Servers are optional to increase throughput and availability, but they can't read your data.
- Your rules hold everywhere. Every replica applies the same writes in the same order, re-running your handlers, so they reach the same state, offline included.
- Explicit Side Effects: Service code is executed in a WASM sandbox; all side effects must be declared up front.  They run once and only the result is synchronized to peers.

Our Purpose

- To make p2p apps as easy and familiar to build as traditional client/server software
- To promote free speech, personal autonomy, and private custody of data
- To promote an economic model that serves the individual rather than selling their attention and data to the highest bidder

---

Reviewing docs/guarantees.md:

The way this is structured overall just needs to be rewritten.  There's still too much duplication, and dangling paragraphs of stuff that *almost* addresses what I need and then just turns out to be fluff.

I'd like to see something more like this:

Introduction
Table of Contents
Services
Channels and Access
Call
Callsync (split these out from the current table, I think it would make more sense to just describe them thoroughly, one at a time)
Replication and Consistency
Horizons and Pruning
Rules for Service Authors

---

    Reads are calls too, answered from this device's state

Fine.  I don't want to argue about that.

    The table row is wrong.

Yeah, in general the table looks like garbage to me, and creates more confusion than it alleviates.  That's why I proposed just breaking it up into CALL/CALLSYNC.

    - Two of the rules for service authors aren't in the doc.
      - A GET that calls a write is refused with a 400
      - A handler that returns before its calls settle fails with a 500, so await every call.

Sure.

    a call to its own service runs inside the op under a savepoint

I don't know if I like the use of the word "savepoint".  I think maybe that's SQLite terminology?  If you use it, explain it the first time.  Can you explain calls in terms of read consistency and write consistency?

    A read gets what the service answered on this device at that moment

Instead: A read gets the current local state, at the correct time in the oplog.  A caller records the call's first result: it may change later due to conflict resolution, and the caller will not be notified.  If you need consistency between calls, use Callsync instead.

    do you accept moving Replication and Consistency ahead of Call and Callsync

I put it that way because I think it makes more sense to the reader.  First describe what I can do (call/callsync) and then describe what the result is (Replication & Consistency).

    and adding an Effects section?

Yes, that's good.

And we won't be covering this in an agenda item, we'll just be performing the changes directly.

I'm fine if you want to take a stab at this rewrite.

---

I don't like that you're using "packages" to describe service WASMs.  Package already means something in the Node.js world, and we use it in that sense elsewhere.  I don't think we need a second word to describe what a "service" is, just call it a "service".

    - **Removal is a position in the oplog, never a time.** Removing a member, a member leaving, or revoking a lost device records, for each device covered, the last op of its log the remover held: ops up to it stay; ops past it are denied on every replica, `403 DENIED`, and what depended on them fails. Welcoming the identity again ends a removal from the welcome on; a revoked device never comes back, and rejoins under a new key.

That doesn't read very fluently.  Can you fix it?

    **To its own service,** either binding, `call` or `callsync`, runs the call inside the same op:

Hmm.  I'm not sure that it should.  I think `call` should just always behave like a side effect, essentially, and you should use `callsync` if you want transactional ACID.  I bet that would probably clean up the code as well.

---

    1:
    about 290 mentions in Rust, about 64 in docs and stories, and five story files with "package" in their names.

That's an annoying proliferation, but I'm glad we're getting rid of it now.

    2: agree

    3:
    Your new Call intro says "fire-and-forget", but a handler must await every call

Claude.  Can you manage to say what I said without exploding the verbosity 5x?

I'm in agreement with denying "call" to the same service.

---

    Use it for a step nothing needs to undo

Use it for a step you won't need to undo

    the running service's id field is called service

Call it `id`.

Proceed with these changes.

---


