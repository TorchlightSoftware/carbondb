use super::*;

#[test]
fn creates_a_channel_inside_another_and_points_to_it() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let create = |name: &str| on(&carbon, &identity.personal, &identity, "POST [@carbon]/channel", json!({"name": name})).unwrap();
  let created = create("Randall's Playhouse");
  assert_eq!((created["slug"].as_str(), created["kind"].as_str()), (Some("randalls-playhouse"), Some("channel")));
  assert_eq!(create("Randall's Playhouse")["slug"].as_str(), Some("randalls-playhouse-2"));
  let channel = created["channel"].as_str().unwrap();
  assert_eq!(carbon.find_ref(&identity.personal, "channel:randalls-playhouse").unwrap()["channel"], json!(channel));

  let playhouse = space_now(&carbon, channel).unwrap();
  assert_eq!(logged(&playhouse), vec!["POST [channel]/origin"]);
  let personal = carbon.local_store(&carbon.channel(&identity.personal).unwrap(), "carbon").unwrap();
  assert_eq!(logged(&personal), vec!["POST [@carbon]/services", "POST [@carbon]/channel", "POST [@carbon]/channel"], "[@carbon] logs in the channel it was called on");
  assert_eq!(logged(carbon.system()), vec!["POST [@carbon]/identity"]);
  assert_eq!(playhouse.channel.id, channel, "a channel's own [channel] belongs to it");
  let status = on(&carbon, channel, &identity, "GET [@carbon]/status", Value::Null).unwrap();
  assert_eq!(
    (&status["name"], &status["kind"], &status["access"], &status["sync"], &status["peers"], &status["services"]),
    (&json!("Randall's Playhouse"), &json!("channel"), &json!(["manage"]), &json!("off"), &json!([]), &json!([]))
  );
  assert_eq!(status["state"], json!("idle"));
}

#[test]
fn reports_the_status_of_a_channel_or_one_of_its_services_for_the_identity_acting() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let channel = on(&carbon, &room, &identity, "GET [@carbon]/status", Value::Null).unwrap();
  assert_eq!(channel["services"], json!([{"name": "notes", "access": ["manage"], "sync": "off", "state": "idle"}]));
  let notes = on(&carbon, &room, &identity, "GET [@carbon]/status", json!({"service": "notes"})).unwrap();
  assert_eq!(notes, json!({"name": "notes", "access": ["manage"], "sync": "off", "peers": [], "state": "idle"}));
  let stranger = now(|answer| carbon.call(Some(&room), None, "GET [@carbon]/status", Value::Null, answer)).unwrap();
  assert_eq!(stranger["access"], json!([]), "no one acting has no access, and no identity's access is borrowed");
  let refused = [("GET [@carbon]/status", json!({"service": "chat"}), 404), ("GET [@carbon]/status", json!("notes"), 400)];
  for (key, input, status) in refused {
    assert_eq!(on(&carbon, &room, &identity, key, input.clone()).unwrap_err().status, status, "{input}");
  }
  let system = call_now(&carbon, carbon.system(), &actor(&identity), "GET [@carbon]/status", json!({})).unwrap_err();
  assert_eq!(system.message, "Make this call on a channel's handle");
}

#[test]
fn refuses_a_call_no_service_of_the_channel_answers() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let refused = [
    ("a service the channel does not name", "GET [chat]/messages"),
    ("a local service this device does not run", "GET [@elsewhere]/x"),
    ("a [@carbon] call it does not answer", "POST [@carbon]/status"),
  ];
  for (why, key) in refused {
    assert_eq!(on(&carbon, &identity.personal, &identity, key, json!({})).unwrap_err().status, 404, "{why}");
  }
}

#[test]
fn names_a_service_it_creates_and_resolves_calls_to_it() {
  let (directory, carbon) = carbon();
  crate::testing::register_script(&carbon, "jots", &[]);
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let named = on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": "scratch", "package": "jots"})).unwrap();
  assert_eq!(named["version"], json!("jots-v1"));
  on(&carbon, &room, &identity, "POST [scratch]/run", json!({"do": [{"insert": "s"}]})).unwrap();
  assert_eq!(on(&carbon, &room, &identity, "GET [scratch]/texts", Value::Null).unwrap(), json!(["s"]));
  assert_eq!(texts(&service(&carbon, &room, "notes").store().reader().unwrap()).unwrap(), json!([]), "each service keeps its own tables");
  let services: Vec<Value> = on(&carbon, &room, &identity, "GET [channel]/services", Value::Null).unwrap().as_array().unwrap().iter().map(|named| named["name"].clone()).collect();
  assert_eq!(services, [json!("notes"), json!("scratch")]);
  let refused = [
    (json!({"name": "notes"}), 409),
    (json!({"name": "channel"}), 409),
    (json!({"name": "crm"}), 404),
  ];
  let spaces = || std::fs::read_dir(directory.path().join("data")).unwrap().count();
  let before = spaces();
  for (input, status) in refused {
    assert_eq!(on(&carbon, &room, &identity, "POST [@carbon]/services", input.clone()).unwrap_err().status, status, "{input}");
  }
  assert_eq!(spaces(), before, "a refused [@carbon] op deletes the spaces it created");
  assert_eq!(on(&carbon, &room, &identity, "GET [elsewhere]/texts", Value::Null).unwrap_err().status, 404);
}

#[test]
fn a_channel_names_a_service_only_on_carbons_signed_word() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let notes = service(&carbon, &room, "notes");
  let claimed = json!({"name": "copy", "space": notes.id, "package": "notes", "version": "notes-v1", "calls": [], "signature": "00"});
  let refused = on(&carbon, &room, &identity, "POST [channel]/services", claimed).unwrap_err();
  assert_eq!((refused.status, refused.message.as_str()), (403, "POST [channel]/services records only what [@carbon] signed with the op's device key"));
}

#[test]
fn only_a_builtin_service_makes_the_effects_that_pair_publish_and_revoke() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  for effect in ["invite", "welcome", "accept", "request", "publish", "revoke"] {
    let refused = on(&carbon, &identity.personal, &identity, "POST [notes]/run", json!({"do": [{"effect": effect, "input": {}}]})).unwrap_err();
    assert_eq!((refused.status, refused.message.clone()), (403, format!("Only a builtin service makes the effect {effect}")));
  }
}

#[test]
fn only_a_manager_changes_a_channel() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let personal = space_now(&carbon, &identity.personal).unwrap();
  let stranger = Actor { identity: Some("someone-else".into()), device: None };
  let error = call_now(&carbon, &carbon.local_store(&personal.channel, "carbon").unwrap(), &stranger, "POST [@carbon]/channel", json!({"name": "Room"})).unwrap_err();
  assert_eq!(error.status, 403);
  let leaving = call_now(&carbon, &personal, &stranger, "POST [channel]/leave", json!({})).unwrap_err();
  assert_eq!(leaving.code, "NOT_FOUND", "leaving needs no manage, only to be a member");
  assert_eq!(on(&carbon, &identity.personal, &identity, "GET [channel]/refs", Value::Null).unwrap(), json!([]));
}

#[test]
fn refuses_what_needs_peers_and_what_breaks_the_rules() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let alice_on = |key: &str, input: Value| on(&carbon, &identity.personal, &identity, key, input).unwrap_err().code;
  let cases = [
    ("POST [channel]/invite", json!({"contact": "sally", "access": "write"}), "SINGLE_NODE"),
    ("POST [channel]/invite", json!({"access": "owner"}), "BAD_REQUEST"),
    ("POST [channel]/accept", json!({"code": "scanned"}), "SINGLE_NODE"),
    ("POST [channel]/request", json!({}), "SINGLE_NODE"),
    ("POST [channel]/welcome", json!({"code": "scanned"}), "SINGLE_NODE"),
    ("POST [channel]/welcome", json!({"code": "scanned", "invitation": "i1"}), "NOT_FOUND"),
    ("POST [channel]/leave", json!({}), "SINGLE_NODE"),
    ("POST [channel]/revoke", json!({"device": identity.device}), "SINGLE_NODE"),
    ("POST [channel]/manage", json!({"add": ["sally"]}), "UNREACHABLE"),
    ("DELETE [channel]/members/sally", Value::Null, "NOT_FOUND"),
    (&format!("DELETE [channel]/members/{}", identity.id), Value::Null, "SINGLE_NODE"),
    ("DELETE [channel]/invitations/i1", Value::Null, "NOT_FOUND"),
    ("POST [channel]/origin", json!({"kind": "team", "name": "x", "manage": []}), "CONFLICT"),
    ("POST [channel]/ref", json!({"channel": "c1"}), "BAD_REQUEST"),
    ("POST [channel]/ref", json!({"channel": "c1", "kind": "team", "name": "!!"}), "BAD_REQUEST"),
    ("GET [channel]/nothing", Value::Null, "NOT_FOUND"),
    ("GET [channel]/ref", json!({"kind": "team", "slug": "sales"}), "NOT_FOUND"),
    ("POST [@carbon]/sync/start", Value::Null, "UNREACHABLE"),
  ];
  for (key, input, code) in cases {
    assert_eq!(alice_on(key, input), code, "{key}");
  }
  let system = |key: &str, input: Value| call_now(&carbon, carbon.system(), &actor(&identity), key, input).unwrap_err().code;
  assert_eq!(system("GET [@carbon]/status", json!({})), "BAD_REQUEST");
  assert_eq!(system("GET [@carbon]/nothing", Value::Null), "NOT_FOUND");
  assert_eq!(system("GET [channel]/refs", Value::Null), "NOT_FOUND");
  assert_eq!(on(&carbon, &identity.personal, &identity, "GET [channel]/members", Value::Null).unwrap(), json!([{"identity": identity.id, "access": "manage"}]));
  assert_eq!(on(&carbon, &identity.personal, &identity, "GET [channel]/invitations", Value::Null).unwrap(), json!([]));
}

#[test]
fn a_ref_to_the_same_channel_replaces_the_last() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  for name in ["Sales", "Sales West"] {
    on(&carbon, &identity.personal, &identity, "POST [channel]/ref", json!({"channel": "c1", "kind": "team", "name": name})).unwrap();
  }
  let refs = on(&carbon, &identity.personal, &identity, "GET [channel]/refs", Value::Null).unwrap();
  assert_eq!(refs, json!([{"channel": "c1", "kind": "team", "name": "Sales West", "slug": "sales-west", "cascade": []}]));
}

// Every replicated store's running cell hash, read off its results, is the
// hash of its tables read whole, what its service's setup wrote included,
// such as `[channel]`'s record of its migrations.
#[test]
fn each_replicated_stores_running_cell_hash_is_the_hash_of_its_tables_setup_included() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  room(&carbon, &identity);
  let replicated: Vec<_> = carbon.open_stores().into_iter().filter(|store| !crate::channels::service::LOCAL.contains(&store.runs.package.as_str())).collect();
  assert!(replicated.iter().any(|store| store.runs.package == "channel"), "[channel] stores are among them");
  for store in replicated {
    assert_eq!(crate::ops::results::cells_as_of(store.store(), None).unwrap(), store.store().cell_hash().unwrap(), "{} ({})", store.id, store.runs.package);
  }
  let channel = carbon.opened(&identity.personal).unwrap();
  let setup = channel.store().reader().unwrap().get("SELECT cells FROM carbon_base", &[]).unwrap();
  assert_ne!(setup["cells"], json!(crate::store::cells::CellHash::empty().to_hex()), "[channel]'s setup wrote cells of its own");
}
