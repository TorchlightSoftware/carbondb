//! `[@error]`, the core's own local service: every error on this device in
//! its channel, kept in its own store, for the app to tell its user and
//! re-issue what failed. The runtime writes each entry as it happens, as one
//! more place an op's outcome goes beside its service's store, and a watch on
//! `[@error]` runs again when one is written, as on any store. Two kinds land
//! here:
//!
//! - **An op that did not apply here**, an error or denied, keyed by its hash,
//!   written before its store keeps its result, so a crash in between leaves
//!   the op pending to run again. It is listed with its row in the channel's
//!   log, input included, which never changes once logged, so reading it
//!   needs no watching. An op a later run applies stays listed, reverted,
//!   with when this device applied it, until it fails again.
//! - **A message that failed the check** every received op passes, which
//!   never became an op (`crate::nodes::receive`): keyed by its p2panda
//!   operation hash, since the op hash it claims is unproven, with its p2panda
//!   author, when it arrived and the signed operation, kept as evidence.
//!
//! Each entry says who made it, `by`: `core`, which refused an op before or
//! instead of its handler, or failed a message, or the service whose handler
//! failed the op, as its channel names it (`[notes]`, `[@carbon]`). No
//! service fails with a code only the core gives (`crate::error::RESERVED`).
//! Entries are this device's own record and never leave it. It answers GETs
//! only; the app decides what to do with each entry.
//!
//! - `GET [@error]/all`: every entry, the ops in the shared order, then the
//!   messages as they arrived.
//! - `GET [@error]/service/:name`: those of the ops addressed to the service
//!   its channel names `[name]`.

use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::calls::service_call::ServiceCall;
use crate::carbon::Carbon;
use crate::channels::channel::Channel;
use crate::calls::watch::WatchId;
use crate::error::{PROTOCOL_ERROR, Result, ServiceError};
use crate::ops::clock::wall;
use crate::ops::oplog;
use crate::services::Service;
use crate::store::changeset::tables;
use crate::{Db, HandlerContext, Op, Routing};

// The name `[@error]`'s package goes by, and its store's in each channel.
pub const PACKAGE: &str = "error";

// Who an entry the core made says made it.
const CORE: &str = "core";

// Its one table, set up in every channel's `[@error]` store.
const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS error (
  hash TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK (kind IN ('op', 'message')),
  made_by TEXT NOT NULL CHECK (made_by IN ('core', 'service')),
  error TEXT NOT NULL,
  author TEXT,
  arrived INTEGER,
  signed TEXT,
  reverted INTEGER,
  CHECK ((kind = 'message') = (signed IS NOT NULL)),
  CHECK (kind = 'op' OR reverted IS NULL)
) WITHOUT ROWID";

// Who made an error: the core, or the service whose handler failed the op,
// listed as its channel names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
  Core,
  Service,
}

// A message that failed the receive check, as it arrived.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
  pub operation: String,
  pub author: String,
  pub arrived: u64,
  pub failed: String,
  pub signed: String,
}

// An entry as `[@error]` lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Entry {
  Op {
    #[serde(flatten)]
    op: Op,
    service: String,
    cause: Option<String>,
    by: String,
    error: ServiceError,
    reverted: Option<u64>,
  },
  Message {
    hash: String,
    author: String,
    arrived: u64,
    signed: String,
    by: String,
    error: ServiceError,
  },
}

// A write to a channel's `[@error]`, whose watches run again once the op it
// notes has settled.
pub(crate) struct Noted {
  space: String,
  tables: Vec<String>,
}

// `[@error]` as the core registers it.
pub fn service() -> Service {
  Service { setup: Rc::new(|db: Rc<dyn Db>| db.run(SCHEMA, &[]).map(|_| ())), ..Service::core(PACKAGE, entry) }
}

fn entry(call: Rc<ServiceCall>) {
  let listed = match (call.call.method(), call.call.resource.strip_prefix("/service/")) {
    ("GET", Some(service)) => listed(&call, Some(service)),
    ("GET", None) if call.call.resource == "/all" => listed(&call, None),
    _ => Err(call.call.unknown()),
  };
  let _ = call.settle(listed.map(|entries| json!(entries)));
}

// The entries in the call's channel: every one, or those of the ops addressed to one service.
fn listed(call: &ServiceCall, service: Option<&str>) -> Result<Vec<Entry>> {
  let rows = call.all("SELECT hash, kind, made_by, error, author, arrived, signed, reverted FROM error ORDER BY arrived, hash", &[])?;
  let (ops, messages): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|row| row["kind"] == "op");
  let hashes: Vec<String> = ops.iter().map(|row| text(row, "hash")).collect();
  let logged = oplog::rows_of(call.space().channel.log(), &hashes)?;
  let of_ops = logged.into_iter().filter_map(|row| ops.iter().find(|kept| kept["hash"] == json!(row.op.hash)).map(|kept| op_entry(row, kept)));
  let of_messages = messages.into_iter().filter(|_| service.is_none()).map(message_entry);
  let entries = of_ops.chain(of_messages).collect::<Result<Vec<Entry>>>()?;
  Ok(entries.into_iter().filter(|entry| service.is_none_or(|service| matches!(entry, Entry::Op { service: addressed, .. } if addressed == service))).collect())
}

fn op_entry(row: oplog::LogRow, kept: &Value) -> Result<Entry> {
  let service = row.service()?;
  let by = match serde_json::from_value(kept["made_by"].clone())? {
    By::Core => CORE.to_string(),
    By::Service => format!("[{service}]"),
  };
  Ok(Entry::Op { op: row.op, service, cause: row.cause, by, error: parsed(kept)?, reverted: kept["reverted"].as_u64() })
}

fn message_entry(kept: &Value) -> Result<Entry> {
  let arrived = kept["arrived"].as_u64().unwrap_or_default();
  Ok(Entry::Message { hash: text(kept, "hash"), author: text(kept, "author"), arrived, signed: text(kept, "signed"), by: CORE.to_string(), error: parsed(kept)? })
}

// Note that an op did not apply here, with why and who said so, replacing what an earlier run noted, reverted or not.
pub fn record(db: &dyn Db, hash: &str, by: By, error: &ServiceError) -> Result<()> {
  db.run("INSERT OR REPLACE INTO error (hash, kind, made_by, error) VALUES (?, 'op', ?, ?)", &[json!(hash), json!(by), json!(error.to_text())]).map(|_| ())
}

// Note a message that failed the receive check, once.
pub fn record_message(db: &dyn Db, message: &Message) -> Result<()> {
  let error = ServiceError::new(400, PROTOCOL_ERROR, format!("A message from {} failed the check every received op passes: {}", message.author, message.failed)).with_details(json!({"failed": message.failed}));
  db.run(
    "INSERT OR IGNORE INTO error (hash, kind, made_by, error, author, arrived, signed) VALUES (?, 'message', 'core', ?, ?, ?, ?)",
    &[json!(message.operation), json!(error.to_text()), json!(message.author), json!(message.arrived), json!(message.signed)],
  )
  .map(|_| ())
}

// Note that an op whose error stood applied here at a time: its error is reverted.
pub fn revert(db: &dyn Db, hash: &str, at: u64) -> Result<()> {
  db.run("UPDATE error SET reverted = ? WHERE hash = ? AND kind = 'op' AND reverted IS NULL", &[json!(at), json!(hash)]).map(|_| ())
}

// Drop the entries of other devices' ops pruned behind a horizon (`crate::ops::prune`).
pub fn forget(db: &dyn Db, hashes: &[String]) -> Result<()> {
  db.run("DELETE FROM error WHERE kind = 'op' AND hash IN (SELECT value FROM json_each(?))", &[json!(json!(hashes).to_string())]).map(|_| ())
}

// Why an op did not apply here, and who said so, while that stands.
pub fn of(db: &dyn Db, hash: &str) -> Result<Option<(By, ServiceError)>> {
  let row = db.get("SELECT made_by, error FROM error WHERE hash = ? AND kind = 'op' AND reverted IS NULL", &[json!(hash)])?;
  match row.is_null() {
    true => Ok(None),
    false => Ok(Some((serde_json::from_value(row["made_by"].clone())?, parsed(&row)?))),
  }
}

fn parsed(row: &Value) -> Result<ServiceError> {
  Ok(serde_json::from_str(row["error"].as_str().unwrap_or("null"))?)
}

fn text(row: &Value, column: &str) -> String {
  row[column].as_str().unwrap_or_default().to_string()
}

impl Carbon {
  // Note in a channel's `[@error]` what became of an op there: one that did
  // not apply is listed with why and who said so; one that applied reverts
  // the error it had, written only when one stood. Its watches wait for `noted`.
  pub(crate) fn note_outcome(self: &Rc<Self>, channel: &Rc<Channel>, hash: &str, failed: Option<(By, &ServiceError)>) -> Result<Option<Noted>> {
    let space = self.local_store(channel, PACKAGE)?;
    let store = space.store();
    if failed.is_none() && of(store, hash)?.is_none() {
      return Ok(None);
    }
    let (_, changeset) = store.write(|db| match failed {
      Some((by, error)) => record(db, hash, by, error),
      None => revert(db, hash, wall()),
    })?;
    Ok(Some(Noted { space: space.id.clone(), tables: tables(&changeset)? }))
  }

  // Drop from a channel's `[@error]` the entries of ops pruned behind a horizon, and run its watches again.
  pub(crate) fn forget_errors(self: &Rc<Self>, channel: &Rc<Channel>, hashes: &[String]) -> Result<()> {
    let space = self.local_store(channel, PACKAGE)?;
    let (_, changeset) = space.store().write(|db| forget(db, hashes))?;
    self.committed(&space.id, &tables(&changeset)?);
    Ok(())
  }

  // Note a message that failed the receive check in its channel's `[@error]`, and run its watches again.
  pub(crate) fn note_message(self: &Rc<Self>, channel: &Rc<Channel>, message: &Message) -> Result<()> {
    let space = self.local_store(channel, PACKAGE)?;
    // On disk before the message is acknowledged: p2panda never offers it again.
    let (_, changeset) = space.store().on_disk(|store| store.write(|db| record_message(db, message)))?;
    self.committed(&space.id, &tables(&changeset)?);
    Ok(())
  }

  // A write to `[@error]` noted as an op settled: its watches run again, now that the op has.
  pub(crate) fn noted(self: &Rc<Self>, noted: Option<Noted>) -> Vec<WatchId> {
    noted.map(|noted| self.committed(&noted.space, &noted.tables)).unwrap_or_default()
  }
}
