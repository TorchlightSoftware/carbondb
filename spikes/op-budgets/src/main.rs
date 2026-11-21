//! What honest handlers use of a fuel and step budget, how fast this machine
//! spends each, and what metering costs: the numbers a default budget is
//! chosen from. `cargo run --release -- [runs]`, by default 21 runs a call.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use op_budgets::services::{CHAT, NOTES, measured, numbered};
use op_budgets::{Budget, Cost, Host, Request};
use rusqlite::{Connection, StatementStatus};
use serde_json::json;

// The core's default timeout (crates/core/src/services/mod.rs).
const TIMEOUT: Duration = Duration::from_millis(200);

fn main() {
  let runs: usize = std::env::args().nth(1).map(|runs| runs.parse().expect("runs is a number")).unwrap_or(21);
  let (metered, unmetered) = (Host::new(true), Host::new(false));
  calls(&metered, &unmetered, runs);
  let fuel_rate = fuel_per_ms(&metered);
  let step_rate = steps_per_ms();
  one_step_work();
  progress_handler_overhead();
  defaults(fuel_rate, step_rate);
}

fn median<T: Ord + Copy>(mut values: Vec<T>) -> T {
  values.sort();
  values[values.len() / 2]
}

fn micros(duration: Duration) -> String {
  format!("{:.0}", duration.as_secs_f64() * 1e6)
}

// What each call uses, by median over its runs, and how long it takes with
// and without fuel metering.
fn calls(metered: &Host, unmetered: &Host, runs: usize) {
  println!("## What a call uses\n");
  println!("| Service | Language | Call | Fuel instantiating | Fuel handling | VM steps | µs metered | µs unmetered |");
  println!("|---|---|---|---|---|---|---|---|");
  for call in measured() {
    let measure = |host: &Host| -> Vec<Cost> {
      let service = call.service(host);
      service.ok(&call.request);
      (0..runs).map(|_| service.ok(&call.request)).collect()
    };
    let (with, without) = (measure(metered), measure(unmetered));
    let of = |costs: &[Cost], part: fn(&Cost) -> u64| median(costs.iter().map(part).collect());
    let elapsed = |costs: &[Cost]| micros(median(costs.iter().map(|cost| cost.elapsed).collect()));
    println!(
      "| {} | {} | {} | {} | {} | {} | {} | {} |",
      call.built.name,
      call.built.language,
      call.label,
      of(&with, |cost| cost.instantiate),
      of(&with, |cost| cost.handle),
      of(&with, |cost| cost.steps),
      elapsed(&with),
      elapsed(&without)
    );
  }
  println!();
}

// How much fuel this machine spends a millisecond: a JavaScript handler
// computing in a loop until its fuel runs out, and one reading a thousand
// rows into JSON.
fn fuel_per_ms(metered: &Host) -> f64 {
  println!("## Fuel a millisecond\n");
  println!("| Work | Fuel | ms | Fuel a ms |");
  println!("|---|---|---|---|");
  let notes = NOTES.open(metered);
  let spin = Request::new("POST", "/spin", json!({"text": "spin"}));
  let spun = median((0..5).map(|_| notes.handle(&spin, Budget { fuel: 2_000_000_000, steps: u64::MAX }).1.elapsed).collect());
  let chat = CHAT.open(metered);
  chat.binding.run(&op_budgets::services::messages(1000), &[]).unwrap();
  let list = Request::new("GET", "/messages", json!(null));
  let listed: Vec<Cost> = (0..11).map(|_| chat.ok(&list)).collect();
  let rows = [("JavaScript computing in a loop", 2_000_000_000u64, spun), ("chat GET /messages, 1000 held", median(listed.iter().map(Cost::fuel).collect()), median(listed.iter().map(|cost| cost.elapsed).collect()))];
  let mut rates = Vec::new();
  for (work, fuel, elapsed) in rows {
    let rate = fuel as f64 / (elapsed.as_secs_f64() * 1e3);
    rates.push(rate);
    println!("| {work} | {fuel} | {:.1} | {:.0} |", elapsed.as_secs_f64() * 1e3, rate);
  }
  println!();
  rates[0]
}

// A table of `rows` items, with an index on `sku`, and a table to copy them to.
fn items(rows: u64) -> Connection {
  let connection = Connection::open_in_memory().unwrap();
  connection.execute_batch("CREATE TABLE item (id TEXT PRIMARY KEY, kind TEXT, price INTEGER, sku TEXT) WITHOUT ROWID; CREATE INDEX item_by_sku ON item (sku); CREATE TABLE copy (id TEXT, price INTEGER)").unwrap();
  connection.execute_batch(&numbered(rows, "INSERT INTO item SELECT 'i' || i, 'kind ' || (i % 10), i % 1000, printf('s%08d', i) FROM n")).unwrap();
  connection
}

// A statement's VM steps and median time, read to its end.
fn statement(connection: &Connection, sql: &str) -> (u64, Duration) {
  let mut timings = Vec::new();
  let mut steps = 0;
  for _ in 0..7 {
    let mut statement = connection.prepare(sql).unwrap();
    let started = Instant::now();
    let mut found = statement.query([]).unwrap();
    while found.next().unwrap().is_some() {}
    drop(found);
    timings.push(started.elapsed());
    steps = statement.get_status(StatementStatus::VmStep) as u64;
  }
  (steps, median(timings))
}

// How many VM steps this machine runs a millisecond, by statement, on tables
// of growing size.
fn steps_per_ms() -> f64 {
  println!("## VM steps a millisecond\n");
  println!("| Statement | Rows held | VM steps | µs | Steps a ms |");
  println!("|---|---|---|---|---|");
  let statements = [
    ("lookup by key", "SELECT price FROM item WHERE id = 'i50'"),
    ("range of an index, 10 rows", "SELECT price FROM item WHERE sku BETWEEN 's00000050' AND 's00000059'"),
    ("filter on an unindexed column", "SELECT id FROM item WHERE price = 7"),
    ("sum of a column", "SELECT sum(price) FROM item"),
    ("sort of an unindexed column", "SELECT id FROM item ORDER BY price LIMIT 10"),
    ("group by an unindexed column", "SELECT kind, count(*) FROM item GROUP BY kind"),
    ("copy the 1% of rows a filter finds", "INSERT INTO copy SELECT id, price FROM item WHERE price < 10"),
    ("update the 0.1% of rows a filter finds", "UPDATE item SET kind = kind || '' WHERE price = 7"),
  ];
  let mut rates = Vec::new();
  for rows in [1_000, 100_000] {
    let connection = items(rows);
    for (name, sql) in statements {
      let (steps, elapsed) = statement(&connection, sql);
      let rate = steps as f64 / (elapsed.as_secs_f64() * 1e3);
      if rows == 100_000 && steps > 10_000 {
        rates.push(rate as u64);
      }
      println!("| {name} | {rows} | {steps} | {} | {:.0} |", micros(elapsed), rate);
    }
  }
  println!();
  median(rates) as f64
}

// Work one VM step does: counting a table, or building a long value.
fn one_step_work() {
  println!("## Work inside one step\n");
  println!("| Statement | VM steps | ms |");
  println!("|---|---|---|");
  let connection = items(1_000_000);
  for (name, sql) in [
    ("count(*), 1,000,000 rows", "SELECT count(*) FROM item".to_string()),
    ("a 20 MB text built", "SELECT length(replace(hex(zeroblob(5000000)), '0', 'ab'))".to_string()),
    ("a 200 MB text built", "SELECT length(replace(hex(zeroblob(50000000)), '0', 'ab'))".to_string()),
  ] {
    let (steps, elapsed) = statement(&connection, &sql);
    println!("| {name} | {steps} | {:.1} |", elapsed.as_secs_f64() * 1e3);
  }
  println!();
}

// What checking a step budget costs: a scan with and without a progress
// handler, at its period.
fn progress_handler_overhead() {
  println!("## What checking a step budget costs\n");
  println!("| Progress handler | µs for a sum over 1,000,000 rows |");
  println!("|---|---|");
  let connection = items(1_000_000);
  for period in [0, 1000, 100, 1] {
    let left = Arc::new(AtomicU64::new(u64::MAX));
    let checking = Arc::clone(&left);
    let handler = (period > 0).then_some(move || {
      checking.fetch_sub(1, Ordering::Relaxed);
      false
    });
    connection.progress_handler(period, handler).unwrap();
    let (_, elapsed) = statement(&connection, "SELECT sum(price) FROM item");
    let label = if period == 0 { "none".to_string() } else { format!("every {period} steps") };
    println!("| {label} | {} |", micros(elapsed));
  }
  println!();
}

// Budgets this machine spends in the core's default timeout.
fn defaults(fuel_rate: f64, step_rate: f64) {
  let ms = TIMEOUT.as_secs_f64() * 1e3;
  println!("## Spent in the default timeout of {ms:.0} ms\n");
  println!("| Budget | A ms | In {ms:.0} ms |");
  println!("|---|---|---|");
  println!("| fuel | {fuel_rate:.0} | {:.0} |", fuel_rate * ms);
  println!("| VM steps | {step_rate:.0} | {:.0} |", step_rate * ms);
}
