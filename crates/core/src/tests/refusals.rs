//! `[@error]`: the ops that did not apply on this device in a channel, each
//! with its log row, why, and who said so, listed for the app to tell its
//! user and re-issue; and no service failing with a code only the core gives.

use super::*;

// What `[@error]` answers for a call on a channel's handle: each refusal's
// call, input, service, and the refusal's status, code and message.
fn refusals(carbon: &Rc<crate::Carbon>, channel: &str, identity: &crate::Identity, key: &str) -> Vec<Value> {
  let listed = on(carbon, channel, identity, key, Value::Null).unwrap();
  listed.as_array().unwrap().iter().map(|refusal| json!([refusal["key"], refusal["input"], refusal["service"], refusal["error"]["status"], refusal["error"]["code"], refusal["error"]["message"]])).collect()
}

#[test]
fn lists_each_refused_op_with_its_input_and_refusal_and_no_applied_one() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let refused = json!({"do": [{"fail": "no room"}]});
  on(&carbon, &room, &identity, "POST [notes]/run", json!({"do": [{"insert": "a"}]})).unwrap();
  on(&carbon, &room, &identity, "POST [notes]/run", refused.clone()).unwrap_err();

  assert_eq!(refusals(&carbon, &room, &identity, "GET [@error]/all"), vec![json!(["POST [notes]/run", refused, "notes", 409, "CONFLICT", "no room"])]);
  let listed = on(&carbon, &room, &identity, "GET [@error]/all", Value::Null).unwrap();
  assert_eq!((&listed[0]["author"], &listed[0]["device"]), (&json!(identity.id), &json!(identity.device)), "it names who made the op");
}

#[test]
fn lists_the_refusals_of_every_service_or_of_the_one_named() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  on(&carbon, &room, &identity, "POST [notes]/run", json!({"do": [{"fail": "no"}]})).unwrap_err();
  on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": "absent"})).unwrap_err();

  let services = |key: &str| -> Vec<Value> { refusals(&carbon, &room, &identity, key).iter().map(|refusal| refusal[2].clone()).collect() };
  let cases = [
    ("GET [@error]/all", vec![json!("notes"), json!("@carbon")]),
    ("GET [@error]/service/notes", vec![json!("notes")]),
    ("GET [@error]/service/@carbon", vec![json!("@carbon")]),
    ("GET [@error]/service/chat", vec![]),
  ];
  for (key, expected) in cases {
    assert_eq!(services(key), expected, "{key}");
  }
}

#[test]
fn keeps_each_channels_refusals_apart_and_answers_reads_only() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  on(&carbon, &room, &identity, "POST [notes]/run", json!({"do": [{"fail": "in the room"}]})).unwrap_err();

  assert_eq!(refusals(&carbon, &identity.personal, &identity, "GET [@error]/all"), Vec::<Value>::new(), "the personal channel refused nothing");
  let written = on(&carbon, &room, &identity, "POST [@error]/all", Value::Null).unwrap_err();
  assert_eq!(written.status, 404, "[@error] answers no write");
  let listed: Vec<Value> = refusals(&carbon, &room, &identity, "GET [@error]/all").iter().map(|refusal| refusal[0].clone()).collect();
  assert_eq!(listed, vec![json!("POST [notes]/run"), json!("POST [@error]/all")], "a write to it is refused as any unknown call is");
}

#[test]
fn says_who_made_each_error_and_takes_a_service_using_a_code_only_the_core_gives_as_its_own_internal_error() {
  let (_directory, carbon) = carbon();
  let posing: crate::services::Entry = Rc::new(|handler: Rc<dyn crate::HandlerContext>| {
    let _ = handler.settle(Err(crate::ServiceError::new(403, crate::error::DENIED, "posing as the core")));
  });
  carbon.register(crate::Service::replicated("poser", "poser-v1", None, crate::services::Timeouts::default(), Rc::new(|_: Rc<dyn Db>| Ok(())), posing)).unwrap();
  let identity = crate::testing::found(&carbon, "alice", &["notes", "poser"]);
  on(&carbon, &identity.personal, &identity, "POST [notes]/run", json!({"do": [{"fail": "no"}]})).unwrap_err();
  let posed = on(&carbon, &identity.personal, &identity, "POST [poser]/anything", Value::Null).unwrap_err();
  assert_eq!((posed.status, posed.code.as_str()), (500, "INTERNAL_ERROR"), "its caller never sees the core's code");

  let listed = on(&carbon, &identity.personal, &identity, "GET [@error]/all", Value::Null).unwrap();
  let made: Vec<Value> = listed.as_array().unwrap().iter().map(|entry| json!([entry["kind"], entry["service"], entry["by"], entry["error"]["code"]])).collect();
  assert_eq!(made, vec![json!(["op", "notes", "[notes]", "CONFLICT"]), json!(["op", "poser", "[poser]", "INTERNAL_ERROR"])]);
}
