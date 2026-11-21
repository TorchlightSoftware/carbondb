//! The services measured, and the calls an op makes to each: the core's
//! builtins and fixtures, built in Rust, and the JavaScript fixtures and chat
//! service, each built as the repository builds it.

use serde_json::json;

use crate::{Host, Request, Service};

// A built component and the name its service.toml gives its `sql` binding.
pub struct Built {
  pub name: &'static str,
  pub language: &'static str,
  pub path: &'static str,
  pub binding: &'static str,
}

pub const CHAT: Built = Built { name: "chat", language: "JavaScript", path: "packages/services/chat/chat.wasm", binding: "db" };
pub const NOTES: Built = Built { name: "notes", language: "JavaScript", path: "packages/carbondb/fixtures/notes/notes.wasm", binding: "db" };
pub const ROLES: Built = Built { name: "roles", language: "JavaScript", path: "packages/carbondb/fixtures/roles/roles.wasm", binding: "db" };
pub const PROBE: Built = Built { name: "probe", language: "Rust", path: "crates/core/fixtures/probe.wasm", binding: "db" };
pub const IDENTITY: Built = Built { name: "identity", language: "Rust", path: "crates/core/builtins/identity.wasm", binding: "db" };

impl Built {
  pub fn open(&self, host: &Host) -> Service {
    Service::open(host, &crate::component(self.path), self.binding)
  }
}

// `rows` numbered rows from 1, for an INSERT to select from.
pub fn numbered(rows: u64, insert: &str) -> String {
  format!("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {rows}) {insert}")
}

// What a service holds before a call: `rows` messages, or notes, from Ann.
pub fn messages(rows: u64) -> String {
  numbered(rows, "INSERT INTO message (id, author, text, sent_at) SELECT 'm' || i, 'ann', 'message number ' || i, i FROM n")
}

pub fn notes(rows: u64) -> String {
  numbered(rows, "INSERT INTO note (id, text) SELECT 'n' || i, 'note number ' || i FROM n")
}

// A call to measure: the service, what it holds first, and the call.
pub struct Measured {
  pub built: &'static Built,
  pub holding: Option<String>,
  pub label: String,
  pub request: Request,
}

// The calls an op makes that this spike measures, as a handler a service
// writes would: validate, look up by key, write a row or two, or read a list.
pub fn measured() -> Vec<Measured> {
  let call = |built: &'static Built, holding: Option<String>, label: &str, request: Request| Measured { built, holding, label: label.into(), request };
  let mut calls = vec![
    call(&CHAT, None, "POST /messages", Request::new("POST", "/messages", json!({"text": "Hello, everyone"}))),
    call(&CHAT, Some(messages(1)), "PUT /messages/m1", Request::new("PUT", "/messages/m1", json!({"text": "Hello again"}))),
    call(&NOTES, None, "POST /notes", Request::new("POST", "/notes", json!({"text": "A note"}))),
    call(&ROLES, None, "POST /grants", Request::new("POST", "/grants", json!({"person": "bob", "role": "bookkeeper"}))),
    call(&ROLES, None, "GET /roles/bob", Request::new("GET", "/roles/bob", json!(null))),
    call(&PROBE, None, "POST /note", Request::new("POST", "/note", json!({"text": "A note"}))),
    call(&IDENTITY, None, "GET /devices", Request::new("GET", "/devices", json!(null))),
  ];
  for rows in [10, 100, 1000] {
    calls.push(call(&CHAT, Some(messages(rows)), &format!("GET /messages, {rows} held"), Request::new("GET", "/messages", json!(null))));
    calls.push(call(&PROBE, Some(notes(rows)), &format!("GET /notes, {rows} held"), Request::new("GET", "/notes", json!(null))));
  }
  calls
}

impl Measured {
  // Its service, opened on a host and holding what the call expects.
  pub fn service(&self, host: &Host) -> Service {
    let service = self.built.open(host);
    if let Some(holding) = &self.holding {
      service.binding.run(holding, &[]).expect("the service holds its rows");
    }
    service
  }
}
