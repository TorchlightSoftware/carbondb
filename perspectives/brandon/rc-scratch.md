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

    index or a table of its own should fix it

Why not just add an index?

    Every Reader opens its own SQLite connection

Connection pooling would be good.  What about using one connection for a whole frame?

    Making a new wasm instance per call, plus QuickJS, is about half the CPU.

Why are we doing that?  Isolation of one service from another: yes.  But isolation of calls from each other?  I don't know that it is necessary.  I would be fine caching the wasm instance.  I think we should unless we have a good reason not to.

I agree with your other proposals.

---

    - Proposal: merge the pointer into the result. A row with no outcome yet is pending, with a partial index over just those rows in the shared order.

Ok.

    A pool keeps connections open, with their schema already parsed, and each read still starts its own snapshot.

Do that.

    There is a good reason for a fresh instance per call: every replica has to compute the same result and burn the same fuel for an op

Weren't you telling me that WASM execution is most of the execution time?  There should be something we can do about that, right?

---

    First, a correction: the wasm guest is most of the CPU only at NORMAL. At FULL, which is what we ship, syncing is about 85% of apply time and the guest about 6%

I'm confused.  Didn't you tell me a minute ago that we would be switching to NORMAL, given that the performance benefits are much better?

---

    a power loss can drop the log's last commits after p2panda has already acknowledged them

And I asked you if we couldn't just restore the node from a snapshot on the horizon, and you said no, but I don't remember us resolving that conversation very clearly.

    What we agreed: the comparison loads used NORMAL only to price the syncs, as a test-only setting

Ok, I didn't realize that's what I was agreeing to.

    So the two figures describe different situations:
    - Today, at FULL: syncing is about 85% of an op's apply time, and the guest about 6%.
    - After batching: ops that arrive in a sync look much like the NORMAL profile, where the guest is about 40% and leads. An op that arrives alone by gossip still pays its own syncs, about 20 ms.

Can we do better than that?  I'm not satisfied that we've fully explored the "ways to recover from a power outtage" and I'm not satisfied that we're taking a performance hit to optimize for a scenario that probably happens pretty rarely.  It's important that we be able to recover consistency after a power outtage of course, but I think we can do so without the penalty.

---

    That would let received ops apply in about 3 ms instead of 20, whether or not we batch frames.

Yes.  We absolutely need to do that.

    A recovery step when the device starts could repair every loss locally, without waiting for a horizon

Yes.

I think you can just implement this yes?  Do you need a plan beyond what we've discussed?

---

    Log mark: a number the log records every so often, and that each result keeps

Is this just the hash of the most recent op that's been applied?

    A power loss leaves the log with every mark up to some latest one, so any result stamped earlier than that is safe.

This is confusing language.  I think you mean that anything before the mark has been applied.

    I avoided "checkpoint"

Good.

    the record of ops waiting to be taken up again

I don't know what "waiting to be taken up again" means.  Again, confusing language.  It doesn't tell me at all why they're waiting, and if by "taken up" you mean yet another term for "applied" please knock off the poetic license and use "applied" consistently.

    docs/TERMS.md defines Reconsider for a changed cause, access or horizon

Ok... you shouldn't reuse the term unless you're also reusing the mechanism behind it, which I don't think you are.  Can you show me a table of different phases of the application process, and the terms and mechanisms for various forms of reapplication?

    Durable commit

I'm confused: You had two things you wanted names for, and now you're showing me a third, along with a table that it needs to store values.  It's some form of durable commit, which I'm to believe is special and different from other commits.  How is it special or different, and why is this coming up now?

---

    Forgetting ops the log lost is almost never needed

Ok, then let's simplify the code and get rid of this, and record this in docs/decisions.

    The ack concern I raised earlier is not a problem

Ok, so can you simplify the code related to that?

    No test proves the FULL commits survive a real power loss

Is that something we can simulate?

    A store the replay makes isn't recorded in the channel's service table

I'm not sure what you're talking about.  Why would a replay "make" a store?  Stores are made when we register services in a channel, right?  So is this a scenario where the registration op gets first applied during a replay?

In general I would say that ops need to apply consistently whether they were replayed or otherwise, and if it's different from that it's a bug and we need to fix it.

    Re-measure with NORMAL as the shipped default

Yes, do that.

---

    Proposals (waiting for your go)

    1. Remove forgetting and write the decision doc, as in point 2.
    2. Profile chat-text-100 with samply and find the 4.5 ms per op.
    3. Make the replay found its channel through ops and deliver through Carbon::receive; fix the shortcuts in tests/access.rs and tests/replicas.rs too. Do this before point 2's profile if the 404 path turns out to be the cause.
    4. Acknowledge only the newest message per author on each release.
    5. Build a LazyFS power-loss tool test.

Go ahead.

---

    Skipping the sync for an empty list would save one sync per local write

Do that.

    Run the LazyFS test

And that.

    a dropped channel left its [@error] store files behind

Investigate and fix that.

    A test channel now has to be founded through real rows

That's fine.

---

    CarbonDB's developers tracking regressions, or adopters judging whether it fits their use case?

Both.  Primary audience is the latter, so write to them.  Devs will figure out what they need to do.

---

    Store::on_disk always resets the connection to synchronous = NORMAL after it runs

Why is it doing that?  This should be set in the config.toml, and the code should honor it.

I have updated performance.md.  In particular I say that this regenerates on each commit.  Can you investigate how to make that a true fact?

Also, I think another angle of our testing should ask "How much gets transmitted over the network?"  And "How does the system perform in high latencies?"  I suppose we will answer this and other questions when we do our network testing, but ultimately I would like this added to the report.

    ## Disk: history for the window, then your data

That's a really awful title, and I'm not sure what this section is telling me overall.  You already told me in the previous section storage and application time per op with different settings.  If we're talking about horizons and long term storage here I would want these numbers to be totals.  Like:

Store: 5000 ops (applied)
Horizon: 2500 ops (retained)
Store: 10MB
Horizon: 30MB

And then this should be varied for different workloads and horizon settings.  That would be sensible, whereas what you have there now... I don't think it tells me anything actionable that would help me determine whether to use CarbonDB or what settings to use.

    ## Devices that come back online

Ok, this is a great section to follow up with.  But:

1) what's the purpose of showing so many examples?
2) if you're trying to show a gradient of performance maybe split that out into separate tables rather than interweaving them.  I can look at different data sizes run with a single configuration and see a trend.  But that's harder to do when they're all clumped in together.
3) I'd like to see some more "brutal thrashings" of the system.  This might be best in its own section so people don't confuse those numbers with well intentioned actors

    how a store rewinds

Correct me if I'm wrong: yesterday we implemented code that rewinds only the ops that were conflicting or altered, rather than rewinding all the ops.  Correct?  It might be nice to have some test scenarios that show that.

    Optionally, drop the one-page tables (8 or 16 bytes per op) from the bytes-per-table table: they're noise for that audience.

Yes.

---

    The hook would skip commits that touch nothing in crates/, Cargo.lock or packages/services

We're really only testing core in this way, so you only need to look for changes to core.

    The stamp can't name the commit it lands in

That's fine and it doesn't matter.  Because the test results become an artifact that's a part of that commit, and they are restorable by git with that commit hash.

    Hooks aren't versioned. Each clone has to run git config core.hooksPath .githooks once. An npm prepare script can do that.

In the npm world you have husky.  I don't know if there's something similar in the Rust world.

    Today the splice refuses a doc whose regions differ from those the run measured

You're speaking gobbley gook a bit to my ears.  But what I want is: When we implement the network tests, the results will be output in the same document.  All of the sections will be present in the template/previous results.  And the two different test processes will just update their corresponding sections.  If you were just confirming that you don't need to add the network sections now, then yes: wait until we have the network tests.  I'm telling you this now so you can update the agenda topic that corresponds to that.

    a realistic team chat at about 20k ops a day takes roughly a minute per replica. That's too slow for a pre-commit hook

Hmm.  Maybe we have two separate perf tests: light and heavy.  Light runs with every commit.  Heavy gets updated when a new release is stamped.  Could that be automated and baked into the tooling?

    Each table shows one gradient

Yes, but with rewinds for instance the interesting thing you want to show is: for settings X Y and Z held constant, how does the system deal with 10, 100, 1000 rewinds?  Is it linear?

    One row per load, with "online" and "catching up" columns

What is the "online" and "catching up" column?  Does that mean processing the ops one at a time vs in batch?

- A separate stress section. Candidates:
  - a hot row: every edit hits one message
  - 80% of ops late, one op per batch
  - a device offline for a long stretch
  - the game workload, already agreed as the stress test

Agreed.  And many of these don't actually require stress over extended periods of time (minutes) they can be tested in fractions of a second, and therefore included in the main perf tests.

The game workload... we'll see where it ends up and whether it's runnable in a reasonable time.

    These stay apart from topic 4's lying peers.

Yes.

    Once an op does rewind, rewind::undo_set still undoes every later op that touched any table in its store

I don't appreciate that we've gone back and forth on this several times.  I thought we were clear, and that you agreed to fix this, and dedicated a work effort to doing so.  I don't like finding out that it is not fixed.

    Trimming one-page tables needs each file's page size in the measurement
    Then rows that hold a single page in every load can be dropped

I don't know what you're talking about.

    #disk-history-for-the-window-then-your-data breaks when that section is renamed

Fix it.

Answer me particularly on:

- light and heavy perf tests
- correct gradient for horizon storage size results

And then I'll have you shore up the perf tests first (along with your other proposals) and implement the "on commit" logic, and then in the next step I will have you implement more granular rewinds.  You can put that as its own topic.

---

    is a version change in Cargo.toml the right trigger for the heavy tests?

Yes.

    "Online" and "catching up" differ in the order ops arrive, not batching

Would it be appropriate to offer figures for "Optimistic" and "Worst Case"?  That would catch my attention a lot more and help me to more quickly understand the figures.  Can you create tests that make those words true?

    SQLite stores each table in 4 KB pages. A table with almost nothing in it still takes one page, which over 500 ops reads as "8 bytes per op".

That makes sense.

    Those rows are noise and get dropped, as you agreed.

I don't know what that means.  Your context was laid out in terms of pages and now you're talking about rows.

Are you ready to implement the test updates and the perf-report-on-commit?

---

    After the first prune, the next horizon is refused whenever some device has been quiet

Um.  That sounds like something we should have tested for when horizons were implemented to begin with.  But ok.  Let's fix it now.  I thought that during the original implementation we agreed that the cutline would be retained.

    That leaves one op per device behind forever.

No... it just leaves it behind until the next horizon, where it will be replaced by a different one.

    Carry entries forward

I thought that during implementation we had problems with this which prevented it from being implemented this way.  If you CAN do that, then sure, go for it.  But I'm fine with you falling back to keeping the cutline.  It's immaterial to me.

    A horizon that refuses the channel's own origin makes the core loop forever

We've already discussed solutions to this.  1) you can't keep the origin op around because you don't have any control over p2panda's pruning.  2) we had discussed putting it in a separate table.  3) I think at some point you decided not to do that because you didn't think it was necessary?  But apparently you just didn't test the scenario where the problems would occur.

Does this help you propose a proper solution?

---


