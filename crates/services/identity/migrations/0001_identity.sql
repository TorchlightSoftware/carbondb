-- [identity]: the identity, named by its list's id, with its first device;
-- what it notes privately of each device that acts for it, which its list
-- says: its name and tags; and its invitations to a new device not yet
-- accepted, each with the name and tags the device will be noted with.
CREATE TABLE identity (
  id TEXT PRIMARY KEY,
  device TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE device (
  pubkey TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  tags TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE invitation (
  invitation TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  tags TEXT NOT NULL,
  invited_by TEXT NOT NULL,
  expires INTEGER NOT NULL
) WITHOUT ROWID;
