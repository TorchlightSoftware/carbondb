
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

EG

This is something that I've thought extensively about in the Symplasma project. How do you handle data visibility for existing data when adding group members. I don't think there is one correct answer, but choosing wrong creates significant friction. Signal has chosen to never show old data to new people, which is consistent with their preference toward deleting data over sharing/leaking data.
2:18 PM

BM

Ah... that's fair.

My primary use cases are more like a Trello board though.  It doesn't make sense to hide the stuff that happened before you arrived.  You would be missing big holes in the information graph.  It doesn't really serve the purpose of "we're collaborating, and I want to get you on the same page with everybody else".
2:20 PM

💯

The way this is structured now is:

- SQL stores on each peer
- a replication window is tunable per channel: right now the default is 48 hours.  You can be offline for up to 48 hours and your changes will merge without conflict.  Stay away longer than that, and you need to "rebase" - apply your changes as of present time, not retroactively.
2:22 PM

EG

For that use case, yes. However there are other use cases where the way Signal handles it is more appropriate.
2:22 PM

BM

Oh totally.

There are some parameters that are tunable.  Like how long that replication window is, and what the interval is by which it's moved.  I could see a "dissappearing messages" being viable, but only on certain data types.  Chat is append only transcript so it makes sense for that.
2:23 PM

The way this is structured now is:

- SQL stores on each peer
- a replication window is tunable per channel: right now the default is 48 hours.  You can be offline for up to 48 hours and your changes will merge without conflict.  Stay away longer than that, and you need to "rebase" - apply your changes as of present time, not retroactively.

EG

Not sure I understand how this holds. What's so magical about the 48 hour timeframe?

I know that CRDTs guarantee merging mathematically, but I'm not aware of how you can give such guarantees for SQL. Further, even short time frames can create conflicts that cannot be automatically reconciled.

Is the thinking behind this explained in the readme?

EG

Have you read the Ink and Switch article about how distributed systems require an inversion of access control i.e. instead of Auth & Auth on the bottom like today's apps, Authorization goes on the bottom of the stack via cryptography.
2:25 PM

BM

You have a tradeoff: set the window longer and you allow older ops to sync, but it takes up more storage space on each peer.  You're looking at roughly 2-3x the disk space of the data itself, assuming we get things more optimized.  Once the op has "settled" and we prune the log, that extra storage space goes away.

A system like Holochain makes all ops commutative, takes the oplog as the source of truth, and only ever calculates the current state in memory.
2:30 PM

EG

How are you handling the ordering of events that are being sync'd?

- Theory of Patches (from Darcs)
- Vector clocks
- CRDT
2:31 PM

BM

I'm not doing that here.  I wanted to provide SQL, and that is mutually exclusive with commutative ops.

We use vector clocks

And I would say it's *mostly* CRDT?  But instead of commutative ops, a conflict requires us to rewind state and replay the new ops on top of it.

My understanding is you can't achieve SQL, ACID, transactional semantics without implementing rewind.

BM

And I would say it's *mostly* CRDT?  But instead of commutative ops, a conflict requires us to rewind state and replay the new ops on top of it.

That kinda sounds like Theory of Patches. I believe they had inversions as one of their transformations.

The biggest problem with this approach (at least with regard to Darcs) is that there are pathological cases that lead to geometric explosions to get things to merge cleanly. They will merge, but it will take just short of forever. Darcs was famous for being slow due to this.

EG

I believe both Git and Pijul both reference this issue as motivation for their designs.
2:35 PM

BM

Mmm... this is the kind of feedback and criticism that I'm looking for.

I'd love to have you poke at it with an LLM, and see if it fails in X way, and whether that's something we can address, or whether it's a fundamental architecture flaw.
2:36 PM

EG

It's been years if not a decade or two since I read about Darcs' model so I can't provide much more detail above what I wrote above, but you should definitely look into Darcs and the issues with their approach.

As far as I remember, the approach was mathematically sound.
2:36 PM

BM

And it's what I'm seeking to do right now in my performance testing.  I know in theory you could drop "bomb" ops in this system that would force everything to rewind across the whole replication window.  Assuming certain schemas and data dependencies...
2:37 PM

EG

Their approach was specifically designed for merging text patches. Not sure how well it generalizes to other data types.
2:37 PM

BM

But 1) we actually have some pretty cool budgeting of CPU and SQL ops baked in, thanks to this being measurable and deterministic for WASM and SQLite
2) I think we could also prevent the "bomb" abusive case by establishing a rewind budget and saying "nah bro, you gotta rebase that"
2:38 PM

EG

Yeah, keep the pathological cases in mind. They are both performance and security issues.

In addition to malicious cases, there are also cases that just arise naturally. If these cases happen more than every once in a great while, it could really hurt the system.

And if there aren't mitigations for malicious payloads, users will be very open to DoS attacks.
2:40 PM

BM

Yeah.

1) can we make this practical for small groups where there's a certain degree of trust, and if someone starts shitting on your project management board you just boot them and revoke their changes?
2) can we make it suitable for larger, public channels?  How large?  What are the performance limits if everyone plays nice?  What are the performance limits with adversarial action?

I'm not that far yet.  Focused on #1 first.

But still want to provide some perf testing, at least be aware of different scenarios.  Hence what I'm doing now.

Again, if you want to poke at it with an LLM and ask these questions I would welcome that.  Maybe if you wait a day I will have a better test harness for you that will enable that.


----

  - "We use vector clocks" is wrong

Noted.  We need a comprehensive restructure of internals.md, and we will end up mentioning this more prominently at the beginning.  Set that aside as its own topic.

  - "Merge without conflict for 48 hours" overclaims

Uh... the state is resolveable by the system during that window.  Your answer while accurate is incredibly verbose.  We need to find a more concise way of stating that.

  - The rough floor is about 150 bytes plus 3x the payload.

We're in a performance optimization process now, and we're going to try to get as close to that as we can.  Please don't nitpick me on this for now.

  - "Boot them and revoke their changes" isn't what's built

It's what I want you to build.  Can you add a story for this, slated for the 1.0 release?

  - The rewind budget you described ("nah bro, rebase that") would split devices

You're being hysterical.  Knock it off.  We've discussed since the very beginning that a peer whose ops get rejected by a horizon will have the opportunity to reapply them at the present time.  And I've been calling that a "rebase", which might not be entirely the correct term, but again, is far less verbose than the text walls you are dumping out.

  - The 48 hours is a minimum, not a hard edge. A horizon also needs at least 1,000 ops (min_ops) and a vote

Fair.

  - "SQL ACID needs rewind" should say "needs rewind or coordination". That's invariant confluence, already cited in docs/comparisons.md.

Yeah well.  We're not doing coordination.  You can be exact about this in the docs.  I'm probably not going to be in chat conversation.

  - Across devices, writes are serializable in the shared order, and tentative until a horizon passes, as in Bayou.

I don't think the Bayou comparison is very helpful.  Very likely no one knows what that is.  I found a link to the paper on it:  http://vis.usal.es/rodrigo/documentos/sisdis/papers/Bayou1996.pdf

1) I hear client/server terminology being used.  We don't use client/server architecture... is that a relevant and important difference?
2) "Dynamically changing which server is playing the role of the primary is one means of adaptability in Bayou" - we're a p2p architecture, this doesn't apply to us
3) "As Bayou servers learn of new servers or of the retirement of previously known servers, their version vectors grow and shrink accordingly" is that true of our system?
4) What other modern systems reference Bayou as prior work?

We could create docs/prior-work.md and begin to explore more academically the algorithms and past examples we pull from, which could eventually turn into our own whitepaper.

  - Holochain stores its data in SQLite and builds state from link queries; it doesn't compute it only in memory.

"builds state from link queries"... Are you nitpicking me while saying essentially the same thing?

  CarbonDB has a total order, so there is no search

Important information... probably belongs in internals, towards the top.

  Cascades between services haven't been measured

Isn't that already on our current agenda?

  A bomb needs no lying node

I know.  That's like saying "being rude is not illegal".  True, but it could still get you squelched or banned.

  The closest prior art is Time Warp

Wow.  1985.  Totally agree we should learn from it, but CRDTs were basically unknown at that time, so we just need to be careful to not misapply concepts.

  Its literature has decades of measurements of rollback thrashing and ways to limit it.

Yeah, if it has insights towards testing and performance tuning we should do, that is interesting.  You can add it to docs/prior-work.md.

  Report work, not just milliseconds

I like that a lot.

  A test would check that runs per store stay within n(n+1)/2 across generated scenarios that include cascades

I like it.

  Measure the sustained rate of late ops a device can absorb before it falls behind for good. That rate answers "how large can a channel get if everyone plays nice?"

Also like it.  I think it could be done in a short sample window and then the results extrapolated over a larger period?

  Bomb scenarios in the replay

I think the game scenario will test that.

  Add a board workload (cards in ordered columns)

Agreed.

  Removing a member rotates the key

That should be clearly documented in guarantees.md: Channels and Access

  p2panda spaces use p2panda's data encryption scheme
  The Signal-style option is p2panda's message scheme

That should be documented.  A question for a backlog story: should we offer more granular/nuanced control of what scheme we are operating with?  I don't think we would ever change the meanings of ops or channels, or the scheme they run with... but we might provide some kind of ephemeral chat channel, similar to what we did with [list], where it uses different underlying p2panda primitives.

  Ink & Switch article; CarbonDB's position is:
    - Write access: every device re-checks it from signed ops
    - Read access: only as fine-grained as encryption keys

Yes.  Our position is "if you don't trust peers with read access, don't give them membership".  stories/remote-access.md describes another route: just grant remote access to a non-member and expose via HTTP, and you have traditional RBAC for reads.

Do you need to update topics in the agenda?  You can do that now.

Want to add additional topics?  Only do so if you think we should implement them as a part of the current cycle.  Be conservative.

And feel free to suggest stories or backlog stories that should be created/updated.

Put the FAQ at the bottom of the README not as a separate doc.  Do that now.  Don't call them "bomb loads" and don't draft anything for EG.  For the additional test columns or anything else that requires code updates, add them to the agenda but don't perform right now.

There's a tremendous lot here that we're talking about, so please condense it down to a small summary and only ask me about what you truly have questions on.  I don't need to nitpick or discuss these items any further.

---

Put Freenet and Tinybase into comparisons.md.

Keep prior-work.md focused on work that we're building on, computer science foundations that are useful in understanding our own implementation.  Leave the contrasts out.  Include holochain papers only to the extent they're a good reference for our own implementation.

  What's missing from the list:
  - State machine replication (Schneider, 1990).

Might be too low level?  Probably inferred by other higher level stuff we're referencing?

  - HLC (Kulkarni et al., 2014).

Hybrid Logical Clock.  Ok.

  - Calvin (Thomson et al., 2012): a database that fixes the order of transactions first, then runs them deterministically. It's very close to us.

https://cs.yale.edu/homes/thomson/publications/calvin-sigmod12.pdf
This looks very familiar.  I'm pretty sure I've seen it before.  This I would say is more relevant than any of the other papers you've surfaced.  They also say how to achieve the scaling factors we are looking for.  I think this should probably be our bible, Claude.

  - CRDTs (Shapiro et al., 2011) and local-first software (Kleppmann et al., 2019).

Yes, obviously.

  - Keyhive (Ink & Switch).

Maybe?  What specifically are we building on?  They might belong more in comparisons.

  - Invariant confluence (Bailis et al., 2014), already cited in docs/comparisons.md.

https://www.vldb.org/pvldb/vol8/p185-bailis.pdf
Very relevant as well.  Keep this, and let's learn from it.

  - Single-decree Paxos, which our horizon vote follows.

Yes.  Absolutely needs to be referenced.

  - Incremental multiset hashes (Clarke et al., 2003), the basis of our cell hash.

Great.

  - SQLite's session extension, which our changesets and rewinds use.

Yes.

  - The testing tools we already cite: TigerBeetle's VOPR, FoundationDB's simulator, LazyFS, proptest and Hypothesis.

Just include what we are actually using.

---

- Why its scaling doesn't carry over:
  - Calvin agrees each batch's order through Paxos before execution, so it never rolls anything back. We run ops first and rewind when a late one arrives.
  - It spreads data across machines, each running only its own share. Every one of our devices holds the whole channel.

Gotcha.  So Calvin still wants to run in a datacenter, not p2p.

- Lessons that might carry over, for the optimizations topic:
  - Parallel apply: run ops whose read and write sets don't overlap in parallel, as Calvin's deterministic lock manager does. Today a store applies one op at a time.

Great.  Yes.  Put that in a story slated for 1.0.

  - Epoch batching: collect incoming ops into short fixed batches. Our frames are close to this.

Yes.  Agreed, this is our frames.  Is there anything else we can learn from how Calvin did this?

  - Reconnaissance reads: Calvin's OLLP learns an op's read set before running it. We only record read sets after the fact.

Hmm... we record them after the fact on the originating device.  But then they're part of the oplog that gets transmitted, right?

    Bailis's invariant confluence: The paper classifies which rules need coordination and which hold however writes interleave. Those classes could become concrete guidance in "Rules for service authors"

Well, that might inform as well, tags that service authors can put on ops.  We already have talked about an "append" tag.  Bailis probably gives us the full set of tags that we should be thinking about.

    DCGKA

Yes, absolutely.  Let's talk about the consequences that bubble up to us.

    Grouping: group the entries by what we take from them (ordering and execution, consistency, agreement, integrity, storage, testing)

Yes.

Ok, this sounds great Claude.  Are you ready to update comparisons.md and prior-work.md?

---


