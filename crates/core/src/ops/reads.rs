//! Reads across services in a channel, through `callsync`: the ops that
//! changed a row after the reader's place, whose changes a read as of that
//! place undoes (`store::as_of`), and the record of who read it.
//!
//! Both indexes are keyed by table, key and place, so the writers or readers
//! of a row placed after a place are one range of the index, however many
//! there are before it.
//!
//! Each store indexes the rows its own ops wrote (`carbon_write`), and the
//! rows its own ops read in the channel's other stores (`carbon_read`): by
//! the store read, with the reader's place and a hash of the row as it read
//! it. An op's read records are kept during its run and written with its
//! result, applied or not (`crate::ops::results`), so a reader that failed
//! re-runs too should the row it read change; they are deleted as the reader
//! is undone. An op applied or undone in the store read at an earlier place,
//! which changes what a reader read, re-runs it: each store of the channel
//! is asked for its readers of the rows changed (`readers_of`).

use serde_json::{Value, json};

use crate::Db;
use crate::error::Result;
use crate::ops::pointers::Pointer;
use crate::store::changeset::Row;

// The op whose reads a call makes, by its place in the shared order, and the
// store it applies in: an op, and every `callsync` read made inside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
  pub place: Pointer,
  pub store: String,
}

// A row an op read through `callsync`: the store read, the row, and a hash
// of the row as the op read it, standing for its values.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadRecord {
  pub read_store: String,
  pub row: Row,
  pub row_hash: String,
}

// Index rows of one table row placed after (?, ?, ?) in the shared order;
// both indexes keep a device of '' for none.
const AFTER: &str = "tbl = ? AND key = ? AND (time, device, %hash) > (?, ?, ?)";

fn after(row: &Row, place: &Pointer, hash: &str) -> (String, Vec<Value>) {
  let params = vec![json!(row.table), json!(row.key), json!(place.time), json!(device(place)), json!(place.hash)];
  (AFTER.replace("%hash", hash), params)
}

// A place's device as the indexes key it.
fn device(place: &Pointer) -> &str {
  place.device.as_deref().unwrap_or_default()
}

// The changesets of the ops placed after a place that changed a row, newest
// first: undone in turn on the row as it is now, they leave it as it stood then.
pub fn later_changesets(db: &dyn Db, row: &Row, place: &Pointer) -> Result<Vec<Vec<u8>>> {
  let (after, params) = after(row, place, "hash");
  let sql = format!("SELECT changeset FROM carbon_result WHERE hash IN (SELECT hash FROM carbon_write WHERE {after}) ORDER BY time DESC, device DESC, hash DESC");
  // A changeset reads back through the JSON binding as an array of bytes.
  db.all(&sql, &params)?.into_iter().map(|found| Ok(serde_json::from_value(found["changeset"].clone())?)).collect()
}

// Record in the reader's store what it read, at its place; a row it read
// before stays recorded once, with the hash it last read.
pub fn record(store: &dyn Db, reader: &Pointer, records: &[ReadRecord]) -> Result<()> {
  records.iter().try_for_each(|read| {
    let params = [json!(read.read_store), json!(read.row.table), json!(read.row.key), json!(reader.time), json!(device(reader)), json!(reader.hash), json!(read.row_hash)];
    store.run("INSERT OR REPLACE INTO carbon_read (read_store, tbl, key, time, device, reader, row_hash) VALUES (?, ?, ?, ?, ?, ?, ?)", &params).map(|_| ())
  })
}

// The readers in a store placed after an op in the store read that read any
// of the rows it changed, each once, in the shared order: what it changed is
// what they should have seen.
pub fn readers_of(store: &dyn Db, read_store: &str, rows: &[Row], placed: &Pointer) -> Result<Vec<Pointer>> {
  let found = rows.iter().map(|row| {
    let (after, params) = after(row, placed, "reader");
    let sql = format!("SELECT reader AS hash, time, NULLIF(device, '') AS device FROM carbon_read WHERE read_store = ? AND {after}");
    store.all(&sql, &[[json!(read_store)].as_slice(), &params].concat())
  });
  let mut readers: Vec<Pointer> = found.collect::<Result<Vec<Vec<Value>>>>()?.into_iter().flatten().map(|row| Pointer::of(&row)).collect();
  readers.sort_by(|one, other| (one.time, &one.device, &one.hash).cmp(&(other.time, &other.device, &other.hash)));
  readers.dedup();
  Ok(readers)
}

// Every read a store's ops recorded, each with its reader's place: what a
// start checks again (`crate::calls::recovery`).
pub fn recorded(store: &dyn Db) -> Result<Vec<(Pointer, ReadRecord)>> {
  let rows = store.all("SELECT reader AS hash, time, NULLIF(device, '') AS device, read_store, tbl, key, row_hash FROM carbon_read ORDER BY time, device, reader", &[])?;
  let text = |row: &Value, column: &str| row[column].as_str().unwrap_or_default().to_string();
  Ok(rows.iter().map(|row| (Pointer::of(row), ReadRecord { read_store: text(row, "read_store"), row: Row { table: text(row, "tbl"), key: text(row, "key") }, row_hash: text(row, "row_hash") })).collect())
}

// Forget what readers read, as they are undone, in the same transaction.
pub fn forget(store: &dyn Db, readers: &[String]) -> Result<()> {
  store.run("DELETE FROM carbon_read WHERE reader IN (SELECT value FROM json_each(?))", &[json!(json!(readers).to_string())]).map(|_| ())
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;
  use crate::ops::{pointers, results};
  use crate::ops::results::OpResult;
  use crate::store::Store;
  use crate::store::changeset::{Change, change_to};

  // A service's store holding the core's tables and a `member` table.
  pub(crate) fn store(member: &str) -> (tempfile::TempDir, Store) {
    let directory = crate::testing::directory();
    let store = Store::open(&directory.path().join("identity.db"), crate::store::Synchronous::Normal).unwrap();
    store.migrate(crate::channels::service::MIGRATIONS).unwrap();
    store.run_batch(member).unwrap();
    (directory, store)
  }

  pub(crate) const MEMBER: &str = "CREATE TABLE member (id TEXT PRIMARY KEY, role TEXT) WITHOUT ROWID";

  pub(crate) fn place(hash: &str, time: u64) -> Pointer {
    Pointer { hash: hash.into(), time, device: None }
  }

  fn member(id: &str) -> Row {
    Row { table: "member".into(), key: json!([id]).to_string() }
  }

  // Apply an op at a place as dispatch does: its writes and its result committed together.
  pub(crate) fn apply(store: &Store, at: &Pointer, sql: &str) {
    pointers::write(store, at).unwrap();
    store.begin_write().unwrap();
    store.run_batch(sql).unwrap();
    let changeset = store.changeset().unwrap();
    results::record(store, &at.hash, &OpResult::applied(json!(null), json!([])), &[], &changeset, &[]).unwrap();
    store.end_write(true).unwrap();
  }

  // Ann is granted a role at 10 and loses it at 30; Bob joins at 20, applied
  // last. The ops after a place that changed a row come newest first,
  // whatever order they applied in.
  #[test]
  fn the_ops_after_a_place_that_changed_a_row_come_newest_first() {
    let (_directory, store) = store(MEMBER);
    apply(&store, &place("grant", 10), "INSERT INTO member VALUES ('ann', 'inviter')");
    apply(&store, &place("revoke", 30), "UPDATE member SET role = NULL WHERE id = 'ann'");
    apply(&store, &place("add bob", 20), "INSERT INTO member VALUES ('bob', NULL)");
    let text = |value: &str| Some(rusqlite::types::Value::Text(value.into()));
    let revoked = Change::Updated(vec![text("ann"), text("inviter")]);
    let cases = [("ann", 5, vec![revoked.clone(), Change::Inserted]), ("ann", 15, vec![revoked]), ("ann", 35, vec![]), ("bob", 15, vec![Change::Inserted]), ("bob", 25, vec![])];
    for (id, time, expected) in cases {
      let changes: Vec<Change> = later_changesets(&store, &member(id), &place("reader", time)).unwrap().iter().map(|changeset| change_to(changeset, &member(id)).unwrap().unwrap()).collect();
      assert_eq!(changes, expected, "{id} after {time}");
    }
  }

  // The steps of a statement's query plan.
  fn plan(db: &dyn Db, sql: &str, params: &[Value]) -> String {
    db.all(&format!("EXPLAIN QUERY PLAN {sql}"), params).unwrap().iter().map(|step| step["detail"].as_str().unwrap().to_string()).collect::<Vec<_>>().join("; ")
  }

  // However many ops wrote or read a row before a place, the ones after it
  // are one range of the index, never a scan of the row's whole history.
  #[test]
  fn the_writers_and_readers_of_a_row_after_a_place_are_one_range_of_their_index() {
    let (_directory, store) = store(MEMBER);
    let (after_writes, params) = after(&member("ann"), &place("reader", 5), "hash");
    let writers = plan(&store, &format!("SELECT hash FROM carbon_write WHERE {after_writes}"), &params);
    assert!(writers.contains("USING PRIMARY KEY (tbl=? AND key=? AND (time,device,hash)>(?,?,?))"), "{writers}");
    let (after_reads, params) = after(&member("ann"), &place("reader", 5), "reader");
    let readers = plan(&store, &format!("SELECT reader FROM carbon_read WHERE read_store = ? AND {after_reads}"), &[[json!("roles")].as_slice(), &params].concat());
    assert!(readers.contains("USING PRIMARY KEY (read_store=? AND tbl=? AND key=? AND (time,device,reader)>(?,?,?))"), "{readers}");
  }

  fn read(read_store: &str, row: Row) -> ReadRecord {
    ReadRecord { read_store: read_store.into(), row, row_hash: "h".into() }
  }

  #[test]
  fn readers_placed_after_a_change_to_a_row_they_read_are_found_once_each_in_the_store_they_read() {
    let (_directory, store) = store(MEMBER);
    record(&store, &place("early", 5), &[read("roles", member("ann")), read("roles", member("bob"))]).unwrap();
    record(&store, &place("late", 25), &[read("roles", member("ann")), read("roles", member("bob")), read("ledger", member("ann"))]).unwrap();
    record(&store, &place("other", 30), &[read("roles", member("carol"))]).unwrap();
    assert_eq!(readers_of(&store, "roles", &[member("ann"), member("bob")], &place("change", 20)).unwrap(), [place("late", 25)]);
    assert_eq!(recorded(&store).unwrap().len(), 6);
    forget(&store, &["late".to_string()]).unwrap();
    assert_eq!(readers_of(&store, "roles", &[member("ann")], &place("change", 20)).unwrap(), []);
    assert_eq!(readers_of(&store, "ledger", &[member("ann")], &place("change", 20)).unwrap(), []);
    assert_eq!(recorded(&store).unwrap().iter().map(|(reader, read)| (reader.hash.as_str(), read.row.key.as_str())).collect::<Vec<_>>(), [("early", r#"["ann"]"#), ("early", r#"["bob"]"#), ("other", r#"["carol"]"#)]);
  }
}
