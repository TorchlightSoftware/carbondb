-- [channel]: what the channel is, fixed by its first op, whether it is
-- sealed, its frame limit, if its managers set one, and its horizon policy,
-- none when it mints no horizons; the services it names, each with the names
-- it calls; the channels it points to; its members, each an identity at an
-- access level; the invitations not yet accepted, each until it expires; the
-- devices revoked here, each once; and its horizons (`horizons`).
--
-- The horizon chain starts at the origin, its first link, keyed by the
-- origin op's hash. Each later link is a decided horizon, keyed by its
-- proposal's hash, naming the link before it, with the electorate that
-- decided it; at most one holds after each link. One an exclusion undid no
-- longer holds, and stays as it was decided. An exclusion is kept as each
-- device it took out of the electorate after a horizon; a double signer as
-- its device, out of every electorate.
CREATE TABLE origin (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  manage TEXT NOT NULL,
  sealed INTEGER NOT NULL DEFAULT 0,
  frame_ms INTEGER CHECK (frame_ms BETWEEN 1 AND 1000),
  horizons TEXT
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
CREATE TABLE horizon (
  hash TEXT PRIMARY KEY,
  last_horizon TEXT,
  as_of INTEGER NOT NULL,
  cutline TEXT NOT NULL,
  heads TEXT NOT NULL,
  stores TEXT NOT NULL,
  managers TEXT NOT NULL,
  electorate TEXT NOT NULL,
  holds INTEGER NOT NULL DEFAULT 1
) WITHOUT ROWID;
CREATE UNIQUE INDEX horizon_after ON horizon (COALESCE(last_horizon, '')) WHERE holds = 1;
CREATE TABLE exclusion (
  last_horizon TEXT NOT NULL,
  device TEXT NOT NULL,
  PRIMARY KEY (last_horizon, device)
) WITHOUT ROWID;
CREATE TABLE double_signer (
  device TEXT PRIMARY KEY
) WITHOUT ROWID;
