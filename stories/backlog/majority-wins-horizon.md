# A channel can let its writers' majority overrule the managers' horizon

Status: backlog — manager wins is the only rule built ([horizons](../horizons.md))

## Idea

When managers exclude devices that block a horizon, those devices may be partitioned rather than gone, and may mint a horizon of their own from the same predecessor. Today the managers' horizon wins: a horizon whose electorate still holds a device an exclusion names is invalid, and the devices that took it discard their state and resync ([old ops](old-ops.md)).

A channel setting could choose the other winner, `majority wins`: the horizon minted by a majority of the predecessor's electorate beats the managers' one, so a partitioned majority that comes back keeps its history and the managers' side resyncs instead.

## To decide

- Which channels want it: every horizon minted after an exclusion becomes provisional, since the managers cannot know whether the excluded devices will return with a horizon of their own.
- Whether the managers' trust model still holds when writers can overrule an exclusion.
