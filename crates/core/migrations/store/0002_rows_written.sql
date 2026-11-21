-- The rows each applied op wrote, by table and key, from its changeset, with
-- the op's place in the shared order (a device of '' for none): a read of a
-- row as of a place finds the ops placed after it that wrote it as one range
-- of this key, and undoes their changes to it, newest first.
CREATE TABLE IF NOT EXISTS carbon_write (
  tbl TEXT NOT NULL,
  key TEXT NOT NULL,
  time INTEGER NOT NULL,
  device TEXT NOT NULL,
  hash TEXT NOT NULL,
  PRIMARY KEY (tbl, key, time, device, hash)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS carbon_write_by_op ON carbon_write (hash);
