-- Each op addressed to this service, from the moment the store points to it
-- in its channel's log, keyed by the op's hash: its place in the shared order
-- (time, device and hash), and what this device did with it. The op itself
-- is read from the channel's log.
--
-- An op is pending until a run settles it, and pending again when it is
-- reconsidered or a rewind undoes it. Its outcome is what last became of it:
-- applied, or not, an error or denied, why being `[@error]`'s to keep, with
-- the code of the error it failed with; none before its first run settles,
-- or once a rewind forgets it, and kept while it is reconsidered, until its
-- next run settles. It is what a cause's calls follow, what decides whether
-- an op is published, and whether a removal counts. It commits with the op's
-- writes, so no power loss keeps one without the other.
--
-- A settled op keeps its result: its output when it applied, the calls it
-- made, the tables and rows it read, and its changeset, its undo record,
-- whose tables are its write set; and the change its changeset made to the
-- store's cell hash (`crate::store::cells`), in hex. An op that did not apply
-- rolled its writes back, so its changeset is empty and changed no cell.
-- Results never leave this device. A rowid table, so a result with a long
-- output or changeset stays on its page, as the log's ops do (`carbon_oplog`).
CREATE TABLE IF NOT EXISTS carbon_result (
  hash TEXT PRIMARY KEY,
  time INTEGER NOT NULL,
  device TEXT,
  pending INTEGER NOT NULL DEFAULT 1,
  outcome TEXT CHECK (outcome IN ('applied', 'error', 'denied')),
  code TEXT,
  output TEXT,
  calls TEXT NOT NULL DEFAULT '[]',
  read_set TEXT NOT NULL DEFAULT '[]',
  changeset BLOB NOT NULL DEFAULT x'',
  cells TEXT
);

-- The pending ops in the shared order: the next to apply is the first.
CREATE INDEX IF NOT EXISTS carbon_result_pending ON carbon_result (time, device, hash) WHERE pending;

-- The cell hash a store's kept results start from, in hex: what its
-- service's setup left its tables at, each setup adding the change its
-- changeset made, plus the changes of the ops pruned behind a horizon.
CREATE TABLE IF NOT EXISTS carbon_base (
  one INTEGER PRIMARY KEY CHECK (one = 1),
  cells TEXT NOT NULL
) WITHOUT ROWID;
