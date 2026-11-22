//! `[list]`: facts a channel publishes to anyone who knows where to look. Its
//! ops record each fact in the channel, which stays private to its members,
//! and publish it, once, by the `publish` effect, to the list's stream: a
//! p2panda stream on a topic its id names, signed and not encrypted (`facts`).
//! Only the channel's own ops write it, under the channel's access.
//!
//! Its origin names its first author, and its id is the hash of that origin,
//! so knowing a list reveals nothing of its channel. In an identity's own
//! channel it lists the devices that act for the identity: the identity's id
//! is its list's, so whoever receives an op from a device finds, from the
//! identity the op names, the list that says whether the device acts for it.
//! A device listed is listed by one already listed, so anyone holding the
//! entries traces each device back to the origin.

pub mod facts;

use std::rc::Rc;

use carbondb_service_bindings::error::{Result, bad_request, conflict, forbidden, not_found, unknown};
use carbondb_service_bindings::{Db, HandlerContext, Package, migrations};
use facts::{Entry, Fact, Place};
use serde::Deserialize;
use serde_json::{Value, json};

pub use facts::id_of;

pub const PACKAGE: Package = Package { setup, entry };

#[cfg(target_arch = "wasm32")]
carbondb_service_bindings::serve!(PACKAGE);

// Its tables, set up by `setup` on every open.
const MIGRATIONS: &[migrations::Migration] = &[("0001_list", include_str!("../migrations/0001_list.sql"))];

fn setup(db: &dyn Db) -> Result<()> {
  migrations::apply(db, "d1_migrations", MIGRATIONS)
}

// A device to list: its key, and its p2panda key bundle when it syncs.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listing {
  device: String,
  bundle: Option<String>,
}

type Context = Rc<dyn HandlerContext>;

fn entry(context: Context) {
  let resource = context.resource().to_string();
  match (context.method(), resource.as_str()) {
    ("POST", "/origin") => publish(context, |context, listing| write_origin(context, listing).map(|id| (Fact::Origin { device: listing.device.clone(), bundle: listing.bundle.clone() }, json!({"id": id, "device": listing.device})))),
    ("POST", "/authors") => publish(context, |context, listing| list_author(context, listing).map(|()| (Fact::Author { device: listing.device.clone(), bundle: listing.bundle.clone() }, json!({"device": listing.device})))),
    ("GET", "/origin") => settle(&context, origin(context.as_ref())),
    ("GET", "/authors") => settle(&context, authors(context.as_ref())),
    (method, resource) => settle(&context, Err(unknown(method, resource))),
  }
}

fn settle(context: &Context, result: Result<Value>) {
  let _ = context.settle(result);
}

// Record a fact about a device, then publish it at this op's place, and answer once published.
fn publish(context: Context, record: impl FnOnce(&dyn HandlerContext, &Listing) -> Result<(Fact, Value)>) {
  let recorded = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|listing: Listing| {
    let (fact, answer) = record(context.as_ref(), &listing)?;
    Ok((entry_at(context.as_ref(), fact)?, answer))
  });
  let (published, answer) = match recorded {
    Ok(recorded) => recorded,
    Err(error) => return settle(&context, Err(error)),
  };
  let answering = Rc::clone(&context);
  Rc::clone(&context).effect("publish", json!({"entry": published}), Box::new(move |output| settle(&answering, output.map(|_| answer))))
}

// The entry a fact makes at this op's place, in the list this channel keeps.
fn entry_at(context: &dyn HandlerContext, fact: Fact) -> Result<Entry> {
  let op = context.op().ok_or_else(|| bad_request("Listing needs an op"))?;
  let place = Place { time: op.time, device: op.device.clone().unwrap_or_default(), hash: op.hash.clone() };
  Ok(Entry { list: origin(context)?["id"].as_str().unwrap_or_default().to_string(), place, fact })
}

// The origin, written once, by the device it names as the first author.
fn write_origin(context: &dyn HandlerContext, listing: &Listing) -> Result<String> {
  if !context.get("SELECT 1 AS present FROM origin", &[])?.is_null() {
    return Err(conflict("A list's origin is written once"));
  }
  if context.actor().device.as_deref() != Some(listing.device.as_str()) {
    return Err(forbidden("A list's origin is written by the device it names"));
  }
  let id = id_of(&listing.device);
  context.run("INSERT INTO origin (one, id, device) VALUES (1, ?, ?)", &[json!(id), json!(listing.device)])?;
  insert_author(context, listing)?;
  Ok(id)
}

// List an author, as an author already listed.
fn list_author(context: &dyn HandlerContext, listing: &Listing) -> Result<()> {
  let by = context.actor().device.clone().unwrap_or_default();
  if context.get("SELECT 1 AS present FROM author WHERE device = ?", &[json!(by)])?.is_null() {
    return Err(forbidden("Only an author this list names lists another"));
  }
  if !context.get("SELECT 1 AS present FROM author WHERE device = ?", &[json!(listing.device)])?.is_null() {
    return Err(conflict(format!("This list already names {}", listing.device)));
  }
  insert_author(context, listing)
}

fn insert_author(context: &dyn HandlerContext, listing: &Listing) -> Result<()> {
  let op = context.op().ok_or_else(|| bad_request("Listing needs an op"))?;
  let row = [json!(listing.device), json!(listing.bundle), json!(op.time), json!(op.device), json!(op.hash)];
  context.run("INSERT INTO author (device, bundle, time, listed_by, hash) VALUES (?, ?, ?, ?, ?)", &row)?;
  Ok(())
}

fn origin(db: &dyn Db) -> Result<Value> {
  let row = db.get("SELECT id, device FROM origin", &[])?;
  match row.is_null() {
    true => Err(not_found("This list has no origin yet")),
    false => Ok(row),
  }
}

// Its authors, in the order they were listed.
fn authors(db: &dyn Db) -> Result<Value> {
  Ok(json!(db.all("SELECT device, bundle FROM author ORDER BY time, listed_by, hash", &[])?))
}
