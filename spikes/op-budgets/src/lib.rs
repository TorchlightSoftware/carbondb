//! What an op's handler costs, counted the same way on every device: wasmtime
//! fuel for the work a component does itself, and SQLite VM steps for the
//! work its statements do. Host calls cost no fuel, so the two together are
//! the whole of a replay's work once side effects are recorded.
//!
//! A host of the core's `carbondb:service` world, kept to what a handler that
//! reads and writes its binding needs, runs the real built components: the
//! core's builtins and fixtures, and the JavaScript fixtures and chat service.
//! It configures wasmtime as the core does (`crates/core/src/wasm`), each call
//! in an instance of its own, adding fuel metering, and counts each
//! statement's VM steps (`SQLITE_STMTSTATUS_VM_STEP`). A budget stops a call
//! by fuel in the instance and by a progress handler in SQLite.

pub mod services;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fallible_iterator::FallibleIterator;
use rusqlite::types::{Value as Sql, ValueRef};
use rusqlite::{Batch, Connection, StatementStatus, params_from_iter};
use serde_json::{Map, Value, json};
use wasmtime::component::{Accessor, Component, ComponentType, InstancePre, Lift, Linker, Lower, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreContextMut, Trap};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
use wasmtime_wasi_http::{WasiHttpCtx, WasiHttpCtxView, WasiHttpView};

// How often the engine's epoch ticks, as the core's does.
const TICK: Duration = Duration::from_millis(10);

// How many VM steps SQLite runs between checks of a step budget: the budget's
// granularity.
pub const STEP_PERIOD: i32 = 1000;

// What a call may use: wasmtime fuel and SQLite VM steps.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
  pub fuel: u64,
  pub steps: u64,
}

impl Budget {
  pub const UNLIMITED: Budget = Budget { fuel: u64::MAX, steps: u64::MAX };
}

// What a call used: fuel instantiating its instance and handling the call,
// its statements' VM steps, and how long it took.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
  pub instantiate: u64,
  pub handle: u64,
  pub steps: u64,
  pub elapsed: Duration,
}

impl Cost {
  // The fuel the call used in all.
  pub fn fuel(&self) -> u64 {
    self.instantiate + self.handle
  }

  // What is counted the same on every device: everything but the time.
  pub fn counted(&self) -> (u64, u64, u64) {
    (self.instantiate, self.handle, self.steps)
  }
}

// Why a call ended without an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Stopped {
  OutOfFuel,
  OutOfSteps,
  Failed(String),
}

// An engine and linker as the core configures them, metering fuel when asked.
pub struct Host {
  engine: Engine,
  linker: Linker<Turn>,
  fuel: bool,
}

impl Host {
  pub fn new(fuel: bool) -> Host {
    let engine = engine(fuel);
    let linker = linker(&engine);
    Host { engine, linker, fuel }
  }
}

// An engine as the core configures it, its epoch ticking, metering fuel when asked.
fn engine(fuel: bool) -> Engine {
  let mut config = Config::new();
  config.wasm_component_model_async(true).epoch_interruption(true).consume_fuel(fuel);
  let engine = Engine::new(&config).expect("the configuration is valid");
  let ticking = engine.weak();
  std::thread::spawn(move || {
    while let Some(engine) = ticking.upgrade() {
      engine.increment_epoch();
      drop(engine);
      std::thread::sleep(TICK);
    }
  });
  engine
}

// A component of the repository, by its path from the repository's root.
pub fn component(path: &str) -> Vec<u8> {
  let at = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
  std::fs::read(&at).unwrap_or_else(|error| panic!("{path} is built: {error}"))
}

// A service's `sql` binding: its database, and what its statements count.
pub struct Binding {
  connection: Mutex<Connection>,
  // VM steps the current call's statements ran.
  steps: AtomicU64,
  // VM steps the current call may still run, checked every STEP_PERIOD.
  left: Arc<AtomicU64>,
}

impl Binding {
  pub fn in_memory() -> Arc<Binding> {
    let connection = Connection::open_in_memory().expect("an in-memory database opens");
    let left = Arc::new(AtomicU64::new(u64::MAX));
    let checking = Arc::clone(&left);
    let over = move || {
      let left = checking.load(Ordering::Relaxed);
      checking.store(left.saturating_sub(STEP_PERIOD as u64), Ordering::Relaxed);
      left < STEP_PERIOD as u64
    };
    connection.progress_handler(STEP_PERIOD, Some(over)).expect("a progress handler installs");
    Arc::new(Binding { connection: Mutex::new(connection), steps: AtomicU64::new(0), left })
  }

  // Start counting a call, under a step budget.
  fn begin(&self, steps: u64) {
    self.steps.store(0, Ordering::Relaxed);
    self.left.store(steps, Ordering::Relaxed);
  }

  fn stepped(&self) -> u64 {
    self.steps.load(Ordering::Relaxed)
  }

  fn out_of_steps(&self) -> bool {
    self.left.load(Ordering::Relaxed) < STEP_PERIOD as u64
  }

  // Run statements, with parameters for one; answers the rows changed.
  pub fn run(&self, sql: &str, params: &[Value]) -> Result<u64, String> {
    let connection = self.connection.lock().expect("never poisoned");
    let mut batch = Batch::new(&connection, sql);
    let mut changed = 0;
    while let Some(mut statement) = batch.next().map_err(text)? {
      let ran = statement.execute(params_from_iter(params.iter().map(sql_of)));
      self.steps.fetch_add(statement.get_status(StatementStatus::VmStep) as u64, Ordering::Relaxed);
      changed = ran.map_err(text)? as u64;
    }
    Ok(changed)
  }

  // The rows a query answers, as JSON objects.
  pub fn all(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>, String> {
    let connection = self.connection.lock().expect("never poisoned");
    let mut statement = connection.prepare(sql).map_err(text)?;
    let names: Vec<String> = statement.column_names().into_iter().map(String::from).collect();
    let mut rows = statement.query(params_from_iter(params.iter().map(sql_of))).map_err(text)?;
    let mut found = Vec::new();
    let read = loop {
      match rows.next() {
        Ok(Some(row)) => found.push(Value::Object(names.iter().enumerate().map(|(index, name)| (name.clone(), json_of(row.get_ref_unwrap(index)))).collect::<Map<_, _>>())),
        Ok(None) => break Ok(found),
        Err(error) => break Err(text(error)),
      }
    };
    drop(rows);
    self.steps.fetch_add(statement.get_status(StatementStatus::VmStep) as u64, Ordering::Relaxed);
    read
  }
}

fn text(error: impl std::fmt::Display) -> String {
  error.to_string()
}

fn sql_of(value: &Value) -> Sql {
  match value {
    Value::Null => Sql::Null,
    Value::Bool(flag) => Sql::Integer(*flag as i64),
    Value::Number(number) => number.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(number.as_f64().unwrap_or_default())),
    Value::String(text) => Sql::Text(text.clone()),
    other => Sql::Text(other.to_string()),
  }
}

fn json_of(value: ValueRef<'_>) -> Value {
  match value {
    ValueRef::Null => Value::Null,
    ValueRef::Integer(number) => json!(number),
    ValueRef::Real(number) => json!(number),
    ValueRef::Text(text) => json!(String::from_utf8_lossy(text)),
    ValueRef::Blob(bytes) => json!(bytes),
  }
}

// What an instance holds: its service's binding, the draws its op made, and
// WASI as closed as the core's.
pub struct Turn {
  binding: Arc<Binding>,
  // Which op of its service's this is, and how many draws it made.
  op: u64,
  draws: u64,
  wasi: WasiCtx,
  http: WasiHttpCtx,
  table: ResourceTable,
}

impl WasiView for Turn {
  fn ctx(&mut self) -> WasiCtxView<'_> {
    WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
  }
}

impl WasiHttpView for Turn {
  fn http(&mut self) -> WasiHttpCtxView<'_> {
    WasiHttpCtxView { ctx: &mut self.http, table: &mut self.table, hooks: Default::default() }
  }
}

#[allow(dead_code)]
#[derive(ComponentType, Lift, Lower, Clone, Copy, Debug)]
#[component(enum)]
#[repr(u8)]
enum Level {
  #[component(name = "debug")]
  Debug,
  #[component(name = "info")]
  Info,
  #[component(name = "warn")]
  Warn,
  #[component(name = "error")]
  Error,
}

fn params(text: &str) -> Result<Vec<Value>, String> {
  serde_json::from_str(text).map_err(|error| format!("A query's parameters are a JSON array: {error}"))
}

// Reaching another service or the outside world is recorded on the author
// and replayed elsewhere, so it costs a replay nothing here.
async fn unreachable() -> wasmtime::Result<(Result<String, String>,)> {
  Ok((Err(json!({"status": 501, "code": "NOT_IMPLEMENTED", "message": "This spike reaches no other service"}).to_string()),))
}

// What every instance links: the world's host imports, WASI, and HTTP.
fn linker(engine: &Engine) -> Linker<Turn> {
  let mut linker = Linker::new(engine);
  let mut host = linker.instance("carbondb:service/host@0.1.0").expect("the host instance links");
  host
    .func_wrap("run", |store: StoreContextMut<'_, Turn>, (sql, params_text): (String, String)| Ok((params(&params_text).and_then(|params| store.data().binding.run(&sql, &params)),)))
    .expect("run links");
  host
    .func_wrap("all", |store: StoreContextMut<'_, Turn>, (sql, params_text): (String, String)| {
      Ok((params(&params_text).and_then(|params| store.data().binding.all(&sql, &params)).map(|rows| Value::from(rows).to_string()),))
    })
    .expect("all links");
  host
    .func_wrap("draw", |mut store: StoreContextMut<'_, Turn>, (): ()| {
      let turn = store.data_mut();
      turn.draws += 1;
      Ok((Ok::<String, String>(format!("{:016x}{:016x}{:032x}", turn.op, turn.draws, 0)),))
    })
    .expect("draw links");
  host.func_wrap("log", |_store: StoreContextMut<'_, Turn>, (_level, _message): (Level, String)| Ok(())).expect("log links");
  for name in ["call", "callsync", "effect"] {
    host.func_wrap_concurrent(name, |_accessor: &Accessor<Turn>, (_key, _input): (String, String)| Box::pin(unreachable())).expect("reaching links");
  }
  wasmtime_wasi::p2::add_to_linker_async(&mut linker).expect("WASI 0.2 links");
  wasmtime_wasi::p3::add_to_linker(&mut linker).expect("WASI 0.3 links");
  wasmtime_wasi_http::p2::add_only_http_to_linker_async(&mut linker).expect("WASI 0.2 HTTP links");
  wasmtime_wasi_http::p3::add_to_linker(&mut linker).expect("WASI 0.3 HTTP links");
  linker
}

// A call as `handle` receives it. A write carries an op, whose time stops
// every clock the instance sees.
#[derive(Clone, Debug)]
pub struct Request {
  pub method: &'static str,
  pub resource: String,
  pub input: Value,
}

impl Request {
  pub fn new(method: &'static str, resource: impl Into<String>, input: Value) -> Request {
    Request { method, resource: resource.into(), input }
  }

  fn writes(&self) -> bool {
    self.method != "GET"
  }

  fn text(&self, binding: &str) -> String {
    let op = self.writes().then(|| json!({"key": format!("{} {}", self.method, self.resource), "input": self.input, "author": "ann", "device": "laptop", "version": "v1", "time": 1_700_000_000_000u64, "hash": format!("{:064x}", 7)}));
    json!({"method": self.method, "resource": self.resource, "input": self.input, "actor": {"identity": "ann", "device": "laptop"}, "op": op, "binding": binding}).to_string()
  }
}

// A service running on one engine, its database in memory.
pub struct Service {
  engine: Engine,
  fuel: bool,
  ready: InstancePre<Turn>,
  binding_name: String,
  pub binding: Arc<Binding>,
  // How many calls it has handled, so each op draws its own ids.
  ops: std::cell::Cell<u64>,
  runtime: tokio::runtime::Runtime,
}

impl Service {
  // A component compiled and linked, its `setup` run.
  pub fn open(host: &Host, bytes: &[u8], binding_name: &str) -> Service {
    let component = Component::new(&host.engine, bytes).expect("a component");
    let ready = host.linker.instantiate_pre(&component).expect("a component of the carbondb:service world");
    let runtime = tokio::runtime::Builder::new_current_thread().build().expect("a runtime");
    let service = Service { engine: host.engine.clone(), fuel: host.fuel, ready, binding_name: binding_name.into(), binding: Binding::in_memory(), ops: Default::default(), runtime };
    service.setup().expect("setup succeeds");
    service
  }

  fn store(&self, writes: bool, fuel: u64) -> Store<Turn> {
    let mut wasi = WasiCtx::builder();
    if writes {
      let stopped = Duration::from_millis(1_700_000_000_000);
      wasi.wall_clock(StoppedClock(stopped)).monotonic_clock(StoppedClock(stopped)).insecure_random_seed(7);
    }
    self.ops.set(self.ops.get() + 1);
    let turn = Turn { binding: Arc::clone(&self.binding), op: self.ops.get(), draws: 0, wasi: wasi.build(), http: WasiHttpCtx::new(), table: ResourceTable::new() };
    let mut store = Store::new(&self.engine, turn);
    store.set_epoch_deadline(1);
    store.epoch_deadline_async_yield_and_update(1);
    if self.fuel {
      store.set_fuel(fuel).expect("fuel is on");
    }
    store
  }

  fn setup(&self) -> Result<(), String> {
    let mut store = self.store(true, u64::MAX);
    self.runtime.block_on(async {
      let instance = self.ready.instantiate_async(&mut store).await.map_err(text)?;
      let setup = instance.get_typed_func::<(), (Result<(), String>,)>(&mut store, "setup").map_err(text)?;
      setup.call_async(&mut store, ()).await.map_err(text)?.0
    })
  }

  // Handle a call under a budget: its answer, or why it stopped, and what it used.
  pub fn handle(&self, request: &Request, budget: Budget) -> (Result<Value, Stopped>, Cost) {
    let mut store = self.store(request.writes(), budget.fuel);
    self.binding.begin(budget.steps);
    let started = Instant::now();
    let (answer, instantiate) = self.runtime.block_on(async {
      let instance = match self.ready.instantiate_async(&mut store).await {
        Ok(instance) => instance,
        Err(error) => return (Err(error), used(&store, budget.fuel)),
      };
      let instantiate = used(&store, budget.fuel);
      let handle = instance.get_typed_func::<(String,), (Result<String, String>,)>(&mut store, "handle").expect("the world exports handle");
      let request = request.text(&self.binding_name);
      let answer = store.run_concurrent(async |accessor| handle.call_concurrent(accessor, (request,)).await).await;
      (answer.and_then(|answered| answered), instantiate)
    });
    let elapsed = started.elapsed();
    let cost = Cost { instantiate, handle: used(&store, budget.fuel) - instantiate, steps: self.binding.stepped(), elapsed };
    (self.answer(answer.map(|answered| answered.0)), cost)
  }

  fn answer(&self, answered: wasmtime::Result<Result<String, String>>) -> Result<Value, Stopped> {
    match answered {
      Ok(Ok(text)) => Ok(serde_json::from_str(&text).expect("an answer is JSON")),
      Ok(Err(_)) | Err(_) if self.binding.out_of_steps() => Err(Stopped::OutOfSteps),
      Err(error) if error.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) => Err(Stopped::OutOfFuel),
      Ok(Err(text)) => Err(Stopped::Failed(text)),
      Err(error) => Err(Stopped::Failed(format!("{error:?}"))),
    }
  }

  // Handle a call with no budget, which must succeed.
  pub fn ok(&self, request: &Request) -> Cost {
    let (answer, cost) = self.handle(request, Budget::UNLIMITED);
    answer.unwrap_or_else(|stopped| panic!("{} {} succeeds: {stopped:?}", request.method, request.resource));
    cost
  }
}

// The fuel a store has used of what it was given.
fn used(store: &Store<Turn>, given: u64) -> u64 {
  store.get_fuel().map(|left| given - left).unwrap_or(0)
}

// A clock stopped at an op's time, as the core's.
struct StoppedClock(Duration);

impl wasmtime_wasi::HostWallClock for StoppedClock {
  fn resolution(&self) -> Duration {
    Duration::from_millis(1)
  }
  fn now(&self) -> Duration {
    self.0
  }
}

impl wasmtime_wasi::HostMonotonicClock for StoppedClock {
  fn resolution(&self) -> u64 {
    1_000_000
  }
  fn now(&self) -> u64 {
    self.0.as_nanos() as u64
  }
}
