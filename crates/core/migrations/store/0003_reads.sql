-- The rows of the channel's other services this store's ops read through
-- `callsync`, kept on this device only: the store read, the row, the reader
-- op's place in the shared order (a device of '' for none), the reader op,
-- and a hash of the row as the reader read it (`crate::store::as_of`). A read
-- made inside another, nested, is recorded as the first reader's. An op
-- applied in the store read at an earlier place, or undone there, that writes
-- one of these rows re-runs the readers placed after it, one range of this
-- key in each store of the channel (`crate::ops::reads`). Written with the
-- reader's result, whether it applied or not, and deleted as it is undone,
-- so no power loss keeps one without the other; a start compares each row
-- read with its hash, and re-runs the readers whose row changed.
CREATE TABLE IF NOT EXISTS carbon_read (
  read_store TEXT NOT NULL,
  tbl TEXT NOT NULL,
  key TEXT NOT NULL,
  time INTEGER NOT NULL,
  device TEXT NOT NULL,
  reader TEXT NOT NULL,
  row_hash TEXT NOT NULL,
  PRIMARY KEY (read_store, tbl, key, time, device, reader)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS carbon_read_by_reader ON carbon_read (reader);
