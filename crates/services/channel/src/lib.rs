//! `[channel]`: what a channel is, the services it names and the channels it
//! points to, its members, their invitations, and its manage list. It runs in
//! every channel's own space.
//!
//! Every POST but the origin, leaving and revoking one's own device needs
//! manage on the channel. A sealed channel refuses every such POST after its
//! seal, and leaving, but not revoking, which an identity's own channel takes
//! too. What changes p2panda or reaches another device is an effect, which
//! only the builtin services make. Creating a channel or a service is the core's, through `[@carbon]`,
//! which then names the new service here, signed with the op's device key
//! (`signature`), with the services it calls; one whose calls would close a
//! cycle among the channel's services is refused (`calls`).
//!
//! An identity becomes a member one of two ways, both made by a manager: it
//! invites one (`POST /invite`), whose code the identity accepts on its own
//! channel (`POST /accept`); or it welcomes one that asked (`POST /request`),
//! scanning the code it shows (`POST /welcome`). An accepted invitation
//! becomes a welcome on the device that made it. Either way the channel
//! records the identity, not its devices: those are its list's to say, and
//! a manager's device adds them to the channel's space as its list names them.
//!
//! A member leaves (`POST /leave`), or a manager removes one (`DELETE
//! /members/:identity`); either way the `revoke` effect names the highest op
//! the device making it had seen from each of the member's devices, and the
//! channel takes none of their ops past it, on every replica, until the
//! identity is welcomed back. An identity revokes one of its own devices here
//! the same way (`POST /revoke`), for good, once: a later revocation of the
//! same device fails, so the earliest in the shared order decides. The
//! revocations ride on these ops' rows in the channel's log, which the core
//! reads them from, rather than in a table here, which a rewind of an earlier
//! op would undo with them; the table of devices revoked here only refuses a
//! second revocation.
//!
//! A channel's horizons (`horizons`): its origin sets the policy, none when
//! it mints none, and starts the chain of horizons as its first link; a
//! manager changes the policy (`PUT /horizons`). Any device records a horizon
//! its electorate decided (`POST /horizon`), or an exclusion two thirds of
//! its managers signed (`POST /exclusion`), which the checks in `horizons`
//! accept or refuse alike on every replica, sealed channel or not.
//!
//! A channel's frame limit (`frame_ms`) is how long, at most, what a sync
//! brings waits before the core applies it, a budget for how stale a
//! device's view of the channel may get: set with the origin, or changed by a
//! manager (`PUT /frame`), from 1 to `FRAME_MS_MAX` milliseconds; when none is
//! set, the core's default applies.

pub mod calls;
pub mod horizons;
pub mod names;


use carbondb_service_bindings::error::{Result, ServiceError, bad_request, conflict, forbidden, not_found, unknown};
use carbondb_service_bindings::{Db, HandlerContext, Package, migrations, signature};
use horizons::{Exclusion, Horizon, Policy};
use carbondb_service_bindings::context::{Context, after, settle};
use names::{slugify, unique_slug};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PACKAGE: Package = Package { setup, entry };

// The longest frame limit a channel may set, in milliseconds.
pub const FRAME_MS_MAX: u64 = 1000;

#[cfg(target_arch = "wasm32")]
carbondb_service_bindings::serve!(PACKAGE);

// Its tables, set up by `setup` on every open.
const MIGRATIONS: &[migrations::Migration] = &[("0001_channel", include_str!("../migrations/0001_channel.sql"))];

fn setup(db: &dyn Db) -> Result<()> {
  migrations::apply(db, "d1_migrations", MIGRATIONS)
}

// What a channel is, fixed by its first op.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Origin {
  pub kind: String,
  pub name: String,
  pub manage: Vec<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub frame_ms: Option<u64>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub horizons: Option<Policy>,
}

// A channel's frame limit, as a manager sets it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrameLimit {
  frame_ms: u64,
}

// A pointer from this channel to another. It grants nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ref {
  pub channel: String,
  pub kind: String,
  pub name: String,
  pub slug: String,
  #[serde(default)]
  pub cascade: Vec<String>,
}

// A ref as a call asks for it: its slug defaults to the name's, and is made
// unique among this channel's refs of the same kind.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewRef {
  channel: String,
  kind: String,
  name: String,
  slug: Option<String>,
  #[serde(default)]
  cascade: Vec<String>,
}

// A service `[@carbon]` created for this channel to name: the name the
// channel calls it by, its space, the package registered on the device that
// created it, that package's version and the services its service.toml says
// it calls, and the signature by the op's device key over them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewService {
  name: String,
  space: String,
  package: String,
  version: String,
  calls: Vec<String>,
  signature: String,
}

// A service this channel names: `[name]` resolves to its space; it calls
// the services named in `calls`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Named {
  pub name: String,
  pub service: String,
  pub package: String,
  pub version: String,
  pub calls: Vec<String>,
}

// The ref a kind and slug name here.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefName {
  kind: String,
  slug: String,
}

fn entry(context: Context) {
  let resource = context.resource().to_string();
  match (context.method(), resource.as_str()) {
    ("POST", "/origin") => {
      let written = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|origin| write_origin(context.as_ref(), origin));
      settle(&context, written)
    }
    ("GET", "/origin") => settle(&context, origin(context.as_ref()).map(|origin| json!(origin))),
    ("GET", "/manage") => settle(&context, origin(context.as_ref()).map(|origin| json!(origin.manage))),
    ("GET", "/services") => settle(&context, services(context.as_ref()).map(|services| json!(services))),
    ("GET", "/refs") => settle(&context, refs(context.as_ref()).map(|refs| json!(refs))),
    ("GET", "/ref") => {
      let found = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|RefName { kind, slug }| find_ref(context.as_ref(), &kind, &slug));
      settle(&context, found.and_then(|found| found.map(|found| json!(found)).ok_or_else(|| not_found("No such ref in this channel"))))
    }
    ("GET", "/members") => settle(&context, members(context.as_ref())),
    ("GET", "/invitations") => settle(&context, invitations(context.as_ref())),
    ("GET", "/horizons") => settle(&context, horizon_state(context.as_ref())),
    ("POST", "/horizon") => settle(&context, record_horizon(context.as_ref())),
    ("POST", "/exclusion") => settle(&context, exclude(context.as_ref())),
    ("POST", "/leave") => leave(context),
    ("POST", "/revoke") => revoke(context),
    ("POST", _) | ("PUT", _) | ("DELETE", _) => managing(context, resource),
    (method, resource) => settle(&context, Err(unknown(method, resource))),
  }
}

// A call that changes the channel: only a manager makes one, and none once it is sealed.
fn managing(context: Context, resource: String) {
  if let Err(error) = may_change(context.as_ref()) {
    return settle(&context, Err(error));
  }
  match (context.method(), resource.as_str()) {
    ("POST", "/seal") => settle(&context, seal(context.as_ref())),
    ("PUT", "/frame") => {
      let set = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|FrameLimit { frame_ms }| set_frame(context.as_ref(), frame_ms));
      settle(&context, set)
    }
    ("PUT", "/horizons") => {
      let set = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|policy| set_horizons(context.as_ref(), policy));
      settle(&context, set)
    }
    ("POST", "/ref") => {
      let added = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|new| add_ref(context.as_ref(), new));
      settle(&context, added.map(|reference| json!(reference)))
    }
    ("POST", "/services") => settle(&context, name_service(context.as_ref())),
    ("POST", "/invite") => invite(context),
    ("POST", "/welcome") => welcome(context),
    ("POST", "/request") => after(&context, "request", json!({}), |_, requested| Ok(requested)),
    ("POST", "/accept") => accept(context),
    ("POST", "/manage") => change_manage(context),
    ("DELETE", resource) if resource.starts_with("/invitations/") => cancel(context, resource["/invitations/".len()..].to_string()),
    ("DELETE", resource) if resource.starts_with("/requests/") => {
      let request = resource["/requests/".len()..].to_string();
      after(&context, "unrequest", json!({"request": request}), |_, _| Ok(json!({})))
    }
    ("DELETE", resource) if resource.starts_with("/members/") => remove(context, resource["/members/".len()..].to_string()),
    ("DELETE", resource) if resource.starts_with("/refs/") => settle(&context, unref(context.as_ref(), &resource["/refs/".len()..])),
    (method, resource) => settle(&context, Err(unknown(method, resource))),
  }
}

fn json_column(row: &Value, column: &str) -> Result<Vec<String>> {
  Ok(serde_json::from_str(row[column].as_str().unwrap_or("[]"))?)
}

// Write the origin, and start the horizon chain with it: its first link,
// whose one head is the origin's device, under its author, so the managers'
// devices vote on the first horizon.
fn write_origin(context: &dyn HandlerContext, origin: Origin) -> Result<Value> {
  if !context.get("SELECT 1 AS present FROM origin", &[])?.is_null() {
    return Err(conflict("A channel's origin is written once"));
  }
  origin.frame_ms.map(frame_limit).transpose()?;
  let horizons = origin.horizons.clone().map(Policy::checked).transpose()?;
  let policy = horizons.as_ref().map(|policy| json!(policy).to_string());
  context.run("INSERT INTO origin (one, kind, name, manage, frame_ms, horizons) VALUES (1, ?, ?, ?, ?, ?)", &[json!(origin.kind), json!(origin.name), json!(origin.manage), json!(origin.frame_ms), json!(policy)])?;
  for identity in &origin.manage {
    context.run("INSERT OR REPLACE INTO member (identity, access) VALUES (?, 'manage')", &[json!(identity)])?;
  }
  let op = context.op().ok_or_else(|| bad_request("A channel's origin is an op"))?;
  let heads = op.device.as_ref().map(|device| json!({device: {"identity": op.author, "seq": 0}})).unwrap_or_else(|| json!({}));
  let link = [json!(op.hash), json!(op.time), json!(heads.to_string()), json!(json!(origin.manage).to_string())];
  context.run("INSERT INTO horizon (hash, last_horizon, as_of, cutline, heads, stores, managers, electorate) VALUES (?, NULL, ?, '{}', ?, '{}', ?, '[]')", &link)?;
  Ok(json!(origin))
}

fn origin(db: &dyn Db) -> Result<Origin> {
  let row = db.get("SELECT kind, name, manage, frame_ms FROM origin", &[])?;
  if row.is_null() {
    return Err(not_found("This channel has no origin yet"));
  }
  let (kind, name) = (row["kind"].as_str().unwrap_or_default().to_string(), row["name"].as_str().unwrap_or_default().to_string());
  Ok(Origin { kind, name, manage: json_column(&row, "manage")?, frame_ms: row["frame_ms"].as_u64(), horizons: horizons::policy(db)? })
}

// Change the channel's horizon policy, or stop it minting horizons with none.
fn set_horizons(db: &dyn Db, policy: Option<Policy>) -> Result<Value> {
  let policy = policy.map(Policy::checked).transpose()?;
  db.run("UPDATE origin SET horizons = ?", &[json!(policy.as_ref().map(|policy| json!(policy).to_string()))])?;
  Ok(json!({"horizons": policy}))
}

// The channel's horizon policy and the last link of its chain.
fn horizon_state(db: &dyn Db) -> Result<Value> {
  let last = horizons::chain(db)?.pop();
  Ok(json!({"policy": horizons::policy(db)?, "last": last.map(|link| json!({"hash": link.hash, "as_of": link.as_of, "electorate": link.electorate}))}))
}

// Record a horizon its electorate decided, after the chain's last link, and
// the double signers its evidence shows, unless it does not hold.
fn record_horizon(db: &dyn HandlerContext) -> Result<Value> {
  let horizon: Horizon = serde_json::from_value(db.input().clone())?;
  let policy = horizons::policy(db)?.ok_or_else(|| conflict("This channel mints no horizons"))?;
  let chain = horizons::chain(db)?;
  let last = chain.last().map(|link| link.hash.clone()).unwrap_or_default();
  let (excluded, double_signers) = horizons::left_out(db, &last)?;
  let found = horizons::double_signers(&horizon.proposal.evidence, &signature::all_verify)?;
  let double_signed = double_signers.into_iter().chain(found.iter().cloned()).collect();
  let electorate = horizons::check_horizon(&horizon, &chain, &policy, &excluded, &double_signed, &signature::all_verify)?;
  for device in &found {
    db.run("INSERT OR IGNORE INTO double_signer (device) VALUES (?)", &[json!(device)])?;
  }
  let proposal = &horizon.proposal;
  let hash = proposal.hash();
  let link = [json!(hash), json!(proposal.last_horizon), json!(proposal.as_of), json!(json!(proposal.cutline).to_string()), json!(json!(proposal.heads).to_string()), json!(json!(proposal.stores).to_string()), json!(json!(proposal.managers).to_string()), json!(json!(electorate).to_string())];
  db.run("INSERT INTO horizon (hash, last_horizon, as_of, cutline, heads, stores, managers, electorate) VALUES (?, ?, ?, ?, ?, ?, ?, ?)", &link)?;
  Ok(json!({"horizon": hash, "electorate": electorate}))
}

// Record an exclusion two thirds of a decided horizon's managers signed: the
// devices it takes out of the next electorate, and the horizons it undoes.
fn exclude(db: &dyn HandlerContext) -> Result<Value> {
  let exclusion: Exclusion = serde_json::from_value(db.input().clone())?;
  let chain = horizons::chain(db)?;
  horizons::check_exclusion(&exclusion, &chain, &signature::all_verify)?;
  for device in &exclusion.devices {
    db.run("INSERT OR IGNORE INTO exclusion (last_horizon, device) VALUES (?, ?)", &[json!(exclusion.last_horizon), json!(device)])?;
  }
  let undone = horizons::undone_by(&exclusion, &chain);
  db.run("UPDATE horizon SET holds = 0 WHERE hash IN (SELECT value FROM json_each(?))", &[json!(json!(undone).to_string())])?;
  Ok(json!({"excluded": exclusion.devices, "undone": undone}))
}

// A frame limit a channel may set: from 1 to `FRAME_MS_MAX` milliseconds.
fn frame_limit(frame_ms: u64) -> Result<u64> {
  match (1..=FRAME_MS_MAX).contains(&frame_ms) {
    true => Ok(frame_ms),
    false => Err(bad_request(format!("A frame limit is from 1 to {FRAME_MS_MAX} ms, not {frame_ms}"))),
  }
}

// Change the channel's frame limit.
fn set_frame(db: &dyn Db, frame_ms: u64) -> Result<Value> {
  db.run("UPDATE origin SET frame_ms = ?", &[json!(frame_limit(frame_ms)?)])?;
  Ok(json!({"frame_ms": frame_ms}))
}

// Whether the acting identity may change the channel: a manager, while it is not sealed.
fn may_change(context: &dyn HandlerContext) -> Result<()> {
  let actor = acting(context, "Changing a channel")?;
  match unsealed(context)?.manage.contains(&actor) {
    true => Ok(()),
    false => Err(forbidden("Only a manager of this channel may change it")),
  }
}

// Its origin, while it is not sealed.
fn unsealed(context: &dyn HandlerContext) -> Result<Origin> {
  if context.get("SELECT sealed FROM origin", &[])?["sealed"] == json!(1) {
    return Err(forbidden("This channel is sealed and takes no further changes"));
  }
  origin(context)
}

// The identity making a call.
fn acting(context: &dyn HandlerContext, what: &str) -> Result<String> {
  context.actor().identity.clone().ok_or_else(|| forbidden(format!("{what} needs an acting identity")))
}

fn seal(db: &dyn Db) -> Result<Value> {
  db.run("UPDATE origin SET sealed = 1", &[])?;
  Ok(json!({"sealed": true}))
}

// Name a service `[@carbon]` created, once it shows the op's device signed
// it, unless what it calls would close a cycle among the channel's services.
fn name_service(context: &dyn HandlerContext) -> Result<Value> {
  let request: NewService = serde_json::from_value(context.input().clone())?;
  let named = Named { name: request.name, service: request.space, package: request.package, version: request.version, calls: request.calls };
  signature::check(context.op(), "POST [channel]/services", &signed(&named), &request.signature)?;
  let existing = services(context)?;
  if named.name == "channel" || existing.iter().any(|service| service.name == named.name) {
    return Err(conflict(format!("This channel already names a service [{}]", named.name)));
  }
  let graph: calls::Calls = existing.into_iter().map(|service| (service.name, service.calls)).collect();
  if let Some(cycle) = calls::cycle(&graph, &named.name, &named.calls) {
    let path = cycle.iter().map(|name| format!("[{name}]")).collect::<Vec<_>>().join(" calls ");
    return Err(conflict(format!("Naming [{}] would close a cycle of calls among this channel's services: {path}", named.name)).with_details(json!({"cycle": cycle})));
  }
  let row = [json!(named.name), json!(named.service), json!(named.package), json!(named.version), json!(json!(named.calls).to_string())];
  context.run("INSERT INTO service (name, space, package, version, calls) VALUES (?, ?, ?, ?, ?)", &row)?;
  Ok(json!({"name": named.name, "service": named.service, "version": named.version}))
}

// What `[@carbon]` signs to have a service named: everything the channel records of it.
pub fn signed(named: &Named) -> Value {
  json!({"name": named.name, "space": named.service, "package": named.package, "version": named.version, "calls": named.calls})
}

// The services this channel names, by name.
fn services(db: &dyn Db) -> Result<Vec<Named>> {
  let rows = db.all("SELECT name, space, package, version, calls FROM service ORDER BY name", &[])?;
  let text = |row: &Value, column: &str| row[column].as_str().unwrap_or_default().to_string();
  rows.iter().map(|row| Ok(Named { name: text(row, "name"), service: text(row, "space"), package: text(row, "package"), version: text(row, "version"), calls: json_column(row, "calls")? })).collect()
}

// What a member may do, as p2panda grants it to each of their devices.
const ACCESS: [&str; 4] = ["pull", "read", "write", "manage"];

// An invitation for an identity to join, at an access level, and named by
// the contact it is meant for; or a welcome to one that asked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inviting {
  #[serde(default)]
  contact: String,
  #[serde(default = "write")]
  access: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Welcoming {
  code: String,
  #[serde(default = "write")]
  access: String,
  invitation: Option<String>,
}

fn write() -> String {
  "write".to_string()
}

fn access_level(access: &str) -> Result<()> {
  match ACCESS.contains(&access) {
    true => Ok(()),
    false => Err(bad_request(format!("'{access}' is not an access level: pull, read, write or manage"))),
  }
}

// An invitation, which this device answers once: the code the `invite`
// effect makes, recorded so every member sees it pending.
fn invite(context: Context) {
  let inviting = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|inviting: Inviting| access_level(&inviting.access).map(|()| inviting));
  let inviting = match inviting {
    Ok(inviting) => inviting,
    Err(error) => return settle(&context, Err(error)),
  };
  let by = context.actor().identity.clone().unwrap_or_default();
  after(&context, "invite", json!({}), move |context, invited| {
    let row = [invited["invitation"].clone(), json!(inviting.contact), json!(inviting.access), json!(by), invited["expires"].clone()];
    context.run("INSERT INTO invitation (invitation, contact, access, invited_by, expires) VALUES (?, ?, ?, ?, ?)", &row)?;
    Ok(invited)
  })
}

fn invitations(db: &dyn Db) -> Result<Value> {
  Ok(json!(db.all("SELECT invitation, contact, access, invited_by AS by, expires FROM invitation ORDER BY invitation", &[])?))
}

// An invitation not yet accepted, which has not expired by this op's time.
fn pending(context: &dyn HandlerContext, invitation: &str) -> Result<Value> {
  let row = context.get("SELECT access, expires FROM invitation WHERE invitation = ?", &[json!(invitation)])?;
  let now = context.op().map_or(0, |op| op.time);
  match row["expires"].as_u64() {
    None => Err(not_found(format!("No invitation {invitation} is pending"))),
    Some(expires) if expires < now => Err(ServiceError::new(410, "EXPIRED", format!("Invitation {invitation} expired"))),
    Some(_) => Ok(row),
  }
}

fn cancel(context: Context, invitation: String) {
  if let Err(error) = pending(context.as_ref(), &invitation) {
    return settle(&context, Err(error));
  }
  after(&context, "uninvite", json!({"invitation": invitation}), move |context, _| {
    context.run("DELETE FROM invitation WHERE invitation = ?", &[json!(invitation)])?;
    Ok(json!({}))
  })
}

// Welcome the identity a code shows, at the access it is given or its
// invitation gave, which is then spent: the `welcome` effect starts
// answering it with this channel, and it is recorded as a member.
fn welcome(context: Context) {
  let planned = serde_json::from_value(context.input().clone()).map_err(Into::into).and_then(|welcoming: Welcoming| {
    let access = match &welcoming.invitation {
      Some(invitation) => spend(context.as_ref(), invitation)?,
      None => welcoming.access,
    };
    access_level(&access).map(|()| (welcoming.code, access))
  });
  let (code, access) = match planned {
    Ok(planned) => planned,
    Err(error) => return settle(&context, Err(error)),
  };
  after(&context, "welcome", json!({"code": code}), move |context, welcomed| {
    context.run("INSERT OR REPLACE INTO member (identity, access) VALUES (?, ?)", &[welcomed["identity"].clone(), json!(access)])?;
    Ok(json!({"identity": welcomed["identity"], "access": access}))
  })
}

// Spend an invitation, answering the access it gives.
fn spend(context: &dyn HandlerContext, invitation: &str) -> Result<String> {
  let row = pending(context, invitation)?;
  context.run("DELETE FROM invitation WHERE invitation = ?", &[json!(invitation)])?;
  Ok(row["access"].as_str().unwrap_or_default().to_string())
}

// Accept an invitation's code, from the channel that will point to the one
// it joins: the `accept` effect answers the device that made it, which
// welcomes this identity; the ref to the joined channel is written here once
// its answer arrives.
fn accept(context: Context) {
  #[derive(Deserialize)]
  #[serde(deny_unknown_fields)]
  struct Accepting {
    code: String,
  }
  match serde_json::from_value::<Accepting>(context.input().clone()) {
    Ok(Accepting { code }) => after(&context, "accept", json!({"code": code}), |_, accepted| Ok(accepted)),
    Err(error) => settle(&context, Err(error.into())),
  }
}

fn members(db: &dyn Db) -> Result<Value> {
  Ok(json!(db.all("SELECT identity, access FROM member ORDER BY identity", &[])?))
}

// Remove a member, as a manager: revoke its devices, then take it off the
// members and the managers.
fn remove(context: Context, identity: String) {
  if let Err(error) = member(context.as_ref(), &identity) {
    return settle(&context, Err(error));
  }
  revoke_member(&context, identity)
}

// Leave the channel, as a member of it, unless it is sealed: the same as being removed.
fn leave(context: Context) {
  let leaving = acting(context.as_ref(), "Leaving a channel").and_then(|identity| unsealed(context.as_ref()).and(member(context.as_ref(), &identity)).map(|()| identity));
  match leaving {
    Ok(identity) => revoke_member(&context, identity),
    Err(error) => settle(&context, Err(error)),
  }
}

// Revoke a member's access, past the ops this device had seen from its
// devices: the `revoke` effect names them, and the identity is no longer a member.
fn revoke_member(context: &Context, identity: String) {
  after(context, "revoke", json!({"identity": identity, "kind": "member"}), move |context, revocation| {
    context.run("DELETE FROM member WHERE identity = ?", &[json!(identity)])?;
    let manage: Vec<String> = origin(context.as_ref())?.manage.into_iter().filter(|manager| *manager != identity).collect();
    context.run("UPDATE origin SET manage = ?", &[json!(manage)])?;
    Ok(revocation)
  })
}

// Revoke one of the acting identity's own devices here, for good, unless it
// already is: the `revoke` effect checks the identity's list names it, and
// names the highest op this device had seen from it.
fn revoke(context: Context) {
  #[derive(Deserialize)]
  #[serde(deny_unknown_fields)]
  struct Revoking {
    device: String,
  }
  let revoking = acting(context.as_ref(), "Revoking a device").and_then(|identity| {
    let Revoking { device } = serde_json::from_value(context.input().clone())?;
    if !context.get("SELECT 1 AS present FROM revoked WHERE device = ?", &[json!(device)])?.is_null() {
      return Err(conflict(format!("{device} is already revoked here")));
    }
    Ok((identity, device))
  });
  match revoking {
    Ok((identity, device)) => after(&context, "revoke", json!({"identity": identity, "kind": "device", "device": device}), move |context, revocation| {
      context.run("INSERT INTO revoked (device) VALUES (?)", &[json!(device)])?;
      Ok(revocation)
    }),
    Err(error) => settle(&context, Err(error)),
  }
}

// An identity that is a member of this channel.
fn member(db: &dyn Db, identity: &str) -> Result<()> {
  match db.get("SELECT 1 AS present FROM member WHERE identity = ?", &[json!(identity)])?.is_null() {
    true => Err(not_found(format!("{identity} is not a member of this channel"))),
    false => Ok(()),
  }
}

// Drop the ref to a channel, if there is one.
fn unref(db: &dyn Db, channel: &str) -> Result<Value> {
  db.run("DELETE FROM ref WHERE channel = ?", &[json!(channel)])?;
  Ok(json!({}))
}

fn change_manage(context: Context) {
  #[derive(Deserialize)]
  #[serde(deny_unknown_fields)]
  struct Add {
    add: Vec<String>,
  }
  let Add { add } = match serde_json::from_value(context.input().clone()) {
    Ok(add) => add,
    Err(error) => return settle(&context, Err(error.into())),
  };
  after(&context, "manage", json!({"add": add}), move |context, _| {
    let mut manage = origin(context.as_ref())?.manage;
    manage.extend(add.into_iter().filter(|identity| !manage.contains(identity)).collect::<Vec<_>>());
    context.run("UPDATE origin SET manage = ?", &[json!(manage)])?;
    Ok(json!(manage))
  })
}

// A second ref to the same channel replaces the first.
fn add_ref(db: &dyn Db, new: NewRef) -> Result<Ref> {
  let base = new.slug.clone().unwrap_or_else(|| slugify(&new.name));
  if base.is_empty() || slugify(&base) != base {
    return Err(bad_request(format!("'{}' gives no usable slug", new.name)));
  }
  let taken = |slug: &str| find_ref(db, &new.kind, slug).ok().flatten().is_some_and(|found| found.channel != new.channel);
  let reference = Ref { slug: unique_slug(&base, taken), channel: new.channel, kind: new.kind, name: new.name, cascade: new.cascade };
  db.run(
    "INSERT INTO ref (channel, kind, name, slug, cascade) VALUES (?, ?, ?, ?, ?)
       ON CONFLICT (channel) DO UPDATE SET kind = excluded.kind, name = excluded.name, slug = excluded.slug, cascade = excluded.cascade",
    &[json!(reference.channel), json!(reference.kind), json!(reference.name), json!(reference.slug), json!(reference.cascade)],
  )?;
  Ok(reference)
}

fn to_ref(row: &Value) -> Result<Ref> {
  Ok(Ref {
    channel: row["channel"].as_str().unwrap_or_default().to_string(),
    kind: row["kind"].as_str().unwrap_or_default().to_string(),
    name: row["name"].as_str().unwrap_or_default().to_string(),
    slug: row["slug"].as_str().unwrap_or_default().to_string(),
    cascade: json_column(row, "cascade")?,
  })
}

fn refs(db: &dyn Db) -> Result<Vec<Ref>> {
  db.all("SELECT channel, kind, name, slug, cascade FROM ref ORDER BY kind, slug", &[])?.iter().map(to_ref).collect()
}

fn find_ref(db: &dyn Db, kind: &str, slug: &str) -> Result<Option<Ref>> {
  let row = db.get("SELECT channel, kind, name, slug, cascade FROM ref WHERE kind = ? AND slug = ?", &[json!(kind), json!(slug)])?;
  if row.is_null() { Ok(None) } else { to_ref(&row).map(Some) }
}
