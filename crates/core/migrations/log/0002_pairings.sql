-- The pairings under way on this device that were made in this channel, the
-- system's for a device asking to join an identity, each until it ends or
-- expires: its key, the identity whose node runs it (the asking device's own
-- key until it joins one), the pairing secret, its role and what it says
-- (asking to join, inviting, or answering one that asks), and when it expires.
-- An asking device's secret key is kept in its role until it joins.
CREATE TABLE IF NOT EXISTS carbon_pairing (
  key TEXT PRIMARY KEY,
  node TEXT NOT NULL,
  secret TEXT NOT NULL,
  role TEXT NOT NULL,
  expires INTEGER NOT NULL
) WITHOUT ROWID;
