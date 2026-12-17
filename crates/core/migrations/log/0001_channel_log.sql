-- A channel's log: every op this device received for the channel's services,
-- local calls and synced ops alike, written as it arrives, before it applies,
-- and never changed but that it gains the effects its first run made and its
-- seq. Each op names the service it is addressed to, and the op whose call
-- made it, its cause, when one service called another. Its seq is its
-- position in its device's p2panda log for the channel: a received op's, from
-- its signed header; one of this device's own, once p2panda has published it
-- and handed it back, so an own op with a seq is published. A rowid table,
-- so an op with a long input stays on its page: a WITHOUT ROWID row over
-- about a quarter of a page spills into an overflow page of its own.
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
);
CREATE INDEX IF NOT EXISTS carbon_oplog_cause ON carbon_oplog (cause);

-- The horizon this device last pruned the channel's history behind, the op
-- that recorded it, and its `as_of` (`crate::ops::prune`): should it stop
-- holding, what was pruned is gone, and the channel stops here. A store
-- holding results of ops placed before its `as_of` that the log no longer
-- holds prunes them too.
CREATE TABLE IF NOT EXISTS carbon_pruned (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  horizon TEXT NOT NULL,
  op TEXT NOT NULL,
  as_of INTEGER NOT NULL
) WITHOUT ROWID;

-- This device's promise in each voting round on a horizon, by the horizon
-- it follows: the proposal it endorsed, kept before its endorsement goes
-- out, so it never endorses another after the same one, across restarts
-- (`crate::nodes::horizons`).
CREATE TABLE IF NOT EXISTS carbon_promise (
  last_horizon TEXT PRIMARY KEY,
  proposal TEXT NOT NULL
) WITHOUT ROWID;

-- Devices this device found endorsing two proposals after one horizon, with
-- the two signatures, kept until a horizon carries them as evidence.
CREATE TABLE IF NOT EXISTS carbon_evidence (
  device TEXT NOT NULL,
  last_horizon TEXT NOT NULL,
  evidence TEXT NOT NULL,
  PRIMARY KEY (device, last_horizon)
) WITHOUT ROWID;
