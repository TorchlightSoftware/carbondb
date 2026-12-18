//! One SQLite file, the store behind a space or the system database: its
//! connections, its transactions, the changeset each op's transaction records,
//! and the first system failure met on it.
//!
//! A store keeps one writer connection, on which one op's transaction runs at a
//! time. A session records the transaction's changes as a changeset: what a
//! rewind undoes, and the write set, the rows it changed by table and key;
//! watches re-run on their tables, since it holds only rows whose values
//! changed. The authorizer records the tables the
//! transaction's statements read, its read set. A call made inside an op runs under a
//! savepoint, so its writes roll back alone when it fails, and leave nothing in
//! the changeset. The op log, results and the core's migrations are left out of
//! it. The core's own tables move forward by migrations, applied when the file
//! opens and tracked in `carbon_migrations`.
//!
//! Each top-level GET opens its own read-only `Reader`, which in WAL mode sees
//! only committed state and records every table it reads, the read set a watch
//! re-runs on. Reads therefore never wait for a write, nor for each other. A
//! read through `callsync` reads as of the reader's place instead
//! (`store::as_of`), each row rebuilt from the changesets rewinds keep and read
//! on the store's scratch connection (`store::scratch`); SQLite checkpoints
//! the WAL as usual.
//!
//! A service's statements run inside a call window
//! (`crate::sql::call_window`); the core's own run outside one. Statements
//! are prepared fresh each time, never from a
//! cache, because the authorizer only runs when a statement is prepared.
//!
//! No statement waits for a lock: another process holding the file is a system
//! failure, like an I/O error or corruption, and it is recorded here so the
//! space stops whatever the statement's caller does with the error.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use rusqlite::session::{ConflictAction, Session, invert_strm};
use rusqlite::types::Value as Sql;
use rusqlite::fallible_iterator::FallibleIterator;
use rusqlite::{Batch, Connection, OpenFlags, params_from_iter};
use self_cell::self_cell;
use serde_json::{Map, Value};

pub use carbondb_service_bindings::Db;
use carbondb_service_bindings::migrations::{self, Migration};

pub mod as_of;
pub mod cells;
pub mod changeset;
pub(crate) mod scratch;

use crate::ops::reads::Reading;
use crate::sql::call_window::{CallWindow, Scoped, guard};
use crate::sql::Statements;
use as_of::AsOf;
use scratch::Scratch;
use crate::sql::authorizer::{Read, Shared, start_reading, stop_reading, unrecorded};
use crate::error::{Result, ServiceError, bad_request, is_system_failure, sqlite, system_failure};

// The core's own record of a space, which no rewind undoes.
const UNRECORDED: [&str; 5] = ["carbon_result", "carbon_write", "carbon_read", "carbon_base", MIGRATED];

// Where a file tracks the migrations of the core's own tables.
const MIGRATED: &str = "carbon_migrations";

// The first system failure met on a store's connections, shared with its readers.
pub(crate) type Failure = Rc<RefCell<Option<ServiceError>>>;

type Recording<'a> = RefCell<Option<Session<'a>>>;

self_cell!(
  // The writer connection, and the session recording the open write transaction.
  struct Writer {
    owner: Connection,
    #[not_covariant]
    dependent: Recording,
  }
);

pub struct Store {
  path: PathBuf,
  writer: Writer,
  access: Shared,
  failure: Failure,
  statements: Rc<Statements>,
  scratch: Rc<Scratch>,
  synchronous: Synchronous,
}

// How a file's commits reach the disk, by SQLite's `synchronous` setting:
// what `carbondb.toml`'s `[sqlite]` sets for every log and store on a
// device (`crate::config`), and what the system database always does. At
// `normal`, in WAL mode, a commit does not wait for the disk, and a power
// loss may lose the file's last commits, never corrupting it; what the
// device tells someone else is committed `on_disk` all the same. At `full`,
// every commit waits for the disk. A device's own setting: it changes what
// survives a power loss there, never what any replica computes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Synchronous {
  #[default]
  Normal,
  Full,
}

impl Synchronous {
  fn pragma(self) -> &'static str {
    match self {
      Synchronous::Normal => "PRAGMA synchronous = NORMAL",
      Synchronous::Full => "PRAGMA synchronous = FULL",
    }
  }
}

impl Store {
  // A file in WAL mode, its commits reaching the disk as `synchronous` says.
  pub fn open(path: &Path, synchronous: Synchronous) -> Result<Store> {
    let connection = Connection::open(path).map_err(sqlite)?;
    connection.busy_timeout(Duration::ZERO).map_err(sqlite)?;
    connection.execute_batch(synchronous.pragma()).map_err(sqlite)?;
    #[cfg(test)]
    tuning::apply(&connection)?;
    connection.pragma_update(None, "journal_mode", "wal").map_err(sqlite)?;
    connection.pragma_update(None, "foreign_keys", "on").map_err(sqlite)?;
    let access = guard(&connection)?;
    let failure = Failure::default();
    let scratch = Rc::new(Scratch::open(Rc::clone(&failure))?);
    let writer = Writer::new(connection, |_| RefCell::default());
    Ok(Store { path: path.to_path_buf(), writer, access, failure, statements: Rc::default(), scratch, synchronous })
  }

  // Run work whose commits must be on disk before the device tells anyone
  // of them: each commit it makes waits for the disk, which in WAL mode puts
  // every earlier commit of the file there too; then the file commits as its
  // setting says again. Made between transactions, since SQLite changes how
  // a file syncs only outside one.
  pub fn on_disk<T>(&self, work: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
    if self.synchronous == Synchronous::Full {
      return work(self);
    }
    batch(self.connection(), &self.failure, Synchronous::Full.pragma())?;
    let done = work(self);
    let restored = batch(self.connection(), &self.failure, self.synchronous.pragma());
    done.and_then(|done| restored.map(|_| done))
  }

  // SQLite's WAL checkpoint, waiting on no reader: whether every commit made
  // so far is now in the database file and on disk, which at NORMAL a
  // completed checkpoint syncs. A reader holding an older snapshot can leave
  // it short of the newest commits; a later checkpoint finishes them.
  pub fn checkpoint(&self) -> Result<bool> {
    let counts = self.connection().query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| Ok((row.get::<_, i64>(1)?, row.get::<_, i64>(2)?)));
    let (logged, checkpointed) = checked(&self.failure, counts)?;
    Ok(logged == checkpointed)
  }

  pub fn path(&self) -> &Path {
    &self.path
  }

  fn connection(&self) -> &Connection {
    self.writer.borrow_owner()
  }

  // The system failure met on this store, if any: the space must stop.
  pub fn failure(&self) -> Option<ServiceError> {
    self.failure.borrow().clone()
  }

  // Meet a system failure from outside the file, such as a space this one
  // reads having stopped: the space stops as for its own.
  pub(crate) fn fail(&self, failure: ServiceError) {
    self.failure.borrow_mut().get_or_insert(failure);
  }

  // Forget the failure once it is fixed by hand, as the space resumes.
  pub fn clear_failure(&self) {
    self.failure.borrow_mut().take();
  }

  // The hash of its service's tables read whole (`cells`).
  pub fn cell_hash(&self) -> Result<cells::CellHash> {
    cells::of_tables(self.connection())
  }

  // Open a write transaction and start recording its changes and the tables it reads.
  pub fn begin_write(&self) -> Result<()> {
    batch(self.connection(), &self.failure, "BEGIN IMMEDIATE")?;
    start_reading(&self.access);
    self.writer.with_dependent(|connection, recording| {
      let mut session = Session::new(connection).map_err(sqlite)?;
      session.table_filter(Some(|table: &str| !UNRECORDED.contains(&table)));
      session.attach(None::<&str>).map_err(sqlite)?;
      *recording.borrow_mut() = Some(session);
      Ok(())
    })
  }

  // End the write transaction, committing or rolling back, and stop recording
  // it. Its changeset is read before, with `changeset`.
  pub fn end_write(&self, commit: bool) -> Result<()> {
    stop_reading(&self.access);
    self.writer.with_dependent(|_, recording| recording.borrow_mut().take());
    batch(self.connection(), &self.failure, if commit { "COMMIT" } else { "ROLLBACK" })
  }

  // The open transaction's read set so far: the tables and rows its
  // statements read, leaving out the core's own record.
  pub fn read_set(&self) -> Vec<Read> {
    let mut access = self.access.lock().expect("access");
    access.read().iter().filter(|read| !UNRECORDED.contains(&read.table())).cloned().collect()
  }

  // The open transaction's changeset so far: the one place a session's
  // changes become bytes. The session reads the rows it changed to build it,
  // which is no read of the op's.
  pub fn changeset(&self) -> Result<Vec<u8>> {
    unrecorded(&self.access, || {
      self.writer.with_dependent(|_, recording| match recording.borrow_mut().as_mut() {
        Some(session) => {
          let mut bytes = vec![];
          session.changeset_strm(&mut bytes).map_err(sqlite).map(|_| bytes)
        }
        None => Ok(vec![]),
      })
    })
  }

  // Undo a committed changeset inside the open transaction by applying its
  // inverse. Undoing changesets newest first, back to an op, leaves the rows
  // they wrote as they stood before it, so the inverse never meets a row that
  // differs from what it expects; when it does, the space no longer matches
  // its own record, a system failure.
  pub fn undo(&self, changeset: &[u8]) -> Result<()> {
    let mut inverse = vec![];
    checked(&self.failure, invert_strm(&mut &changeset[..], &mut inverse))?;
    let input: &mut dyn std::io::Read = &mut &inverse[..];
    let applied = self.connection().apply_strm(input, None::<fn(&str) -> bool>, |_, _| ConflictAction::SQLITE_CHANGESET_ABORT);
    applied.map_err(|error| {
      let failure = system_failure(format!("Undoing a changeset met rows it did not write: {error}"));
      self.failure.borrow_mut().get_or_insert_with(|| failure.clone());
      failure
    })
  }

  // A call inside the open transaction starts here; its writes keep or roll back on their own.
  // Savepoints share one name: the innermost is always the one released or rolled back to.
  pub fn savepoint(&self) -> Result<()> {
    batch(self.connection(), &self.failure, "SAVEPOINT carbon_call")
  }

  // End the innermost savepoint, keeping its writes or undoing them.
  pub fn end_savepoint(&self, keep: bool) -> Result<()> {
    batch(self.connection(), &self.failure, if keep { "RELEASE carbon_call" } else { "ROLLBACK TO carbon_call; RELEASE carbon_call" })
  }

  // Run a synchronous write in one transaction: commit on success, roll back
  // on error. Returns its value and changeset.
  pub fn write<T>(&self, work: impl FnOnce(&Store) -> Result<T>) -> Result<(T, Vec<u8>)> {
    self.begin_write()?;
    let done = work(self).and_then(|value| Ok((value, self.changeset()?)));
    match done {
      Ok(done) => self.end_write(true).map(|_| done),
      Err(error) => {
        let _ = self.end_write(false);
        Err(error)
      }
    }
  }

  // A statement of the core's own whose parameters need SQLite's own types,
  // such as a changeset's bytes, which the JSON `Db` binding cannot carry.
  pub(crate) fn run_typed(&self, sql: &str, params: &[Sql]) -> Result<u64> {
    checked(&self.failure, self.connection().execute(sql, params_from_iter(params))).map(|changed| changed as u64)
  }

  // A read on its own connection, over a snapshot of committed state; a
  // system failure it meets stops this store's space.
  pub fn reader(&self) -> Result<Reader> {
    Reader::over(&self.path, Rc::clone(&self.failure), Rc::clone(&self.statements))
  }

  // A read through `callsync` as of the place of the op reading: each
  // statement reads its one row as it stood then (`as_of`).
  pub fn reader_as_of(&self, reading: Reading) -> Result<AsOf> {
    Ok(AsOf::over(self.reader()?, Rc::clone(&self.scratch), reading))
  }

  // Bring the core's own tables in this file up to date, in one transaction:
  // forward only, refusing a file that newer code has migrated.
  pub fn migrate(&self, migrations: &[Migration]) -> Result<()> {
    self.write(|store| migrations::apply(store, MIGRATED, migrations)).map(|_| ())
  }

  // Several statements with no parameters.
  pub fn run_batch(&self, sql: &str) -> Result<()> {
    batch(self.connection(), &self.failure, sql)
  }

  // The writer inside a service's call window.
  pub fn scoped(&self, window: CallWindow) -> Scoped<'_> {
    Scoped { connection: self.connection(), access: &self.access, failure: &self.failure, statements: &self.statements, window }
  }

  // Run the core's own reads on the writer, between or inside an op, without
  // their joining what the op read.
  pub(crate) fn unrecorded<T>(&self, work: impl FnOnce(&Store) -> T) -> T {
    unrecorded(&self.access, || work(self))
  }

}

impl Db for Store {
  fn run(&self, sql: &str, params: &[Value]) -> Result<u64> {
    run(self.connection(), &self.failure, sql, params)
  }

  fn all(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
    all(self.connection(), &self.failure, sql, params)
  }
}

// A GET's snapshot of committed state, recording what it reads.
pub struct Reader {
  connection: Connection,
  access: Shared,
  failure: Failure,
  statements: Rc<Statements>,
}

impl Reader {
  // A read of a file no store holds open here, over a snapshot of committed state.
  pub fn open(path: &Path) -> Result<Reader> {
    Reader::over(path, Failure::default(), Rc::default())
  }

  fn over(path: &Path, failure: Failure, statements: Rc<Statements>) -> Result<Reader> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(sqlite)?;
    connection.busy_timeout(Duration::ZERO).map_err(sqlite)?;
    let access = guard(&connection)?;
    batch(&connection, &failure, "BEGIN")?;
    start_reading(&access);
    Ok(Reader { connection, access, failure, statements })
  }

  // End the read and return what it read: the tables and rows it read.
  pub fn end(&self) -> Result<Vec<Read>> {
    let ended = batch(&self.connection, &self.failure, "COMMIT");
    let read = stop_reading(&self.access);
    ended.map(|_| read)
  }

  pub fn scoped(&self, window: CallWindow) -> Scoped<'_> {
    Scoped { connection: &self.connection, access: &self.access, failure: &self.failure, statements: &self.statements, window }
  }
}

// The tables reads read, in name order, which watches re-run on.
pub fn tables_read(reads: &[Read]) -> Vec<String> {
  let tables: std::collections::BTreeSet<String> = reads.iter().map(|read| read.table().to_string()).collect();
  tables.into_iter().collect()
}

impl Db for Reader {
  fn run(&self, sql: &str, params: &[Value]) -> Result<u64> {
    run(&self.connection, &self.failure, sql, params)
  }

  fn all(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
    all(&self.connection, &self.failure, sql, params)
  }
}

// A SQLite result as the core's, noting a system failure on the store.
pub(crate) fn checked<T>(failure: &Failure, result: rusqlite::Result<T>) -> Result<T> {
  result.map_err(|error| {
    let system = is_system_failure(&error);
    let error = sqlite(error);
    if system {
      failure.borrow_mut().get_or_insert_with(|| error.clone());
    }
    error
  })
}

pub(crate) fn batch(connection: &Connection, failure: &Failure, sql: &str) -> Result<()> {
  checked(failure, connection.execute_batch(sql))
}

// Run SQL as the `db` binding promises: one statement with its parameters, or
// several with none, as a migration holds. Returns the rows it changed.
pub(crate) fn run(connection: &Connection, failure: &Failure, sql: &str, params: &[Value]) -> Result<u64> {
  match params.is_empty() {
    true => each(connection, failure, sql),
    false => one(connection, failure, sql, params),
  }
}

// One statement with its parameters; several are refused before any runs.
fn one(connection: &Connection, failure: &Failure, sql: &str, params: &[Value]) -> Result<u64> {
  match connection.execute(sql, params_from_iter(params.iter().map(to_sql))) {
    Err(rusqlite::Error::MultipleStatement) => Err(bad_request("Several statements run only without parameters")),
    executed => checked(failure, executed).map(|changed| changed as u64),
  }
}

// Statements with no parameters, each prepared once the one before it has run,
// since it may name what that one created.
fn each(connection: &Connection, failure: &Failure, sql: &str) -> Result<u64> {
  let mut statements = Batch::new(connection, sql);
  let mut changed = None;
  while let Some(mut statement) = checked(failure, statements.next())? {
    changed = Some(changed.unwrap_or(0) + checked(failure, statement.execute([]))? as u64);
  }
  changed.ok_or_else(|| bad_request("No SQL statement to run"))
}

pub(crate) fn all(connection: &Connection, failure: &Failure, sql: &str, params: &[Value]) -> Result<Vec<Value>> {
  let mut statement = checked(failure, connection.prepare(sql))?;
  let columns: Vec<String> = statement.column_names().iter().map(|name| name.to_string()).collect();
  let rows = statement.query_map(params_from_iter(params.iter().map(to_sql)), |row| {
    let mut object = Map::new();
    for (index, column) in columns.iter().enumerate() {
      object.insert(column.clone(), from_sql(row.get(index)?));
    }
    Ok(Value::Object(object))
  });
  checked(failure, rows.and_then(|rows| rows.collect::<rusqlite::Result<Vec<Value>>>()))
}

// A JSON value as a SQLite value: strings and numbers bind directly, and only
// objects and arrays are stored as JSON text.
pub(crate) fn to_sql(value: &Value) -> Sql {
  match value {
    Value::Null => Sql::Null,
    Value::Bool(flag) => Sql::Integer(*flag as i64),
    Value::Number(number) => number.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(number.as_f64().unwrap_or_default())),
    Value::String(text) => Sql::Text(text.clone()),
    nested => Sql::Text(nested.to_string()),
  }
}

pub(crate) fn from_sql(value: Sql) -> Value {
  match value {
    Sql::Null => Value::Null,
    Sql::Integer(number) => Value::from(number),
    Sql::Real(number) => Value::from(number),
    Sql::Text(text) => Value::from(text),
    Sql::Blob(bytes) => Value::from(bytes),
  }
}

// The page size a test sets on every store this thread opens, to measure
// what it costs (`crate::testing::scenarios`); how commits reach the disk is
// the device's config instead (`Synchronous`). It applies before the file
// turns to WAL, while a new file's page size can still change.
#[cfg(test)]
pub(crate) mod tuning {
  use std::cell::Cell;

  use rusqlite::Connection;

  use crate::error::{Result, sqlite};

  thread_local! {
    static PAGE_SIZE: Cell<Option<u32>> = const { Cell::new(None) };
  }

  // Run something with every store opened meanwhile at this page size, or SQLite's own.
  pub fn with_page_size<T>(page_size: Option<u32>, run: impl FnOnce() -> T) -> T {
    PAGE_SIZE.set(page_size);
    let ran = run();
    PAGE_SIZE.set(None);
    ran
  }

  pub(super) fn apply(connection: &Connection) -> Result<()> {
    PAGE_SIZE.get().map_or(Ok(()), |page_size| connection.pragma_update(None, "page_size", page_size).map_err(sqlite))
  }
}

// Hold a store's file from another connection, as another process would.
#[cfg(test)]
pub(crate) fn hold_lock(path: &Path) -> Connection {
  let holder = Connection::open(path).unwrap();
  holder.execute_batch("BEGIN IMMEDIATE").unwrap();
  holder
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::store::changeset::{rows, tables};
  use serde_json::json;

  fn store() -> (tempfile::TempDir, Store) {
    let directory = crate::testing::directory();
    let store = Store::open(&directory.path().join("space.db"), Synchronous::Normal).unwrap();
    store
      .run_batch("CREATE TABLE message (id TEXT PRIMARY KEY, text TEXT) WITHOUT ROWID; CREATE TABLE member (id TEXT PRIMARY KEY) WITHOUT ROWID; CREATE TABLE carbon_result (hash TEXT PRIMARY KEY) WITHOUT ROWID")
      .unwrap();
    (directory, store)
  }

  fn texts(db: &dyn Db) -> Vec<Value> {
    db.all("SELECT id FROM message ORDER BY id", &[]).unwrap().into_iter().map(|row| row["id"].clone()).collect()
  }

  // How a store syncs its commits, as SQLite numbers it: 1 is NORMAL, 2 FULL.
  fn synchronous(store: &Store) -> Value {
    store.get("SELECT synchronous FROM pragma_synchronous", &[]).unwrap()["synchronous"].clone()
  }

  #[test]
  fn a_store_opened_with_a_page_size_set_for_a_test_takes_it_and_the_next_does_not() {
    let directory = crate::testing::directory();
    let tuned = tuning::with_page_size(Some(8192), || Store::open(&directory.path().join("tuned.db"), Synchronous::Normal).unwrap());
    let plain = Store::open(&directory.path().join("plain.db"), Synchronous::Normal).unwrap();
    let read = |store: &Store| store.get("SELECT page_size FROM pragma_page_size", &[]).unwrap()["page_size"].clone();
    assert_eq!((read(&tuned), read(&plain)), (json!(8192), json!(4096)));
  }

  // At `normal` a store commits without waiting for the disk, but on_disk
  // waits and then goes back to `normal`; at `full` every commit waits,
  // on_disk too, and it stays at `full`.
  #[test]
  fn a_store_commits_as_its_setting_says_and_on_disk_always_at_full() {
    let directory = crate::testing::directory();
    for (synchronous_set, set, during, after) in [(Synchronous::Normal, 1, 2, 1), (Synchronous::Full, 2, 2, 2)] {
      let store = Store::open(&directory.path().join(format!("{synchronous_set:?}.db")), synchronous_set).unwrap();
      store.run_batch("CREATE TABLE message (id TEXT PRIMARY KEY)").unwrap();
      assert_eq!(synchronous(&store), json!(set), "{synchronous_set:?} as it opens");
      let committing = store.on_disk(|store| store.run("INSERT INTO message (id) VALUES ('m1')", &[]).map(|_| synchronous(store))).unwrap();
      assert_eq!((committing, synchronous(&store)), (json!(during), json!(after)), "{synchronous_set:?} on disk, then after");
    }
  }

  #[test]
  fn a_checkpoint_tells_whether_every_commit_is_on_disk_and_a_reader_can_hold_it_short() {
    let (_directory, store) = store();
    store.run("INSERT INTO message (id) VALUES ('m1')", &[]).unwrap();
    assert!(store.checkpoint().unwrap());
    let reader = store.reader().unwrap();
    reader.get("SELECT id FROM message", &[]).unwrap();
    store.run("INSERT INTO message (id) VALUES ('m2')", &[]).unwrap();
    store.run("INSERT INTO message (id) VALUES ('m3')", &[]).unwrap();
    assert!(!store.checkpoint().unwrap(), "the reader's snapshot holds the newest commits back");
    reader.end().unwrap();
    assert!(store.checkpoint().unwrap());
  }

  // A case of `run`: its SQL and parameters, the rows it changed or the status
  // it failed with, and the messages left after it.
  type RunCase = (&'static str, &'static str, Vec<Value>, std::result::Result<u64, u16>, Vec<Value>);

  #[test]
  fn runs_one_statement_with_its_parameters_or_several_without_each_in_turn() {
    let cases: [RunCase; 5] = [
      ("one statement with its parameters", "INSERT INTO message (id) VALUES (?)", vec![json!("a")], Ok(1), vec![json!("a")]),
      (
        "several without, each prepared once the one before it has run",
        "CREATE TABLE extra (id TEXT PRIMARY KEY) WITHOUT ROWID; INSERT INTO extra (id) VALUES ('x'); INSERT INTO message (id) VALUES ('b'), ('c')",
        vec![],
        Ok(3),
        vec![json!("b"), json!("c")],
      ),
      ("several with parameters, refused before any runs", "INSERT INTO message (id) VALUES (?); INSERT INTO message (id) VALUES ('d')", vec![json!("a")], Err(400), vec![]),
      ("no statement", "", vec![], Err(400), vec![]),
      ("only a comment", "-- nothing to run", vec![], Err(400), vec![]),
    ];
    for (name, sql, params, expected, ids) in cases {
      let (_directory, store) = store();
      assert_eq!(store.run(sql, &params).map_err(|error| error.status), expected, "{name}");
      assert_eq!(texts(&store), ids, "{name}");
    }
  }

  #[test]
  fn a_write_reports_the_tables_whose_rows_it_changed_leaving_out_the_cores_own() {
    let (_directory, store) = store();
    store.run("INSERT INTO member (id) VALUES ('same')", &[]).unwrap();
    let (_, changeset) = store
      .write(|store| {
        store.run("INSERT INTO message (id, text) VALUES (?, ?)", &[json!("m1"), json!("hi")])?;
        store.run("UPDATE member SET id = 'same' WHERE id = 'same'", &[])?;
        store.run("DELETE FROM member WHERE id = 'nobody'", &[])?;
        store.run("INSERT INTO carbon_result (hash) VALUES ('h')", &[])?;
        store.all("SELECT * FROM member", &[])
      })
      .unwrap();
    assert_eq!(tables(&changeset).unwrap(), vec!["message"]);
  }

  #[test]
  fn a_write_reports_each_row_it_changed_by_its_table_and_key() {
    let (_directory, store) = store();
    store.run("INSERT INTO message (id, text) VALUES ('m2', 'old'), ('m3', 'gone')", &[]).unwrap();
    let (_, changeset) = store
      .write(|store| {
        store.run("INSERT INTO message (id, text) VALUES ('m1', 'new')", &[])?;
        store.run("UPDATE message SET text = 'edited' WHERE id = 'm2'", &[])?;
        store.run("DELETE FROM message WHERE id = 'm3'", &[])
      })
      .unwrap();
    let rows: Vec<(String, String)> = rows(&changeset).unwrap().into_iter().map(|row| (row.table, row.key)).collect();
    let expected = [("message", r#"["m1"]"#), ("message", r#"["m2"]"#), ("message", r#"["m3"]"#)];
    assert_eq!(rows, expected.map(|(table, key)| (table.to_string(), key.to_string())));
  }

  #[test]
  fn a_savepoint_rolled_back_leaves_nothing_in_the_changeset() {
    let (_directory, store) = store();
    store.begin_write().unwrap();
    store.run("INSERT INTO message (id) VALUES ('kept')", &[]).unwrap();
    store.savepoint().unwrap();
    store.run("INSERT INTO member (id) VALUES ('undone')", &[]).unwrap();
    store.end_savepoint(false).unwrap();
    assert_eq!(tables(&store.changeset().unwrap()).unwrap(), vec!["message"]);
    store.end_write(true).unwrap();
  }

  #[test]
  fn a_read_reports_the_tables_it_read_and_sees_only_committed_state() {
    let (_directory, store) = store();
    store.begin_write().unwrap();
    store.run("INSERT INTO message (id, text) VALUES ('m1', 'hi')", &[]).unwrap();
    let reader = store.reader().unwrap();
    let rows = reader.all("SELECT m.id FROM message m JOIN member p ON p.id = m.id", &[]).unwrap();
    assert_eq!((rows, tables_read(&reader.end().unwrap())), (vec![], vec!["member".to_string(), "message".to_string()]));
    store.end_write(true).unwrap();
    assert_eq!(store.reader().unwrap().get("SELECT text FROM message", &[]).unwrap(), json!({"text": "hi"}));
  }

  #[test]
  fn a_failed_write_rolls_back() {
    let (_directory, store) = store();
    let result = store.write(|store| {
      store.run("INSERT INTO message (id) VALUES ('m1')", &[])?;
      store.run("INSERT INTO message (id) VALUES ('m1')", &[])
    });
    assert_eq!(result.unwrap_err().status, 500);
    assert_eq!(texts(&store.reader().unwrap()), Vec::<Value>::new());
    assert_eq!(store.failure(), None);
  }

  #[test]
  fn a_savepoint_rolls_back_only_its_own_writes_at_any_depth() {
    let (_directory, store) = store();
    store.begin_write().unwrap();
    store.run("INSERT INTO message (id) VALUES ('outer')", &[]).unwrap();
    store.savepoint().unwrap();
    store.run("INSERT INTO message (id) VALUES ('kept')", &[]).unwrap();
    store.savepoint().unwrap();
    store.run("INSERT INTO message (id) VALUES ('undone')", &[]).unwrap();
    store.end_savepoint(false).unwrap();
    store.end_savepoint(true).unwrap();
    store.end_write(true).unwrap();
    assert_eq!(texts(&store.reader().unwrap()), vec![json!("kept"), json!("outer")]);
  }

  #[test]
  fn a_reader_cannot_write() {
    let (_directory, store) = store();
    assert!(store.reader().unwrap().run("INSERT INTO message (id) VALUES ('m1')", &[]).unwrap_err().message.contains("readonly"));
  }

  #[test]
  fn json_values_round_trip_through_sqlite() {
    let (_directory, store) = store();
    // An untyped column keeps each value's own type; a TEXT column would coerce numbers.
    store.run_batch("CREATE TABLE cell (id TEXT PRIMARY KEY, value)").unwrap();
    let cases = [json!("hello"), json!(42), json!(1.5), json!(null), json!({"nested": [1]})];
    for (index, value) in cases.iter().enumerate() {
      store.run("INSERT INTO cell (id, value) VALUES (?, ?)", &[json!(index.to_string()), value.clone()]).unwrap();
    }
    let values: Vec<Value> = store.reader().unwrap().all("SELECT value FROM cell ORDER BY id", &[]).unwrap().into_iter().map(|row| row["value"].clone()).collect();
    assert_eq!(values, vec![json!("hello"), json!(42), json!(1.5), json!(null), json!("{\"nested\":[1]}")]);
  }

  // Another process holding the file fails at once, and the store keeps the
  // failure whichever statement met it, a service's included.
  #[test]
  fn records_the_first_system_failure_met_on_any_statement() {
    let (directory, store) = store();
    let holder = hold_lock(&directory.path().join("space.db"));
    let window = CallWindow { service: true, op: None, account: None };
    let error = store.scoped(window).run("CREATE TABLE note (id TEXT PRIMARY KEY) WITHOUT ROWID", &[]).unwrap_err();
    assert_eq!((error.status, error.code.as_str()), (503, "SYSTEM_FAILURE"));
    assert_eq!(store.begin_write().unwrap_err().status, 503);
    drop(holder);
    assert_eq!(store.failure(), Some(error));
    assert!(store.run("INSERT INTO message (id) VALUES ('m1')", &[]).is_ok());
    assert!(store.failure().is_some_and(|failure| failure.status == 503));
  }
}
