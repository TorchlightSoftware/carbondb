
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
