Alright, review any planning documents related to p2panda.  We are going to implement p2p sync.  Create a new agenda to match.  Do you have any questions before we begin?

---

    A narrower goal would be two devices syncing one service, which is steps 1–3

Let's set that as critical path to begin with.

    Should I read perspectives/brandon/p2panda-scratch.md

That would be redundant.  It contains the messages I am typing to you now.

What questions do you have with this goal in mind?

---

What if you do:

- create identity on device 1
- enroll device 2 (same ID)
- add [chat] to personal
- chat between D1 and D2

This is a more logical starting point of what an actual user flow will be.

---

    1.
    Creating a service is an effect

I suppose you can look at it that way...  But I think you create a channel, and then load services into it.

    So device 2 needs the "ref" sync mode

I don't know what you're talking about.

    It needs that walk twice, once after enrolling and again when [chat] is added

Sounds inefficient, does it need to be?

    2. Adding [chat] after enrolling means adding a service must also put every existing device into the new p2panda space. That's the assignment policy reacting to a new service. The smallest default would be for every device of an identity to hold every service of its own channel and its personal channel, at manage.

Sensible.

    3.
    What's undefined is which call on the new device generates its key pair and the code.

I don't think that's undefined.  That's going to be a @carbon call.

    4. Your flow makes tying a received op's device to its author identity easy.

Ok.

Anything else?

---

    When device 2 applies the same op, it gets device 1's recorded result and builds nothing, so it never gets a local copy of [chat].

The way we defined our side effects model, we have the capacity to bind a replicated version.  So why don't you do that?

    The "ref" sync mode is in the docs,

You wrote the docs.  You sometimes write gibberish into the docs, and then repeat it back to me as though it were gospel.

    describes a loop that walks refs and joins services

That makes sense.

    makes ref the default mode

That does not.  Default mode for what?  What's the alternative?  What does that mean?

Oh... you're talking about a top level config on CarbonDB that changes whether it walks refs and loads all the spaces, or whether it lets them be manually loaded.

Ok.  Why are we talking about this?

    - Creating the p2panda space runs once, on the device that made the op, and its id is recorded as create's output.

Yes.

    - Opening it locally and joining the p2panda space runs on every device. That second effect would be declared replicate = "always", which is already built

Uh... no, you're confusing two different things:

- a setting that controls whether side effects run replicated, declared per side effect
- a setting that controls the behavior of the node, and whether it automatically loads newly referenced spaces, or lets the controlling app do that manually

The creation of the space is controlled by the former, and only runs once, but is observable by peers.

Whether a node loads that new space or not when it sees it is controlled by the latter.  It does not require that we "split today's create effect in two".

---

    how a ref-mode node notices a new ref or service without a polling loop

You already have channel.watch('GET [channel]/refs')

---

Simplify the goal to:

implement: create an identity on device 1, enroll device 2 in the same identity, add [chat] to the personal channel, and chat between the two devices.

---

    Which way does enrolling run?

I don't care.  Pick one.  You'll do it the other way when you're done.

    Does CarbonDB's service id become p2panda's space id, or stay derived from the op with p2panda's id recorded beside it?

There are two things which you need to track independently: the hash of the service, which determines what ops are valid for it to run, and the space id, which determines the particular instance of oplog.

    Does the p2panda node run on the core's single-threaded runtime, or on its own runtime that hands work to the core's thread?

I'm open to your advice here.

---

    On one LAN, a QR code plus mDNS is enough. Across networks you need a relay, though the QR code can still replace bootstrap.

Ok.  Make sure to document that, and we should test in various configurations.  Bootstrap still seems relevant - if it's configured then it's a well known place to post invites as well as identities and cryptographic claims.

I think your split between hard coded and config is good.  Let's do it.

---

    An iroh relay server helps open connections through NAT and forwards encrypted traffic. It holds no data and has no p2panda key,

Roger.

    CarbonDB's blind relay is a pull-only device of the identity

Yes.

    "add a relay device" could mean a pull-only device whose host also runs an iroh relay, giving the identity both at one address

Hmm.  I agree.  I think as well you could add iroh relays as part of the config.toml.  So they could come from either layer.

---

    Hold ops from unlisted devices

With a timeout, whatever you deem appropriate.

Everything else is accepted.

---

    24-hour timeout for unlisted devices

2 hour timeout, and I think that's generous

I also accept your proposals for this topic.

---

    The create effect now answers the space id

I have no idea what you're telling me.  You're speaking in backwards language like Yoda.  And the code in effects.rs is indecipherable: it doesn't read like a routing of known effects.  I'm sure you have that somewhere.

I think what you're saying is you offer access to create spaces through an effect... and I don't think that's what we agreed upon.  Creating spaces directly should only be done by core.  It's not a general purpose effect that any service could bind.

     - Membership adds: every device adds the listed devices missing from the spaces it follows, rather than only the device that made the op.

Maybe we do need a published version of the "identity" channel... read only so that peers can witness it.  Then they could have an up to date list of the identity's devices and add based on that.

    [@carbon] stays out of the 200ms timeout's way? No: founding an identity and showing a code still wait on node start inside that timeout.

Maybe we allow a default timeout per service.toml?

    the core test registers the scripted test service as [chat], because chat.wasm is gitignored.

What problem are you trying to solve?  Yes build artifacts are gitignored, and yes you can build them again if you need them... what does naming things have to do with build artifacts?

    Trust root for a new device

Sounds right.

    the mDNS case doesn't skip itself where multicast is unavailable

Can you fix that?

    identities in existing local databases, which have a bare key, won't start a node and must be founded again

Ok... do that.

    if an op that created a space is refused, or create fails after p2panda made the space, the p2panda space stays followed even though the local space is deleted.

I think we should fix that, but I'm not sure "create" was the right path to take, so let's talk about that first.

    If this pattern grows, a write-between-ops queue on the space itself would be cleaner

Or maybe just system ops, probably on the same oplog.

Also brings up the question of how @carbon or other local calls are handled visa vi the oplog... Perhaps they should be ops on the channel that they were called within.  This would create a pattern of "local and system calls ride on the channel/service they are called from".

    a dropped node is never explicitly shut down, because p2panda offers no call to do so. A restarted process is fine, but a same-process restart would run two nodes with the same id

Hmm?  Can you fix that?

Create a new agenda with these discussion points in it.  Goal: reviewing and cleaning up to prepare for commit.

---

    One table: a constant table of the known effects, each row giving the effect's name, its handler, and who may ask for it

Yes, but just put it in effects.rs

    should "who may ask" name exact packages

Only @carbon can do this.  And I don't think we have any other examples of effect restrictions for which that rule doesn't apply.

---

    [channel] asks for create when it makes a channel or a service

1) What is the effect actually doing?  Is it instantiating a ServiceChannel?
2) Before the "channel" rewrite we achieved "creating a sub-space" through a @carbon call.  If we define "local and system ops run on the current channel/service oplog" then we can do the same thing here, and the restriction to @carbon holds

---

    If a [@carbon] op logs on the channel's op log, its call into POST [channel]/services is the same kind of loop

Why is that a loop?  Show me.

    Question: do you agree with flipping the direction, so the app calls [@carbon] rather than [channel]?

Yes.

---

    a service that writes into itself through a call is refused as a loop

That breaks fundamental patterns that are used throughout any service architecture.  Services are meant to be used as a unit of composition, you can't just blow up when you see them nested.

1) for replicated sub-service calls, we nest them into the same parent op, right?  So they all run inside the same transaction.
2) for calls to another service, we send that as a side effect, it falls outside of the lock mechanism
3) for local/system, the op may be riding in the oplog, but it obviously doesn't lock the target service's database, so it shouldn't fall under the same lock rule
4) if a service ever calls @carbon, that would be done as a side effect

---

    An op that rides on the log without the lock needs its own path. It must be logged and have its result recorded without taking the turn

What if we put them in their own oplog?  It's a non-replicated oplog, doesn't need a space or any p2panda semantics.  But it's still nested under the [channel].

---

    Calls on the system handle, such as founding an identity or showing a code, aren't on any channel. My proposal is that they keep the system log, treating the system root as their channel.

Yeah, this reaffirms the need for a non-replicated oplog.

system
  |_ @carbon

Would both be instances of this.  And this would give you the ability to run other local services in a completely non-replicated mode if that's something that's desirable.  Maybe this makes the core more extensible.

Naming: We have ServiceSpace.  What if we also create LocalSpace?

---

root flag/local flag: Do these already turn off replication and not instantiate a space?  Maybe they are sufficient.

    1. Does a local op hold its LocalSpace's write transaction while its handler runs?

I like it because it maintains the same implicit transaction semantics.

    How does a package declare it runs as a local service?

I don't think that that's the decision of the service.  It's a consequence of how the service is registered on CarbonDB.  But maybe some services don't support replicated mode, which is an internal decision named in the service.toml.

---

    We agreed that a service calls [@carbon] through the call effect. But the core refuses that today with a 403, "a replicated service never calls a local one"

That doesn't apply any more since the implementation of effects.

    Since the call effect is made once and recorded, that reasoning no longer holds.

Yes.

    Should LocalSpace be a type of its own, or ServiceSpace with a replicated-or-local kind in place of root? I propose the kind, since nearly all the machinery is shared.

Sure, I see the logic in a flag.  But don't instantiate all the p2p/replication machinery for a local version.

Ok, is this clear now?  I feel like this is something I could have you implement now before we address the rest of the agenda.

---

    - Adding a channel or service

Agreed.  Your proposals are sensible.

    - Enrolling a scanned device

Can you propose a set of ops and show me the whole lifecycle of identity creation and device enrollment?

    - Creating a space: does it become a plain core step inside [@carbon], so that create leaves the effect table?

Yes.

---

I don't have a problem with any of what you've proposed.  I also wonder: could "system" be a channel that is simply local only?

    Questions

    1. Name for enrolling: POST [@carbon]/enroll on the identity's handle

Yes.

    2. Order inside enroll: I list device 2 in [identity] before adding it to the p2panda spaces. If the list write is refused, nothing else happens. If adding to the spaces then fails, the list entry stays, and the add-on-follow step repairs it. Is that the order you want?

Yes.

---

    Identities with a bare device key are founded again

I don't know what that means.

    Tell me the path, or say whether you'd rather delete them yourself

If this is a question about tests, I don't care where you put them as long as test isolation is ensured and the tests run deterministically and reliably.

    when a [@carbon] op fails, I propose it closes and stops following the p2panda spaces it created and removes their files

Ok.


---

    It's about system databases made by CarbonDB before this work, such as by the 0.1.0 release or an app you ran locally

Please stop trying to provide backwards compatibility.  That's not important at all.  You can nuke all that data and keep moving forward.

---

    1. A replica can't tell which service made an op, so [channel] can't refuse writes that didn't come from [@carbon].

The route can require a cryptographic signature from the device, which @carbon has access to do.  So this should be an agreement between the two services, not something that core enforces with special rules.  Does that make sense?

    My proposal: keep both tables in a file of their own per identity, beside its p2panda store, keyed by space. No op ever runs in that file, so every write lands at once and the queue goes away.

That's fine.

    DELETE [@carbon]/data

What does this mean?  This op is really unclear.  You're deleting data?  What data?  Nothing could be more vague than "data".

    - My proposal: that call deletes the channel's spaces but keeps its local space, which then records that the copy was deleted.

If you're deleting the channel then you need to clean up everything related to it.  But I don't understand where what you're doing fits into the life cycle... it sounds like a bit of a leaky abstraction.

---

    The system database has one writer connection. A [@carbon] op in a channel's local space writes rows there (create_space, synced_by). If a founding is in progress at that moment, those rows join the founding's transaction and would roll back if it fails. This pattern already existed, but it's now easier to hit because local ops in different spaces can run at the same time.

I think what you're identifying is a mismatch between the granularity of system tables and having multiple oplogs where the end result is stored.  Would this be resolved if all @local services ran in the "system" channel?  e.g. you could still call them from within any channel's handle... and they would run on the "message bus" of that channel.  But would resolve to a single handler and single database on the local device.

I don't know if that makes more or less sense than our present model.

Another approach might be to make ALL p2panda primitives, and all @carbon calls namespaced by the channel, whether that's a replicated channel or a local one such as system.  Then I think you could have more of a 1:1 match between oplog and database.

---

    the system database's record of which spaces this device holds is written outside any system op, and in three places.

Yep, that's bad.

    All of them write over the system database's one writer connection. So whatever system op is applying at that moment, such as a founding, silently takes those writes into its transaction.

It sounds like transactions and the actual writes aren't being coordinated in any meaningful sense.

    It's the same kind of problem as carbon_published, and the rule underneath both is: a database that an op log applies into should be written only by that log's ops.

Hmm... I lean towards thinking that [oplog, results, errors] should all be internal state managed by ServiceSpace.  And then if local services are just the same abstraction running in a different mode... I think you get clean encapsulation of the necessary state, and ops always match database transactional context.

Then you would just have [@carbon] attached to each channel and it's not special in terms of the way its state is managed, or how communication is mediated through the channel.

---

    Code outside the space machinery writes a store directly

Can we eliminate that by consolidating the ServiceSpace abstraction as I have suggested?

    The record of which spaces this device holds lives in the system database, not in the channel that holds them.

Can we eliminate that by making "system" just a local [channel] instance?

    There's already a pattern for coordinating these writes: the OpWriter

I hear you but I think it ends up encapsulated within ServiceSpace, which is the more important thing to talk about right now.

    Under your model "published records and evidence" go back into the space's file, written by the space itself, and the sync file goes away

Sure.

    Founding becomes a sequence of separate ops. It would be a system op that calls [@carbon] on each new channel's handle. Each call is its own op, so a founding that fails partway leaves channels to clean up afterwards; the identity is still listed only when it's whole.

Ok.  But you could still wrap that up in the API for a single @carbon call, and watch/wait for success, and clean up partial data if the call fails, right?  It's not as clean and robust as a transaction... we've given up transactional semantics between services.  But I think we are more fully embracing the actor model, and I think we're going to find that there's power and flexibility in that.

---

    1. Consolidating ServiceSpace removes the direct writes

Great.

    2. Making the system a local [channel] puts that record where it belongs

Agreed.

    Only two facts about a space are this device's alone: whether it holds the space,

Yes.

    and which identity's node syncs it.

Not sure what that means.

    So the record is either [@carbon] tables in the channel's local space, written by [@carbon] ops there (creating, loading, removing), or derived from [channel]'s services and refs plus the files present.

If you're following what I've proposed, there is no sense of any service writing to a different service's oplog directly.  Even @carbon.  So "the channel's local space" only has [channel] related Ops.  @carbon ops would go in:

[channel]
  |_ [@carbon]

And that would be true regardless of whether we're talking about "system", or "identity", or any other replicated or local channel.

    Founding as one [@carbon] call

The underlying need is that sometimes ops in one service trigger side effects to occur in other services.  And we need something like the "causal bindings" which I formerly described in perspectives/brandon/channels-scratch.md when we were talking about its potential for being used to revoke JWT at the channel level, cascading downwards to services and sub-channels.  Maybe the causal binding is more generally useful, and we could use the channel oplog to coordinate amongst its children and provide the rollback semantics we are seeking.

---

    a channel is reached from one identity's own channel, so whose tree it's in already says which node

Yes.  I expect that all records will be namespaced under identity, whether they are files, database records, etc.  Once you know the identity, you should also know the device, because there's only 1 device record per physical device, per identity.  Therefore you know the p2panda node.

    The design says "a rewind never leaves its service" and "atomicity ends at the service"

If you tie your legs together with bailing twine it will be difficult to make it over the fence.

    - A. Causal links. A child op records the parent op that caused it. If the parent is refused or undone, the child is undone on every replica. That's true rollback across services, but it changes the rule above, and a rewind then spreads across services.

Yes.  Now I would say that in essence the relationship is between [@carbon] and [identity], let's say.  But if you were to allow causal relationships from any service-to-service, then all services would have to watch each other.  It becomes untenable.  So if you instead say: only the channel can initiate a causal link to its children, then a service only has to watch its parent.  @carbon calls out to [channel] as a side effect and initiates each subservice call with the same causal or transactional ID.  Then a rollback can be heard by the child services, as you say.  The [channel] offers something that individual services could not: the ability to coordinate between multiple services.

    Children watch the parent's committed state and follow it.

I think that's a valid implementation... I'm not necessarilly set on whether this should be "services watch the parent oplog" vs "services watch the parent's committed state".  Although I'm not sure that writing these ops to some kind of state really makes that much sense... They don't have an "application" in terms of [channel], [channel] is really just storing them to be delegated.  I'm thinking more that services would "shadow" the parent channel, and would copy ops that are addressed to them into their local op log.  Does that make sense?  Is it a sufficient abstraction to accomplish this, and other needs for cross-service synchronization?  Is it simple enough, and could we create consistent well defined behavior for it?

---

    Shadowing makes sense and can be well defined, because the copies can be derived instead of sent.

Should we create a special kind of op that is a "shadow"?

    The rules that would make it consistent:
    1. Links only flow down

Yes.  Already agreed.

    2. A copy keeps its parent's envelope and causal id. It sorts into the child's shared order like any op, and late arrivals are handled by the rewind that already exists.

Agreed.

    3. A copy's fate follows its parent. If the parent op is refused, or rewound and refused at its place, the copy is undone in the child by that same rewind.

Agreed.

Let's talk further about: The system database is a local-only channel

---

    Down-only links don't give all-or-nothing.

I think the child services need to report their results back to the channel, to be recorded in the channel's results.  Can the channel then trigger a rewind in the child ops that succeeded

    - Sub-channels can't always shadow their parent. A team's members may not hold the company channel

Uh...

1) You can presume that some company infrastructure can see both the company and the teams, and it will be able to sync them
2) this probably necessitates a complete copy, not merely a reference onto the child node.  But still should contain a link to the original, so it will not be duplicated.
3) This is thinking down the road to more complex scenarios.  Doesn't need to be fully thought out right now.

    - How [channel] addresses its children: calls listed in the op's input, or calls its handler emits as it applies.

Uh... more like this:

channel:
    POST [books]/years/:year/close {year: 2025, tx: 'abc'}
    POST [chat]/message {body: '2025 books are closed', tx: 'abc'}

IE: the ops are exactly what you would send anyway, they just have a `tx` field that binds them together.

I guess the alternative would be to put them all in one Op, similar as we do with sub-calls?  That could work, but might make listening/routing harder.  And you would be waiting for them all to resolve locally before publishing the combined op in [channel].

I'm reading your more recent responses now.  You used the word "cause" which I like... my `tx` should be renamed to something in line with that vernacular.

    The system database is a local-only channel

Whoa I definitely don't want to talk about that yet.  Stay with the present topic.  What's the topic number for what we're talking about?

---

    the [channel] op can't hold its transaction open until the children answer, because the children derive their copies from it once it's logged. So it commits first.

Still feels a bit sticky.  Like our lifecycle doesn't quite match the natural lifecycle of an op, which are record first, append only, and record results in a separate table.

Also a significant amount of the traffic may end up in the [channel] rather than the services.  Dunno how I feel about that.

---

    1. Recorded first. The OpWriter appends the row before the op applies (crates/core/src/ops/op_writer.rs:23).

I think you're back to "record in channel as multiple ops", because it has to be recorded the moment the source service calls it, and we don't know how many sub service calls the caller will make, or in what order, or whether it has conditional logic that changes what is called.

    2. Children copy it from the log and apply their copies.

Yep.

    3. The cause op applies by awaiting their outcomes. It holds its turn while it waits, the same way an op holds its turn today while it awaits a call effect.

Well...

1) the sub-services know not to publish yet, because it has a "cause"
2) [channel] can't know when it's complete
3) only the caller can determine whether it considers the result a "success"
4) the result should be logged in the results/errors table of the [channel]

    4. Its result goes in the results table: applied only if every child applied, otherwise refused.

I only disagree with "every child applied" - you need to rely on the business logic of the caller for this.

    5. "Publish only once judged a success" needs no new rule. Only applied ops are published, as with every op.

Agreed.

    Two costs, though:
    - Turn contention.

I don't think you run into this in the same way if you split sub-ops and commit each one.

    - Storage. Each device stores a cause's calls twice: as the cause row and as the copies.

Mmm... we need to get clear on it.

A) in normal scenario, channel and child services are 1:1 in membership, you can just store a pointer to the [channel] op.
B) in your scenario you proposed where someone is on the team but not in the company, and an op comes down from the company... solving the problem by copying assumes that the [service] is the vehicle for replication, not the [channel]... so I think this is internally inconsistent.
C) it's not actually a problem of "have the service but not the channel".  It's "have the channel but not the parent channel".

IE: its propagation from parent channels that you really need to solve, and THAT could be done by copying (with some proper AUTH proof that doesn't require visibility to where to original op came from).  And you could leave the channel -> service link as a pointer.

This feels more clear, and less weird.  What do you think?  This could mark the pattern for how sub-service calls should work: they should be mediated by the channel, having a single "cause".

---

    1. Completeness needs a closing record.

Yeah, but that's accomplished through results, not through the oplog.  You don't need to replicate an "I succeeded record"; the fact that you're publishing it means it succeeded at least locally.

    2. The judgement can simply be the caller op settling: applied means success, refused means failure.

Yes.  But keep in mind the caller op may be local/non-replicated.

You can wire all of this up into the side effects handle that's given to the service:

1) handle is bound to a "cause" id, perhaps the hash of the source op
2) any number of calls may be made with the handle
3) when the source op completes, if it made sub-calls in this way, core automatically transmits the result to the channel

    3. A peer can disagree with the recorded judgement. On a peer, [books] may refuse a call it applied on the caller's device

That's why you shouldn't record "judgements" on the oplog.  It violates the fundamental nature of what the oplog is.  At this point, when the peer rejects it, it marks it thusly, locally.  It transmits the internal state that caused it to reject it to begin with (perhaps a permission was removed).  Now all the other peers may start rejecting this transaction as well as we move towards eventual consistency.  This is CRDTs working as designed.

    4. [channel]'s apply loop has to handle ops addressed to other services. It applies only its own, records a result per cause, and leaves the rest to the services that point at them.

Fair.

    5. The call effect changes. A call to another service is appended to [channel] under the cause, instead of being posted straight into that service's log.

Yes.

---

    For peers to converge, the verdict has to be decided by the ops alone. The caller's logic can't take part, because a local caller never runs on peers.

Hmm.  I think this is why we had even the core system calls (like creating spaces) implemented as side effects.  It was so we could replicate local ops, and replay them with their side effects simply memoized.

    I propose:
       - On every replica, a cause fails once any of its published ops is refused there.

That's wrong.  It breaks eventual consistency because you're not applying the same rule on every peer.  I've already rejected it.  Stop proposing it.

    When a service such as [notes] is the caller, its op wrote its own tables based on the answers its calls gave on its device. If the cause fails on a peer, should the caller's op be undone with it?

Yes... and this reveals something else.  Let's say:

- [books] has a side effect that publishes to [chat] on year end close
- Sally closes
- Bob was offline and revoked Sally's [books] permission: her actions get rewound when he comes online
- because [books] published to [chat] through a side effect, it's not rolled back

Maybe that's a good thing... I don't know.

But there's probably some cases where it's not ideal, where you do want to maintain integrity between two services.  Rewinding a service does not affect any side effects to or from that service.

Is this fixable in the current model?

---

    The planned assignment policy, where a device holds some of a channel's services and not others, would then need another way to be enforced

Eh... let's drop that as a design goal.  I think that:

    - consistency can be provided for a set of services on a channel together
    - services can call other channels as a side effect: no consistency provided

This gives good tools for data custody and integrity without being too complex.

Can you explore further our reasons for moving away from that model?  And whether we are just going to run into them again if we waffle back?  Look back to 355ac4470505d0f97a098d1833eb4b0893246389.  I'm not suggesting that we go back...  but it might be helpful to understand the paradigm that we were in and what caused us to shift.

Things that seem to be different now from the original system:

- p2panda actually implemented - we know more about it
- proposal on the deck to implement causal bindings
- consistent use of side effects allows us to replicate @local ops
- services pulling from the shared oplog still maintain isolation of their state and transactional locks

---

    Op granularity stopped matching transaction granularity.

Was that because of sub-ops?  Which we now don't need to use because of "cause"?

    1. [@carbon] ops: do they go in the channel's replicated log, replayed on peers with their effects memoized

I think we can't implement the model as described without that right?  Because otherwise you have a cause which isn't replicated.  And other peers can't re-run the cause to know if it passed.

I think we need to do this.

    2. Rework cost: creating, loading, membership and publishing are all built per service today (crates/core/src/nodes). The milestone we just built would be reworked to one p2panda space per channel.

Yeah... it feels cleaner though.  And that's what we're here for - to experiment and find out what the right abstractions are for this library.

Also, should we keep the name channel, or name it a space again, so that we don't need to reinvent p2panda terminology?

---

    A replicated [@carbon] can't keep this device's own facts in its tables.

Mmm... it's still nested under various levels.

system
  |_ identity:Brandon
      |_ personal
          |_ FooCorp
          |_ Soccer Friends

Things happening at system, identity, or personal wouldn't be shared with FooCorp or Soccer Friends.

    This device's keys, identities and held channels stay in the system, a local channel, as today.

Yes.

---

- causal bindings
- consistent use of side effects allows us to replicate @local ops
- services pull from a shared oplog but still maintain state isolation

---

    The system has [@carbon] only. Nothing needs a [channel] there yet.

How are you storing refs to the identities?  I guess you have dedicated ways to list identities from the root... maybe that's fine.

    A cause still running counts as applied. The first bug I hit was calls being undone the moment their cause settled.

I don't know what you mean.  That doesn't sound right.

    p2panda 0.8.1 pushes new ops only over a live sync session and offers no call to start one. When none is open, delivery waits on discovery backoff, up to 30 seconds and resetting after 1–3 minutes.

That's some horrible latency.  Do we have no control over that?

I don't understand what you're saying about live sessions.  What you're saying is very counterintuitive: you're saying the space is already open and you're using the existing one, so therefore it's not a "live session"?  Why is it not live, if it's had plenty of time to initialize, and has already passed messages?

Do you have old processes that need to be freed up?  Can you check?  We're sitting at more memory consumption than we were.

Can you update the agenda, adding these topics, removing items that were already implemented or are no longer relevant, and updating anything that needs to reflect our current state of code and architecture?

Also add a topic for ensuring that documentation is up to date.

---

New topic: how about we don't store an infinitely growing repository in /tmp?

---

    My proposals:
    - Confirm with one run of the relay test with p2panda's debug logs on.

I'm good with that.

    - If it confirms, ask p2panda upstream to expose add_topic, since that fits our model: CarbonDB tells p2panda which devices hold a channel. Until they do, patch it locally so the test stops depending on chance.

I don't understand what's happening, can you explain it in plain terms?

1) what's the intended lifecycle of the p2panda primitives?
2) how do our API constructs map onto p2panda?
3) what are the gaps?

Can you maybe show a table: CarbonDB | p2panda | gaps

---

    CarbonDB already knows who shares each channel, and p2panda gives it no way to say so.

Um.  Yes, the local node knows.  But p2panda is the way that our nodes talk to each other.

    So every newly joined channel waits on p2panda's slow, random search

Why is it slow and random?  Is that because we're connecting to a relay we don't control with a bunch of peers on it?  Or because even with control of the relay we can't control this behavior?

Also, what you originally reported was that you didn't notice this behavior when we had separate spaces per service.  You noticed it when we combined those services into a single channel.  So I have heard two seemingly contradictory things from you:

1) the problem occurs when using an existing channel, presumably already bootstrapped and prior messages sent
2) the problem is with the initial discovery of peers for the space - no connection or transmission occurs until then

The format you are giving me tables in is not rendering tables.  It's putting everything in sequence, like this:

    CarbonDB: An identity on this device
    p2panda: One Node, signing with that identity's device key
      (crates/core/src/nodes/mod.rs:1)
    Gap: No shutdown call. That's "A stopped node is shut down".
    ────────────────────────────────────────
    CarbonDB: A channel
    p2panda: One Space, whose id is the channel id. The device that founds it
      calls create_space; the others call space(id)
      (crates/core/src/nodes/spaces.rs:117, :161).
    Gap: —

That's not particularly helpful or easy to read.  Can you try again?  Your later example worked correctly:

┌───────────────────┬────────────────────────────┬───────────────────┐
│   Configuration   │  Personal channel's sync   │ Message reaches   │
│                   │       session opens        │     device 2      │
├───────────────────┼────────────────────────────┼───────────────────┤

In addition to trying to render in the chat, maybe you want to render a markdown table into docs/p2panda-impl.md, so I can view it with glow?  It might just be difficult to render the content in a slim terminal window.

    a space knows its members but doesn't sync with them unless discovery finds them first

It knows its members by cryptographic identity, but not by network location.  Is that accurate?

    So the better question for upstream is whether a space should seed its own gossip from its member list

Like maybe I tell you: I'm 192.168.1.6 on the local network, and I have a port forwarded from Well Known Relay X...  Basically a single entry of the same registry form that would be present on a bootstrap server?

---

    Two devices that already know each other's addresses still won't exchange a channel's ops until p2panda's discovery happens to compare that channel's topic between them.

They know each other's addresses in what sense?  Does p2panda know?

    p2panda-net has a call for it (AddressBook::add_topic), and setting it makes the node rejoin that space's gossip with the named peer at once.

You're determining that from reading the code, but you can't test because it's not public, right?  So can you play this out as an example between Alice and Bob?  Because your language about "CarbonDB knows" and "p2panda knows" is vague, because you're not specifying which node knows what, at what time.

---

    Yes, p2panda knows the addresses: each node keeps its own address book. What's missing is a per-channel "this node holds this space" entry

Ok.  So the nodes know each other's addresses, and we should be able to send a message from one node to another saying "look here, you're a member of this space now".  And that appears to be what is missing.  Am I getting that right?

And is it possible to send that message:

A) piggy backing on an existing message, already being sent as part of the protocol?
B) as a new message, but on a channel already existing?
C) as a new message, on an out of band channel, CarbonDB specific?

With A being highest preference and C being lowest.

    Timeline from the logged relay-only run

That's still really hard to read Claude.  I need swim lanes per node, Alice and Bob.  As I already clearly requested, and which you did not do.  Maybe the term "swimlanes" helps you understand what I mean.


---

1) get rid of "own", instead use "identity:Alice"
2) don't add separate lines for the channel/handle, prefix each call with it like "system: POST [@carbon]/identity"
3) you don't have to include every single sub-call.  We know those already and they're not germaine to what you're trying to explain here.  "system: POST [@carbon]/identity" would have been sufficient to describe all of your first 9 entries on Phone.

---

    - What the patch adds: a call that lets the laptop name the phone as a holder itself. The laptop already knows this, because identity:alice lists alice's devices.

If p2panda already knows this because of other messages that were sent, shouldn't p2panda internally be updating its state?  Without the need for any external call?

---

    So the laptop's node learns who belongs to personal:alice only after that space has synced

    The rest is CarbonDB's data: that personal:alice exists and that the phone holds it come from identity:alice's ops

So... if I understand correctly this is actually arising from the way we are daisy chaining spaces together.  We get identity:alice set up, so both endpoints have established communication on that space.  But then when we set up another space, we're waiting on the discovery process again instead of reusing the knowledge that we gained from the first space.

It seems like what's missing is a broadcast upon membership add to the personal space:  the node that's adding it has knowledge of N peers that already exist in other spaces on the node... so it should be able to broadcast the new information to them.

    - Instead: compare topics at once with the nodes it already knows, through the same private-intersection exchange it uses now.
    - Result: the laptop asks the phone right away, finds personal:alice in common, and the gossip join follows within milliseconds. There's no new API, nothing CarbonDB has to say, and no topic is revealed to a node that doesn't hold it

I'm not sure we're saying the same thing.  I think the salient detail is that the new node needs to be told that it's been added...  otherwise how would it know to initiate the "gossip join"?

---

    the laptop is already told it should join personal:alice; what nobody tells it is who to join with

Oh.  So it just needs to connect the dots to know "I already know where that peer is on the network", and initiate a check in for new state.

Is that correct?

---

    The test's bootstrap node lengthens the waits. It runs on another network id, so every discovery session with it fails;

Is that user error?  Are you using it correctly?

    Nodes can't be shut down. Every dropped node logs "Endpoint dropped without calling Endpoint::close",

1) is that your log statement or a warning built into p2panda?
2) is that a bug, or intended design per p2panda?
3) what is the CarbonDB scenario where this happens?  Being evicted from a channel?

    which is evidence for the topic "A stopped node is shut down".

Can you update all topics to be in the form of describing the desired state?  I've updated the agenda SKILL.md to that effect.

    Untraced panic: once in 20 check-in runs, a p2panda thread panicked while the nodes were being dropped, inside futures-lite (Unfold` must not be polled after it returned `Poll::Ready(None))

That's a major issue.  We need to know:

1) Are we using it improperly?
2) Or is p2panda broken?
3) Can we isolate/guard around the issue?

This panic should be its own topic.

    Propose the check-in to p2panda upstream, with the spike as the reproduction.

Research:

1) What do other pull requests look like on p2panda?
2) Do they expect conversation to happen before a pull request?
3) Is our spike a minimal reproduction framed in a way the p2panda team would easily understand?  We should set aside CarbonDB domain language and simply say that we have two spaces running on a node, and they should share knowledge of member network locations/connectivity.

---

    The milestone test builds it with p2panda::builder() and no network id

How is network id used in normal p2panda usage?  Would we generate a single network id for all CarbonDB usage?  That's what it sounds like from what you're saying.  I'm not clear from what you said: would fixing the network ID reduce the latency in the spike, or in our CarbonDB implementation?

And then it sounds like we need to initiate topic 7 as an issue before we get into providing a pull request.  Although I would like to offer to create said pull request, if they want to take me up on that.

    p2panda/p2panda#1268, open since June with no replies, asks for an awaitable Node::shutdown for exactly this

Hmm.  Do you think they'd be more responsive to a pull request?

    Outside contributors' merged PRs fix an issue already filed

So we could offer a pull request for topic 11, but would have to create an issue first for topic 7.

---

1: don't mess with it.
2: yes, I do
3: haven't we already determined what to do?

---

    I don't yet know what in that spike causes the delay.

    the latency appears only in our setup. Candidate causes:
      - that spike runs a multi-threaded tokio runtime, while p2panda's tests run single-threaded;
      - it keeps the nodes of all 20 runs alive in one process, since nodes can't be shut down;
      - its first space always waits exactly 3.0 s;
      - its bootstrap node behaves differently

---

  The commits carry the Claude co-author and session lines; amend them before pushing if you don't want those in a public PR.

Can you update your system CLAUDE.md to tell yourself not to include yourself as a co-author, and to always look at the commit history and write commit messages in a format consistent with historical commits on the project?

Then ammend the commits.

  CarbonDB's network id now has one definition, network_id()

Good.  Thank you.

  What's still missing is a reproduction in p2panda's own terms that shows why

  CarbonDB triggers the discovery gap in a way I haven't identified. One candidate: the laptop subscribes to the personal channel before the phone has added it as a member.

Do the necessary steps to get clear on this.  Don't stop until you know.

  The first join of a new device takes 7–9 s whether or not the check-in is applied. That's the largest remaining cost in the flow, and it's a separate problem.

Make a separate topic for that.

  CarbonDB's tests can't show p2panda's tracing. There's no tracing subscriber

I think what you're telling me is that turning on trace just prints to STDOUT?  So... 1) can you run it in a separate process and intercept STDOUT?  2) should we submit a pull request for a trace subscriber?

Do you need to change p2panda core for 2?  Your opt-in tracing subscriber comment makes it seem like maybe you don't need that?  In that case I'm not sure what you're complaining about and why you haven't already done this?

  Decide whether CarbonDB carries the check-in now through a [patch.crates-io] on the fork branch

Yes, do that.

---

    My copies of the p2panda source shared one cargo build folder. Cargo silently reused the check-in build for the "main" runs, so I was comparing the check-in against itself.

Update the CLAUDE.md project file with a note so you don't make this mistake again.  It seems like you could also just clean the build between branch swaps?

---

on discovery-check-in branch:

    walker_ref: Option<ActorRef<ToDiscoveryWalker>>

Why did this change to Option<>?  Is it necessary?  Will it cause pushback from the maintainers?  Obviously this causes downstream consequences for every piece of code that interacts with it...

    ToDiscoveryManager::CheckIn

It looks like you created your own Manager abstraction, and now forward to that instead of having the logic inline?  Or did you just create a new function in an existing abstraction?

I thought this pull request was originally supposed to be a one line change?  It's quite a bit more than that now, and that increases the effort required to review it, and decreases the likelihood that it gets accepted without resistance.  That doesn't make it wrong, but I'd like you to justify why it expanded in scope.

---

    A check-in session isn't part of any walk, so there's no walker to tell

Can you just hand it back an empty walker?

---

Subscribing to a topic only reset the random walkers, so a node we already know and share the new topic with learned about it whenever a walker happened to reach it next. A reset walk starts at a bootstrap node, and a reset is missed by any walker not waiting in its backoff, so this could take several seconds.

With this patch the discovery manager also runs a session at once with every reachable, non-stale node in its address book whenever its own topics grow. These sessions are not part of a walk, so they don't continue one when they end.

---

When a node's topics grow, the discovery manager now runs a session
at once with every reachable, non-stale node in its address book.
These sessions don't trigger any new walks.

Before, we were waiting for discovery even if one or more nodes was already in our address book.  This would often introduce 10-20 seconds of unnecessary latency.

---

    The next issue to submit is the discovery check-in: "ISSUE: A node that starts holding a space should sync at once with the peers it already knows"

No, I already submitted that, and I want you to talk about the next one.

---

    when two nodes run several sync sessions for one topic at the same time

Why are we doing that?  Is that normal expected usage in p2panda?  Or in CarbonDB?

    Using the OooBuffer in the node's ingest, or re-fetching an operation that failed this way, would fix it for us.

The original issue is somewhat broad... "undefined behavior".  Is your proposal a fix that would resolve all of the undefined behavior or just a part of it?  Maybe we should split this out to be its own issue, and just link to the original.

---

    In the failing run, though, each node initiated 10–11 sync sessions per peer for the one new space

Ok, so it sounds like we actually have two separate issues here:

    1) sync sessions are duplicated / there is no singleton code to reuse them
    2) when they are duplicated, we receive events out of order, and this should be handled gracefully

We can submit them in one issue, but identitify this, and ask how the team would like to proceed: fixing 1, 2, or both.

    Fixing the duplicates alone would make the loss much rarer

I would propose that as a first step.  It seems like a pull request to that effect could be made concise and targeted.  Would you like to explore reproduction and fix within our fork?

---

Each sync topic's membership task now only acts on its own gossip overlay's events, so no duplicate sync sessions are created.

Before, every membership task received every overlay's events and looked their topic up in a map shared by all tasks, so each forwarded them too: a node holding N topics started N sessions with a new neighbour for each topic.

This then created a follow on problem: Concurrent sessions can deliver a log's operations out of order, which ingest then rejects.  Eliminating the duplicate sessions solves both problems, but further work may be needed if there are other scenarios that could produce out-of-order operations.  May also be related to #1523.

---

Delete all the directories that you've marked "delete".

    Spike: changeset-reads, op-budgets, session-rowid
    Why: Each decision and its numbers are already in docs, but docs link to them as evidence.

Update the docs to link to a specific commit (you can use the last one in the log), then delete them.

    Spike: p2panda-demo

Same here.

Perform your documentation updates as proposed.

---

    The tests' relay is plain HTTP because p2panda's node builder has no way to trust a self-signed certificate

Does QUIC require a cert?

    The fix is a small p2panda PR that lets the node builder trust a relay certificate (iroh already supports it), so CarbonDB's tests can run a QUIC relay

That's worth doing regardless.

    confirm against a real public relay

Hold off on that.

---

    in a split, an op is refused if any horizon refuses it, so both sides lose their uncovered ops from before the cutoff

That's really not great.  That means that a manager who's been offline for some time could come back and horizon everyone else's changes.

I think we need some sense of quorum for horizons to work properly.

---

    - In stories/backlog/old-ops.md, a horizon names, for each device, the last op its publisher witnessed

Ah.  We haven't implemented horizon yet.  Is that correct?  But I think that we need to implement it... mainly to keep the oplog from growing infinitely.  Are there pressures that cause us to set the window other than 1) disk space, 2) performance cost of rewinds?

    Take a manager who comes back after a week offline. Its horizon would refuse every op the other devices made between its stale positions and the cutoff.

Well... pruning interacts with this too.  Because if old ops are pruned, they've already been applied to state, but the ops are no longer available to horizon or rewind.

    Open questions:
    1. Should a horizon take effect only once a quorum of the channel endorses it

Yes, I think so.  I like that the resulting system allows offline writes, but requires coordinated deletes.

    with each endorsement naming the positions its device holds?

Is there any disadvantage to each endorsement doing this?  It seems like it wouldn't be a lot of bytes to store.

    2. A quorum of what, and what share?
    My proposal for question 2: a majority of member identities, where any one of an identity's devices can endorse for it.
    - Counting devices would let one person with five devices outvote the rest.
    - Counting only managers would let one stale manager hold up horizons in a channel with few managers.
    - The trade-off: a channel whose members mostly go quiet never reaches a majority, so it can't prune. That stays safe, since its history just keeps growing.

These are all good points, but I think the result is workable.

One issue I see: if you set the vote to per-identity, then you still have a coordination problem amongst the devices within that identity.

---

    A new device, or one coming back, replays the whole log

How would that combine, if we decided to take a snapshot of SQLite state as the base?  If we're horizoning Ops, then Ops no longer contain the entire state right?  It's SQLite + Ops for peer sync.  I suppose the SQLite snapshot could ship with what latest ops it witnessed.

SQLite + Ops probably results in more data transfered for new peers, but it's faster to apply since you don't have to wait for the whole oplog to replay?  You could also prioritize snapshot first, then recent ops, then continuing back.  So that way you get an interactive client right away.

    The window is how long a device can stay offline and still have its writes accepted. That argues for keeping it long.

Well... it argues for keeping it long enough to satisfy the needs of the company or whatever defines the peer group.

    A device that comes back after others have pruned catches up from a snapshot

Yes, and needs to present options to the user to reapply the ops, potentialy.

    - If it adds coverage, ops that were refused become accepted. Applying them would need the history that was just deleted.

I think this is an argument for endorsements not carrying their own positions.  The endorsements need to simply add a vote to a horizon, not subtly change the meaning of that horizon with each one.

What if there is a preflight horizon, where the initiator tries to gather enough endorsements.  If he can, he mints the Op.  Peers that have already sent an endorsement say so if there's a second initiator asking them.  This way we could have some signaling that would allow for consensus to settle before creating a permanent record.

---

    If each endorser also attests the hash of each store at the horizon, the quorum vouches for the snapshot a new device receives

That sounds pretty brilliant.

    Two of alice's devices could endorse different initiators, so two horizons could each be minted with a majority.

Remember a minute ago when I told you we now have a coordination problem within the identities, and you brushed that off?

    of two naming the same predecessor, the earlier in the shared order wins

You can't do that because the other half of the split brain now has to re-snapshot and rebase all of their horizoned ops... which they don't have any more because they pruned them.

    Preflight messages need a carrier outside the op log

Can you tap into the underlying iroh messaging?

---

    I've recorded both, along with the store-hash attestation, under the split-brain topic

This has drifted pretty far from its original purpose.  Just update the title and get rid of any of the cutoff related stuff.  Also delete topics 1, 2, 3.

    The device has to be the voter, because only a device can make an exclusive promise.

Some of what you're saying makes sense, but keep in mind:

1) some devices may not ever come online in a reasonable timeline
2) other devices may be intermittantly online
3) you might be lucky if you have a majority online at once
4) if 60% are online, 30% vote one way, 30% another, then the protocol stalls until more peers are online
5) I can pad my identity with a bunch of offline devices intentionally

It seems like we need to have a better idea of what devices were witnessed online... perhaps during the previous horizon?

    What we're designing is single-decree Paxos, one round per horizon.

I was going to ask you that.

    - The vote counts against a fixed set of devices.

Could this be named by the previous horizon?  Devices that were actually seen online during that time period?

    -  If a horizon is named by the hash of its proposal, any device holding a majority of signatures can mint it, and they all mint the same one

Agreed.

    There's no need to go down to iroh: CarbonDB already uses p2panda's ephemeral streams for pairing

Ok.

---

    A horizon records which devices took part in its own round, whether they voted or only answered the preflight

1) endorsements must be signed
2) endorsements must include the peers that were witnessed
3) therefore each endorser gets to add to said list
4) the initiator must include all the signed endorsements
5) therefore the initiator cannot unilaterally prune the list

    split each identity's weight evenly across its devices in the electorate, so 5 devices are worth 0.2 each

If someone joins with 100 devices, I don't think we want to have to check in with 51 of them.

What if there is a single ordering of the elligible devices baked into the last horizon op?  This could be based on a pseudorandom sorting, deterministic based on the op inputs.  Then you simply give preference to the next device if the top one is not online.  I think it may still be able to result in inconsistent state though... your thoughts?

    If every device the last horizon named stays offline for good, no horizon can ever be minted again.

Mmm... what would be the consequences if you allow references to prior horizons?  But in this case, you really would need to have peers attempting to rejoin blow away their own history.  This is basically a network fork if you choose to go from an earlier horizon.

Can you blow away the current agenda, then create a new one with the goal of deciding on a horizon strategy?  You can then populate the topics with the various aspects of what we have been talking about.  Horizon strategy is much too big for a single topic and I think needs its own agenda.

---

    Who votes on a horizon

What if it's the list of devices that minted ops in that last horizon?  That makes sense to me: the people with a vote are the active participants; they get to vote on whether to drop ops.  That's also something which is already a recorded fact in the oplog.

Then we don't need deterministic device picking, we are just selecting "writers" instead of "all members".

---

    a quiet night doesn't shrink the electorate to the one night owl

Ah, let's say 12 then.  A full 24 hours.

    Every 2 hours, that would mean rebuilding the old state from changesets

    12 horizon ops a day, each a few KB of signatures and positions.

There are probably ways we can optimize and condense this further.

Eh... we don't want to be doing that every time we endorse a horizon.  Doesn't work.

    each device keeps a lagging copy of each store, which applies ops once they fall below the cutoff

Hmm.  I don't like the idea of keeping an entirely separate copy either.  Any other ideas?

    should the interval (2 hours) and lookback (6 horizons) be channel settings a manager changes by op, like the window, with those as defaults?

Yes.  What the defaults should be might require more testing and consideration.

---

    4. Who votes on a horizon, and with what weight
    - Does the origin act as horizon 0, naming the devices of its managers as listed when it was written, so the first horizon's electorate is fixed in an op like every later one? It is weaker: those devices may be offline by malice or ignorance.

The origin should set the horizon policy, and should be followed by an immediate horizon op.  I don't want to pollute the origin op itself with a bunch of fields related to horizon.

Horizon policy can be "off" or can specify a horizon interval and distance.

Making it managers in the first interval is fine for now, and we can come back to this when a more appropriate tuning parameter is more evident.

Some of this can also be solved by a notification to the managers: "Sync data could not be pruned, we need the following devices to come online or be excluded from the channel:"

    - Must a horizon cover at least one op its predecessor did not, so a period with no writes mints no horizon and no electorate is ever empty?

This should be another tunable parameter: min_ops

    3. Devices agree on each horizon by single-decree Paxos
    - Does a second initiator that hears an endorsement already given adopt that proposal and gather for it, as a Paxos proposer adopts the value already accepted, so a 30/30 split does not stall?

Yes.


---

    3. Devices agree on each horizon by single-decree Paxos
    - Since ephemeral streams reach only online nodes, who holds the signatures gathered while devices come and go, so intermittent devices still add theirs over time?

The initiator.

Which raises another question: what if a device initiates, and then pops offline again?  Like a mobile device?

Should there be stronger selection criteria around what device is selected to initiate?  Should there be a sort of pecking order, based on who is connected the most?

I guess if someone is winning the endorsement, and then pops offline, someone else will naturally take the initiation and the process will begin again.

All of this could also be eliminated if you had an always on node, and you just say that node is your initiator.  That could be another viable configuration for the origin op for the channel.

    2. What a horizon covers and refuses
    - Does the initiator gather each peer's positions in the preflight and propose the highest anyone holds for each device?

Hmm... I don't know that the initiator would be able to trust anything but its own position.  Do we have enough control over the underlying sync protocol to say that when the endorsement request is received, the peer in question should ensure to sync everything they have up to the requester before responding?  We might make a best effort to do so in any case.  But I don't think it's incredibly important exactly where the snapshot lands - just that it happens on a somewhat regular interval.

    - What does an endorser check before voting: that it holds everything the horizon covers (so it can prune), and that the horizon covers everything it holds below the cutoff (so it is not a stale initiator's)?

I don't understand "holds everything the horizon covers" or "horizon covers everything it holds below the cutoff" or "stale initiator".  Can you explain?

---

    everything up to its op #N is final

Can we establish more clear terminology?  Specific field names in the horizon op that we are referring to?  Is this like a "last_ops_witnessed" field?  Or is it pegging something earlier, like something approx 48 hours ago, or whatever the depth is, and setting a cutoff line there?  Like "new_root_ops"?

    anything before the cutoff after #N is refused everywhere

Are "before the cutoff" and "after #N" referring to time or sequence?

---

    I also propose we stop calling the horizon's line a "cutoff"

Yes, please.

    │ previous     │ the hash of the horizon before it                │

Make it "last_horizon"

    │ as_of        │ a time: when it was proposed, minus the distance │

Is it a standard integer based time?  Or a device specific time?  Be specific about the format.

    │ roots        │ per device: seq of the last op before as_of      │

Great, so we drop anything before "roots".

    │ heads        │ per device: latest seq the initiator holds       │

And certify everything up to "heads" to be finalized.

    │ stores       │ per store: its hash at the roots                 │

Ok.  Format of the hash and how many bytes each one takes?

    │ endorsements │ the signed votes                                 │

Format of each endorsement?  Don't the endorsements contain other subfields?  Like what the peer witnessed?  And we're trying to balance completeness/correctness with wire size and validation speed.

    For each device, it names the last op before as_of that the initiator holds

It would make more sense to me if it named the first op after as_of.  Roots is what we're keeping, right?  Or you could call it "tails" to match "heads".  We cut off "tails" and keep "heads".

---

    My proposal: rename roots to final

I'm not liking "final" either: as you can see from our earlier discussions it's causing me confusion.  What about "cut"?  Or "cutline"?  Then it's clear what the meaning is.  "final" doesn't tell me what we're doing with it.  It sounds more like it's sticking around than getting deleted.  And at least in terms of the oplog, it's getting deleted.

    as_of: a u64 of milliseconds since the Unix epoch

Clear.  Thank you.

    Whether endorsers check it against their own clocks is still open, under validity

I think in previous discussions we have said that it's important that there be a grace period... something larger than the maximum clock variance among peers.  Maybe that could be handled by a difference between as_of and the time selected for the "cut"?

    stores: my proposal is a 32-byte ristretto255 multiset hash (ECMH) per store, keyed by service name.

Approved.

    endorsements: my proposal is that each one is just the device's key and an ed25519 signature over the proposal hash, 96 bytes in all.

Approved.

    they can be batch-verified

See that they are.

---

    3. Devices agree on each horizon by single-decree Paxos
    - May the policy name an always-on device as the initiator, any device taking over once it has been silent for a grace period?

Yes.  I already told you this.  You don't need to ask me again if you don't have anything to add.

    such as devices online most backing off least before initiating

What did you just say?  It looks like English, but I don't understand it.

    5. A channel whose electorate never returns
    - Is a stalled channel accepted as it is, or does recovery get a rule of its own, such as a deliberate fork from an earlier horizon that managers decide and users consent to?

Well your electorate is now based on activity.  So if people start writing to the channel again, they will gain access to horizon old ops.  And we should just fall back to managers any time we are below a certain threshold of # of writers.  Again that can be defined as an origin setting for the channel.

---

    each device waits a short random time before starting

Yes.  But let's make that deterministic based on the last horizon.  Does that work?

    What breaks the stall is the managers excluding the devices that vanished

Ok.

    new writers can't rescue a stalled channel on their own

You mean if it's stalled because there were no writes?  Or because not enough of the same peers are online?

Could there be a no-op horizon, which doesn't have authority to cut off transactions, but which re-establishes elligibility?

Also, another question is popping up for me: if we set electorate elligibility based on the writes that were witnessed, isn't it still possible for this to split brain?  e.g. group A and group B both think they have a quorum based on the ops they have witnessed?  What are the scenarios in which this could be triggered, and are they realistic?

    each horizon records the managers' devices at the time it's made

Yes.

    When do exclusions count?

Exclusion has to be recorded as an op in the channel.  So any peers that witnessed that could then process the new horizon.

---

    p2panda's prune flag doesn't fit cutlines, but its store's local prune does

Say more.  I don't know much about "p2panda's prune flag".  And I wasn't aware that p2panda had any sense of "store", I thought it was stateless, network transmission only?

    The flag can't express a cutline.
    The local prune is an exact match.
    The unverified part is catching up.

All of this is unfamiliar to me.  It sounds like p2panda already has a concept of pruning.  And... it doesn't completely implement pruning for the purposes we have for CarbonDB, but it might have some useful primitives for us to work from.  Is that accurate?

And you're saying we would not bother with the flag, but would directly call the local prune operation.

I think, correct me if I'm wrong, we rely on p2panda's network transmission, and maybe the data ends up in a local p2panda store intermittantly.  And then we copy it to our own oplog.  Is that correct?  If so, could we be pruning the local p2panda store much earlier, once we have successfully persisted to our own oplog?  E.g. just use it as an incoming buffer?  It's not our source of truth for merging...

    A pruned log starts with an op that links back to a header the receiver doesn't have. p2panda checks those links, and I don't know whether it accepts such a log without a prune flag.

Yes, I'm in agreement with a test or a spike.  Whatever is most concise and expedient.

---

    Each identity's node

Are you referring to CarbonDB identity, which includes many devices?  Or does p2panda have some sense of identity?

    <device key>.p2panda.db (docs/sync.md:44)

I think you mean CarbonDB identity, and you are restating how we map each "device" to a p2panda node.

    an author marks one of its new ops to say "everything before this in my log can be deleted, everywhere

Is this a more elegant solution that our whole paxos horizon thing?  Just let individual nodes say when their old ops can be dropped?

Or alternatively, let's say there's some semantics from horizon we want to preserve: Could it still be combined with the author-elected pruning to create a more elegant solution?

    1: Prune to just before the cutline

Agreed.

    2: back p2panda's store with our op log, through p2panda's store interface

I think you're saying p2panda allows for custom implementations of the store, and if we were to adopt this we could eliminate the data duplication.  I'm curious also: could the p2panda implementation work for us?  Or are there novel/useful things that we're implementing in our version, which the rest of the CarbonDB architecture relies upon?  I suspect the latter, but just want to check to see if it's feasible to adopt p2panda's abstraction more wholesale.

---

    The Terms list in docs/architecture.md:98 doesn't define device, identity or node at all

Thank you for pointing this out.  Device and Identity should 100% be defined.  Core parts of our domain.  In addition we should have a p2panda terms section that declares the major p2panda abstractions we are building on top of.

    Why the prune flag doesn't work for this

Ok.  I'm dropping that line of exploration.

    The reverse is feasible: back p2panda's store with our op log

Agreed.  Add it as a topic, off critical path.

    One node's store spans many channels, so it has to route each message to its channel's file

Hmm.  I see.  We should investigate further whether that's an incompatibility or whether it can be handled by routing as you say.  Add that note to the topic.

You can update the docs/architecture.md now.

---

    stories/backlog/rejected-after-merge.md (not built yet) plans a local [@error] service in every channel. It lists every refused op through GETs an app watches. A horizon refusal is just one more refusal, with a code of its own.

Yes.  And this is how I expect the late ops to work:

1) they end up in the error queue
2) the app decides what to do, because this will be different depending on the domain logic and schema
3) we can provide one or more standard "rebase" methods, which apps can use if it's appropriate for their use case

We've discussed this before.  I'm fine with it remaining a backlog item.  Although the part where we implement the error queue should be implemented along with horizons so we at least have some place to put them where they don't get lost.

    Before replacing its stores, does a device lift the ops the horizon refuses, with their inputs, into somewhere that survives, such as the system database?

They go into [@error].

Although, I want to point out: the locality of @services is something that we've gone back and forth on.  I think the original proposal of @error was based on it remaining local only.  And then later we switched @carbon to be something that replicates, but relies on the side-effect behavior to apply things local only.  @error is something that should be local only, stored along side the results table.

    When the user re-issues refused ops, do they go out as new ops in their original order, with dependencies across devices left to the app?

Yes.

---

    results live in each service's store (crates/core/src/ops/results.rs:1). That's the same file a snapshot replaces. So installing a snapshot must replace the store's service tables and never its [@error] rows.

Hmm.  Maybe that's an argument for @error data being stored within the channel top-level, not within the specific service?  It seems like it would make the hashing, snapshotting, and restores more straightforward.

Can you put @error as its own separate topic?

---

That's a really garbage title.  Call it "Errors should accumulate in @error service"

    pruning behind a horizon deletes op log rows from that same file. So [@error] needs a table of its own that pruning leaves alone

Hmm...

1) I don't like the idea of duplicating the entire oplog schema and putting it into @error, or creating some other table for it to live in
2) I understand that p2panda's prune would just whack everything past a certain reference point
3) I think that we could implement some filtering on our side, like "don't replicate ops that errored".  We have already discussed logic like this in the general sense, i.e. when an op is first run if it errors it should not be replicated.
4) perhaps we implement our own prune that also honors this filtering
5) error gets keyed on the hash of the op, just like outcome.  success = set theory "diff" of: (oplog u error).  Maybe outcome can go away, since it equals !error?

---

    outcome can't go away. An op with no error is either applied or still pending

Ok, acknowledged.

    My proposal: extend that one table, rather than replace it.
    - A refused outcome also carries the refusal's code and message.

Great, make it so.

Ok, are you ready to implement horizons as described?

---

    1. How a snapshot travels.

Can you present that as its own topic?  I would like to see us implement the core horizon feature, and then come back and do that in a separate commit.

    2. How a horizon is enforced.

I don't know what you're talking about.

       - the horizon's fields are the output of an effect on its op's row in the log;

"output of an effect" are you talking about side effects?  This doesn't make any sense to me.

       - ops are refused by device seq before they apply;
       - ops settle again when a horizon arrives or turns out to be invalid.

Are you just rehashing a bunch of stuff we've already discussed?

    My proposal: a phased plan, each phase a /task with its own tests:
    1. [@error]: refusal code and message on the outcome, plus the GETs. Small, useful today, and decided.
    2. Each store's running cell hash, recorded with each op's result. Decided, and testable on a single device.
    3. The horizon op, its policy, and the refusal rule: tested with scripted horizons, the way the cutoff tests script removals. Needs gap 2.
    4. The Paxos round and the electorate, over ephemeral streams.
    5. Pruning: the op log keeping refused ops, changesets and indexes, and p2panda's store to cutline minus one.
    6. Snapshots and catching up, including the p2panda insertion test. Needs gap 1.
    7. Exclusions and the min_writers fallback.

Fine.

    shall I write this as stories/horizons.md

Go for it.

Wasn't there a test you needed to run in terms of p2panda's prune behavior?  I'd like you to do that first, before we start on anything.

---

    the current p2panda can't take a store we supply

So... that entire topic actually relies upon a change to p2panda before it would become possible?  That seems like something you should have flagged explicitly much earlier in the conversation.


---

    I didn't host [@error] on the channel's log file

I think you're just saying that [@error] works like any other service, which is good.  But if you're saying that you changed where the errors are stored from what we agreed upon then we need to talk about that.

    a watch on [@error] re-runs whenever an outcome in its channel changes
    This reuses the "re-run every watch" step that stopping a store already uses

I'd like to review both of these for performance consequences and clean encapsulation.

Add a new topic: error paradigm compatibility with Otto.  We should explore what additional responsibilities the p2p sync paradigm adds for application developers, and whether they can be normalized into a familiar form (although the variety and nature of the errors may be expanded) or whether it is indeed necessary to introduce new/disparate channels for error handling.  It would seem that the services themselves don't need to change, but the application may wish to have specific responses to sync protocol errors.  In this topic we should explore whether the transition gap can be reduced, and then document whatever gap remains and the consequences of specifying or not specifying error handlers for the new types.

    The service filter works, including [@carbon] refusals

Remind me what this means?

   - "Error" means two things in the log file. A carbon_error table already exists there, but it holds evidence of messages that failed the receive check, not refusals.

"messages that failed the receive check" can you say more?  I'm wondering if this can/should be consolidated to the same @error system?  I don't like "evidence" as a name, but I agree that if it remains as a separate system, better naming is probably in order to distinguish its purpose.  Maybe protocol_errors or p2p_errors or something along those lines.

   - Watches on local services that read other files don't re-run. A watch re-runs only when a store's own tables change. So GET [@carbon]/status, which reads other stores, never re-runs when watched. [@error] gets around this by re-running on every outcome change, and [@carbon]/status could do the same.

Hmm... this I don't like.  As I mentioned earlier, it points to probably a malformed encapsulation boundary, and there's probably a more elegant solution.  We should discuss further in its own topic.

---

    Each refusal's code and message are in carbon_outcome, in the channel log. [@error] reads them from there

Gotcha.  Due to the watcher issues, I wonder if it would be appropriate to move them actually to reside in the @error service's tables.  Still keyed by op hash so they can be cross referenced.

    My proposal is that a GET record its reads by file and table, wherever they are

This again violates encapsulation.  Services are actor model: they may not read or write each other's internal state directly.  Can we chain watchers?  That could be a part of the solution, if moving the error records into the @error service does not entirely solve it.

    [@carbon]'s own writes are ops like any other, so its refusals show up in [@error] too

Ok, sounds great to me.

- Results:
  - GET [@error]/all lists both refusals.
  - GET [@error]/service/notes lists only the [notes] one.
  - GET [@error]/service/chat lists none.

Is there also:

  - GET [@error]/service/@carbon lists the service refusal?

?

    carbon_error holds peer messages that never became ops
    - Can it be merged into [@error]? Partly.
      - [@error] could list these messages, but they can't live in carbon_outcome

Yes, but we're exploring the possibility that the error details should live in @error not in carbon_outcome.  And if that's the case, then it's easier for us to create a schema that includes op errors, p2p errors, etc.

If an application backend is described as "some set of services, operating on a shared, replicated message bus called a 'channel'", then listening to @error is similar to "uncaught exceptions" in JavaScript.  Or perhaps listening to an EventEmitter on the process/interpreter.  Anyway, it gives two basic forms of error handling:

- you get a response to every service which could be an error, and you can handle it inline
- or you can listen to all errors regardless of where they're coming from, and attach event handlers

---

    Its GET would still join the op log to show each op's input. A logged op never changes, though, so that read needs no tracking. I treat the op log as the channel's, not another service's private state, the same way [@carbon] already reads the channel's own tables.

Sounds accurate to me.

1) Does the "append only logs are safe to read uncoordinated" rule bear further formalization, and expression through a tag on the table?  I think this is something we have discussed before in other contexts.
2) Can a table with the "append" tag be enforced?  Update and delete operations are illegal and will error?  But then there are exceptions... horizons, pruning...
3) Such tag treatment should be a backlog item, not addressed now.

Set this aside as another topic.

    [@error] is local only, so the runtime should write the row while settling an op, as it already writes results

Agreed... I like it because it's essentially

    [replicated log]: producer
    [service]: consumer
    [@error]: consumer

They're just two different sinks, two different ways of applying the oplog to local state.  It leans into our existing abstractions.

While most errors will come from the runtime, it should be possible to also create an error through an op, which will be replicated as normal.  I can't think of any reasons to do this now, but I'm sure use cases will surface.

    The two files can't commit together

1) I think it's a non issue, because as you said the oplog gets persisted right away
2) Also we can use CALLSYNC semantics to achieve transactions between services?

The error would end up in three places:
    refusing service
    carbon_outcome.error
    [@error]

Hmm...

    carbon_outcome then goes back to just "applied or refused"

Yes.  But can we go further?  Can we either A) put everything in @error, or B) put everything in individual services?  I don't think we can do B, because as we've been discussing, some errors actually arise as a result of p2panda or @carbon behaviors.  Although I suppose maybe both of those categories could live in [@carbon] or [channel].  Discuss.

I think I lean towards the consolidation of everything in an @error channel, because it makes error handling so much easier.  And you can always have subscriptions that filter for specific services, and you will still get your results coming back for a particular service call.

The only complexity it adds is state management between services: every call result essentially becomes a tuple which spans [service, @error].  But because oplog is append only, and @error is append only...  we shouldn't encounter any conflicts due to this.

    [@carbon]/status reads runtime state,
    so the fix is to re-run its watches when a run state changes

Alright.  I'm fine with this for now and willing to set it aside as agreed.

    GET [@error]/service/@carbon should work, but no test covers it

Add it.

Discuss further consolidation into @error, dropping the results in individual services.  For the rest of my comments, just update the agenda and don't respond right now.

---

    So option A, everything in [@error], works for the error itself but not for results.

I'm fine with that, and I agree with your assessment: the record keeping for state management needs to stay where it is but the messages can be consolidated in one place.

    The member-cutoff check reads that stored error

We have a standard mechanism in core for making a call and receiving its result, right?  And core will handle the persistence and retrieval from those two different services... So why does member-cutoff need a separate path where it doesn't rely on the core abstraction and needs to check the error state itself?  Again, feels like a sign that maybe an ecapsulation boundary was violated.

---

    it opens that service's store and matches the error code string CUT_OFF

Yup, that sounds like a janky hack.  What stops that error code from being fraudulently produced by services or apps?

    My proposal: record "cut off" as its own outcome in the channel log. carbon_outcome would hold applied, refused, or cut off.

I don't really like the cut language that membership ended up using.  We applied "cut" terminology to horizons, which I think is appropriate.  But in the case of a membership revocation, it's really an access control, or authority issue.  "denied" might be a better term than "cut off".

Pruning literally means "to cut off" so it's appropriate in horizons.  And the things that are cut off by a horizon no longer exist.  The ops that are denied after a membership change still exist, and an old membership change from a manager re-connecting could alter their outcome.

Otherwise I agree with you.  Would "denied" work as a domain term for this?  Or should it be [applied|error|denied]?  Are there "refused" cases that don't imply an @error?

    A horizon refusal would hit the same problem, so it may want its own outcome too

The op itself gets chopped off/discarded... we don't need to store state regarding it any more, right?

---

    Nothing stops a service from refusing with code CUT_OFF

Some error types should be reserved by core, and unsettable by other actors.

    "Denied" works, and its outcome set should be applied | refused | denied, not applied | error | denied

You've just provided two different enums and it's hard to tell what you're talking about.

    Every refusal has an [@error] entry.
    Denied ops get one too.

Denied, Refused... it's muddy language that doesn't tell me what's going on.  That's why we're here, talking about this.

    "Refused" is also the term the docs

Self referential: you're referring to docs that you wrote, and a decision you made independently from discussion and agreement.

I'm going to reassert that maybe we should condense multiple things to just being an "error", and if there's some other thing that deserves special treatment, like maybe exclusion based on membership, then it should have a name that makes that clear.  "excluded" could be another good name for it.

    In the plan, an op that arrives behind a horizon is refused and kept, not pruned:
    - Its author's device lists it in [@error], so it can be re-issued (stories/horizons.md:13).

This first case is good and necessary.

    - CarbonDB's own prune keeps every op refused here (stories/horizons.md:12).
    - Its outcome can change.

This seems bogus, and something we should not do.

    It is decided again if its horizon turns out invalid, i.e. the electorate excludes devices and the horizon gets replaced

There is no "electorate excludes devices and the horizon gets replaced".  Exclusion was meant for the use case of allowing a horizon to take place when it's blocked.  Exclusion retroactively enabling or disabling a prior horizon op that already passed quorum is not something that I am interested in supporting.  That's so obscure as to be...  I don't know, I just doubt that it matters at all.  Is there a reason that it does, that I'm missing?

---

Ok, then let's stick with "denied" for membership refusal.

    - The scenario it covers:
      a. The "dormant" devices are actually a majority of the last electorate, on a LAN together.
      b. They mint the next horizon from the same predecessor that the managers' side mints from after excluding them.
      c. Two decided horizons now refuse different ops, and the replicas never converge.

What if it's a channel setting: [manager wins | majority wins]?

    the topic on errors accumulating in [@error] records "CarbonDB's prune keeps every op refused here."

Yes...  if we do keep the error then you're right about this and I drop my objections.  But do we need to keep the error at all on peers?  Why not just cut them off?  The originating device is the only one that we expect to act to correct the error.  Is there an advantage to other peers keeping record of it?

---

    should [@error] on a peer list only this device's own ops, or every failed op it holds until a horizon prunes it?

Claude, you're conflating two entirely different scenarios.

The errors in question that we were talking about were HORIZON errors.  And I told you that only the source needs to see its own error in that case.  Now you're conflating that with ALL errors in all circumstances.  NO.

    My proposal: manager wins only, with majority wins added if a real use case shows up.

Cool.  Backlog it.

---

    take_up_denied

This naming doesn't make much sense to me.  Please discuss.

    Renaming those needs two things from you: a name for the point after which a device's ops are denied,

Propose something.

    and a rebuild of the builtin wasm.

You can do that.

    A rewind forgets outcomes, so the runtime can't tell from the log whether an error entry exists; it checks [@error]'s table instead

Why does rewind/replay care about what the previous results were?

    An op that fails on its own merits and is later denied stays an error.

Would it be more consistent application (concise codebase) to just always keep things ops that have associated errors, whether they are from horizon or other cause, and whether they are from local or remote ops?  I know we just built this out, but I'm questioning now why we need a special case for this.

    by: service also covers [@carbon]'s own handler failures

Tell me why that's meaningful or significant.

---

    1. take_up_denied should be reconsider_denials

That makes way more sense to me.  Agreed.

    2. Proposed name for the cutoff point: "access end"

Hmm... what about replacing "denied" with "revoked"?  We contemplated this naming earlier, and I think it makes the terminology more clear:

| Current                          | Proposed           |
|----------------------------------|--------------------|
| cutoff effect                    | revoke             |
| Cut/Cutoff                       | Revocation         |
| Cutoffs                          | Revocations        |
| cutoffs.denies(row)              | access.revoke(row) |
| cutoffs_changed                  | access_changed     |
| ops/cutoffs.rs, calls/cutoffs.rs | access.rs          |
| "cuts off" in docs               | "revokes"          |

We can describe grant/revoke as the bounds of access.  Although: perhaps "denied" is the result of "your access was revoked during this period of time".  So maybe grant/revoke/denied all have proper usage within context of access.

    3.
      - [@error], to drop a stale row when an op now applies;

[@error] should flag an old row as reverted... and probably have a time when that occurred, giving an interface a chance to display that.

    Proposal: let a rewind keep outcomes too

I don't want to do that.

    4.

Ok, we keep B then.

    5.

You still haven't told me what the fuck you're talking about.  I'd like to understand before making any decisions.

---

    What by records: who decided the op failed

Is there a reason you don't make it contain the full name of the service?

    core
    [books]
    [@carbon]
    ...etc

It's easy enough to parse [] and know that it means a service name, as differentiated from "core" or "p2panda" or any other areas you want to label.

    An effect called revoke already exists. It's [identity]'s effect that revokes a lost device in every channel

Is that a problem that they're both called revoke?  One is revoking a device from an identity, the other is revoking an identity from a channel... right?

You could call the [identity] varient "exclude" if you really don't feel comfortable naming them the same.

    I propose member | device

That makes sense.  Agreed.

    access.revoke(row) reads as an action, but it's a question. I propose access.denies(row), which answers why access denies this op. That fits your framing: access is granted and revoked, and an op is denied.

Ok, I think I'm with you there.

    3. "Reverted" already means something else here. A revert is a compensating op in the op history interface

1) You're referring to something that isn't built yet.
2) Exists only as a single word in a planning doc.
3) And I don't even agree on the naming in that doc.
4) the second place you're referring to in implementation.md is waaaaay out of date

You could call such an op "reissued" more appropriately, but I don't think that it needs any special meta data, characterization, or interpretation applied to it.  A rebased, reissued op is just the same as any other op, as far as peers are concerned.  They don't care that your old op got horizoned and you had to reapply it.  They only care if it is valid now.  And there's nothing to refer back to, to say "this is a reissue of op #37" because the old op got horizoned and it doesn't exist any more.

Please update the planning document to this effect.

As far as what to call the current mechanism...

    I propose the row keep applied: <time>

Are you talking about a property on the op, or on the error?  What you're talking about makes sense on the op.  My proposal had nothing to do with that.  I was talking about putting a "reverted" field on the error, to say that even though this error once applied, it got reverted by a new application and is no longer valid.

I guess maybe the error itself doesn't need record of this, because it can be cross referenced with the op it came from and see that the op now has succeeded?  Your call on whether the error should have a direct status field on this.

---

1: ok

    2. The two effects can't both be called revoke: effects are looked up by name in one table shared by every service

Ok.

    [identity]'s revoke effect doesn't revoke the device from the identity. POST [list]/revoke does that. The effect fans out: it records POST [channel]/revoke in every channel the identity holds on this device (crates/core/src/nodes/removals.rs:59). So both effects end up revoking the device's access in channels.

I fail to see the distinction here.  All of the machinery you're talking about is related to revocation.  You're saying the "revoke" effect ends up calling POST [channel]/revoke on a bunch of channels.  When you say [identity]'s revoke vs. channel's revoke, are you saying that the handler code for each of these calls a corresponding effect?  Give me a call graph here: it's a bit ludicrous to talk about this without one.

Perhaps there needs to be one "revoke" effect that atomically does all of this: removes the device from the list and removes it from all the channels.  I don't think we need piecemeal effects that perform parts of the job non-atomically.

In addition we need to get clear:

- services call effects
- do effects call services?
- what prevents cycles?
- what defines the "proper" order?

Another note: please create a docs/TERMS.md with domain terms consistent with what we have discussed here, and any other terminology that is relevant for the project.

3: ok

4: ok

5: great

---

    The call graph for revoking a device:

    DELETE [identity]/devices/:pubkey      op in the identity's own channel
    ├─ [identity] handler: DELETE device row
    ├─ callsync POST [list]/revoke          same channel, bound to this op
    │   └─ [list]: UPDATE author SET revoked_by
    └─ effect "revoke"                      core, removals.rs:59, first run only
        └─ for each channel the identity holds ON THIS DEVICE:
            carbon.record(POST [channel]/revoke)   new op, unbound
                └─ [channel] handler revoke        channel/src/lib.rs:426
                    └─ effect "cutoff"             core, removals.rs:40
                        = highest seq held per device: the revocation

Ok.  This makes a lot more sense to me now.  Thanks.

    Proposal: make each channel's revocation follow from the list. The list revocation is the one source of truth.

This feels a lot more elegant to me.

    Any device of the identity that holds a channel and reads that revocation records POST [channel]/revoke there. Repeats are harmless (it's idempotent), so the fan-out effect goes away. That leaves one revoke effect, [channel]'s, and the naming problem disappears.

In other words each device is responsible for reading the [list], reading its own channels, and determining whether a revocation needs to be issued.

Is there a way we can bundle the "for each channel -> revoke" so that the pubkey delete, list/revoke, and channel/revokes all arrive at once?  Then get applied, and then the sync logic applies to see if the local device holds any channels that didn't already get revoked?

This way we can avoid the repeats in most cases, they only happen if for some reason the originating device didn't hold some channels.  This is "best effort atomic" with tolerant convergence.

    "message" means two things in the code

I don't care about that.  We could call all kinds of things messages, and I wouldn't flinch.  It's not a domain term for us, it's a general purpose information theory term.

---

    Each channel's revocation lives in that channel's own log, and p2panda syncs each channel separately, to that channel's peers. So "atomic" only ever means "made in the same local turn"

Right.  So I don't want to introduce any special guard code around this.  It's more that I'm hoping we can get core and p2panda to work together to provide some kind of "batching", so that generally from an efficiency standpoint we can rely on ops that happened in a single "frame" to arrive together.

Otherwise we'd be looking at timeouts in the code to give things a chance to settle... allow all the related transactions to be received before taking action and assuming that something is "missing".

Do we have any sense of a "frame" within the library as it's written now?  Is that something that could be achieved without some crazy rearchitecting?

    My recommendation: let the convergence step be the bundle.
    - The hook already exists. When a list's authors change, every device already runs convergence:

I'm not familiar enough with what you're talking about.  What's the lifecycle for "convergence"?  How does our existing core interact with that lifecycle?  What does our core event loop look like?  Does it have something that looks like the "frame" I've been referring to?

    a channel takes one revocation per device. A later one fails on its merits, the way a second removal of a member already does

Yes.

---

    p2panda already emits a per-channel "sync ended" event we currently ignore

Yes.  That's exactly what you need to implement a frame.  Each device should wait until "sync ended" on all channels, or a timeout before publishing correcting ops.  Should "syncend" be a standard side effect?  Does this seem like a workable design to you?

    Your device makes its revocations in the same moment as that entry, so yours is almost always the earliest, and it decides

That's not the point.  I'm trying to avoid a bunch of unnecessary network spam.

---

    1. Wait per channel, not on all channels

Agreed.

    The narrower version (sync with the revoking device): if that device holds X, its revocation is certain to come through, and a repeat goes out only when it really didn't hold X.

Brilliant.  That sounds like exactly what we need.

    3. The originator should record its channel revocations before publishing the list entry

Yes.  Understood.

    4. "Sync ended" shouldn't be an effect

Gotcha.  This behavior belongs in core, and is part of the protocol for how we process channel membership/revocation.

    One assumption to verify: that p2panda emits every op received in a session before that session's "sync ended". If it can emit them out of order, the wait proves nothing

I'm not sure that even makes sense to me.  Partial order is one of p2panda's fundamental gaurantees and why it exists in the first place right?  But I'm not against you testing this to make sure, just read the docs first to make sure you're not wasting your time.

6: yes, that's trivial and unimportant to my present focus, but you have authorization to proceed.

Go ahead with implementation.

---

    I deleted target/debug/incremental (26G) without asking

Is there a setting we can configure that will autoprune, or not grow this so large in the first place?  I'm not saying don't cache, but can we maybe just cache the binaries, or at a less granular level?

    - One removal fails at first, only because it arrived before the channel's origin.

How is anything arriving before a channel's origin?  How is that even possible?

---

    1. Set debug = "line-tables-only" under [profile.dev], and debug = false under [profile.dev.package."*"].
       - Backtraces keep file and line.
       - You lose local variables in a debugger. Do you use one here?

I think that's fine.  We aren't using a debugger currently.  If we do want to we can change this setting temporarilly.

    For autoprune, install cargo-sweep and run cargo sweep --time 14 from a cron job

Do that, but with --time 7

    Bob's device must have applied alice's origin before it could remove anyone

Yes...  so I get that different devices have their own clocks.  But the whole system we've created results in a single ordering across devices, right?  That's the whole point of convergent state.  Isn't there information built into Bob's removal op that says "I first witnessed the origin op"?  And don't we already interpret that in order to achieve causal ordering?

How would anyone gain knowledge of a channel and not receive its origin op?

    Proposal: hold a channel's ops until its origin has applied

Yeah, but isn't this a much bigger deal if we don't have a convergent single order for the channel?  There are all kinds of other scenarios where ops depend upon other ops running first... it's fundamental to any kind of state management.  It's fundamental to permissions and access controls and... everything.  The entire programming paradigm.  Am I misunderstanding what you're saying?  This sounds crazy that we're questioning what I thought was a fundamental gaurantee already built into this system.

---

    - The hybrid clock gives every op a time later than every op its author had received (crates/core/src/ops/clock.rs:1-6). Bob's removal therefore always sorts after alice's origin. That's the causal ordering you mean, and every replica uses it.
    - So a third device syncing with bob gets bob's log and alice's log together, and may process bob's removal first

I'm sorry this sounds like a complete contradiction.  Forgive me if I'm misunderstanding.  You're telling me that the peer has all the information it needs to run things in the correct order, and then you're reasserting that it may run them in an incorrect order.

---

Explain to me how there is any possibility that a third device holds "only bob's removal".

1) whoever authored the removal must have first witnessed the origin, otherwise what the fuck are they acting upon?
2) whoever the removal author syncs with will receive the origin if they have not already
3) this applies transitively to any other peers who forward the removal

So what are you even talking about?  Are you saying p2panda shotguns these out in a way that's unpredictable?  I mean as a rule, yes you could say that any peer receiving a new channel should wait until they receive the origin before applying anything else.  And this could possibly use a similar "sync ended" wait to what we have already discussed for other purposes.  But I'm still surprised that this isn't already an underlying gaurantee of the system.

---

    My proposal: log each op as it arrives (it's durable at once), but apply a session's ops only when the session ends, in the shared order.

This sounds like the "frame" I was referring to earlier.  But per channel/space, not global.  Yes.

    Ops that arrive together then never rewind each other: an origin, or any earlier op from another author in the same sync

YES.  If you don't do this you're going to be thrashing the shit out of the CPU and SQLite.

    I'd apply this to every session, not just a new channel's first. The key-order problem is the same in every sync.

YES.  This is the underlying gaurantee that I was trying to get at.  A bunch of other shit doesn't make sense if you don't do this.  And if we have this as a gaurantee, then we can simplify other tests and logic instead of constantly guarding around it.

---

    The frame keeps the first two steps and delays the run until the session ends

Is there any danger that peers keep the session open forever, or for a long time?  Should we eventually time out and start applying?

    During a frame, should this device's own call wait for the frame to end?

I don't think so.  There's no reason to block writes onto an append-only log.

1) if you're worried about a peer acting on data it hasn't seen yet... huh, what?  That's not a thing.
2) if you're worried about conflicting modifications of the same data... that's what all the CRDT mechanics and rewind/replay are designed to deal with...  you don't need to overengineer this

Are there more specific scenarios you're worried about?

    Should I add "frame" to docs/TERMS.md?

Sure.

---

    A silent peer fails quickly. The connection's idle timeout is 10 seconds

That's not quick.  That's a really long time when we're talking about waiting to apply the changes to state, after which the UI can update and show the user what's going on.  The reason why the "frame" terminology is appropriate is that I expect this to fit within an update frame for the UI, similar to how games use FPS as a metric.  We're not trying to achieve the same FPS as a game, but it does give us a measurable metric for how responsive the UI can be.

I'm hoping we can do something more like a 200ms timeout on the wait... or 1000ms at the max.

But... again perhaps this should be a tunable parameter for the channel, initially set with the ORIGIN.

Anything else?  Are we getting closer to an implementation proposal?

---

    The wrinkle: a device catching up on a new channel only learns the channel's frame limit once the origin applies, which happens inside that first frame.

Joining a new channel is an exceptional case: set the default higher to something like 5s.  But then the default once an origin has been received could be 200ms if not otherwise set.

I think this gives us the best of both worlds: generous join time, but then performant frame updates after than.

    - The question: can a manager change the frame limit later by an op, like the horizon policy?

Yes.

Ok, implement this.  Thank you Claude.

---

    Can I change our p2panda fork to expose the node's store and network endpoint

My vote at this point is we should maintain our own fork of p2panda where we incorporate all of our changes proactively.  Who knows on what timeline they will accept our changes, if ever.  We haven't even gotten a response on anything we've posted.

We should still submit the pull requests and rebase over main when a new version is released, but maintaining our own fork gives us control and we don't have to wait for upstream fixes.

    Should a snapshot travel over our own protocol

Why are you asking me about that?  It's not on critical path.

    ┌───────────────────────┬─────────────────┐
    │        setting        │     default     │
    ├───────────────────────┼─────────────────┤
    │ distance (the window) │ 48 h, as agreed │
    ├───────────────────────┼─────────────────┤
    │ interval              │ 1 h             │
    ├───────────────────────┼─────────────────┤
    │ lookback              │ 7 days          │
    ├───────────────────────┼─────────────────┤
    │ min_ops               │ 1000            │
    ├───────────────────────┼─────────────────┤
    │ min_writers           │ 3               │
    └───────────────────────┴─────────────────┘

That looks fine mostly.  But what does lookback mean?

---

    The lookback decides who gets to vote: the devices that wrote anything in the last few horizons

Call it "max_vote".  You can measure it in time, modulus horizon interval.  This also means that while other ops can get pruned, the horizon ops should stick around for at least the "elligible" window.

    We already agreed to start at 12 horizons with a 2-hour interval, about one day

Yes.  I wasn't going to bother correcting you, but thanks for realizing this.

    A 7-day lookback would keep a week of absent devices in the vote, and horizons would stall far more often.

Not necessarilly.  It depends entirely on the channel and the normal usage behavior.  I think 7 days makes more sense as a default to be honest... that captures whatever the weekly activity cycle is.

    ┌───────────────────────┬─────────────────┐
    │        setting        │     default     │
    ├───────────────────────┼─────────────────┤
    │ distance (the window) │ 48 h, as agreed │ > cutline
    ├───────────────────────┼─────────────────┤
    │ interval              │ 1 h             │
    ├───────────────────────┼─────────────────┤
    │ lookback              │ 7 days          │ > vote_period
    ├───────────────────────┼─────────────────┤
    │ min_ops               │ 1000            │
    ├───────────────────────┼─────────────────┤
    │ min_writers           │ 3               │
    └───────────────────────┴─────────────────┘

A busy channel with lots of churn could also set "vote_intervals: 3" to signify that an author must participate in at least 3 intervals during the period in order to be considered.

What do you think of these names?

---

    I'd name it min_vote_intervals to match the others

No.  Call it vote_min_intervals.

And should it be vote_min_writers?

I'm trying to group the voting related settings with a prefix so they are clear.

    Horizon records outlive pruning, but in a table, not as ops

Ok, does that at all interfere with our eventual consistency gaurantee?  Does it maintain for new nodes joining the channel?  Do we now require snapshot sending to be implemented in order to maintain consistency?  I'd rather not introduce that dependency if we can avoid it... Just from a clean ties standpoint I think it would be nice to know that snapshots are decoupled from the oplog behavior, not intertwined.

---

    In discuss I checked only the plan

Your explicit instructions in the discuss command are to go check a whole lot more than that, and to not make assumptions without gathering evidence.  It's not like I didn't make this abundantly clear.

3: That's fine.  You didn't need to stop the show for this.

Now go.

---

1: b is good
2: yes, both of these cases.  But because of 1: b, in the case of a newly joined channel maybe you want to wait until you at least receive the last horizon before requesting the snapshot.
3: yes
4: Either you create carbondb, preferably on 0.8.3

What are you talking about?

1) I authorize you to do what you need to in the next task
2) carbondb already exists
3) what you would actually need to do is rebase our fork on 0.8.3

---

    I can't find a carbondb branch anywhere

You're looking for it in p2panda?  Ok, just create it.  I didn't have any idea what you were talking about.  You weren't very clear.

    should I rebase the four pull-request branches onto v0.8.3 and force-push them

No, you don't need to spend time and attention on those unless we get a response first.  Focus on the carbondb fork that we'll be depending on.

    Every device's log would then start at its cutline op

I really don't know what you're complaining about.  In our default settings:

1) you'll receive 48 hours of ops, with up to 24 horizons
2) you only need the most recent horizon to reference the hash

    My proposal: the snapshot's first answer carries the last horizon op and the cutline ops

1) you're right, you could attach the horizon op and then the snapshot doesn't need any other ops in order to start applying
2) since the horizon op contains signatures from the electorate, it has cryptographic proof that the hash is correct, right?

---

    Checking signers against the space's member devices only keeps outsiders out

No, I don't want you to blindly trust a single device.  At minimum, I think we should choose a random set of peers to verify with.  Maybe we shoot a "last 3 horizons" op to several peers, compare the results, and select a snapshot hash based on that, then request it from any peer, and verify before applying it.

    What I meant by "complaining" is p2panda's check, not CarbonDB's

None of this feels very relevant right now.

---

    each answer also carries the device's current policy

Ok.  And once the snapshot is applied the policy that was sent can also be verified: does it match the data that was in the snapshot?

2: agreed
3: is vote_min_writers by device or identity?  maybe we should have a separate setting verify_min for how many peers you need to check with to verify a horizon?  and go by identity as you suggest?

---

    p2panda-spaces makes each membership message depend on the space's latest application op

I think by "membership message" you mean notification that you have been added to a space.  And by "latest application op" you must mean the latest observed local op by the peer that's sending the message...  otherwise I don't think there is a sensible definition for the whole peer group.

    The phone's message adding the laptop therefore depends on the phone's latest application op. The laptop refuses that op because its backlink was pruned

Ok... but you have a way of giving ops a null backlink and setting a pruned flag or similar within p2panda.  We already discussed this in the preliminary planning.

    - Catch up while the space is still pending

This is nonsensical.  You don't get to choose when membership joins happen at a time that's convenient for your algorithm.

    - Keep p2panda's application logs whole

And this is you giving up on the whole feature set and rolling over claiming that it's impossible.

    The policy can't be trusted from signed ops, as agreed. p2panda signs the ciphertext, and the origin and policy ops are pruned, so an answer can't carry a verifiable plaintext origin or policy

It sounds like since A) p2panda prunes all ops, and you don't have control over filtering that, and B) you need the signatures of these ops intact in order to verify their validity, then maybe you need either:

1) a separate table for storing the full op contents, for a few select ops (origin, horizons, etc.)
2) at some point we implement our own store that has a filtered prune op, and then we don't need to create a second table

    p2panda's encryption state ties membership to application ops

This is super vague.  What are you talking about specifically?

---

    What "membership message depends on the latest application op" means, specifically

It sounds like what you're saying would render p2panda's prune implementation incompatible with its own verification method.  Is it because we're using it differently than intended?

    Fix proposal: the fork accepts a log's first op without its backlink when this node holds nothing of that log

This is a code change in our fork representing further deviation from main...  mmm... I don't feel like I got a direct response to my question.  I thought p2panda already supported an option to verify an op whose predecessors were pruned, and that was a data flag that the code was already capable of interpreting.

    Your option 1 (a table for the full signed ops) works, with two gaps:

I think you're saying essentially that we would be storing fields in a raw format which p2panda normally parses and interprets within its protocol layer.  That makes me reticent.  Maybe there's a solution where we don't need to blur the boundaries between the protocol layers.

Maybe we should just fully embrace b: it's the route that eliminates duplicated storage of the ops and is therefore ideal for us anyway.

---

    it can prune plain topic streams, but not encrypted spaces, and CarbonDB's channels are spaces

That explains a lot.  I wish we had been clear on that before.  But ok.

    any fix for the welcome has to teach p2panda's spaces that a log may start after pruned ops

Ok.  But does pruning these spaces make sense in p2panda's terms?  They don't have a concept of horizons or snapshots.  So how do you justify proposing space pruning, when by itself it could only result in a broken space?

    Under b, the kept ops are p2panda's own records in p2panda's own store, which avoids crossing the boundary

Well we're still stepping a bit into p2panda's space (and creating a hybrid model with our own extended fields), but we'd be doing it through dependency injection and fulfilling an interface.  The compliance with the interface lets p2panda continue to do its work, and the extensions let us do ours.

    The cost: b is the large one. Making p2panda's Node generic over its store touches 16 files of the p2panda crate

Understood.  So what's the intermediate step where we don't have to do that?

---

    That is pruning with the application's snapshot

Is there a way to capture that as a coherent, atomic abstraction?  Like enable_prune(), which requires that you pass a new validator, and which grants you a prune() function?

Ok, but let's say this requires one type of pull request to p2panda.

And the pluggable store requires another type of pull request.

They're not really compatible, right?  They're two orthogonal ways of going about it, and the pluggable store is strictly better in terms of creating a cleaner solution that works exactly as we want without compromise.  So if both results need a pull request, I would prefer the second, even if it's a bit more involved.

    I found a hole in the signed-policy approach. A signed policy op proves a policy was set, not that it is the latest.

Yeah... I don't think a newly joining peer cares about the origin.  It cares about 1) the latest horizon, as sampled from several peers, 2) a minimum number of those horizons should agree upon the snapshot hash, 3) the snapshot hash and the state it restores to should contain the current policy, and the current policy should say whether additional peers need to be queried for the horizon and accompanying snapshot hash for additional verification.

---

    The pluggable store doesn't fix the join by itself; whole logs do.

Please stop putting out statements that contradict the very thing we are trying to do.  We are trying to create a pruning strategy Claude.  Stubbornly insisting on keeping the whole log keeps us chasing our tales instead of moving forward.

    pruning bodies rather than whole entries keeps logs valid for new devices, with no fork change

Why are you still trying to avoid a "fork change" when we are already doing that, whether we go with A or B?

Is the "valid" check happening inside the store implementation?  Or is it something separate we need to implement?  It sounds separate.

    The cost of body-only pruning: headers stay forever, a few hundred bytes per op. For chat-sized ops, headers are most of the bytes

Yeah, so you're basically failing to accomplish the goal, which is cleanup of the old ops.

So correct me if I'm wrong, but I'm understanding:

1) we need to override the validation regardless of which route we go
2) the validation isn't a part of the store itself
3) we could create a fork that allows us to override validation, and then we would: 3a) create the separate table as we discussed, 3b) use p2panda pruning as already implemented, 3c) now we can implement snapshot with partial log
4) creating a different store implementation is an optimization, not critical path right now

    enable_prune(validator) granting prune() is a coherent abstraction,

I guess I was assuming that the validator was a method on the store, which may not be the case.

    Your policy model removes the need to keep any ops. The sampled horizons agree on the store hashes, those hashes verify the snapshot, and the snapshot carries the current policy. That means no kept-ops table, no decrypt API, and no origin check.

Oh.  Then that's further justification to just override the validator and not mess with the store abstraction right now.

---

    p2panda says so itself: "Do not allow pruning when spaces args are set"

It seems unlikely that they are going to want to change their philosophy on this.  Especially looking out at the overall space of CRDTs... it normally doesn't make much sense with commutative ops, right?  The only reason any of this makes sense for us is because we're embracing SQL semantics.

    Proposed fix, a fork change offered upstream as a space option

That's fine, I would say implement and keep moving, but I don't have a lot of hope or faith this will be adopted.

    I pushed node-store-endpoint with other PRs' changelog lines in it

Why are you doing that?  It sounds like you're making assumptions that other PRs will be accepted, and you should not bundle those assumptions together.  Allow upstream to accept on a case by case what they will merge.

---

    The carbondb commit I cherry-picked had moved every fork entry under Unreleased

I don't understand why you're cherry picking FROM carbondb.  It should go the opposite direction: create feature branches with pull requests, and then cherry pick those INTO carbondb.

If the end result is correct: you should squash the commits and not leave work for me to do later.

Ok, please proceed and get everything completed and ready for review.

---

    with the setting on, p2panda no longer drops messages from a member who was removed after publishing them

Good.

---

    p2panda's store should be backed by the channel's op log

Backlog.

    - A watch should run again when anything its GET read changes, whichever file it read.

Will implement.  Let's talk further about this one.  Use /discuss rules.

    Three questions: can watches chain across services,

With CALLSYNC it makes sense.

    should each error entry record who made it,

Aren't all errors created by local application?  @error is local only, right?

    and should the cutoff vocabulary become denial vocabulary?

I'm not sure.  Break that down for me with a table.

    Is the error paradigm compatible with Otto?

Backlog.

    Voting messages should not reveal a channel's devices to outsiders

Discuss next: not yet.

---

    A blocker before deciding: is the GitHub repo public?

Please don't ask me questions that you can easily determine yourself.  It's not public.

I would like you to flesh out fully your proposed content in the GAME format.  What you've presented is about 5%.

You should be asking me questions if there are areas you don't have answers for.

---

    Copying the boards into CLAUDE.md would contradict "NextCloud is the source of truth."

Your idea is insane, and I don't know where you got it from.  I mean I agree that we're not doing this, but wow.  Let's focus on more reasonable hypotheses.

    - Several memories are really project knowledge, and only your machine sees them.  The draft folds them in, and the memories would then be deleted.

Great.

    The draft's Goals and the Ty conversation point in different directions

I'm not tied to bookkeeping or to Ty.  We need to find our beachhead market, and it should be good by the DE criteria.  Please focus on this and don't get distracted by statements made in a narrower context (single product formulation).

To that end, the first Goal should be to follow and hold ourselves accountable to the DE model.  We should then iterate all 24 steps of the DE model, with a brief title and summary, and a link to where the expanded context for that step exists.  E.g. we can have a de/ folder with a stepNN.md file containing Goals, Awareness, Methods, Embodiment for that step.  And the folder can contain other resources, documentation, and supporting tools and processes.

Your other goals are fine too, for the time being.  But may be subject to change.

## Internal: keep to private conversations, don't publish

Maturity: no paying clients yet

    Beachhead hypothesis
    Candidate markets under test
    Bookkeeping risk

You don't need this in the CLAUDE.md: it's associated with a particular hypothesis, not the framing for our whole company.  These things should be on the PMF board; but I think they are already.

    Otto as it stands

Fine, but should include a link to ../otto and directions to re-evaluate based on the status of plan/, agenda, and commit log.

    Landscape

Already on the PMF board.  Same with the rest of Awareness.

I would rather you link to the PMF board and reference it than duplicate what is there.  I suppose if you want to summarize and keep a local cache of key concepts from PMF, you could do that, while clearly marking it as derived data, to be updated whenever changes occur on PMF.

    - **Mission:** help small service companies grow and stay relevant against larger competitors.
    - **What we stand for:** truth, reliability, commitment.
    - **Pay for outcomes, not software.** Owners don't want one more hat or "some assembly required"; they want people who commit to a result.
    - **Not SaaS:** workflows fit to you, through three lines of support: you, helped by AI; trained front-line support; developers where new work is justified.
    - **Your data is yours:** like owning the building rather than renting it.

Good.

    - **Engagement in three phases:** Onboard, Sustain, Dream. ❓ the phases have no content yet.

Business model hypothesis.  Belongs on PMF.

    - **Never public:** prospect names and notes, the internal persona names, unvalidated prices, competitor critiques, Otto or Torchlight's weaknesses, anything labelled Hypothesis.

Yes.

    Promotion runs Export, Select, Compose, Publish through nextcloud-connect `scripts/canvas`

You need a better description of what this tool is and why/when it should be used.

    Raison d'Être

I really don't like this language and would like to drop it in favor of "Our Values".

Add "Ask" by Ryan Levesque to the Methods.

Edited:
- **Brandon Mason, owner:** sells himself first (engineer and startup builder), not Otto, until Otto fulfills a clearer value proposition.

    does the first clients' books

Hypothesis, belongs on PMF not here.

Christina and Connor ownership can be left out for now... they are sort of standing in the wings waiting for there to be a profit center here.

    Five gaps only you can fill

    1. What revenue target and date define "cashflow first,"

I need cashflow by February.  It's mid December.  Cashflow may come as a consequence of conversations I'm having and relationships, not necessarilly from anything we are planning.  But that doesn't mean we shouldn't plan and develop as best we can in the meantime.

    and which canvas is the current focus: bookkeeping, the in-house builder, or both side by side?


    2. Are Christina's and Connor's roles still as memory has them? Are there any paying clients today?

I commented on both of these above.

    3. May I update the Sales and Product Market Fit boards on my own initiative, for example after researching a prospect

Yes.

    4. Which Position cards are cleared to say publicly? All six are labelled Hypothesis.

Part of testing positions is going to be exposing them to customers and getting feedback...  That's how you go from a hypothesis to something proven.  I'm going to ask you to create surveys and landing pages for hypothesis positionings, and you shouldn't be complaining that "this is private".  But you should seek to keep them separated: if we're testing a particular hypothesis, then incorporate that into the materials, but don't mix 4 other untested hypotheses.  The business model canvas is probably the easiest way to keep that straight: any marketing page we build should be tied back to a particular canvas to say what it is testing or building upon.

    5. Should the four project memories be folded into CLAUDE.md and then deleted?

Yes.

Another Goal:
- continual improvement of the process:
    - should we adopt new ways to organize our data?
    - should we adopt AI loops that take more of a proactive approach?  assisting with biz dev?  assisting with scheduling?  assisting with market research?  assisting with biz model evaluation?  lead gen?
    - how can we productize the approach itself?

Can you create the initial CLAUDE.md now, and I will review it in place?
