# A person learns a call was rejected after merge

Status: backlog — `[@error]` lists errors, with who made each, and an app watches it ([services.md](../../docs/services.md#error)); what remains is below

## Idea

The person works through the errors `[@error]` lists. CarbonDB may offer standard rebase methods an app can use where they fit: re-issuing failed ops as new ops in their original order, for one; ops that depended on each other across devices stay the app's concern. A re-issued op is an op like any other: it carries nothing tying it to the op it replaces, which a horizon may since have pruned, and peers check only that it is valid now. Ops a horizon refuses arrive in `[@error]` too, on the device that made them, under a code only the core gives ([old ops](old-ops.md)).

## To decide

- Whether an error names the op that caused it.
- How an error is cleared once the person has dealt with it.
- What `GET [@error]/search` searches.
- Which standard rebase methods CarbonDB offers.
