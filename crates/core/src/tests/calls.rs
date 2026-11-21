//! What a channel's services call: each declares the others it calls in its
//! service.toml, and the services a channel names and what they call form a
//! graph with no cycle, so no call ever waits on itself.

use super::*;
use crate::testing::register_script;

// A room running `[notes]`, with `[a]` and `[b]` registered on this device,
// each calling the other: whichever the room names second would close a cycle.
fn calling_each_other() -> (tempfile::TempDir, Rc<crate::Carbon>, crate::Identity, String) {
  let (directory, carbon) = carbon();
  register_script(&carbon, "a", &["b"]);
  register_script(&carbon, "b", &["a"]);
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  (directory, carbon, identity, room)
}

#[test]
fn a_channel_refuses_to_name_a_service_whose_calls_would_close_a_cycle() {
  let (_directory, carbon, identity, room) = calling_each_other();
  on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": "a"})).unwrap();
  let refused = on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": "b"})).unwrap_err();
  assert_eq!((refused.status, refused.details), (409, Some(json!({"cycle": ["b", "a", "b"]}))));
  assert_eq!(refused.message, "Naming [b] would close a cycle of calls among this channel's services: [b] calls [a] calls [b]");
  let named: Vec<Value> = on(&carbon, &room, &identity, "GET [channel]/services", Value::Null).unwrap().as_array().unwrap().iter().map(|service| json!([service["name"], service["calls"]])).collect();
  assert_eq!(named, [json!(["a", ["b"]]), json!(["notes", crate::testing::NOTES_CALLS])], "what each named service calls is recorded with it");
}

// Under another name the same package closes no cycle: the graph is of the
// names a channel gives its services, which is what their calls name.
#[test]
fn a_package_named_otherwise_closes_no_cycle() {
  let (_directory, carbon, identity, room) = calling_each_other();
  on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": "a"})).unwrap();
  on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": "c", "package": "b"})).unwrap();
}

#[test]
fn a_service_calls_only_the_services_it_declares_and_its_own() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  register_script(&carbon, "other", &[]);
  on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": "other"})).unwrap();
  let cases = [
    ("a service it declares, through call", json!({"call": "POST [other]/run", "input": {"do": []}})),
    ("a service it declares, through callsync", json!({"callsync": "GET [other]/run", "input": {"do": []}})),
    ("itself, inside its op", json!({"call": "POST [notes]/run", "input": {"do": []}})),
    ("the core, which needs no naming", json!({"call": "GET [@carbon]/status", "input": {}})),
  ];
  for (why, step) in cases {
    let answered = on(&carbon, &room, &identity, "POST [notes]/run", json!({"do": [step]}));
    assert!(answered.is_ok(), "{why}: {answered:?}");
  }
  let undeclared = json!({"do": [{"call": "POST [notes]/run", "input": {"do": []}}]});
  let refused = on(&carbon, &room, &identity, "POST [other]/run", undeclared).unwrap_err();
  assert_eq!((refused.status, refused.message.as_str()), (400, "[other] calls POST [notes]/run, but its service.toml does not name [notes] in `calls`"));
}
