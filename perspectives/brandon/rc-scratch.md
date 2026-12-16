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


