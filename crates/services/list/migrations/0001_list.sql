-- [list]: its origin, naming its first author, whose key its id is the hash
-- of; and its authors, each with its p2panda key bundle when it has one, the
-- place of the op that listed it, and the device that revoked it, if one did.
CREATE TABLE origin (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  id TEXT NOT NULL,
  device TEXT NOT NULL
) WITHOUT ROWID;
CREATE TABLE author (
  device TEXT PRIMARY KEY,
  bundle TEXT,
  time INTEGER NOT NULL,
  listed_by TEXT NOT NULL,
  hash TEXT NOT NULL,
  revoked_by TEXT
) WITHOUT ROWID;
