//! A store's cell hash: one 32-byte value standing for every cell its
//! service's tables hold, each cell a table, a row's key, a column and the
//! value there. It is a multiset hash over ristretto255: each cell hashes to
//! a point, and the store's hash is their sum, so a cell is added or taken
//! away by adding or subtracting its point, in any order. A null holds no
//! cell, so a column added to a table later, null in every row, changes
//! nothing.
//!
//! So an op's changeset gives the change it made to the hash on its own
//! (`delta`): an insert adds the new row's cells, a delete takes away the old
//! row's, an update swaps the cells of the columns it changed. A store's hash
//! as of any place is then the hash its service's setup left, plus the
//! change of each op applied up to there (`crate::ops::results`), with no
//! rebuild and no second copy of the store; and it equals the hash of its
//! tables read whole (`of_tables`), which a device checks a snapshot against.
//! The core's own tables and SQLite's are left out, as they are of the
//! changeset.
//!
//! Every replica running the same version holds the same tables, so a column
//! is named by its place in its table, and a value by its SQLite type and
//! bytes, exactly as the changeset holds it.

use std::iter::Sum;
use std::ops::{Add, Sub};

use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::traits::Identity;
use rusqlite::fallible_streaming_iterator::FallibleStreamingIterator;
use rusqlite::hooks::Action;
use rusqlite::session::{ChangesetItem, ChangesetIter};
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::Connection;

use crate::error::{Result, internal, sqlite};
use crate::hash::{from_hex, to_hex};
use crate::sql::authorizer::CORE;
use crate::store::changeset::{changed_row, key_text};

// A multiset hash of cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellHash(RistrettoPoint);

impl CellHash {
  // The hash of no cells.
  pub fn empty() -> CellHash {
    CellHash(RistrettoPoint::identity())
  }

  // Its 32 bytes, in hex, as a store keeps it.
  pub fn to_hex(&self) -> String {
    to_hex(self.0.compress().as_bytes())
  }

  // The hash hex text holds; text that holds none means the store no longer matches its own record.
  pub fn from_hex(text: &str) -> Result<CellHash> {
    let point = from_hex(text).and_then(|bytes| CompressedRistretto::from_slice(&bytes).ok()).and_then(|compressed| compressed.decompress());
    point.map(CellHash).ok_or_else(|| internal(format!("{text} is not a cell hash")))
  }
}

impl Add for CellHash {
  type Output = CellHash;
  fn add(self, other: CellHash) -> CellHash {
    CellHash(self.0 + other.0)
  }
}

impl Sub for CellHash {
  type Output = CellHash;
  fn sub(self, other: CellHash) -> CellHash {
    CellHash(self.0 - other.0)
  }
}

impl Sum for CellHash {
  fn sum<I: Iterator<Item = CellHash>>(hashes: I) -> CellHash {
    hashes.fold(CellHash::empty(), Add::add)
  }
}

// One cell's point: its table, its row's key, its column's place and its
// value, each length-prefixed so no two cells encode alike. A null is no cell.
fn cell(table: &str, key: &str, column: usize, value: ValueRef) -> CellHash {
  let (kind, bytes): (u8, Vec<u8>) = match value {
    ValueRef::Null => return CellHash::empty(),
    ValueRef::Integer(number) => (1, number.to_le_bytes().to_vec()),
    ValueRef::Real(number) => (2, number.to_bits().to_le_bytes().to_vec()),
    ValueRef::Text(text) => (3, text.to_vec()),
    ValueRef::Blob(blob) => (4, blob.to_vec()),
  };
  let mut hasher = blake3::Hasher::new_derive_key("carbondb cell hash");
  for part in [table.as_bytes(), key.as_bytes(), &(column as u64).to_le_bytes(), &[kind], &bytes] {
    hasher.update(&(part.len() as u64).to_le_bytes());
    hasher.update(part);
  }
  let mut uniform = [0u8; 64];
  hasher.finalize_xof().fill(&mut uniform);
  CellHash(RistrettoPoint::from_uniform_bytes(&uniform))
}

// The change a changeset makes to its store's hash.
pub fn delta(changeset: &[u8]) -> Result<CellHash> {
  let input: &mut dyn std::io::Read = &mut &changeset[..];
  let mut items = ChangesetIter::start_strm(&input).map_err(sqlite)?;
  let mut changed = CellHash::empty();
  while let Some(item) = items.next().map_err(sqlite)? {
    changed = changed + change(item).map_err(sqlite)?;
  }
  Ok(changed)
}

// The change one changed row makes: the cells it adds, less those it takes away.
fn change(item: &ChangesetItem) -> rusqlite::Result<CellHash> {
  let (op, row) = (item.op()?, changed_row(item)?);
  let cell_of = |column: usize, value: rusqlite::Result<ValueRef>| value.map_or(CellHash::empty(), |value| cell(&row.table, &row.key, column, value));
  let columns = 0..op.number_of_columns() as usize;
  Ok(match op.code() {
    Action::SQLITE_INSERT => columns.map(|column| cell_of(column, item.new_value(column))).sum(),
    Action::SQLITE_DELETE => CellHash::empty() - columns.map(|column| cell_of(column, item.old_value(column))).sum(),
    // An update holds a new value only for a column it changed, and the old one beside it.
    _ => columns.filter(|column| item.new_value(*column).is_ok()).map(|column| cell_of(column, item.new_value(column)) - cell_of(column, item.old_value(column))).sum(),
  })
}

// The hash of a store's tables read whole: every table but the core's own and SQLite's.
pub fn of_tables(connection: &Connection) -> Result<CellHash> {
  let listed = "SELECT name FROM pragma_table_list WHERE schema = 'main' AND type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND substr(name, 1, length(?1)) != ?1";
  let mut statement = connection.prepare(listed).map_err(sqlite)?;
  let tables = statement.query_map([CORE], |row| row.get::<_, String>(0)).map_err(sqlite)?.collect::<rusqlite::Result<Vec<String>>>().map_err(sqlite)?;
  tables.iter().map(|table| of_table(connection, table)).sum()
}

// The hash of one table's cells, each row named by its key's values in key order, as a changeset names it.
fn of_table(connection: &Connection, table: &str) -> Result<CellHash> {
  let mut keyed = connection.prepare("SELECT cid FROM pragma_table_info(?) WHERE pk > 0 ORDER BY pk").map_err(sqlite)?;
  let key_columns = keyed.query_map([table], |row| row.get::<_, i64>(0).map(|column| column as usize)).map_err(sqlite)?.collect::<rusqlite::Result<Vec<usize>>>().map_err(sqlite)?;
  let mut statement = connection.prepare(&format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""))).map_err(sqlite)?;
  let width = statement.column_count();
  let mut rows = statement.query([]).map_err(sqlite)?;
  let mut hash = CellHash::empty();
  while let Some(row) = rows.next().map_err(sqlite)? {
    let key = key_text(key_columns.iter().map(|column| row.get::<_, Sql>(*column)).collect::<rusqlite::Result<Vec<Sql>>>().map_err(sqlite)?);
    hash = hash + (0..width).map(|column| row.get_ref(column).map(|value| cell(table, &key, column, value))).sum::<rusqlite::Result<CellHash>>().map_err(sqlite)?;
  }
  Ok(hash)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::store::Store;

  // A store with a table of members, each with a role and a note.
  fn store() -> (tempfile::TempDir, Store) {
    let directory = crate::testing::directory();
    let store = Store::open(&directory.path().join("space.db"), crate::store::Synchronous::Normal).unwrap();
    store.run_batch("CREATE TABLE member (id TEXT PRIMARY KEY, role TEXT, note TEXT) WITHOUT ROWID").unwrap();
    (directory, store)
  }

  // Each write's changeset changes the hash by exactly what it did to the
  // tables, whatever it was, so the changes summed equal the tables read whole.
  #[test]
  fn the_changes_of_each_write_sum_to_the_hash_of_the_tables_read_whole() {
    let (_directory, store) = store();
    let writes = [
      "INSERT INTO member VALUES ('ann', 'member', NULL), ('bob', 'manager', 'hi')",
      "UPDATE member SET role = 'manager' WHERE id = 'ann'",
      "UPDATE member SET note = NULL WHERE id = 'bob'",
      "UPDATE member SET note = 'back' WHERE id = 'bob'",
      "DELETE FROM member WHERE id = 'ann'",
      "INSERT INTO member VALUES ('cy', 'member', x'00ff'), ('di', 'member', 1.5)",
      "UPDATE member SET id = 'dee' WHERE id = 'di'",
      "ALTER TABLE member ADD COLUMN joined INTEGER",
      "UPDATE member SET joined = 7 WHERE id = 'cy'",
    ];
    let mut running = CellHash::empty();
    for write in writes {
      let (_, changeset) = store.write(|store| store.run_batch(write)).unwrap();
      running = running + delta(&changeset).unwrap();
      assert_eq!(running, store.cell_hash().unwrap(), "after {write}");
    }
  }

  #[test]
  fn tables_holding_the_same_cells_hash_alike_and_any_difference_shows() {
    let hash_of = |rows: &str| {
      let (_directory, store) = store();
      store.run_batch(rows).unwrap();
      store.cell_hash().unwrap()
    };
    let same = hash_of("INSERT INTO member VALUES ('ann', 'member', NULL), ('bob', 'manager', 'hi')");
    assert_eq!(hash_of("INSERT INTO member VALUES ('bob', 'manager', 'hi'), ('ann', 'member', NULL)"), same, "the order rows went in counts for nothing");
    let differing = [
      ("another value", "INSERT INTO member VALUES ('ann', 'member', NULL), ('bob', 'manager', 'ho')"),
      ("the same text as a blob", "INSERT INTO member VALUES ('ann', 'member', NULL), ('bob', 'manager', CAST('hi' AS BLOB))"),
      ("values swapped between rows", "INSERT INTO member VALUES ('ann', 'manager', NULL), ('bob', 'member', 'hi')"),
      ("one row fewer", "INSERT INTO member VALUES ('bob', 'manager', 'hi')"),
    ];
    for (why, rows) in differing {
      assert_ne!(hash_of(rows), same, "{why}");
    }
    assert_eq!(hash_of("SELECT 1"), CellHash::empty(), "an empty table holds no cells");
  }

  #[test]
  fn a_hash_survives_its_hex() {
    let (_directory, store) = store();
    store.run_batch("INSERT INTO member VALUES ('ann', 'member', NULL)").unwrap();
    let hash = store.cell_hash().unwrap();
    assert_eq!(CellHash::from_hex(&hash.to_hex()).unwrap(), hash);
    assert!(CellHash::from_hex("not hex").is_err());
  }

  // What hashing costs an op that imports many rows, beside the write itself:
  // 10,000 rows of 3 cells, inserted in one write. A measurement, so ignored;
  // run it with `cargo test -p carbondb --release -- --ignored --nocapture cells::tests::what`.
  #[test]
  #[ignore = "measures time"]
  fn what_hashing_a_bulk_insert_costs_beside_the_write() {
    let (_directory, store) = store();
    let rows = 10_000;
    let started = std::time::Instant::now();
    let (_, changeset) = store.write(|store| store.run_batch(&format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {rows}) INSERT INTO member SELECT 'member ' || i, 'member', 'note ' || i FROM n"))).unwrap();
    let written = started.elapsed();
    let started = std::time::Instant::now();
    let changed = delta(&changeset).unwrap();
    let hashed = started.elapsed();
    assert_eq!(changed, store.cell_hash().unwrap());
    println!("{rows} rows of 3 cells: written in {written:?}, hashed in {hashed:?}, {:?} a cell", hashed / (rows * 3));
  }

}
