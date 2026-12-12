-- [channel]: what the channel is, fixed by its first op, whether it is
-- sealed, and its frame limit, if its managers set one; the services it names, each with the names it calls; the channels
-- it points to; its members, each an identity at an access level; and the
-- invitations not yet accepted, each until it expires; the devices
-- revoked here, each once.
CREATE TABLE origin (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  manage TEXT NOT NULL,
  sealed INTEGER NOT NULL DEFAULT 0,
  frame_ms INTEGER CHECK (frame_ms BETWEEN 1 AND 1000)
) WITHOUT ROWID;
CREATE TABLE service (
  name TEXT PRIMARY KEY,
  space TEXT NOT NULL,
  package TEXT NOT NULL,
  version TEXT NOT NULL,
  calls TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE ref (
  channel TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  slug TEXT NOT NULL,
  cascade TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE member (
  identity TEXT PRIMARY KEY,
  access TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE invitation (
  invitation TEXT PRIMARY KEY,
  contact TEXT NOT NULL,
  access TEXT NOT NULL,
  invited_by TEXT NOT NULL,
  expires INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE revoked (
  device TEXT PRIMARY KEY
) WITHOUT ROWID;
