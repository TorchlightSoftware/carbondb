//! `[notes]`, the scripted test service. `POST [notes]/run` and `GET [notes]/run` run
//! the script in their input, step by step, so a test states what a handler
//! does as data:
//!
//!   {"insert": "a"}                                insert a note, its id drawn from the op
//!   {"replace": ["a", "b"]}                        change note a's text to b, or fail with a 404
//!   {"set": ["k", "b"]}                            set the text of the note keyed k to b, looking it up
//!                                                  by its key and inserting it when there is none
//!   {"delete": "a"}                                delete note a, or fail with a 404
//!   {"unless": "a", "do": [..]}                    run the steps in `do` only when no note says a
//!   {"read": true}                                 add the texts this handler sees to the output
//!   {"get": "k"}                                   add the text of the note keyed k, looked up by its
//!                                                  key, or null, to the output
//!   {"call": "POST [notes]/run", "input": {..}}    make a call, adding its answer to the output
//!   {"callsync": "GET [notes]/run", ..}            the same through `callsync`
//!   {"call": .., "catch": true}                    either, adding a failure's status instead of failing
//!   {"call": .., "expect": answer}                 either, failing with a 409 unless it answers `answer`
//!   {"effect": "fetch", "input": {..}}             ask for an effect, adding its output; `catch` and `expect` too
//!   {"query": "SELECT .."}                         run a statement of its own, adding its rows to the output
//!   {"fail": "why"}                                fail with a 409
//!   {"hang": true}                                 never settle, keeping the call for `hung`
//!
//! `GET [notes]/hang` never settles either. `GET [notes]/texts-of/a` answers
//! the texts `[a]` holds, read through `callsync`, and `GET [notes]/texts-of/a/b`
//! what `[a]` answers for `GET [a]/texts-of/b`, so a chain of reads across
//! services is one key, as a watch, which has no input, needs. A call `[notes]`
//! makes to another service must settle within `NOTES_TIMEOUT`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::error::{Result, conflict, not_found, unknown};
use crate::services::{Effects, Timeouts};
use crate::{Carbon, Db, HandlerContext, Service};

// `[notes]`'s timeout for `call`, unlike the default, so a test sees its own
// set the deadline of a call it makes.
pub const NOTES_TIMEOUT: Duration = Duration::from_millis(100);

thread_local! {
  // The calls `[notes]` left hanging, for a test to settle late.
  static HUNG: RefCell<Vec<Context>> = RefCell::default();
}

// The calls `[notes]` has left hanging since this was last asked.
pub fn hung() -> Vec<Context> {
  HUNG.with(|hung| hung.take())
}

fn hang(context: Context) {
  HUNG.with(|hung| hung.borrow_mut().push(context));
}

// The services tests script `[notes]` to call, none of which calls it back.
pub const NOTES_CALLS: [&str; 4] = ["other", "gauge", "jots", "loud"];

pub fn register_notes(carbon: &Rc<Carbon>) {
  register_script(carbon, "notes", &NOTES_CALLS);
}

// The scripted test service under a name of its own, with its own notes,
// declaring the services it calls.
pub fn register_script(carbon: &Rc<Carbon>, name: &str, calls: &[&str]) {
  register_script_making(carbon, name, calls, &[]);
}

// The scripted test service, declaring the services it calls and the effects
// it makes again on every run.
pub fn register_script_making(carbon: &Rc<Carbon>, name: &str, calls: &[&str], always: &[&str]) {
  carbon.register(Service { calls: named(calls), always: named(always), ..script(name) }).unwrap();
}

// The scripted test service as a package whose service.toml declares these
// effects and no other.
pub fn register_script_declaring(carbon: &Rc<Carbon>, name: &str, effects: &[&str]) {
  carbon.register(Service { effects: Effects::Declared(named(effects)), ..script(name) }).unwrap();
}

// The scripted test service under a name of its own, as host code, which may
// make any effect.
fn script(name: &str) -> Service {
  let setup = Rc::new(|db: Rc<dyn Db>| db.run("CREATE TABLE IF NOT EXISTS note (id TEXT PRIMARY KEY, text TEXT NOT NULL) WITHOUT ROWID", &[]).map(|_| ()));
  Service::replicated(name, &format!("{name}-v1"), Some("db"), Timeouts::default().with("call", NOTES_TIMEOUT), setup, Rc::new(notes))
}

fn named<T: FromIterator<String>>(names: &[&str]) -> T {
  names.iter().map(|name| name.to_string()).collect()
}

pub fn texts(db: &dyn Db) -> Result<Value> {
  let rows = db.all("SELECT text FROM note ORDER BY text", &[])?;
  Ok(Value::Array(rows.into_iter().map(|row| row["text"].clone()).collect()))
}

pub type Context = Rc<dyn HandlerContext>;

fn notes(context: Context) {
  if let Some(names) = context.resource().strip_prefix("/texts-of/").map(str::to_string) {
    return texts_of(context, &names);
  }
  match context.resource() {
    "/run" => {
      let script = context.input()["do"].as_array().cloned().unwrap_or_default();
      step(context, VecDeque::from(script), vec![])
    }
    "/texts" => {
      let result = seen(context.as_ref());
      let _ = context.settle(result);
    }
    "/hang" => hang(context),
    resource => {
      let _ = context.settle(Err(unknown(context.method(), resource)));
    }
  }
}

// Read the texts of the first service named through `callsync`, or what it
// answers for the names after it.
fn texts_of(context: Context, names: &str) {
  let key = match names.split_once('/') {
    Some((service, rest)) => format!("GET [{service}]/texts-of/{rest}"),
    None => format!("GET [{names}]/texts"),
  };
  let caller = Rc::clone(&context);
  context.callsync(&key, Value::Null, Box::new(move |result| {
    let _ = caller.settle(result);
  }));
}

// The texts a handler sees, by the plain name its service gives the table.
fn seen(db: &dyn Db) -> Result<Value> {
  let rows = db.all("SELECT text FROM note ORDER BY text", &[])?;
  Ok(Value::Array(rows.into_iter().map(|row| row["text"].clone()).collect()))
}

// A step that changes a note, which fails when there is no such note.
fn changed(rows: Result<u64>, text: &Value) -> Result<()> {
  match rows? {
    0 => Err(not_found(format!("No note {text}"))),
    _ => Ok(()),
  }
}

// Set a note's text by its key, as an edit looks up the one row it changes.
fn set(db: &dyn Db, key: &Value, text: &Value) -> Result<()> {
  let found = db.all("SELECT id FROM note WHERE id = ?", std::slice::from_ref(key))?;
  let sql = if found.is_empty() { "INSERT INTO note (text, id) VALUES (?, ?)" } else { "UPDATE note SET text = ? WHERE id = ?" };
  db.run(sql, &[text.clone(), key.clone()]).map(|_| ())
}

// A call's answer, failing with a 409 unless it is the one expected, when one is.
fn expect(value: Value, expected: Option<Value>) -> Result<Value> {
  match expected {
    Some(expected) if expected != value => Err(conflict(format!("Expected {expected}, and the call answered {value}"))),
    _ => Ok(value),
  }
}

// Run the rest of a script, then settle with what it gathered.
fn step(context: Context, mut script: VecDeque<Value>, mut output: Vec<Value>) {
  let Some(next) = script.pop_front() else {
    let _ = context.settle(Ok(json!(output)));
    return;
  };
  let done = if let Some(text) = next.get("insert") {
    // A GET has no op to draw an id from, and its `run` refuses before the id matters.
    let id = context.op().map(|op| op.id()).unwrap_or_default();
    context.run("INSERT INTO note (id, text) VALUES (?, ?)", &[json!(id), text.clone()]).map(|_| ())
  } else if let Some([from, to]) = next["replace"].as_array().map(Vec::as_slice) {
    changed(context.run("UPDATE note SET text = ? WHERE text = ?", &[to.clone(), from.clone()]), from)
  } else if let Some([key, text]) = next["set"].as_array().map(Vec::as_slice) {
    set(context.as_ref(), key, text)
  } else if let Some(text) = next.get("delete") {
    changed(context.run("DELETE FROM note WHERE text = ?", std::slice::from_ref(text)), text)
  } else if let Some(text) = next.get("unless") {
    let steps = next["do"].as_array().cloned().unwrap_or_default();
    seen(context.as_ref()).map(|texts| {
      if !texts.as_array().is_some_and(|texts| texts.contains(text)) {
        steps.into_iter().rev().for_each(|step| script.push_front(step));
      }
    })
  } else if next.get("read").is_some() {
    seen(context.as_ref()).map(|texts| output.push(texts))
  } else if let Some(key) = next.get("get") {
    context.get("SELECT text FROM note WHERE id = ?", std::slice::from_ref(key)).map(|row| output.push(row["text"].clone()))
  } else if let Some(sql) = next["query"].as_str() {
    context.all(sql, &[]).map(|rows| output.push(json!(rows)))
  } else if let Some(why) = next["fail"].as_str() {
    Err(conflict(why))
  } else if next.get("hang").is_some() {
    return hang(context);
  } else {
    let catch = next["catch"] == json!(true);
    let expected = next.get("expect").cloned();
    let caller = Rc::clone(&context);
    let answered: crate::Reply = Box::new(move |result| match result.and_then(|value| expect(value, expected)) {
      Ok(value) => {
        output.push(value);
        step(caller, script, output)
      }
      Err(error) if catch => {
        output.push(json!({"error": error.status}));
        step(caller, script, output)
      }
      Err(error) => {
        let _ = caller.settle(Err(error));
      }
    });
    return match (next["callsync"].as_str(), next["effect"].as_str()) {
      (Some(key), _) => context.callsync(key, next["input"].clone(), answered),
      (None, Some(name)) => context.effect(name, next["input"].clone(), answered),
      (None, None) => context.call(next["call"].as_str().unwrap(), next["input"].clone(), answered),
    };
  };
  match done {
    Ok(()) => step(context, script, output),
    Err(error) => {
      let _ = context.settle(Err(error));
    }
  }
}
