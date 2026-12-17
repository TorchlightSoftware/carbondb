What should a release candidate for CarbonDB include in terms of milestones?

- What from the backlog should we include?
- We need to review the current API comprehensively to ensure fluent, ergonomic use and sensible naming and organization.
- What additional forms of testing do we need to do?  Network testing. Performance testing with big snapshots, big logs, high volume activity, high rewind scenarios, difficult network partitions, adversarial peers, privacy, security, and DOS.
- What packaging needs to be present?  Language bindings, SDKs, examples...
- What kinds of adoption and engagement do we need to have?

What else am I missing?  Should there be different phases and milestones in our development, pre 1.0?

---

    But it conflicts with "they run once": a service can already declare an effect that runs on every replay

That's pedantic and verbose, and no one who's reading the README cares about that.  They can find that out by diving in further.

    make also refuses an effect the service's manifest doesn't declare

Yes, do that.

    replicate = "always" is built and tested

Don't fuck with it.  It's fine.

---

    Keybase features with no story yet:
    - Finding a person by name.

You have to have access to the list for an identity to see that person's proofs...  And yeah, we haven't really specced out anything for discoverability yet.  We would need some kind of relay servers with public channels for that.

    - Encrypting for someone you share no channel with, like Keybase's encrypt tool. sign-and-verify.md covers only signing.

Sure.  So you could initiate a private message or an invite to them.  I agree that it should be covered.

    - Messages reaching someone who is offline. For us that's the relay devices

Yeah, you're probably going to get a pretty high degree of success with just p2p nodes, but a relay node would make it more reliable.

    - Exploding messages

Not interested at the moment.

    Keybase features to leave out: git hosting, and the Stellar wallet, since we already dropped crypto from the list of apps CarbonDB suits

Git hosting is out for sure.  I think one of the reasons KeyBase failed as a product was because it was addressed to purely a technical audience and they failed to recognize the wider relevance.  Something like git hosting could be an app/service built on CarbonDB, not in core, and not a primary use case.

Please don't read too much into dropping crypto.  That was an instruction to you in the context of what to currently document in the README, and had no bearing on any change to our roadmap.  However, for 1.0?  Still no crypto wallet.  That needs to take a back seat until we get chat working reliably.

Ok, can you update the roadmap, stories, and backlog based on these instructions?

---

Ok, before we go much further I want to perform some network and performance tests.  stories/network-testing.md contains some general guidelines.


- What additional forms of testing do we need to do?  Network testing. Performance testing with big snapshots, big logs, high volume activity, high rewind scenarios, difficult network partitions, adversarial peers, privacy, security, and DOS.

Please propose an agenda for these topics and then I will have you create it.

---

    You've named the right areas, but they need four kinds of tooling, not one:

    - simulated networks (patchbay)
    - Big logs, snapshots and rewinds (load harness with metrics)
    - Adversarial peers and DoS (test node that lies)
    - Malformed input (fuzzing)
    - every test needs one shared way to check that devices converged

Make those 5 topics, and group the tests most related to them within each topic.

    Generate random ops, deliver them to several replicas in random orders and frames, and check that every replica ends with the same cell hash.

Agreed, and we should do this first actually.  Thanks for the suggestion.  But:

1) the random generation tool should generate scenario files
2) those scenario files should be committed and retained as a part of the codebase

IE we still want the tests to run deterministically so we are not chasing down Heisenbugs.

    sql::lookup should be checked against what SQLite actually reads

Agreed.  We should probably be verifying that both our SQL reads and SQL writes are occurring as expected in each scenario.

    Unbounded buffers are the real DoS surface; per-op compute is already capped

Add these points to the adversarial peers topic.

    Mobile and cross-platform runs are missing:
    - Memory ceilings and the OS killing the app in the background.
    - WASM compile time on ARM.
    - An x86 replica and an ARM replica reaching the same cell hash.

Create a story for it, marked for 1.0, but we won't do it right now.

    Long-running soak tests are missing

Same.

    Crash and full-disk faults during sync belong here too

Add to the big logs topic?  I know it's not directly related, but close enough.  I'm trying to keep the topic number concise.

    "Big logs" can only happen when horizons don't advance

Well no, they also happen when the volume exceeds what you were expecting for the period.  Although with the 2MB cap and current horizon window settings... Can you do some calculations and tell me what kind of realistic maxes we have within the present defaults?

    To stress it we need workloads built to fail the in-place check: counters, aggregate reads, table scans. We also need cascades across stores through callsync and watches.

Cascades across stores is probably my biggest concern.  Access controls is the common case we have talked about that would rewind ops.  What other scenarios would stress it?  Gaming is an obvious one: If you've got health bars and people shooting at each other, you're going to run into various rewind scenarios that could start to get nuts.  Perhaps we incorporate this into the random op generation framework?

1) imagine a set of actors, each represented by a row in a table, each has X, Y coordinates and 20 health
2) these actors send out waves doing a random (1-4) heal or damage in R radius
3) simulate with network partitions

In this case you're going to get a bunch of disagreements that will cause rewinds.  And as a case study it might reveal: A) probably this isn't good for certain types of real time games? B) how bad is it? C) are there performance tunings that help? D) does this match any other scenarios in the business world?

A lot of your proposed agenda I agree with, but 15 points is too many to keep track of, we need to consolidate it as I've said above.

---

    There's no rate limit.

Perhaps rate limit should be a standard configuration on a channel.

    One device's apply ceiling

How did you calculate this?

    The figures below assume about 2 KB on disk per op

That's quite a lot.  How much of that is payload vs headers, hashes, and duplication?

    In a busy channel that rewinds up to 1.8M ops in its store

Is there a way to calculate rewind cost?  Could there be a rewind budget?

    To get cascades, add:
    - A callsync write: a kill records a score in a second service, and when a rewind reverses the kill, the score op is undone and run again.
    - A consistent read: a heal reads the healer's buffs from another service as of the op's place.
    - A watch: a health bar in the UI that re-runs its read when health changes.
    - Access: a player removed mid-partition.

Agreed.

    The shared order decides who shot first after the fact, so a dead player can come back to life on a rewind.

Agreed, but it was easy for me to think of a scenario like this that probably represents worst case behavior of the database.  So that's why I picked it.

    Business cases with the same shape: inventory reservations and overselling, seat and room booking, credit or budget limits, auctions, two people claiming one task, and approvals gated by a role that changes.

I have several comments here:

A) maybe these use cases are better/more realistic than the game scenario for our purposes
B) we already explicitly said such use cases should be treated as side effects and handled within traditional architecture... that might be fine for the time being
C) it might be good to keep the game scenario because then it's a little bit more obvious that we're stress testing and not proposing an intended use
D) Most of these use cases are probably possible by introducing a quorum similar to what we did with horizons.  Or a "decider" node, sacrificing some availability to get a high throughput final decision.  So they could actually be supported within specially configured channels.

    Scenario files: what deterministic replay needs

Agreed.

    Consolidated agenda, 5 topics

Agreed.

    Should load scenarios with millions of ops be committed as a seed and parameters instead of the file itself?

Oh.  That is a very good idea.  Thank you for that.

    Committing a seed is still deterministic, but only while the generator stays unchanged.

We can combine gen version + seed.  But then we have to keep around old implementations of the generator.  And searching the space of the new generator to find viable seeds could waste time and efforts.  Are there existing systems that do this well that we can reach for?

    Should the clock become injectable?

That's fine for test flags, and for the adversarial peer.

Ok, update the agenda and let's see where we stand.  The goal is to validate our assumptions: that the system can perform reasonably well for the use cases we promote.

---

    About 5% of the 2 KB is payload; the rest is hashes, keys and duplication. These are estimates from the schema, for a 100-byte chat message, not measurements:

    Where                     Bytes
    Log row                    ~500
    p2panda's copy             ~600  (header, signature, encrypted body)
    Result                     ~420
    carbon_write + index       ~420
    Pointer                    ~140
    Outcome                     ~80

    Three things drive the overhead:
    - Hashes and device keys are stored as 64-character hex text instead of 32-byte blobs.
    - An op's hash is repeated in five tables and two indexes.
    - The op is stored twice: once in the channel's log and once in p2panda's store.

Feels a bit cringe.

1) it seems like consolidating the store, making p2panda and carbonDB share the same row would eliminate about 500 bytes (1/4)
2) parts of result... maybe could be optimized or calculated from other data
3) but maybe even fully optimized, probably 20-25% payload might be the best we can shoot for.  Given that we record the inputs (ops), and outputs (SQL change set) and state (SQL tables).  That's 3 copies, and I expect there will always be some additional overhead that's unavoidable

---

    My proposal: commit correctness failures as shrunk scenario files, so they never need the old generator. Keep load scenarios as a seed and parameters, and re-baseline them when the generator changes.

That works for now.

    So the business cases aren't use cases we promote, and the game stays as the stress test

Ok.

---

    The mobile and soak-testing stories are agreed but not written yet, because this command only touches the agenda. Tell me to go ahead and I'll write them.

Do it.

---

    The 5% describes only about 49 hours of history, not data kept forever

True, it's really near-worst case scenario with high volume in a short window, and no history stored before that.  Once the dust settles you will be left with mostly just data sitting in SQLite.

    p2panda stores the body encrypted, and its signature covers that ciphertext

1) we can leave it that way, storing the entire encrypted body
2) we can attach our own meta data
3) attach a "reader" API that decrypts it
4) short term caching (across a frame?) so we don't thrash the decryption

So what you're saying isn't contradictory with a shared store.

    p2panda duplicates its own row too. Its operations_v1 table keeps the header as a blob, then again as hex columns for the hash, public key, signature and payload hash (p2panda-fork/p2panda-store/migrations/20250928132835_create_operations.sql). That's about 320 bytes per op, and an easy upstream pull request

Backlog that.  Good find.

    Several parts of a result can be computed from other data:
    - An op's change to the cell hash can be computed from its changeset.
    - carbon_write's rows, and its second index by op, are an index over the changeset. The undo path already has the changeset in hand.
    - The pointer could share a row with the result.
    - The outcome is stored twice, once in the log and once in the store, because they're separate SQLite files.
    - The read set has to stay. Only re-running the op could reproduce it.
    - I haven't yet checked whether a result's recorded calls and output could be computed instead.

Create a topic "What optimizations can be performed now?" to be a bucket to hold any things we discover during our testing.  You can add these details, and anything else that comes up to said topic.

    A percentage target hides how much the ratio depends on message size

Agreed.  Let's say: This is an important metric we should be measuring, and should create a test probe that can do it.  We should measure it in various load scenarios and come back to this when we have more solid numbers.

I would like to get you working on the low hanging fruit here.  I think that's:

    Generate random ops, deliver them to several replicas in random orders and frames, and check that every replica ends with the same cell hash.

Is that what topic 3 is supposed to represent, or does this need its own topic?

What's the most expedient pathway to getting the proper tooling built, and getting some real numbers that we can look at?  Please feel free to reorganize the agenda with that in mind.

---

    your shared-store design, where p2panda keeps the encrypted body, our log keeps its own fields, and a reader decrypts with a cache that lasts one frame

Isn't that already a backlog story?  I don't think it's immediate, low hanging fruit.  We've already evaluated it to be somewhat heavy: an upstream change that would affect everything within p2panda that interacts with the store.

    backlog... already proposes holding each op once, but the other way round, with our log backing p2panda's store

That duplication is a mistake.  This is the same story.  The need for the encrypted body should be documented, and the other notes we made for how to implement it should be merged back into the backlog story.

    Open questions:
    1. What goes into the first build? My proposal, in order:
       a. The scenario format and the replay, with the convergence check.
       b. A generator for one chat-like workload, with random delivery orders and frames, and shrinking.
       c. Probes for bytes per op by table, apply time per op, and how many rewinds happen and how deep they go.
       d. The game workload.
       e. The read and write checks.

Great.  I like that.

       The first three would give us real numbers.

Agreed, can you do the first three in one commit?  And the last two in a second commit?

    2. What format does a scenario file take, and where do they live? My proposal: JSON

Yep.  test/fixtures?

    3. What happens to committed scenarios when the API changes? My proposal: regenerate those that came from the generator, and fix the few hand-shrunk ones by hand.

That's fine.

    4. Which tests gate 1.0? My proposal: decide that once the harnesses exist.

Yes, we need to see some numbers.  The whole point of this is to decide whether we're in the ballpark for acceptable performance, and whether acceptable performance can be obtained by tuning, or whether we have any fundamental architectural limitations that will limit what is possible.

---

    stories/backlog/op-held-once.md

I renamed to consolidate-op-storage.md and moved to stories.  Let's include it in 1.0.

Proceed on scenario-replay.md.

---

  - Storage is about 1.36 KB fixed per op, plus about 3.6 bytes per byte of message.
  - Applying takes about 20 ms per op even with no rewinds, at every message size

Ouch.  What's the theoretical limit?  Do you have any comparable figures from Holochain?

    Undoing only the ops that depend on the late op looks feasible, but it's a change to the core rewind logic

I thought that was already implemented...

    Before tuning, run two comparison loads: one with synchronous = NORMAL, and one with rowid tables or a larger page size. They would turn the two tuning explanations into proven figures.

I'd like you to do that.

---

    Holochain's published figure is in the same range as our current one

Ok, that's some comfort at least.

    NORMAL can lose the last few commits on power loss, but never corrupts the database

Does that turn on WAL?  Didn't we elect not to use that?  docs/wal-vs-changesets.md

Even though it might run faster, it creates yet another duplication of state.

    Only the in-place check is row-level; the rewind itself undoes the whole store

Ah... thanks, that clarifies things.

---

    A power loss, not an app crash, can drop the last few commits of each SQLite file on its own

Couldn't that be detectable through mismatched horizon hashes, and result in the device restoring from snapshot?

From your original proposal:

     If NORMAL wins, it's already the setting we ship.

Does that mean that this per-device setting has to match on all devices in the channel in order to be successfully applied?  What does "wins" mean?

---


