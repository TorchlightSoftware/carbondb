-- The rows of the channel's services that ops of other services read through
-- `callsync`, kept on this device only: the store read, the row, the reader's
-- place in the shared order (a device of '' for none), the reader op and the
-- store it applies in. An op applied in the store read at an earlier place,
-- or undone there, that writes one of these rows re-runs the readers placed
-- after it, one range of this key. Written as each read ends, whatever the
-- store read is doing, so a reader later refused or undone leaves its record
-- behind, costing a re-run at most.
CREATE TABLE IF NOT EXISTS carbon_read (
  read_store TEXT NOT NULL,
  tbl TEXT NOT NULL,
  key TEXT NOT NULL,
  time INTEGER NOT NULL,
  device TEXT NOT NULL,
  reader TEXT NOT NULL,
  reader_store TEXT NOT NULL,
  PRIMARY KEY (read_store, tbl, key, time, device, reader)
) WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS carbon_read_by_reader ON carbon_read (reader);
