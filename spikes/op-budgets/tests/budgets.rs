//! Whether fuel and VM steps can decide an op's outcome the same on every
//! device: each counts the same on every run of the same call, stops a call
//! that would never end, and grows with the work done, not the time it took.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use op_budgets::services::{CHAT, NOTES, measured, messages, numbered};
use op_budgets::{Budget, Host, Request, Stopped};
use rusqlite::{Connection, StatementStatus};
use serde_json::json;

// Every measured call, run on two fresh services, five times each, counts
// the same fuel and steps every time: on a fresh service, and again as the
// service grows, whether or not its instance yielded to the epoch meanwhile.
#[test]
fn a_call_counts_the_same_fuel_and_steps_on_every_run() {
  let host = Host::new(true);
  for call in measured() {
    let runs: Vec<_> = (0..2).map(|_| call.service(&host)).map(|service| (0..5).map(|_| service.ok(&call.request).counted()).collect::<Vec<_>>()).collect();
    assert_eq!(runs[0], runs[1], "{} {}: the same on a second device", call.built.name, call.label);
    assert!(runs[0][0].1 > 0, "{} {}: handling costs fuel", call.built.name, call.label);
  }
}

// A read's counts do not change from one run to the next, as a write's may
// as its table grows.
#[test]
fn a_read_counts_the_same_on_every_run_of_one_service() {
  let host = Host::new(true);
  for call in measured().into_iter().filter(|call| call.request.method == "GET") {
    let service = call.service(&host);
    let counts: Vec<_> = (0..3).map(|_| service.ok(&call.request).counted()).collect();
    assert!(counts.windows(2).all(|pair| pair[0] == pair[1]), "{} {}: {counts:?}", call.built.name, call.label);
  }
}

// A handler that computes forever stops when its fuel runs out, after using
// all of it; one given the fuel it needs finishes as though it had no
// budget, and one given half of it stops.
#[test]
fn fuel_stops_a_handler_that_never_ends() {
  let host = Host::new(true);
  let notes = NOTES.open(&host);
  let (answer, cost) = notes.handle(&Request::new("POST", "/spin", json!({"text": "spin"})), Budget { fuel: 50_000_000, steps: u64::MAX });
  assert_eq!(answer, Err(Stopped::OutOfFuel));
  assert_eq!(cost.fuel(), 50_000_000);
  let post = Request::new("POST", "/notes", json!({"text": "A note"}));
  let needed = notes.ok(&post).fuel();
  assert!(notes.handle(&post, Budget { fuel: needed, steps: u64::MAX }).0.is_ok(), "the fuel it needs");
  assert_eq!(notes.handle(&post, Budget { fuel: needed / 2, steps: u64::MAX }).0, Err(Stopped::OutOfFuel), "half");
}

// A statement that scans more rows than its budget allows stops, and the
// handler's call fails; the same call within budget answers.
#[test]
fn steps_stop_a_statement_that_scans_too_far() {
  let host = Host::new(true);
  let chat = CHAT.open(&host);
  chat.binding.run(&messages(10_000), &[]).unwrap();
  let list = Request::new("GET", "/messages", json!(null));
  let (answer, _) = chat.handle(&list, Budget { fuel: u64::MAX, steps: 50_000 });
  assert_eq!(answer, Err(Stopped::OutOfSteps));
  let (answer, cost) = chat.handle(&list, Budget { fuel: u64::MAX, steps: 10_000_000 });
  assert_eq!(answer.unwrap().as_array().map(Vec::len), Some(10_000));
  assert!(cost.steps > 50_000);
}

// What one statement costs, in VM steps, on a table of a given size.
fn steps(rows: u64, sql: &str) -> i32 {
  let connection = Connection::open_in_memory().unwrap();
  connection.execute_batch("CREATE TABLE item (id TEXT PRIMARY KEY, kind TEXT, price INTEGER, sku TEXT) WITHOUT ROWID; CREATE INDEX item_by_sku ON item (sku)").unwrap();
  connection.execute_batch(&numbered(rows, "INSERT INTO item SELECT 'i' || i, 'kind ' || (i % 10), i % 1000, printf('s%08d', i) FROM n")).unwrap();
  let mut statement = connection.prepare(sql).unwrap();
  let mut found = statement.query([]).unwrap();
  while found.next().unwrap().is_some() {}
  drop(found);
  statement.get_status(StatementStatus::VmStep)
}

// Looking a row up by key or index costs the same steps however large the
// table; a scan or a sort of an unindexed column costs steps for every row.
#[test]
fn steps_grow_with_the_rows_a_statement_visits_not_the_rows_it_holds() {
  let cases = [
    ("a lookup by key", "SELECT price FROM item WHERE id = 'i50'", false),
    ("a lookup by an index", "SELECT price FROM item WHERE sku = 's00000050'", false),
    ("a range of an index", "SELECT price FROM item WHERE sku BETWEEN 's00000050' AND 's00000059'", false),
    ("a filter on an unindexed column", "SELECT id FROM item WHERE price = 7", true),
    ("a sort of an unindexed column", "SELECT id FROM item ORDER BY price LIMIT 10", true),
  ];
  for (name, sql, scans) in cases {
    let (small, large) = (steps(1_000, sql), steps(100_000, sql));
    match scans {
      true => assert!(large > 50 * small, "{name}: {small} steps at 1,000 rows, {large} at 100,000"),
      false => assert_eq!(small, large, "{name}"),
    }
  }
}

// Counting every row of a table is one step, however many rows it walks:
// one VM step can do work that grows with the table, or with a value's size.
#[test]
fn a_count_of_every_row_is_one_step_however_many_rows_it_walks() {
  let sql = "SELECT count(*) FROM item";
  assert_eq!(steps(1_000, sql), steps(100_000, sql));
}

// A progress handler called every step is called once for each step the
// statement reports, so a budget it enforces counts what is measured here.
#[test]
fn a_progress_handler_counts_the_steps_a_statement_reports() {
  let connection = Connection::open_in_memory().unwrap();
  connection.execute_batch("CREATE TABLE item (id INTEGER PRIMARY KEY, price INTEGER)").unwrap();
  connection.execute_batch(&numbered(5_000, "INSERT INTO item SELECT i, i % 100 FROM n")).unwrap();
  let called = Arc::new(AtomicU64::new(0));
  let counting = Arc::clone(&called);
  connection
    .progress_handler(
      1,
      Some(move || {
        counting.fetch_add(1, Ordering::Relaxed);
        false
      }),
    )
    .unwrap();
  for sql in ["SELECT sum(price) FROM item", "SELECT id FROM item ORDER BY price LIMIT 5", "SELECT price FROM item WHERE id = 7"] {
    called.store(0, Ordering::Relaxed);
    let mut statement = connection.prepare(sql).unwrap();
    let mut found = statement.query([]).unwrap();
    while found.next().unwrap().is_some() {}
    drop(found);
    let reported = statement.get_status(StatementStatus::VmStep) as u64;
    assert_eq!(called.load(Ordering::Relaxed), reported, "{sql}");
  }
}

// Filling memory is one instruction, yet it costs a fuel for every byte it
// fills: unlike a VM step, no instruction does work fuel does not count.
#[test]
fn filling_memory_costs_a_fuel_for_every_byte_it_fills() {
  let mut config = wasmtime::Config::new();
  config.consume_fuel(true);
  let engine = wasmtime::Engine::new(&config).unwrap();
  let module = wasmtime::Module::new(&engine, r#"(module (memory 2048) (func (export "fill") (param i32) (memory.fill (i32.const 0) (i32.const 1) (local.get 0))))"#).unwrap();
  let fuel = |bytes: i32| {
    let mut store = wasmtime::Store::new(&engine, ());
    store.set_fuel(u64::MAX).unwrap();
    let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
    instance.get_typed_func::<i32, ()>(&mut store, "fill").unwrap().call(&mut store, bytes).unwrap();
    u64::MAX - store.get_fuel().unwrap()
  };
  assert_eq!(fuel(100_000_000) - fuel(1_000), 100_000_000 - 1_000);
}

// One step can build a value as long as SQLite allows, a gigabyte by
// default; a lower length limit refuses one longer, the same on every device,
// and so bounds the work any one step does on a value.
#[test]
fn a_length_limit_bounds_the_work_one_step_does_on_a_value() {
  let connection = Connection::open_in_memory().unwrap();
  // A text of 4 characters for every byte: zeros in hex, each replaced by two.
  let build = |bytes: u64| connection.query_row(&format!("SELECT length(replace(hex(zeroblob({bytes})), '0', 'ab'))"), [], |row| row.get::<_, i64>(0));
  assert_eq!(build(5_000_000).unwrap(), 20_000_000, "by default");
  connection.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 10_000_000).unwrap();
  assert!(build(5_000_000).unwrap_err().to_string().contains("too big"), "over the limit");
  assert_eq!(build(1_000_000).unwrap(), 4_000_000, "within it");
}
