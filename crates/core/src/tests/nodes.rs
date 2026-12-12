use super::*;
use p2panda_encryption::traits::KeyBundle;
use crate::testing::{awaited, found, on_awaited, reopen, replicated, texts, until};

// An identity's node, once it has started.
fn node(carbon: &Rc<crate::Carbon>, identity: &str) -> std::sync::Arc<p2panda::Node> {
  awaited(|ready| carbon.with_node(identity, ready)).unwrap()
}

#[test]
fn each_identity_runs_a_node_signing_with_its_device_key_across_restarts() {
  let (directory, carbon) = replicated();
  let identity = alice(&carbon);
  let started = node(&carbon, &identity.id);
  assert_eq!(started.id().to_hex(), identity.device);
  let identity_key = *crate::nodes::runtime().block_on(started.me()).unwrap().key_bundle().identity_key();
  assert!(carbon.node_path(&identity.device).exists());
  drop((started, carbon));
  let carbon = reopen(&directory);
  let restarted = node(&carbon, &identity.id);
  assert_eq!(restarted.id().to_hex(), identity.device);
  until(|| [&identity.channel, &identity.personal].iter().all(|space| carbon.followed(space).is_some()));
  assert_eq!(*crate::nodes::runtime().block_on(restarted.me()).unwrap().key_bundle().identity_key(), identity_key);
}

#[test]
fn each_identity_has_a_node_of_its_own() {
  let (_directory, carbon) = replicated();
  let identities: Vec<_> = ["alice", "bob"].iter().map(|slug| found(&carbon, slug, &[])).collect();
  let ids: Vec<String> = identities.iter().map(|identity| node(&carbon, &identity.id).id().to_hex()).collect();
  assert_eq!(ids, identities.iter().map(|identity| identity.device.clone()).collect::<Vec<_>>());
  assert_ne!(ids[0], ids[1]);
}

#[test]
fn a_single_node_carbondb_runs_no_node() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  assert_eq!(awaited(|ready| carbon.with_node(&identity.id, ready)).unwrap_err().status, 404);
}

#[test]
fn publishes_each_op_this_device_applied_in_a_synced_channel_once() {
  let (_directory, carbon) = replicated();
  let identity = alice(&carbon);
  let channel = carbon.channel(&identity.channel).unwrap();
  let hashes = |sql: &str| -> Vec<String> { channel.log().reader().unwrap().all(sql, &[]).unwrap().iter().map(|row| row["hash"].as_str().unwrap().to_string()).collect() };
  let applied = || hashes("SELECT hash FROM carbon_outcome WHERE outcome = 'applied' ORDER BY hash");
  let published = || hashes("SELECT hash FROM carbon_oplog WHERE seq IS NOT NULL ORDER BY hash");
  crate::testing::until(|| !applied().is_empty() && published() == applied());
  assert_eq!(identity.channel.len(), 64, "the own channel's id is its p2panda space's");
  assert!(carbon.followed(&identity.personal).is_some());
}

#[test]
fn a_failed_carbon_op_stops_following_the_p2panda_spaces_it_created() {
  let (directory, carbon) = replicated();
  let identity = alice(&carbon);
  let followed = || carbon.nodes.spaces.followed_ids().len();
  let held = || std::fs::read_dir(directory.path().join("data").join(&identity.id)).unwrap().count();
  let (before, files) = (followed(), held());
  let unusable = awaited(|answer| carbon.call(Some(&identity.personal), Some(&identity.id), "POST [@carbon]/channel", json!({"name": "!!"}), answer)).unwrap_err();
  assert_eq!(unusable.status, 400, "its name gives no slug, so its ref is refused after the channel was created");
  assert_eq!((followed(), held()), (before, files), "the channel and its p2panda space are gone");
}

// Founding waits on the identity's node starting, inside `[@carbon]`'s
// `create` effect, which has as long as the builtins' p2panda effects.
#[test]
fn founding_waits_for_its_node_to_start_longer_than_a_default_effect_timeout() {
  use crate::testing::{later, until};
  let (_directory, carbon, timers) = crate::testing::syncing_timed("mode = \"ref\"\nmdns = \"off\"");
  let input = json!({"slug": "alice", "device": "Pixel9", "services": []});
  let founded = later(|answer| carbon.call(None, None, "POST [@carbon]/identity", input, answer));
  until(|| !timers.delays().is_empty());
  timers.pass(std::time::Duration::from_millis(500));
  until(|| founded.borrow().is_some());
  assert!(founded.borrow_mut().take().unwrap().is_ok(), "the node's start fits within create's time");
}

// A message as it would arrive on a space of alice's, made by `device` for
// alice at `time`, from the p2panda author given; `n` names its operation.
fn message(space: &str, identity: &crate::Identity, device: &str, author: &str, time: u64, n: u8) -> crate::nodes::spaces::Arrival {
  let actor = Actor { identity: Some(identity.id.clone()), device: Some(device.to_string()) };
  let call = <crate::Call as Routing>::from_key("POST [notes]/run").unwrap();
  let op = crate::ops::op::stamp(&actor, &call, &json!({"do": [{"insert": format!("note {n}")}]}), "notes-v1", time);
  crate::nodes::spaces::Arrival { space: space.to_string(), operation: p2panda::Hash::digest([n]), author: author.to_string(), seq: u64::from(n), row: oplog::LogRow::new(op), own: false, signed: "{}".into() }
}

// The same message with its input changed after it was stamped.
fn forged(honest: crate::nodes::spaces::Arrival) -> crate::nodes::spaces::Arrival {
  let op = honest.row.op.clone();
  crate::nodes::spaces::Arrival { row: oplog::LogRow::new(crate::Op::new(op.key, json!({"do": []}), op.author, op.device, op.version, op.time, op.hash)), ..honest }
}

#[test]
fn a_message_that_fails_the_check_is_kept_as_evidence_and_one_not_yet_admissible_is_held() {
  let (_directory, carbon, timers) = crate::testing::syncing_timed("mode = \"ref\"\nmdns = \"off\"");
  let identity = alice(&carbon);
  let notes = crate::testing::personal_notes(&carbon, &identity);
  let personal = identity.personal.clone();
  until(|| carbon.followed(&personal).is_some());
  let (stranger, now) = (crate::keys::generate().unwrap().public, crate::ops::clock::wall());
  let listed = || on(&carbon, &personal, &identity, "GET [@error]/all", Value::Null).unwrap().as_array().unwrap().clone();
  let failed = || listed().iter().map(|entry| entry["error"]["details"]["failed"].as_str().unwrap().to_string()).collect::<std::collections::BTreeSet<_>>();
  let held = || carbon.followed(&personal).unwrap().held.borrow().len();

  carbon.arrived(message(&personal, &identity, &identity.device, &stranger, now, 1));
  carbon.arrived(forged(message(&personal, &identity, &identity.device, &identity.device, now, 2)));
  assert_eq!(failed(), ["device is not the p2panda author", "hash"].map(String::from).into());
  let kept: Vec<Value> = listed().iter().map(|entry| json!([entry["kind"], entry["by"], entry["error"]["code"]])).collect();
  assert_eq!(kept, vec![json!(["message", "core", "PROTOCOL_ERROR"]); 2], "each kept as the core's, under a code only it gives");

  carbon.arrived(message(&personal, &identity, &identity.device, &identity.device, now + 10 * 60 * 1000, 3));
  carbon.arrived(message(&personal, &identity, &stranger, &stranger, now, 4));
  assert_eq!(held(), 2, "one too early, one from a device alice does not list");
  timers.pass(crate::nodes::receive::UNLISTED_FOR);
  assert!(failed().contains("unlisted device"));
  assert_eq!(held(), 1, "the early one waits for the clock");
  assert_eq!(texts(notes.store()).unwrap(), json!([]), "none of them applied");
}

// The keys of the pairings a channel's log keeps.
fn pairings(carbon: &Rc<crate::Carbon>, channel: &str) -> Vec<String> {
  let rows = carbon.channel(channel).unwrap().log().reader().unwrap().all("SELECT key FROM carbon_pairing ORDER BY key", &[]).unwrap();
  rows.iter().map(|row| row["key"].as_str().unwrap().to_string()).collect()
}

#[test]
fn an_invitation_runs_until_it_is_cancelled_and_again_after_a_restart() {
  let (directory, carbon) = replicated();
  let identity = alice(&carbon);
  let invite = || on_awaited(&carbon, &identity.channel, &identity, "POST [identity]/invite", json!({"name": "Laptop", "tags": ["mobile"]})).unwrap();
  let (first, second) = (invite(), invite());
  let keys = |invited: &[&Value]| { let mut keys: Vec<String> = invited.iter().map(|invited| invited["invitation"].as_str().unwrap().to_string()).collect(); keys.sort(); keys };
  assert_eq!(pairings(&carbon, &identity.channel), keys(&[&first, &second]));
  let listed = on(&carbon, &identity.channel, &identity, "GET [identity]/invitations", Value::Null).unwrap();
  assert_eq!((listed[0]["name"].clone(), listed[0]["tags"].clone(), listed[0]["by"].clone()), (json!("Laptop"), json!(["mobile"]), json!(identity.device)));
  let code = crate::nodes::codes::Code::decode(first["code"].as_str().unwrap()).unwrap();
  assert!(matches!(code, crate::nodes::codes::Code::Invitation { admits: crate::nodes::codes::Admits::Device, .. }));

  let cancel = format!("DELETE [identity]/invitations/{}", first["invitation"].as_str().unwrap());
  assert_eq!(on_awaited(&carbon, &identity.channel, &identity, &cancel, Value::Null).unwrap(), json!({}));
  assert_eq!(pairings(&carbon, &identity.channel), keys(&[&second]));
  assert!(!carbon.pairing_runs(first["invitation"].as_str().unwrap()));
  assert_eq!(on_awaited(&carbon, &identity.channel, &identity, &cancel, Value::Null).unwrap_err().status, 404);
  let spent = json!({"code": "scanned", "invitation": first["invitation"]});
  assert_eq!(on_awaited(&carbon, &identity.channel, &identity, "POST [identity]/welcome", spent).unwrap_err().status, 404, "a cancelled invitation welcomes no one");

  drop(carbon);
  let carbon = reopen(&directory);
  until(|| carbon.pairing_runs(second["invitation"].as_str().unwrap()));
}

#[test]
fn a_device_asks_to_join_until_it_stops_or_its_code_expires_and_again_after_a_restart() {
  let (directory, carbon, timers) = crate::testing::syncing_timed("mode = \"ref\"\nmdns = \"off\"");
  let ask = || awaited(|answer| carbon.call(None, None, "POST [@carbon]/request", Value::Null, answer)).unwrap();
  let asked = ask();
  let device = asked["device"].as_str().unwrap().to_string();
  let crate::nodes::codes::Code::Device { member, .. } = crate::nodes::codes::Code::decode(asked["code"].as_str().unwrap()).unwrap() else { panic!("a device's code") };
  assert_eq!(crate::nodes::codes::member(&member).unwrap().id().to_hex(), device, "the code shows the device asking, with its key bundle");
  assert_eq!(pairings(&carbon, "system"), std::slice::from_ref(&device));
  node(&carbon, &device);

  let stop = format!("DELETE [@carbon]/requests/{device}");
  assert_eq!(awaited(|answer| carbon.call(None, None, &stop, Value::Null, answer)).unwrap(), json!({}));
  assert_eq!(pairings(&carbon, "system"), Vec::<String>::new());
  assert_eq!(awaited(|ready| carbon.with_node(&device, ready)).unwrap_err().status, 404, "a device that stopped asking runs no node");
  assert_eq!(awaited(|answer| carbon.call(None, None, &stop, Value::Null, answer)).unwrap_err().status, 404);

  let expiring = ask()["device"].as_str().unwrap().to_string();
  timers.pass(crate::nodes::pairing::EXPIRES);
  assert_eq!(pairings(&carbon, "system"), Vec::<String>::new(), "an expired code asks no more");
  assert_eq!(awaited(|ready| carbon.with_node(&expiring, ready)).unwrap_err().status, 404);

  let waiting = ask()["device"].as_str().unwrap().to_string();
  drop(carbon);
  let carbon = reopen(&directory);
  until(|| carbon.pairing_runs(&waiting));
  assert_eq!(node(&carbon, &waiting).id().to_hex(), waiting, "it asks again on a node under its own key");
}
