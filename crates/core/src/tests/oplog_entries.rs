use super::*;

#[test]
fn logs_every_op_it_receives_and_keeps_what_became_of_it_as_its_result() {
  let (_directory, carbon) = carbon();
  let identity = alice(&carbon);
  let space = room(&carbon, &identity);
  let script = json!({"do": [{"call": "POST [notes]/run", "input": {"do": [{"insert": "a"}]}}]});
  call_now(&carbon, &space, &actor(&identity), "POST [notes]/run", script.clone()).unwrap();
  call_now(&carbon, &space, &actor(&identity), "POST [notes]/run", json!({"do": [{"fail": "no"}]})).unwrap_err();
  call_now(&carbon, &space, &actor(&identity), "GET [notes]/texts", Value::Null).unwrap();

  assert_eq!(logged(&space), vec!["POST [notes]/run", "POST [notes]/run"]);
  assert_eq!(outcomes(&space), vec![Ok(()), Err(409)]);
  let applied = &entries(&space)[0];
  assert_eq!((&applied.author, &applied.device, &applied.input, applied.version.as_str()), (&Some(identity.id.clone()), &Some(identity.device.clone()), &script, "notes-v1"));
  let calls = json!([{"key": "POST [notes]/run", "input": {"do": [{"insert": "a"}]}, "output": []}]);
  assert_eq!(results::of(space.store(), &applied.hash).unwrap(), Some(OpResult::applied(json!([[]]), calls)));
  assert_eq!(oplog::effects(space.channel.log(), &applied.hash).unwrap(), Some(vec![]), "a call to the same service is no effect");
  assert_eq!(texts(&space.store().reader().unwrap()).unwrap(), json!(["a"]));
}

#[test]
fn applies_an_op_left_without_a_result_once_its_service_is_registered_again() {
  let (directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let space = service(&carbon, &room, "notes");
  let call = crate::Call::from_key("POST [notes]/run").unwrap();
  let op = carbon.stamp(&actor(&identity), &call, &json!({"do": [{"insert": "after a crash"}]}), "notes");
  crate::testing::left(&space, op.clone());
  drop((space, carbon));

  let restarted = crate::testing::reopen(&directory);
  let space = service(&restarted, &room, "notes");
  assert!(matches!(space.run_state(), crate::RunState::Stopped { error } if error.code == "PACKAGE_UNAVAILABLE"), "this device lacks its package");
  assert_eq!(outcomes(&space), vec![Err(0)]);
  crate::testing::register_notes(&restarted);
  assert_eq!(outcomes(&space), vec![Ok(())]);
  assert_eq!(texts(&space.store().reader().unwrap()).unwrap(), json!(["after a crash"]));
}

#[test]
fn refuses_an_op_made_for_another_version_of_its_service() {
  let (directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let space = service(&carbon, &room, "notes");
  let call = crate::Call::from_key("POST [notes]/run").unwrap();
  let op = carbon.stamp(&actor(&identity), &call, &json!({"do": [{"insert": "old"}]}), "notes");
  let op = crate::Op::new(op.key, op.input, op.author, op.device, "notes-v0".into(), op.time, op.hash);
  crate::testing::left(&space, op.clone());
  drop((space, carbon));

  let restarted = crate::testing::reopen(&directory);
  crate::testing::register_notes(&restarted);
  let space = service(&restarted, &room, "notes");
  assert_eq!(outcomes(&space), vec![Err(409)]);
  assert_eq!(texts(&space.store().reader().unwrap()).unwrap(), json!([]));
}

#[test]
fn keeps_the_log_and_data_across_a_restart() {
  let (directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let space = service(&carbon, &room, "notes");
  call_now(&carbon, &space, &actor(&identity), "POST [notes]/run", json!({"do": [{"insert": "kept"}]})).unwrap();
  drop((space, carbon));

  let restarted = crate::testing::reopen(&directory);
  crate::testing::register_notes(&restarted);
  let space = service(&restarted, &room, "notes");
  assert_eq!(texts(&space.store().reader().unwrap()).unwrap(), json!(["kept"]));
  assert_eq!(logged(&space), vec!["POST [notes]/run"]);
}

// A late op, placed before one already applied, applies in the store, but a
// power loss takes it from the log: the store keeps its result, at its place,
// and once p2panda offers the op again the log holds it and nothing runs
// again (docs/decisions/lost-log-rows.md).
#[test]
fn a_store_keeps_the_result_of_an_op_its_log_lost_to_a_power_loss_until_the_op_arrives_again() {
  let (directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let space = service(&carbon, &room, "notes");
  arrives(&carbon, &space, json!([{"insert": "first"}]), 1);
  arrives(&carbon, &space, json!([{"insert": "kept"}]), 3);
  let log = crate::testing::FileCopy::of(space.channel.log().path());
  arrives(&carbon, &space, json!([{"insert": "late"}]), 2);
  assert_eq!(outcomes(&space), vec![Ok(()), Ok(()), Ok(())]);
  drop(space);
  crate::testing::turn_off(carbon);
  log.restore();

  let restarted = crate::testing::reopen(&directory);
  crate::testing::register_notes(&restarted);
  let space = service(&restarted, &room, "notes");
  assert_eq!((entries(&space).len(), crate::ops::pointers::hashes(space.store()).unwrap().len()), (2, 3), "the log lost the late op; the store kept it");
  arrives(&restarted, &space, json!([{"insert": "late"}]), 2);
  assert_eq!(outcomes(&space), vec![Ok(()), Ok(()), Ok(())]);
  assert_eq!(space.work(), crate::channels::service::Work::default(), "no op ran again");
  let mut texts = texts(&space.store().reader().unwrap()).unwrap().as_array().unwrap().clone();
  texts.sort_by_key(|text| text.to_string());
  assert_eq!(texts, [json!("first"), json!("kept"), json!("late")]);
}

// An op logged while another applies has its pointer held until that turn
// ends; a crash before then loses the pointer, never the op, and the store
// points to it again from its channel's log as it opens.
#[test]
fn a_pointer_held_while_an_op_applies_is_taken_up_again_after_a_crash() {
  let (directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  let space = service(&carbon, &room, "notes");
  arrives(&carbon, &space, json!([{"hang": true}]), 1);
  arrives(&carbon, &space, json!([{"insert": "logged meanwhile"}]), 2);
  assert_eq!((entries(&space).len(), crate::ops::pointers::hashes(space.store()).unwrap().len()), (2, 1), "both are logged; the second's pointer is held");
  // As a crash leaves it: the applying op's transaction never commits. The
  // hung call keeps this instance alive, so its lock is let go by hand.
  space.store().end_write(false).unwrap();
  drop((crate::testing::hung(), space, carbon));

  let restarted = crate::testing::reopen(&directory);
  crate::testing::register_notes(&restarted);
  let space = service(&restarted, &room, "notes");
  for busy in crate::testing::hung() {
    busy.settle(Ok(json!([]))).unwrap();
  }
  assert_eq!(outcomes(&space), vec![Ok(()), Ok(())]);
  assert_eq!(texts(&space.store().reader().unwrap()).unwrap(), json!(["logged meanwhile"]));
}
