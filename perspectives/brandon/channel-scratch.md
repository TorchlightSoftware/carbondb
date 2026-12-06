    1. When an op is refused after calling another service that wrote, do that service's writes stay or roll back?

I think it's fine if they stay.  The business logic of the service itself can be responsible for consistency: it should know what to do if a subservice call fails.

    2. How does an op stay applied exactly once across a crash, when its writes and its result live in different files?

I think your proposal answers this.

    3. One file per service per space, or one per sql binding?

Per SQL binding.

Even though this answers some questions for us and simplifies things, allows us to eliminate some code...  I'm concerned that it also may reduce the meaning of "spaces" as an abstraction to build on.

Current Model:

- 1 oplog per space
- a set of services selected for the space
- state is kept consistent per space, which makes sense: state management has to happen at the same granularity as the oplog
- [pull, read, write, manage] managed per space

If we go to Per Service DB:

- Also probably want a space per service (oplog)
- Need some sort of bridge semantics for establishing communication between them
- Need [pull, read, write, manage] permissions per service
- putting services into a space was a natural way of establishing a "team" boundary, now we would need some other abstraction for that

I think this probably hinges around "bridge semantics" between spaces, and whether that's something well supported in p2panda.

---

    Consistency per space. Your point that state is managed at the granularity of the op log still holds. That granularity is the space; files sit beneath it.

Mmm...  many service calls will have subcalls.  If you have a subcall tree:

  A
  |_ B
  |_ C
     |_ D

We store that as a single atomic op with subcalls.  It gets replicated that way.  If the parent op is in a @local space, then only the subcalls get replayed.  (This logic can probably be eliminated by the way once we have proper WASM boundary side effect semantics.  Set that aside as another topic, off critical path.)

My concern is that if you rewind A and play it back, now you have to rewind B, C, and D as well.  Which could be on different services.  So now you're coordinating rewinds of database state because your op granularity doesn't match your database ACID granularity.  That was the whole reason why we consolidated the services in a space into one database to begin with.

    On bridges in p2panda: there's nothing to build on. Each p2panda space is its own group with its own stream. There's no shared order, no atomicity and no bridge between spaces. A space per service would mean inventing all of that ourselves, which is the strongest reason to keep the space as the unit.

Heard.  But bear with me for a moment: Is there a JOIN logic by which spaces can be composed?  Should there be?  If we had a mathematically consistent way of doing so, implemented at p2panda layer, would that allow us to work from more granular building blocks?

---

    I added a topic off the critical path: "Local ops replay through side-effect semantics, not their own path",

Rename that to: "Refactor: local ops can run replicated once side-effect semantics are complete"

    1. Files per binding inside one space: yes, rewinds would span files.

This is the reason I stated earlier for ops and DB ACID granularity to match.  I think you prematurely discarded that, and I think you can see that now.

    3. Composing spaces as actors does give granularity.
    - A call from a service in space X to a service in space Y becomes an op posted into Y's log.

Good.  You have my attention.

    - On X's side it's a side effect: made on the first run only, with replays getting the recorded response. That's the default policy we're settling in the side-effects topic.

Yes, so the side effect distinction continues to be important.

    - Each space applies its own log, converges, and rewinds on its own, and never rewinds another space.

Yes.  And: space = actor = service

    - p2panda needs nothing new, except that the calling device has write access to Y.
    - The price is eventual consistency between spaces, the same as between Durable Objects.

But what means is an eventual consistency guarantee provided?  It's provided for a replicated service.  But I don't see where any cross service gaurantee would come from.

---

    Nothing guarantees agreement between two spaces today. Only delivery is guaranteed.

That's fine, and I think we should stop there.  That means that we've created actor model semantics in a p2p setting.  And that's sufficient.  People know how to build apps on actor model, and it's a sane and reasonable way of doing so.

    What doesn't hold: agreement on the answer.

Isn't that fine?  Doesn't it maintain the same semantics as web programming?  And furthermore, it frees up services to have their own independent hosting and data custody decisions.  We build the interconnectivity between them based on communication, without the expectation of them being collocated.

    Where a guarantee could come from: report back.

Doesn't that violate the internal state isolation of an actor?  Actors receive messages, and send messages.  They're not responsible for transcribing changes to their internal state.

---

    An answer from a replicated space is that replica's answer at that moment, and a late op can still change it.

Can we offer the ability to wait for a quorum?  Since we're considering service-to-service calls as a side effect to be provided through the WASM boundary, the quorum setting can be part of the side effect binding configuration.  Does p2panda provide facilities to make this possible?

    How does a message reach a space the caller isn't a member of?

p2panda has [pull, read, write, manage].  `write` is sufficient to message a space, yes?

In addition, completely out of band to what we are discussing here, a service may bind its routes to HTTP and respond to RBAC and cryptographic identity.  (We don't need a topic for this in the agenda, just discuss.)  That is another form of inter-service communication, which doesn't even assume they are on the same network topology or that they are all hosted by CarbonDB.  It's not different in nature from any other HTTP call.  Mediated through the side effect binding.

    When the calling device does hold a replica of the target, does the call get that replica's answer at once?

I would say yes, and in most cases this is how the application development model will probably work.  With the caveat that a quorum setting on the binding might be useful in cases where the application developer knows they want that.

Ok... go ahead and open a new agenda to focus specifically on this possibility.  Document the topics related to:

1) Prefixed with "DROP:" What parts of the system will go away
2) Prefixed with "ADD:" What new components need to be created
3) Prefixed with "DOCUMENT:" consequences we need to understand and document
4) any other open questions

---

    In p2panda, each access level includes all the lower ones (p2panda-auth/src/access.rs:13-15), so write includes read

Oh.  Does read also include pull?  IE: any level of access makes this device a replication peer?

    The question is: does "space = actor = service" mean the service is the code

Claude, the notion of service is well defined, and you are swimming in examples of them.  The ../otto directory is full of one form of them.  ../microql and ../microql-services has another form.  CarbonDB has its own form.  These three forms are different, but ideally compatible?  But you shouldn't be confused about this at this stage in the game.

One service per chat room: We might run one instance of [chat] per company.  Or we might run one for the marketing team.  Or one for our friends "Soccer in the park" group.  The question of whether these are separate chat services is a question of data custody, and varies based on the use case.

In general CarbonDB represents a more granular way of managing data custody, rather than "put all your data in the cloud and hope for the best".

I don't know if that answers your question.

---

    A space is one instance of one service

I would say if we go with this notion of: service = space = actor

Then we should stop talking about "space" as its own domain term, and it's simply an implementation detail of what a "service" becomes in CarbonDB's ecosystem.

    write-only access for messaging doesn't exist in p2panda as it stands

That's fine.  I think that will be implemented by HTTP: you can message the system, but you're not a replication peer.

Hmm... the critical thing I want to discuss here is whether we should perform this rewrite at all.  Can you spell out pros and cons that we know at this point?  What factors might swing the balance?

---

    The biggest risk is not the code but membership: a team that uses five service instances means five sets of members to keep in step.

Right, but again this is a data custody question.  You might want to give John replication access to [chat] and [worklog] but only RBAC mediated REST access to [books].  The service level granularity is actually stronger here.

    4. The built-in services are coupled. [device] calls [space] and [space] calls [identity], all in one identity space today. They'd need redesigning, or to become the core's own records rather than services

That's not just an artifact of the builtins, it's fundamental to the design.  It's fundamental to the mental model that we're offering our developers.  I haven't seen you devote a lot of energy on this topic, and to me it is the most important deciding factor.

We need to actually re-implement these semantics in this model.  It is fundamental to the Otto model, and to MicroQL as well.  You have a catalog of services referred to by "pet" names.  They exist in the same namespace.

In Otto that's implemented by candle-connect, and by CORS settings, by the [identity] service access controls.

In MicroQL it's implemented by the registered services that are callable from within a query.

In CarbonDB, it was implemented up til now by the "space".  And if that goes away, we need to rebuild it.

So the primary question I have to you is:  What does it look to rebuild the namespace by which services know about each other and communicate with each other, if that is not to be done via a "space"?  And is that "worth it"?  Or are we giving up much of the benefit that p2panda provides?

---

    whose directory does a call resolve through?

Let's call it a "channel" not a directory.  The channel should itself be a space.  Replication of the "channel" distributes it to peers, and then each of those peers read the ops and:

- download service WASMs (if required)
- run service WASMs in [pull, read, write, manage] mode

identity:Brandon
  |_ device:Pixel9 [manage]
  |_ device:MacMini [manage]
  |_ device:CloudflareRelay [pull]
  |_ ref:FooCorp
channel:FooCorp
  |_ [chat]
  |_ [worklog]
  |_ [books]

IE: the channel is a signaling layer that directs further deployment of software and data.  Device policy sets the maximum responsibility that a device is willing to receive.  In this way users can configure blind relays.

To answer the original question:

    whose channel does a call resolve through?

Service membership should always be a subset, or even equal to channel membership.  Therefore all peers possess the same channel.  Does that answer your question?

---

    Since every peer of a service also holds its channel, a call to [name] always resolves through that channel, and every peer resolves it the same way

Yes.  The channel will hold the mapping of [name] -> space.

The same way in Otto candle-connect holds [name] -> host.

We're just resolving to p2p instead of http.

    - The channel is a space whose ops name services by pet name. Replicating it tells each peer which WASM components to fetch and what to run, so software and data deployment follow from the channel.

Maybe.

1) the channel itself could probably be implemented as a service, complete with SQLite persistence.
2) it may contain other signaling/negotiation data, such as being invited and accepting/rejecting

How does this intersect with our current concept of @carbon and space services?

    Three questions this leaves:
    1. What does a channel entry hold?

Maybe not as uniform/single op as you are assuming.

    2. Can one service instance appear in several channels? For example, Brandon's [identity] is named in his personal channel and in FooCorp's. If so, which channel does a call resolve through: the caller's own?

Mmm... I want to say no.  And you're wrong: [identity] (a service) is not named by other channels.  And "identity" the space (in current implementation) is also not being passed around or granted access from communication channels the person is in.  The cryptographic proofs associated with the person may be transmitted, and may be used to grant access and authorizations.  The "identity" space is shared between that person's devices.  And the [identity] service runs in that space to mediate access.  Let's not muddy the waters by discussing this further as long as what I've stated is clear.

    3. What access does a device end up with? My proposal: the lower of what its identity is granted on that service and what its device policy accepts.

Yes.  I think that was already clear from what I said before.

Mmm... can you identify the major design decisions at this point, from which everything else will flow?  And propose designs for them?  I will review what you write and decide whether to accept them into the agenda.  Please present this in a table, and try to be concise.  I will ask if I need further context and explainations.

---

    #: 1
    Decision: What a service instance is
    Proposal: One p2panda space holding one service, in one SQLite file with its op log and results. One sql binding per service, so an op and its transaction always match.

Yes.  Implicit.  You didn't have to ask.

    ────────────────────────────────────────
    #: 2
    Decision: What a channel is
    Proposal: A built-in service, [channel], running in its own space with SQLite. It holds [name] → service space, which version runs, and invitations and their answers.

Ok... there's more here that bears exploring...

    ────────────────────────────────────────
    #: 3
    Decision: How services call each other
    Proposal: [name] resolves through the caller's channel. The call goes through the side-effect binding: a local replica answers at once and is recorded;

Can a space ID resolve as some kind of string or serializeable value that can be transmitted itself in the channel space, mapped to the service name?

    otherwise HTTP.

This occurs via explicit mapping.  You would never take a p2p protocol service and fall back to HTTP.

    ────────────────────────────────────────
    #: 4
    Decision: Who deploys what
    Proposal: [@carbon], on each device, reads the channels its identity belongs to. It joins service spaces and fetches their WASM by hash, at the lower of the identity's grant and the device's policy.

Don't use the [@carbon] nomenclature when you're not talking about calls to the [@carbon] service.

What you really mean is that CarbonDB core is responsible for doing this.  It's part of the init/maintenance loop.

    ────────────────────────────────────────
    #: 5
    Decision: Where [space]'s records go
    Proposal: Membership and manage: p2panda, plus the core's own records in each space's file. Origin: the core's records too. Refs: the channel's entries, and the identity's refs to its channels.

I think maybe [space] becomes [channel].  What it was before (a collection of services that can talk to each other) is now accomplished by a channel.

    ────────────────────────────────────────
    #: 6
    Decision: Identity
    Proposal: Unchanged: a space shared by the person's own devices, running [identity] and [device]. Channels never name it; proofs travel to grant access.

Yes.

    ────────────────────────────────────────
    #: 7
    Decision: SQL inside a service
    Proposal: No namespace rewrite. The authorizer records reads and refuses ATTACH and pragmas that reach another file. sqlparser is kept only to narrow reads to one row.

Yes.  We already agreed upon this, it was fundamental to our early discussions.

    ────────────────────────────────────────
    #: 8
    Decision: Domain terms
    Proposal: identity, channel, service. "space" becomes an implementation word.

Yes, again, already agreed.

    What follows from them:
    - Rewind stays within one service space (from 1).
    - Stories 2 and 7, enrolling a device and adding members, are rewritten around channels (from 2, 4 and 6).
    - The side-effects design becomes a prerequisite for calls between services (from 3).

Yes.

What remains unclear?

---

    Still unclear, on the critical path:
    1. What a channel holds beyond [name] → space id

We need to unpack examples and discuss this on its own.

    2. Where a service space keeps what [space] used to keep for it

Uh... I don't think the builtins make as much sense as they used to.  Yes, the functionality needs to be provided in some way.  But does it need to be a replicated service?  This needs to be revisited.  You could probably let core throw some metadata ops onto each space, in accordance with the type and purpose of the space.

In some ways I liked the old model, the fact that we could have a tight focused core, and some things like querying the space, finding refs, could actually be exposed as callable by the services running within that space.

    3. Calling a p2p service this device can't run

Yes, unreachable.

Umm...  I've checked out a feature branch "channel".  Can you propose a rewrite to stories/services.md?  Call it stories/channels.md, but you should retain the same granularity:  I want to know how all of the existing service calls would be translated into the new paradigm.

---

1) You're still using the "space" language heavily, which we agreed to drop in favor of "channel"
2) Your preamble contained a lot of innappropriate language for the type of document this is
3) Does [device] still deserve to be its own service, or should it be joined with [identity]?
4) You have the old form (e.g. POST [@carbon]/space) as the primary mode of organization.  I want you to flip this around: organize everything in terms of the new form.

---

    On [device]: one service per space settles it. Merge device keys into [identity], and keep [device] only for the private part.

    - Device names and tags can't go into [identity]. An identity holds only what may be published.

Just leave the separation then.  I see there was a valid reason for it.

---

  - one beside the identity, holding device keys (POST [device]/origin, GET [device]/devices);
  - one in the personal channel, holding names and tags (POST [device]/ref, GET [device]/refs).

No.  I didn't agree to this.  Please stop and talk to me before making any further changes.  We should not be duplicating service instance which are intended to be connected to the very same state.

---

    My proposal:
    - it lives privately, shared only by the person's devices;

Yes, that's how it already works, and should be maintained in that way.

Go ahead and update the md.

---

Some suggestions:

1) use [channel]/origin; keep the origin pattern
2) what if we reconsolidate [identity] and [device] but we drop the intention of publishing identity's oplog as the public record of device authorization/reputation for that id?  We can defer the public record for now: it's not something we are presently designing around.  Does that solve the problem?
3) "device" still has some private key needs but that can be mediated by @carbon, as it currently is.
4) what can move out of @carbon once we have an implementation of side effects with proper semantics?

---

    without a published log, an invitation must carry the invitee's device keys itself

No it doesn't.  That can be part of the intial handshake.

    4. What could move out of [@carbon]

Debatable whether @carbon needs to still be explicitly a local service.  In practice it is local.  But it doesn't need to be from a perspective of calling side effects any more.  The more practical use of @carbon is to be something that operates in the system channel, before any identities exist.  As you say, most of the operations that occur nested inside identities and channels would no longer need to be done through @carbon calls.

So I would ask as well: can we drop @carbon from being something we include in all other channels?  Is it just a system thing?

---

Would it be bad to drop [@carbon] entirely?  Just use the carbon handle?  carbon.identities.add()?  And if we at some point want a "meta service" which has access to this kind of functionality, we provide it through the normal WASM boundary as a side effect?

Also, I think that given how heavily we are relying on side effects, we need an implementation of this registry in Rust code.  Then we can utilize it within our present services, and it should be a smaller matter to port them to WASM once we implement that.  This should be a new topic.

---

Maybe I shot myself in the foot here by using the /plan command, but the format in which you have typed services is really not what I had intended.  I want this to read as a manual for people interacting with CarbonDB.  You have put a lot of implementation details within it which makes it very hard for me to read and understand: what is the interface boundary that we are committing to?  Can you reformat it with that in mind?

---

    Should each call's answer be shown?

Sure.

I don't need an old to new mapping direct in the doc.  I think that might be better kept in the agenda, in ONE TOPIC, not scattered out as a bunch.

---

Ok, you still have:

    Called on: A channel or a service

Which refers to @carbon running in multiple spaces... which isn't a thing any more.

Instead of Input/Answer use Input/Output.

---

    Called on an identity's handle, by its own devices.

Hmm.  identity is a service that is... dangling outside of any channel.  Would there ever be a reason for other services to run as siblings to it?  Should it run inside the "personal" channel?

We decided on the current hierarchy for a reason:

- you need an identity first, and the cryptographic primitives it implies
- then you can enroll a device
- then you can create a personal channel
- the personal channel can later be shared, in case of caretaker, power of attorney, etc.
- but you wouldn't want to share the identity itself

What if identity itself was a channel?

system
 |_ identity:Brandon
     {ref -> FooCorp}
     |_ [identity]
     |_ [notes]
     |_ [vault]
 |_ channel:FooCorp
     |_ [identity]: Otto Service, RBAC
     |_ [chat]
     |_ [books]
     |_ [worklog]

carbon.ref('identity:Brandon').call('GET [vault]/passwords')
carbon.ref('identity:Brandon').ref('channel:FooCorp').call('GET [chat]/messages')

Or:

system
 |_ person:Brandon
     |_ [identity]

It's kind of weird right?  How do we sort out the relationship between:

- identity (cryptographic primitives and devices)
- identity (the service)
- personal

---

    With custody per service, you can share [notes] with a caretaker without ever sharing [identity]

Uh... I don't think you understand the fundamental nature of that proposal.  That's not how I want to control access for different identities.  It should be per channel, and should apply to all the services.

What if we say:

- identity is a channel
- it runs only the [identity] service (for now)
- we retain the "personal" channel, and this is where we default to nesting everything else under
- identity channel cannot be shared, nested under, etc: it is only for syncing amongst a user's own devices
- putting things in the personal channel therefore creates more flexibility, predictable behavior for the user

---

    Access is given per channel and applies to every service in it;

Let's say for now:  When a member is added to a channel with Access X, they are also added to all services with Access X.  But in the future we could change that behavior.  I just don't anticipate it being an easy concept for users/administrators to wrap their heads around.  So let's keep it simple for now.

    1. Your earlier example. You said John could replicate [chat] and [worklog] but reach [books] only through RBAC over HTTP.

Yeah, I'm mixing paradigms.  Let's set HTTP aside, it's out of band for our present design discussions.

    - (b) The identity channel also runs [channel], holding that single ref.

This feels cleaner to me in terms of API - I don't want to be duplicating.  But maybe we can just "burn" our write priveledges so that any further ops are refused.

---

    Taking away write and manage in p2panda would also stop you enrolling new devices.

Why?  Aren't those attached to the identity, not the [channel]?

    My proposal: a seal op. At founding, write the identity channel's POST [channel]/origin, then its ref to the personal channel, then POST [channel]/seal.

Yes, that works.

Write the plan.  Update the agenda.

---

    Is the invitation replicated, so other managers see it's pending and can cancel it?

Yes.

    Must a manager's device be online at that moment?

I hope not.  I think that the bearer of a cryptographic proof (which was sent with the invite) can be validated by all peers.  Right?

    The phone has to be added to FooCorp and to each of its services
    Unclear: Who adds it? p2panda needs manage to add a device, and John only has write

That's a good question.  Let's say someone with manage needs to be online and is presented with the request.  But that raises other questions in terms of multiple responders, etc... Let's put this aside in stories/channels/backlog/

    Alice upgrades [chat]

Backlog.

    John leaves, or Alice removes him

I think you can figure that out.

---

    actually adding the invitee in p2panda still takes a device with manage.

This speaks to us probably misusing p2panda, right?  Is this a new problem with the `channel` approach, or did it exist before when services were grouped in a `space`?

    Alice sends a bearer token

Approved.

    whether p2panda lets a member remove themselves without manage when leaving. If it doesn't, POST [channel]/leave stops this person's devices at once

I'm fine with best effort on this, and then report back what you end up implementing.

---

    That makes the upstream ask more valuable: once group writes work, the member-devices backlog story and the invitation key could both shrink considerably.

Can you transfer it over to the channels backlog and update it with the additional information?

Then lets discuss the last agenda item on critical path.

---

    My proposal for leaving room to grow: each effect binding in service.toml is a table of named settings, and each setting takes one value from a known set.

That's indecipherably vague.  As is the following two paragraphs.  The example is clear enough, but looks wrong:

    [effects.books]
    replay = "once"

I assume we're already in a service.toml... for books?  You don't need to then say books again.  And replay = once sounds like it will play twice.  I suggest:

    [effects.fetch]
    replicate = "never" | "always"

Does that make sense?

---

    Questions:
    1. The registry proposals, accept as written?

Yes.

    2. Network-dependent calls in single-node mode. Invitations accepted, join, leave, sync, enrolling a device, and adding p2panda members can't really happen yet. My proposal: build each call and what it records, but the p2panda effect fails as unreachable, the way today's calls answer "single node". Network tests come with p2panda.

Um... is there a reason we don't just implement with p2panda?  We've done all this research and laid out a design that's compatible...

    3. Docs. I'd update README.md...

You can update readme and docs/.  Other than that, replicate stories that need to be transfered over into channels/ so I can compare them.

    4. Checkpoints.

I'm just going to have you do it all at once.  I know it's a lot, but that works better for me right now.  I'm going to head to bed and check it in the morning.

---

    componentize-qjs's init can't run our setup

Can you just call it "setup" rather than "set-up"?

    Only the WIT file and the Rust serve! macro see set-up

Just call it "setup" consistently through the stack.  I wasn't stuck on "init".

    Every instance therefore began from the same seed and returned the same sequence, even though WASI's random source was available

Can we correct that?  Because you may write our code around it, sure, but other service developers we do not control are likely to use Math.random, and it would be nicer if it functioned correctly.

    Compiling is CPU work on the one core thread, not waiting, so nothing else moves while it runs

Why don't you do it on another thread?

    "Compiled" meant wasmtime's machine code, not the .wasm.

Ah.  I see.

I think you should have a thread pool dedicated to this, and compile the builtins on CarbonDB boot, because you know for sure you're going to use them.  Other services could be lazy loaded, but should still use the thread pool.

Let's put that aside and implement it in its own commit.

    Each effect takes its slot in the log when it's asked for, and its output fills that slot when it finishes

So let it be written.  So let it be done.

---

    so the per-call fix applies to every developer's code.

I don't know what the "per-call fix" is.

    a library that draws a random number while it loads

Are you talking about "setup"?  Oh.  You said at import.  Ok...  I think there are tradeoffs either way:

- if you don't have entropy in builds, developers have to know that and work around it
- if you do have entropy in builds...  then you have entropy in builds.  They are non-deterministic, hash function is unreliable, etc.

Do we have deterministic builds now?  If we do I would say let's keep them deterministic.  If we don't, and we can't get them to be deterministic regardless of what we do, then I would lean towards providing proper entropy during build, because you can't get the benefits of determinism anyway.

---

    The two components are the same size (1,543,487 bytes) but differ in 160 bytes, in small clusters. That pattern looks like clock or random state read while the snapshot was taken.

Thank you for gathering evidence.  Please add this to docs/wasm-services.md

    The "per-call fix" is a line in carbondb/service that replaces Math.random at the start of every call

Interesting.  Document that in the same place.

---

    - Wasmtime's WASI HTTP hook takes the request and hands back a response that may finish on another thread.

Yeah, you're gonna have to wait for it to finish.

    componentize-qjs has no fetch of its own

We knew that when we decided to use it.  You agreed to implement fetch.

I don't understand your A and B.  I think what you're saying is there's a WASI implementation of fetch, but you don't like how it works in terms of async.  We could just provide our own implementation in Rust and bind it to "fetch" in the WASM boundary, but then services would have to know about this and explicitly call it.  I don't know if that's true... you could still provide an internal wrapping, right?  That's what service-bindings is for... and... whatever the node equavalent is?  Do we have a similar wrapper for node, that runs inside the WASM boundary and provides interface bindings to the service?

---

    there's no Node inside the boundary. JS runs in QuickJS, so it has no Node http or undici, only the globals carbondb/service installs

Fair.  Add a note for exploring the consequences to this in perspectives/brandon/porting-otto.md.

    2. Rust services reach it through WASI HTTP.
    3. JS services reach it through a global fetch

I still don't understand.  Why the split?

    That rules out streaming responses inside a write.

Document inside docs/wasm-services.md

---

    writing JS's fetch over our own effect import is simpler, because it's just JSON in and out. Writing it over WASI HTTP means handling its request, headers, body streams and future responses.

Ok, that makes sense.  Yes, let's just use the WASI implementation and move on.

---

       - Fixing that needs WASI 0.3's async HTTP, or componentize-qjs support for waiting on WASI 0.2 events.

Sounds like you know the solution.  Are you waiting on something?

       - HTTPS is untested. The tests use plain HTTP; HTTPS goes through wasmtime's built-in TLS with bundled root certificates.

Ok, can you test it?

---

    Rust services keep working over 0.2 through wasip2

Claude, why are you pinning an older release for Rust?  Why don't you just update everything?

---

    no test replays a JS write's fetch, because the JS API can't trigger a rewind or read the op log

Huh?  I don't understand why you can't create a test scenario that reproduces this.

    A guest built against a newer 0.3 may not run

I don't want to finick any further with this.  Just document for now.

---

    The JS API can't deliver a late op, but a core test can

Well.  Sync between two nodes is entirely manual right?  So you can produce any sequence of events you wish?  Even without access to the core internal APIs.

---

     compiling starts on the pool as soon as the service is registered

Yes.

    My proposal: a dedicated pool of two threads that only compile, plus parallel-compilation turned on. The pool keeps compiling off the core thread, and parallel compilation shortens each JS compile from the current ~2 s.

Yes.

    The alternative: wasmtime's built-in cache

Is it a problem that it's shared?

---

    - A schema error can arrive later than before. If an app names a service in a channel before its compile finishes, the space is created first. A schema that fails to set up then rejects services.add's promise

Why doesn't space creation await the compilation/readiness of all services?  And the same should happen any time the space is resumed.  Calls in the channel should queue and wait for services that are initializing.  You implemented "status" on channels and services right?  So... enforce the lifecycles.

---

    What's missing:
    1. A failed compile or setup leaves waiting spaces Initializing forever, silently. The lifecycle already has a Stopped state carrying an error: calls fail with 503 SPACE_STOPPED naming the cause, and resume retries. It should be used here.

Yes.

    2. Status doesn't report the lifecycle. [@carbon] status returns name, access, sync and peers, but no state (crates/core/src/services/carbon/mod.rs:81-94).

That's a regression from the pre-channel implementation.  Please fix.

    3. A GET to a space whose service was never registered answers 404 instead of waiting.

I'm not sure "a space whose service was never registered" makes any sense to me.  That made sense in the pre-channel model, when you were adding multiple services to a space.  In the service=space=actor model, the target service should be defined as part of the constructor.

And again... calls need to abide by the lifecycle and queue until the service is ready.

---

    a call to a space whose package this device never gets waits indefinitely

No.  Please don't intentionally break the spec when you have clear and obvious solutions right in front of you.

---

    start a call's deadline when the call is taken, not when it runs

I agree, but it doesn't address the more fundamental and direct cause you were complaining about.

You said:

    a call to a space whose package this device never gets waits indefinitely

And what I was hoping you would realize is: getting a package is a bounded operation.  It either succeeds, or fails, or times out.  And therefore, whatever is waiting on it should not wait forever.

---

    Initializing means "getting the package", and that always finishes.

It means:

- getting the package
- running setup()
- waiting until a health check passes (otto services have a builtin health check for instance at /health.  And the API root prints out capabilities.  see: https://identity.tlsft.com/api)

The health check URI can be configured through service.toml.

---

Maybe we shouldn't be including the service startup/compile time inside the CALL timeout?  Those really are independent expectations.

---

    3. Deeper issues found:
       - A write that fetches holds its space for the whole request

Is there any avoiding this in our present design?  I mean, in essence we are serializing access to a web service.  That's a major killer to throughput, vs how a web service would normally operate.  Does this point to a deeper flaw in the whole design, or is it something we can optimize?  Traditionally database writes may be serialized, but the application wouldn't operate under such a constraint.  And databases make determinations about whether your operations actually need to be serialized.

This seems to be a constraint that our oplog and CRDT mechanics are forcing.  But we probably don't need to be so heavy handed... there's a lot more that we know about the queries that are running, and we should also be able to ascertain whether they can be run in parallel.  Let's talk further about that.

---

    - SQLite allows only one writer per file.

Ok, so it's basically a constraint imposed by SQLite, combined with our implicit wrapping of each call in a transaction.

    What already decides whether ops need ordering: every op records what it read and what it wrote.

Yes.  But it sounds like SQLite only allows one writer... does that mean you can't initiate multiple transactions at once, regardless of if they do not overlap?

    Proposal: make effects outside the transaction, using replay

That takes effects outside of the portion that needs to be serialized, which alleviates the symptoms somewhat, but it doesn't change the shape of the serialization itself.  It's an interesting proposal, and I think you could put it in the backlog as a spike... but we would need to performance test and evaluate whether the savings are worthwhile.

    A handler runs once more for each round of new effects

Yes.

Write your proposal as a backlog item, and continue discussing the core question: Can we actually alter the shape of how Ops run, is it possible to do this in parallel if they do not conflict?  I think the answer is no due to the single write per file constraint you just mentioned but I want to be sure.

---

    - Our own core is single-threaded too, so handlers never compute in parallel anyway

Uh... traditional node or browser JS runs an event loop.  But maybe that's not available in WASM?  I assume there's some sort of lightweight event loop available.  Our core is about to start running tokio, as soon as we implement p2panda.  Services in general were designed to run async: they may be single threaded but they are non blocking.

I don't expect handlers to run multithreaded, but I do expect them to run on an event loop.  But please tell me if there's no benefit to that anyway, because of SQLite's lock.

    do you want Turso's concurrent writes evaluated as a backlog item

No, not interested in Turso.


---

Let's clean up the project documentation.  First get rid of old stories that have been transitioned to stories/channels, then move the channels stories into stories/.  That branch is gone now, and we've merged to main and committed to this direction.

Close the current agenda, and pop up a new agenda with whatever planning and documentation needs to occur.  Feel free to mark "will implement" anything with obvious outcomes that follow from our code.

---

    Add docs/channels.md

The information you need for that is probably already in stories/channels/services.md.  And since we've went over that document extensively, I think it just needs to be promoted to a doc.  I would still call it services.md however, because that's how it is structured.

Does channels.md still have an independent purpose?  Maybe to talk more about access controls and refs?

Otherwise I agree with you.

    - Other backlog items: should I give you each remaining item with a one-line "reword" or "delete" verdict to confirm?

Yes.

    - The p2panda plan: should it be refreshed into the channel model now

Yes.

---

I'm fine with your backlog verdicts, and docs/channels.md

New topic:

In core, we have the folders:

    ops
    services
    sql
    store
    wasm

These are good.  Are there any other folders you can suggest that would help to organize our code around?

---

    Treat a cross-service read as a pinned read, not a generic effect.

My mind was going in a similar direction... We need some way of creating causal bindings between spaces.  I think that would be:

    - from channel to sub-channel
    - from channel to service

They would flow down the hierarchy, but an [identity] service running in the channel could call [channel] to accomplish this.  Reactive DAG model.

    Every member of a channel holds every service in it. So if an op recorded the point in [roles]'s log it read from, every replica could re-check the permission itself instead of trusting the author. A late revocation could then invalidate it through the existing cutoff and rewind machinery.

Not sure if our ideas are compatible: explore with me please.

Do you agree that the needs of access controls actually represent a more general need, which could be accomplished by some kind of causal bindings such as I have described?

---

    1. Every revocation carries a cutoff.

That's fine.

    2. Each fact must have one owner. You proposed [identity] calls [channel], which flows the fact down. But [channel] also has to tell a role service about membership changes

I think your [role] and my [identity] are one and the same, just echoing from planning documents that were written at different times, for different purposes.

I'm not sure why facts having one owner is part of the discussion... I need more information on that.

I guess the sequence might look something like this:

    POST [identity]/roles
    POST [channel]/broadcast
    POST [books]/broadcast
    POST [worklog]/broadcast
    ...subchannel: POST [channel]/broadcast

Maybe "broadcast" is a better name than "causal binding"?  And is this what we need?  Or is it something more direct like:

    POST [books]/do-something (observed clock: [identity])

    3. Someone has to carry the push. If that device is offline, or isn't a member of the sub-channel, the fact never arrives.

Well yeah, if Dave is offline when he revokes Martha's access, no one else will know about it until he regains connectivity.  We can't violate the laws of physics.  But I'm not sure what your point is.

    4. The trust chain needs a root.

[identity] would be initialized with public/private key.  All the other services would need to have [identity]'s public key in their `origin` Op.

---

The one thing that's annoying about the broadcast is that it necessitates replicating a message recursively down through the spaces.  Could be a footgun, especially if someone accidentally or maliciously posts something large.

If we can establish more of an observation chain, maybe that could be more efficient.

    if roles in [identity] can also grant manage-like rights, [books] needs a rule for combining the two

Again, we're translating RBAC from Otto.  [pull, read, write, manage] on a space doesn't begin to describe fine grained access controls on a per service-key basis, which is what the Otto [identity] service does.  The way that's implemented in Otto uses a JWT from [identity] where all of the accessible routes are embedded in it.  Individual services check that JWT, and if it's good, they perform the change.  Maybe simply ability to sync with the parent channel so that a JWT revocation could be read would be sufficient.  Then the broadcast would only need to reach sub-channels, it wouldn't need to be replicated on each service oplog.

    [identity] has no private key to hold. It runs on many devices and many managers. A service key pair would be a secret shared among them

Its `origin` can hold keys of approved managers.

---

    Grants travel inside the op as tokens

Mmm... they're part of the response body of the service call, but we don't record that in an op.

    Your token model translates Otto almost unchanged.

I like what I'm hearing.  I think it would just be instrumenting the JWT revocations so they call the parent channel.

    Revocations only grow, and that makes observing them safe. Two [books] replicas may hold different revocations

No, I just proposed to put the revocations on channels only and not distribute them to the services.  You don't appear to be caught up with that.

    Something outside a service has to be able to start a rewind.

Yes, that's really key.  I think that's a power that the `channel` should have over the services it contains.  The channel's purpose is to route control signals like this.  Whatever we're talking about here... I'll go back to the name "causal bindings"... needs to be something that a service listens to and says "oh wait, I need to rewind".  Maybe the channel can support a tree of state:

jwt:
    bob: 'valid'
    sarah: 'revoke'

And Ops that mutate said state.

    channel.watch('GET [channel]/state')

Or maybe we separate out auth:

    channel.watch('GET [channel]/auth')

I'm illustrating these as .watch() commands.  That's from the application context.  I'm still not clear how we would do this properly from inside a service, or tie everything together so that the causal windows are enforced.  Help?

---

    [identity]'s handler writes opaque facts in its own op, for example jwt/sarah → revoked

The only issue (and you've pointed this out before) is that [identity] may not be synced to all devices that need to read from it.

---

    Causes do work for this, though, if the direction is flipped so [identity] calls [books]

Hmm.  In terms of "side effects" and "dependencies", "cause" is meant to record side effects, but RBAC is a dependency.  Cause maps the chain of "writes", and dependencies map the chain of "reads".

    A GET from [books] to [identity] is answered from [identity]'s current state on the author's device

Right... within an Op application on a single service, we have transactional semantics that allow a consistent view of reads and writes.  Our "cause" tag on ops gets us consistent writes, but we haven't implemented anything for consistent reads.  Does that feel accurate to you?

    The shared channel order makes "[identity] as of this op's place" well defined. It needs three changes:
    - Cross-service GETs answered at the caller's place instead of recorded.

You mean instead of at the current snapshot.

    - Their reads added to the caller's read set.
    - Rewind able to reach across services in a channel.

Yes.  I think we are thinking along the same lines.  It feels like this is extending database semantics to cover and envelop the services themselves.  Which is certainly interesting.  I think it will have both pros (consistency gaurantees) and cons (restrictions on the programming model).  Let's talk further.

Your Route A I don't think is tenable.  I don't think you can merely reverse the direction of the binding and call it good: you need reads and writes to both have their own correct semantics, it's not one or the other.

---

    The simplest way is one apply sequence per channel, which gives up services applying side by side. This is the main decision.

You're saying we give up concurrent application of services in a channel if we want to gaurantee consistency between them.

    Rewinds spread across services

Performance consequences.  Unknown how much this will bite us in real world use cases.

    A late write in [identity] re-runs every op in the channel that read what it wrote.

Which is basically 1:1 with the requirement of service op application consistent with access controls.

    Lookups by whole key keep that narrow; any other query counts as reading the whole table. So authors will be pushed toward key lookups for cross-service reads.

What are "lookups by whole key"?  By "key lookups for cross-service reads" I think you mean you should reference by ID exactly what you are referring to...

So that pattern that flows from that from the application's perspective is probably:

- call [identity]/members/search
- call [chat]/invite (with specific member ids)

E.g. services that make subservice calls do so by ID; the application should conduct a search first to determine IDs it wants to work with.  The application then is responsible for connecting the dots on this, because the services cannot do so in a performant fashion, because it would implicitly be wrapped in a transaction.  Transactional control - being able to run the search outside the context of a transaction - is the missing link if you wanted to implement this purely within a service.

    A GET reached from a write must be pure.

I don't think that's true because we memoize side effects.  That documentation may be out of date.

    Across channels, only delivery is guaranteed.

Yes.  Unless we allow causal binding to extend into subchannels.

    Do you accept one apply sequence per channel as the price of consistent reads?

Not clear on that right now.  That's a really big question.

Can you add a topic to the agenda for this? "Should reads be consistent within a channel?"

Propose test cases that would illustrate the tradeoff.  Place these in stories/backlog/consistent-channel-reads.md.  On the "pro consistent reads" you should show:

- inconsistencies that could show up without the gaurantee, and their consequences
- how human beings would identify and correct

And on the other side:

- performance scenarios that could occur in normal operation, and in more extreme cases
- whatever can be done to mitigate those performance hits

Write that down in the document for my review, but don't talk extensively about it.  I will read the document.  Then discuss with me:

Is there a third path: where we only reject inconsistencies and rewind if the changes fall outside a certain time threshold.  E.g. if Sarah regains connectivity and reveals that she rejected your membership at midnight, then we have to rewind a bunch of stuff to process that.  But if you're both online and transactions are midstream, we don't care whether Sarah's decision falls 5 minutes before, or 5 minutes after.

---

Let's set aside the threshold and continue talking about read consistency.  I'm reading your document.

    The test's bootstrap node lengthens the waits. It runs on another network id, so every discovery session with it fails;

    The simplest way to answer at the caller's place is for the channel to apply its ops in one sequence across services

But that's not the most performant way, right?  There's a more nuanced understanding of dependencies that we could be applying.

    5. A slow op in one service delays another service's ops

I guess what I'm going for is: a service that depends on another service is accepting the consequences of that dependency.  Failures or performance issues in the dependency will cause problems within their own service.  But services that don't depend on others should not be forced to bear the consequences.  So we need something that's a bit more intelligent, where we're only serializing operations that are truly dependent.  If [chat] is decoupled from everything, then it should be able to run blissfully unaware as two services go to lunch beside it.

---

    How a waiting op could work, as my proposal for the open question:
    1. It waits only until [identity] has applied every op before its place. If [identity] is behind, [books] waits. If [identity] is stopped, [books]'s readers stall and [chat] carries on.
    2. If [identity] is ahead, it reads rows as of its place without stopping [identity]. Each later [identity] op's changeset holds the old value of every row it wrote. The row as of place P is the old value in the first op after P that wrote it, or the current row if none did. Since services read each other by id, this is one lookup per row.
    3. A late [identity] op re-runs only the readers of the rows it wrote. It never re-runs [identity] itself or anything that didn't read those rows.
    4. It can't deadlock. Every wait targets an earlier place in the shared order, so two services reading each other can't wait on each other forever.

This sounds perfect, exactly what I'm looking for.  Thank you.

    Question: Should a whole-table read in another service wait at its place, or be refused, which would force callers to read by id?

What if we refuse it, but we provide two mechanisms:

- a service can bind `callsync`, which calls to an any service in the same channel and ensures transactional consistency
- a service can bind `call` which provides no transactional consistency and functions more like our other side effects

Then service implementors can decide.

Question: Do we have meta data that is attached to the service keys that tells us what their shape is?  Or are we getting that from a runtime query plan?  I can't remember how we implemented that.

---

    Question: Do writes made through call still keep their cause, so only reads lose consistency? Or is call a plain message with no cause at all?

I think they should lose the cause - we're now treating them as side effects and memoizing them.  We're not going to rewind or replay them in any circumstance.  Does that sound right to you?

Can you update the agenda and the consistent-channel-reads.md doc?

---

    the write itself still lives on as an ordinary op in its target service.  What it loses is any tie to its caller
    Through call, the write stays and gets published, like an email already sent

Yes.


---

    My suggestion: on the reader connection, put the rebuilt rows in a temp table with the same name. SQLite looks in the temp schema first for unqualified table names, so the handler's SQL runs unchanged against the past rows. This is unproven

No, building temp tables isn't going to be performant, and I suspect will result in a lot of bugs and inconsistencies.  We need to rely on the primitives that are being offered from SQLite and its extensions.

Remind me, what are the two extensions we're using to get the observable read state, and the observable change set?  Does the read state extension give us what we need to implement this?  It's a bridge from one SQLite instance to another, so I would understand if not...

Could you take one of our example cases and draw a mermaid diagram (a tree) of SQLite read state/change sets, and then the references that we are "pinning" from a CarbonDB perspective to build up our cross-instance state integrity?

What's a good example?  Maybe: "3. An invitation names a member who was removed concurrently".  Are you able to illustrate your point within that example?

Something like:

         POST [chat]/invitations
                    |
                CarbonDB
                    |
 (whatever reference tree is required here)
                  /   \
            [chat]   [identity]
             / | \     / | \
 (whatever SQLite Tables, reads, writes)

    2. Does time spent waiting on another service count against the reader's timeout?

I would say YES with callsync and NO with call.  Call should probably have its own independent default timeout setting though.

---

    The primitive: WAL snapshots
    - A snapshot opens a read transaction at an earlier commit. The callee's GET handler runs its own SQL unchanged, with the same read sets.
    - Because a snapshot gives the whole past state, this also removes the column-by-column rebuild problem from last time.

    What snapshots need from us:
    - A compile flag. The bundled SQLite compiles snapshots out. Adding -DSQLITE_ENABLE_SNAPSHOT through LIBSQLITE3_FLAGS turns them on; I checked that libsqlite3-sys 0.37 reads that variable. rusqlite has no safe wrapper, so we'd need a small unsafe FFI module.
    - Holding back checkpoints. A checkpoint can make a snapshot unusable. Keeping an open read transaction at the oldest pinned commit stops checkpoints from passing it. The cost is WAL growth: a reader that is a week behind keeps a week of WAL.
    - Dropping pins on rewind. When the callee rewinds, its later commits are replaced, so pins on them must go.
    - Unproven: restarts. I haven't confirmed that a snapshot survives a process restart (sqlite3_snapshot_recover).

1) it sounds like there's some overlap between WAL and our Oplog, conceptually
2) but they store different kinds of data... Oplog is used to sync between peers, WAL will be used to sync between services on the same peer
3) the mechanics of WAL with checkpoints and pins... maybe we need to be replicating those in terms of our own oplog?
4) I think that would give us control over the window of time that we are retaining the log, and after that window closes we would prune ops that are no longer useful for constructing the current state?

---

    I'd split it: CarbonDB's log should decide which past states stay readable and for how long, but SQLite's WAL should still do the reading.

Fair.

    1-2. there are three logs, not two:
    - The channel oplog holds ops in the shared order, one log per channel, shared with peers. It records what was meant to happen.
    - carbon_result changesets hold row-level undo records, one store per service, kept only on this device. They are already our own logical WAL: rewinds invert them.
    - The SQLite WAL holds pages, per store file, in the order they were committed, kept only on this device. It is the only one SQLite can read from.

    3. Copy the WAL's mechanics, no; own its policy, yes.
    - Our logs hold ops and rows, not pages. SQLite can't run a handler's SQL against them, so reading the past from them means rebuilding state.
    - What we can own is the policy. Turn SQLite's automatic checkpoints off. CarbonDB then decides which places stay pinned and checkpoints up to the oldest pin.

Yes.

    4. Yes: one horizon for everything, and the window for it already exists.
    - stories/backlog/old-ops.md:38 already defines a time window. A device offline longer than it starts over instead of merging, and the window bounds how far back a rewind can reach.
    - If no rewind can reach before the window, no reader can need a state from before it either. So that one window can bound rewinds, oplog pruning, and how much WAL is kept for pins.
    - That also limits WAL growth to the window, not to how far behind a reader is.

Yes.

---

I agree with everything you said in response to 1-4.

    what to do when a pinned commit contains a later-placed op that wrote a row the reader read

1) what's a pinned commit?
2) what's a "later-placed op"
3) wrote a row the reader read: is a tongue twister but I think I know what you mean

I think you're talking about an old op that was received from a peer that was offline, that requires you to rewind and take those changes into account for some other ops that were dependent upon it.  I get that.  But there's some nuance here that's lost on me.

---

    each row's history is in the right order, even though the whole database's isn't

Yes.  Can you record this, and your responses to 1-4 earlier, within consistent-channel-reads.md?

Also, can you update your mermaid diagram from earlier?

1) The tags are too long, expanding the diagram to about 3x my screen width.
2) Obsidian won't let me scroll horizontally, so I can't view most of it at all.
3) There's too much detail present that's not helping me understand the main point, and it's too much in algebraic terms rather than the data values that we're talking about.

---

    Is it acceptable that the statements of one callsync GET each read at a different commit, as long as each row is right as of the caller's place?

Yes.  Sorry I didn't answer that last round.

Your diagram went from too much detail to not accomplishing the original goal at all.  I was asking for:

         POST [chat]/invitations
                    |
                CarbonDB
                    |
 (whatever reference tree is required here)
                  /   \
            [chat]   [identity]
             / | \     / | \
 (whatever SQLite Tables, reads, writes)

---

Erin's write set: carol
nothing shared
bob: gone
snapshot without Dave's op

These things don't mean anything to me.  It's just a bunch of gibberish with no context.

Why don't you take my suggested graph:


         POST [chat]/invitations
                    |
                CarbonDB
                    |
 (whatever reference tree is required here)
                  /   \
            [chat]   [identity]
             / | \     / | \
 (whatever SQLite Tables, reads, writes)

And print that out as separate paragraphs first.  Just discuss with me, don't modify the document any further.

---

You have too many actors here:  Erin, Carol, Ann, Bob.  That doesn't sound like a minimal reproduction of a salient point.  Erin wasn't a part of the original example that I asked you to work from.  Are 4 actors necessary?  Are 3 actors necessary?  Can you do it with 2?

---

Ok, that's understandable, if convoluted.  Were we talking about this because this is a failure scenario the current design doesn't deal with?

---



Ok, update the document with that text.  Then I'd like you to split the visuals into two diagrams.  The first diagram will look like the sequenceDiagram in docs/p2panda-impl.md and will describe the timing and setup.  The second diagram will describe the state on a single node (pick what you think would be the most interesting perspective: ) as the out of order op is being applied.  Do your best to balance 

---

    It leaves SQLite's automatic checkpoints on and checkpoints when the last connection closes, so as built, stores would lose their snapshots.

Does that mean the approach won't work, or just that you would need to configure it without automatic checkpoints for our use?

    To build the old-ops window, first decide how it is measured

I'm wanting a default window of 2 days (48 hours).  The question that you're asking pertains to the different clocks on peers though.  Is there a well known way of resolving this for CRDTs?

---

    The WAL grows until CarbonDB checkpoints

We should make adjusting this available to a manager on the channel as an Op.

    - Every connection to a store file should get the close setting.  A unit test can confirm this.

Write the unit test.

    CarbonDB's clock already limits how far apart replicas can be.

Is that a temporary rejection?  E.g. if the clock is out of sync the peer can just restamp and retry?

    Causal stability

Ok, so you're saying you can prune ops that everyone has seen.  I don't see how that answers a question about what clock to use?

    A grace period

Mmm... "away" from what?  You have to have a sense of a quorum, don't you?  Could we say that ops over a certain age (T-MAXCLOCK_LIMIT) must be accepted by a quorum to be within T?  Let's say we have 5 nodes: A, B, C, D, E.  An op comes in right at the edge and nodes CDE accept it, but nodes AB say it's within the window.  AB both trigger quorum.  C is online and accepts the op.  Even though DE are offline, the op is now accepted with quorum proof attached.

---

    A peer whose clock runs a day fast has its ops wait a day on every receiver.

Interesting.  What happens to a peer with a slow clock?

    A device can judge its own absence by its own clock.

What if I have two devices on my LAN and the internet goes out?  You need a quorum.

    Gaps in the quorum proposal:
    1. In your example C first said one thing and then voted the other way.

No.  C first blanket accepted the op as coming before the quorum window (but didn't communicate anything).  Then when it was asked in quorum it said "yes, I accept this".  You only need quorum during the indeterminate state, within the potential offset of member clocks.

    blanket refusal | quorum +/- offset | blanket accept

    2. A quorum of which members?

You need some measure of "regularly online".  Let's say for instance Bob's identity has 3 devices that are technically enrolled, but we've never seen online since the dawn of his employment, then those don't count.  Or if Joe and Ken are regularly offline in canyons and tunnels, you might not want to consider them part of the quorum.

    3. Two-device channels can't reach a majority while one device is offline. A laptop and phone channel is common.

Indeed.

    4. A returning device may have pruned the history it needs.

1) don't prune things that are younger than T+OFFSET
2) maybe don't prune if you haven't connected to quorum

    5. Cost: this means signed votes and a voting protocol over p2panda, used only for ops near the edge.

Yes.  I also think we should be reticent to build something really complex which will only be used in narrow circumstances.

Another approach: nominate a time server.  But the tricky thing is, you don't want to pick someone who's offline, and you don't want it to be nondeterministic, and you don't want to make a central server once again the gatekeeper.

Any other ideas?  How does yjs solve this?

---

    That works because merging an op is cheap and commutative. CarbonDB can't copy this, because a rewind re-runs handlers over all the history it keeps.

How does Holochain compare to this?  Are their ops "cheap and commutative" or more of the CarbonDB style?  How do they handle late ops?

    My proposal: a horizon op, the "time server" without a gatekeeper.
    any manager can publish one.

Shouldn't the horizon op just need 1 target op from each member, to set where the cutoff is?  Because then you're defining time in terms of how it was witnessed by each member.

And can you create a deterministic schedule by which different managers publish the horizon op?

---

    Holochain works like Yjs, not like CarbonDB. It never rewinds and never refuses late data.

Start a topic "How does this compare to Holochain?" and record what you've uncovered there.

Holochain sounds very different in this regard... I think this is part of why zomes and DNA were confusing to me.  It's forcing you to define your app in a way that doesn't map over any prior notion of a database.

It sounds like we may have some disadvantages in terms of performance, but advantages in terms of familiar programming model.  What other responses do you think programmers encountering the two models might have?  What might someone coming from Holochain criticize, and what could we learn from that?  Put all this in the same topic.

1) I think in the network split, we're just chopping off ops that *either* horizon op disagrees with, right?  That seems fine to me.
2) Maybe devices have some internal algorithm that establishes a trend line... total devices in channel, min devices, max devices, avg...
3) they shoot out a horizon if no one else has and they are relatively "connected"

Would that make sense?  I don't know that it would even need to be a "manager".  Manager sets the policy, but anyone could act on it.

---

    Forced rewinds: a member can make every replica redo work by publishing old ops

They could also "trickle" those ops in to be abusive.

What if there was something more like a budget for old ops which every peer has?  So if they exceed their budget, whatever remaining changes they have get rejected?

---

    When a late op needs a snapshot that's gone, the device replays the channel from its log

I'm not sure what that means.  Does that mean rebuild the whole state from ops?

    The evidence in the code:
    - Rewinds don't need the WAL.

Oh god, we've been having this whole conversation with the assumption that the WAL is the source of truth?  That's definitely wrong, but I think we need to get clearer on where the boundary of areas of responsibility is.

    - Nothing prunes the op log.

Well, we're talking about pruning the op log.  And I think we can do that and still be able to rewind to any point within it.

    Why local clocks are then fine: each device's window only decides when that device has to pay for a replay. It never decides what any replica ends up with. So clock offset, arrival delay, LAN splits and the choice of publisher all stop mattering for this work.

Ok.

    What this work would keep:
    - Snapshots are kept for 48 hours by the device's own clock.
    - A manager can change the 48 hours by an op.

To be clear: I am talking about a default policy of "if you're offline more than 2 days, your data is refused".  You're making it sound like the WAL is an optimization that we can reach consistency without... is that true?

    Question: should I narrow "CarbonDB should own checkpoints, bounded by one horizon" to the local window plus replay, and move the horizon work into stories/backlog/old-ops.md?

I would be fine splitting it off into a separate topic.

But I think we're talking about storing 3 copies of all data:
- the oplog
- the WAL
- SQLite tables

It seems important that we establish time windows for the pruning of that data.
