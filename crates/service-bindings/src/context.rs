//! The handler context: what a service sees of each call made to it.

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::op::Op;

// The `db` binding: the service's own tables, inside an op's transaction or a
// GET's snapshot of committed state. Only a write may `run`. A `run` with no
// parameters may hold several statements, as a migration does.
pub trait Db {
  fn run(&self, sql: &str, params: &[Value]) -> Result<u64>;
  fn all(&self, sql: &str, params: &[Value]) -> Result<Vec<Value>>;

  // The first row, or null when there is none.
  fn get(&self, sql: &str, params: &[Value]) -> Result<Value> {
    Ok(self.all(sql, params)?.into_iter().next().unwrap_or(Value::Null))
  }
}

// Who is acting: the identity making the call, and the device it acts from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Actor {
  pub identity: Option<String>,
  pub device: Option<String>,
}

// How a call answers whoever made it, once.
pub type Reply = Box<dyn FnOnce(Result<Value>)>;

pub trait HandlerContext: Db {
  // The service call: what was asked of this service, with what input, by whom.
  fn method(&self) -> &str;
  fn resource(&self) -> &str;
  fn input(&self) -> &Value;
  fn actor(&self) -> &Actor;

  // The op the call writes within, with its ids and randomness; none for a GET.
  fn op(&self) -> Option<&Op>;

  // Make a call by its service key, as the same actor. A call to this service
  // runs within the op, sees its writes, and when it fails only its own writes
  // roll back. A call to another service, named in this service's channel, is
  // a message to it, the `call` effect: made once, on the op's first run, its
  // answer recorded and replayed; a write it makes stays when this op is later
  // refused. It answers through `reply`, now or later.
  fn call(self: Rc<Self>, key: &str, input: Value, reply: Reply);

  // Make a call by its service key consistently with this op's place in its
  // channel's shared order. A call to this service is as `call`. A write to
  // another service is the `call` effect bound to this op, which it follows:
  // undone when this op is. A read of another service runs on every run, as of
  // this op's place, once that service has applied every op before it; each
  // statement looks up one row by its whole key, and an op applied there later
  // at an earlier place, changing a row it read, runs this op again.
  fn callsync(self: Rc<Self>, key: &str, input: Value, reply: Reply);

  // Make an effect by name: something outside this service's own tables. On
  // an op's first run the effect is made and its output, success or failure,
  // recorded with the op; every replay gets the recorded output instead, unless
  // the service declares the effect `replicate = "always"`. A replay asking for
  // more effects than its first run made gets an unreachable failure.
  fn effect(self: Rc<Self>, name: &str, input: Value, reply: Reply);

  // Settle the call, once.
  fn settle(&self, result: Result<Value>) -> Result<()>;
}

// A handler context as a service's handlers pass it around.
pub type Context = Rc<dyn HandlerContext>;

// Settle a call with what its handler answers; a second answer is dropped.
pub fn settle(context: &Context, result: Result<Value>) {
  let _ = context.settle(result);
}

// Make an effect, then, if it succeeded, settle the call with what `then`
// makes of its output.
pub fn after(context: &Context, name: &str, input: Value, then: impl FnOnce(&Context, Value) -> Result<Value> + 'static) {
  let caller = Rc::clone(context);
  let reply: Reply = Box::new(move |output| {
    let finished = output.and_then(|output| then(&caller, output));
    settle(&caller, finished)
  });
  Rc::clone(context).effect(name, input, reply)
}

// A Rust service as its crate exports it: the `setup` that sets up its schema
// on every open, and its entry point. What it asks of the host, its name,
// binding, quota and effects, is in the service.toml its package carries.
pub struct Package {
  pub setup: fn(&dyn Db) -> Result<()>,
  pub entry: fn(Rc<dyn HandlerContext>),
}
