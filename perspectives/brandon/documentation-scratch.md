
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
