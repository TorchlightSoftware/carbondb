-- A service's pointers into its channel's log: the ops addressed to it, by
-- hash, with what sorts them in the shared order. The op itself is read from
-- the channel's log.
CREATE TABLE IF NOT EXISTS carbon_pointer (
  hash TEXT PRIMARY KEY,
  time INTEGER NOT NULL,
  device TEXT
) WITHOUT ROWID;

-- Results: what this device did with each op addressed to this service, keyed
-- by the op's hash. An op is applied, with its output, or not, an error or
-- denied, why being `[@error]`'s to keep; either way with the calls it made,
-- the tables and rows it read, and its changeset, its undo record, whose
-- tables are its write set; and the change its changeset made to the store's
-- cell hash (`crate::store::cells`), in hex. An op that did not apply rolled
-- its writes back, so its changeset is empty and changed no cell. Results
-- never leave this device, and a rewind replaces them. The pointers with no
-- result yet are pending.
CREATE TABLE IF NOT EXISTS carbon_result (
  hash TEXT PRIMARY KEY,
  outcome TEXT NOT NULL CHECK (outcome IN ('applied', 'error', 'denied')),
  output TEXT,
  calls TEXT NOT NULL,
  read_set TEXT NOT NULL DEFAULT '[]',
  changeset BLOB NOT NULL DEFAULT x'',
  cells TEXT NOT NULL
) WITHOUT ROWID;

-- The cell hash a store's kept results start from, in hex: what its
-- service's setup left its tables at, each setup adding the change its
-- changeset made, plus the changes of the ops pruned behind a horizon.
CREATE TABLE IF NOT EXISTS carbon_base (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  cells TEXT NOT NULL
) WITHOUT ROWID;
