-- A channel's log: every op this device received for the channel's services,
-- local calls and synced ops alike, written as it arrives, before it applies,
-- and never changed but that it gains the effects its first run made and its
-- seq. Each op names the service it is addressed to, and the op whose call
-- made it, its cause, when one service called another. Its seq is its
-- position in its device's p2panda log for the channel: a received op's, from
-- its signed header; one of this device's own, once p2panda has published it
-- and handed it back, so an own op with a seq is published.
CREATE TABLE IF NOT EXISTS carbon_oplog (
  hash TEXT PRIMARY KEY,
  time INTEGER NOT NULL,
  device TEXT,
  author TEXT,
  key TEXT NOT NULL,
  input TEXT NOT NULL,
  version TEXT NOT NULL,
  effects TEXT,
  service TEXT NOT NULL,
  cause TEXT,
  seq INTEGER
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS carbon_oplog_cause ON carbon_oplog (cause);

-- What last became of each op on this device, applied or refused, as its
-- service recorded it: what a cause's calls follow, what decides whether an
-- op is published, and whether a removal cuts off ops. A rewind that makes an
-- op pending again leaves it, until the op's next run settles.
CREATE TABLE IF NOT EXISTS carbon_outcome (
  hash TEXT PRIMARY KEY,
  outcome TEXT NOT NULL CHECK (outcome IN ('applied', 'refused'))
) WITHOUT ROWID;

-- Messages that failed the check every received op passes, kept as evidence
-- and never applied: keyed by their p2panda operation hash, since the op hash
-- they claim is unproven, with the signed operation, its p2panda author, when
-- it arrived and which check it failed.
CREATE TABLE IF NOT EXISTS carbon_error (
  operation TEXT PRIMARY KEY,
  author TEXT NOT NULL,
  arrived INTEGER NOT NULL,
  failed TEXT NOT NULL,
  signed TEXT NOT NULL
) WITHOUT ROWID;
