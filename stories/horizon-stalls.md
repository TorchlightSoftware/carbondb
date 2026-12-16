# Managers should hear when a voting round stalls

Status: draft

A channel's history stays bounded only while its writers keep minting [horizons](../docs/internals.md#horizons). When a majority of the electorate never comes back, no horizon is minted until two thirds of the managers sign an exclusion, and history grows meanwhile. Devices that start writing again never join the electorate, since no horizon records their heads. A chat that runs for years meets this the first time most of its members drop away.

## Idea

Tell the managers when a round has stalled, naming the devices that must come online or be excluded, so they know when to sign an exclusion and whom it names.

## To decide

- When a round counts as stalled: a fixed time, or a multiple of the channel's window.
- How managers hear of it: a row an app watches, such as one in `[channel]` or `[@error]`.

## Test

An electorate whose majority goes offline produces a notice naming those devices.

## Related

- [Horizons should stay sound in every channel](backlog/horizon-refinements.md)
