//! `[identity]`: the identity whose channel this is, and what it notes
//! privately of the devices that act for it. Which devices act for it is its
//! list's to say, `[list]` in the same channel, which publishes them: this
//! service reaches it by `callsync` as each device joins, and the identity's
//! id is its list's. It runs only in the identity's own channel, shared by
//! the person's own devices and never with anyone else.
//!
//! A device joins one of two ways, both made by a device already acting for
//! the identity. It invites one (`POST /invite`), whose code the new device
//! accepts; or it welcomes one that asked, scanning the code that device
//! shows (`POST /welcome`). An accepted invitation becomes a welcome on the
//! device that made it. A device lost or stolen is revoked (`DELETE
//! /devices/:pubkey`): its list says so, and every channel the identity holds
//! cuts it off past the ops it had seen from it, by the `revoke` effect. What
//! reaches another device is an effect, which only the builtin services make.
//! Only the identity itself makes these calls.

use std::rc::Rc;

use carbondb_service_bindings::error::{Result, ServiceError, bad_request, conflict, forbidden, not_found, unknown};
use carbondb_service_bindings::{Db, HandlerContext, Package, Reply, migrations};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PACKAGE: Package = Package { setup, entry };

#[cfg(target_arch = "wasm32")]
carbondb_service_bindings::serve!(PACKAGE);

// Its tables, set up by `setup` on every open.
const MIGRATIONS: &[migrations::Migration] = &[("0001_identity", include_str!("../migrations/0001_identity.sql"))];

fn setup(db: &dyn Db) -> Result<()> {
  migrations::apply(db, "d1_migrations", MIGRATIONS)
}

// The founding entry: the first device, with its name and tags, and its
// p2panda key bundle when it syncs, which its list publishes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OriginInput {
  device: String,
  name: String,
  #[serde(default)]
  tags: Vec<String>,
  bundle: Option<String>,
}

// A device's name and tags.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Naming {
  name: String,
  #[serde(default)]
  tags: Vec<String>,
}

// A device to welcome: the code it shows, and how it is noted here; or the
// invitation it accepted, which says how.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Welcoming {
  code: String,
  name: Option<String>,
  #[serde(default)]
  tags: Vec<String>,
  invitation: Option<String>,
}

// A device acting for the identity, as this service notes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Device {
  pub pubkey: String,
  pub name: String,
  pub tags: Vec<String>,
}

type Context = Rc<dyn HandlerContext>;

fn entry(context: Context) {
  let resource = context.resource().to_string();
  match (context.method(), resource.as_str()) {
    ("POST", "/origin") => write_origin(context),
    ("GET", "/origin") => settle(&context, origin(context.as_ref())),
    ("GET", "/devices") => settle(&context, devices(context.as_ref()).map(|devices| json!(devices))),
    ("GET", "/invitations") => settle(&context, invitations(context.as_ref())),
    (_, _) if context.method() != "GET" => as_itself(context, resource),
    (method, resource) => settle(&context, Err(unknown(method, resource))),
  }
}

// A call that changes the identity's devices, which only the identity itself makes.
fn as_itself(context: Context, resource: String) {
  if let Err(error) = itself(context.as_ref()) {
    return settle(&context, Err(error));
  }
  match (context.method(), resource.as_str()) {
    ("POST", "/invite") => invite(context),
    ("POST", "/welcome") => welcome(context),
    ("DELETE", resource) if resource.starts_with("/invitations/") => cancel(context, resource["/invitations/".len()..].to_string()),
    ("PUT", resource) if resource.starts_with("/devices/") => settle(&context, rename(context.as_ref(), &resource["/devices/".len()..])),
    ("DELETE", resource) if resource.starts_with("/devices/") => revoke(context, resource["/devices/".len()..].to_string()),
    (method, resource) => settle(&context, Err(unknown(method, resource))),
  }
}

fn settle(context: &Context, result: Result<Value>) {
  let _ = context.settle(result);
}

// Make an effect, then, if it succeeded, finish with what it answered.
fn after(context: &Context, name: &str, input: Value, then: impl FnOnce(&Context, Value) -> Result<Value> + 'static) {
  let caller = Rc::clone(context);
  let reply: Reply = Box::new(move |output| {
    let finished = output.and_then(|output| then(&caller, output));
    settle(&caller, finished)
  });
  Rc::clone(context).effect(name, input, reply)
}

// The identity's founding entry, written once, with its first device, which
// its list names as its origin. It answers with the identity's id, the list's.
fn write_origin(context: Context) {
  let written = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|origin: OriginInput| {
    if !origin_row(context.as_ref())?.is_null() {
      return Err(conflict("An identity's origin is written once"));
    }
    note(context.as_ref(), &Device { pubkey: origin.device.clone(), name: origin.name, tags: origin.tags })?;
    Ok(json!({"device": origin.device, "bundle": origin.bundle}))
  });
  let listing = match written {
    Ok(listing) => listing,
    Err(error) => return settle(&context, Err(error)),
  };
  let caller = Rc::clone(&context);
  Rc::clone(&context).callsync("POST [list]/origin", listing, Box::new(move |listed| {
    let recorded = listed.and_then(|listed| {
      caller.run("INSERT INTO identity (id, device) VALUES (?, ?)", &[listed["id"].clone(), listed["device"].clone()])?;
      Ok(listed)
    });
    settle(&caller, recorded)
  }))
}

fn origin_row(db: &dyn Db) -> Result<Value> {
  db.get("SELECT id, device FROM identity", &[])
}

fn origin(db: &dyn Db) -> Result<Value> {
  let row = origin_row(db)?;
  match row.is_null() {
    true => Err(not_found("This identity has no origin yet")),
    false => Ok(row),
  }
}

// Only the identity itself changes its devices.
fn itself(context: &dyn HandlerContext) -> Result<()> {
  let id = origin(context)?["id"].clone();
  match context.actor().identity.as_deref() == id.as_str() {
    true => Ok(()),
    false => Err(forbidden("Only the identity itself changes its devices")),
  }
}

// An invitation to a new device, which this device answers once: the code
// the `invite` effect makes, noted here with how the device will be named.
fn invite(context: Context) {
  let naming: Naming = match serde_json::from_value(context.input().clone()) {
    Ok(naming) => naming,
    Err(error) => return settle(&context, Err(error.into())),
  };
  let by = context.actor().device.clone().unwrap_or_default();
  after(&context, "invite", json!({}), move |context, invited| {
    let row = [invited["invitation"].clone(), json!(naming.name), json!(naming.tags), json!(by), invited["expires"].clone()];
    context.run("INSERT INTO invitation (invitation, name, tags, invited_by, expires) VALUES (?, ?, ?, ?, ?)", &row)?;
    Ok(invited)
  })
}

fn invitations(db: &dyn Db) -> Result<Value> {
  let rows = db.all("SELECT invitation, name, tags, invited_by AS by, expires FROM invitation ORDER BY invitation", &[])?;
  rows.into_iter().map(|row| Ok(json!({"invitation": row["invitation"], "name": row["name"], "tags": tags(&row)?, "by": row["by"], "expires": row["expires"]}))).collect::<Result<Vec<_>>>().map(Value::from)
}

// Cancel an invitation: its code no longer joins.
fn cancel(context: Context, invitation: String) {
  match pending(context.as_ref(), &invitation) {
    Ok(_) => after(&context, "uninvite", json!({"invitation": invitation}), move |context, _| {
      context.run("DELETE FROM invitation WHERE invitation = ?", &[json!(invitation)])?;
      Ok(json!({}))
    }),
    Err(error) => settle(&context, Err(error)),
  }
}

// An invitation not yet accepted, which has not expired by this op's time.
fn pending(context: &dyn HandlerContext, invitation: &str) -> Result<Value> {
  let row = context.get("SELECT name, tags, expires FROM invitation WHERE invitation = ?", &[json!(invitation)])?;
  let now = context.op().map_or(0, |op| op.time);
  match row["expires"].as_u64() {
    None => Err(not_found(format!("No invitation {invitation} is pending"))),
    Some(expires) if expires < now => Err(ServiceError::new(410, "EXPIRED", format!("Invitation {invitation} expired"))),
    Some(_) => Ok(row),
  }
}

// Welcome the device a code shows: the `welcome` effect starts answering it
// with the identity, then it is noted here and listed in the identity's list.
fn welcome(context: Context) {
  let planned = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|welcoming: Welcoming| naming(context.as_ref(), welcoming));
  let (code, naming) = match planned {
    Ok(planned) => planned,
    Err(error) => return settle(&context, Err(error)),
  };
  let caller = Rc::clone(&context);
  Rc::clone(&context).effect("welcome", json!({"code": code}), Box::new(move |welcomed| {
    let noted = welcomed.and_then(|welcomed| {
      let device = Device { pubkey: welcomed["device"].as_str().unwrap_or_default().to_string(), name: naming.name, tags: naming.tags };
      note(caller.as_ref(), &device)?;
      Ok((device, welcomed["bundle"].clone()))
    });
    let (device, bundle) = match noted {
      Ok(noted) => noted,
      Err(error) => return settle(&caller, Err(error)),
    };
    let answering = Rc::clone(&caller);
    Rc::clone(&caller).callsync("POST [list]/authors", json!({"device": device.pubkey, "bundle": bundle}), Box::new(move |listed| settle(&answering, listed.map(|_| json!(device)))))
  }))
}

// How a welcomed device is noted: as the call names it, or as the invitation
// it accepted does, which is then spent.
fn naming(context: &dyn HandlerContext, welcoming: Welcoming) -> Result<(String, Naming)> {
  let Some(invitation) = welcoming.invitation else {
    let name = welcoming.name.ok_or_else(|| bad_request("Welcoming a device needs its name"))?;
    return Ok((welcoming.code, Naming { name, tags: welcoming.tags }));
  };
  let row = pending(context, &invitation)?;
  context.run("DELETE FROM invitation WHERE invitation = ?", &[json!(invitation)])?;
  Ok((welcoming.code, Naming { name: row["name"].as_str().unwrap_or_default().to_string(), tags: tags(&row)? }))
}

// Note a device acting for the identity, once.
fn note(db: &dyn Db, device: &Device) -> Result<()> {
  if !db.get("SELECT 1 AS present FROM device WHERE pubkey = ?", &[json!(device.pubkey)])?.is_null() {
    return Err(conflict(format!("Device {} already acts for this identity", device.pubkey)));
  }
  db.run("INSERT INTO device (pubkey, name, tags) VALUES (?, ?, ?)", &[json!(device.pubkey), json!(device.name), json!(device.tags)])?;
  Ok(())
}

fn rename(context: &dyn HandlerContext, pubkey: &str) -> Result<Value> {
  let Naming { name, tags } = serde_json::from_value(context.input().clone())?;
  if context.run("UPDATE device SET name = ?, tags = ? WHERE pubkey = ?", &[json!(name), json!(tags), json!(pubkey)])? == 0 {
    return Err(not_found(format!("No device {pubkey} acts for this identity")));
  }
  Ok(json!({"pubkey": pubkey, "name": name, "tags": tags}))
}

// Revoke a device: it is no longer noted here, its list revokes it, and the
// `revoke` effect has each channel the identity holds on this device cut it off.
fn revoke(context: Context, pubkey: String) {
  match context.run("DELETE FROM device WHERE pubkey = ?", &[json!(pubkey)]) {
    Ok(0) => return settle(&context, Err(not_found(format!("No device {pubkey} acts for this identity")))),
    Ok(_) => {}
    Err(error) => return settle(&context, Err(error)),
  }
  let caller = Rc::clone(&context);
  Rc::clone(&context).callsync("POST [list]/revoke", json!({"device": pubkey}), Box::new(move |listed| {
    if let Err(error) = listed {
      return settle(&caller, Err(error));
    }
    after(&caller, "revoke", json!({"device": pubkey}), move |_, _| Ok(json!({"pubkey": pubkey, "revoked": true})))
  }))
}

fn tags(row: &Value) -> Result<Vec<String>> {
  Ok(serde_json::from_str(row["tags"].as_str().unwrap_or("[]"))?)
}

fn devices(db: &dyn Db) -> Result<Vec<Device>> {
  db.all("SELECT pubkey, name, tags FROM device ORDER BY name", &[])?
    .iter()
    .map(|row| Ok(Device { pubkey: row["pubkey"].as_str().unwrap_or_default().to_string(), name: row["name"].as_str().unwrap_or_default().to_string(), tags: tags(row)? }))
    .collect()
}
