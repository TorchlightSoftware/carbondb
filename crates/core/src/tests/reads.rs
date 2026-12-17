//! Consistent reads across services in a channel: a `callsync` read answers
//! each row as it stood at the reader's place, whatever order the service read
//! applied its ops in; it waits only for the service it reads; it refuses to
//! read more than one row by key; an op placed before the reader that changes
//! a row it read runs it again; a reader of a stopped service stops with it
//! and resumes with it; and a service calls only those it declares
//! (docs/internals.md).

use super::*;
use crate::testing::{hung, register_script_making};

// A room running `[roles]`, `[ledger]`, which reads it, and `[books]`, which
// reads both and posts to `[jots]`, beside `[notes]`.
fn books_and_roles() -> (tempfile::TempDir, Rc<crate::Carbon>, Rc<crate::ServiceStore>, Rc<crate::ServiceStore>) {
  let (directory, carbon, _identity, roles, books) = books_making(&[]);
  (directory, carbon, roles, books)
}

// The same room, and alice, who made it, where `[books]` makes the effects
// named in `always` again on every run, so counting what they made counts its runs.
fn books_making(always: &[&str]) -> (tempfile::TempDir, Rc<crate::Carbon>, crate::Identity, Rc<crate::ServiceStore>, Rc<crate::ServiceStore>) {
  let (directory, carbon) = carbon();
  let identity = alice(&carbon);
  let room = room_channel(&carbon, &identity);
  for (name, calls, made) in books_services(always) {
    register_script_making(&carbon, name, calls, made);
    on(&carbon, &room, &identity, "POST [@carbon]/services", json!({"name": name})).unwrap();
  }
  let (roles, books) = (service(&carbon, &room, "roles"), service(&carbon, &room, "books"));
  (directory, carbon, identity, roles, books)
}

// The room's services: each with the services it calls and the effects it makes again on every run.
fn books_services<'a>(always: &'a [&'a str]) -> [(&'static str, &'static [&'static str], &'a [&'a str]); 4] {
  [("jots", &[], &[]), ("roles", &[], &[]), ("ledger", &["roles"], &[]), ("books", &["roles", "ledger", "jots"], always)]
}

// Register the room's services again, as after a restart.
fn register_books(carbon: &Rc<crate::Carbon>) {
  books_services(&[]).into_iter().for_each(|(name, calls, made)| register_script_making(carbon, name, calls, made));
}

// What `[jots]` holds: one note for each post a run of `[books]` made.
fn jotted(carbon: &Rc<crate::Carbon>, books: &crate::ServiceStore) -> Value {
  texts(&service(carbon, &books.channel.id, "jots").store().reader().unwrap()).unwrap()
}

// Give someone a role in `[roles]`: their row, keyed by their name.
fn role(who: &str, role: &str) -> Value {
  json!([{"set": [who, role]}])
}

// Post an entry in `[books]`, only when sarah reads as the bookkeeper in `[roles]`.
fn entry() -> Value {
  json!([{"callsync": "GET [roles]/run", "input": {"do": [{"get": "sarah"}]}, "expect": ["bookkeeper"]}, {"insert": "entry"}])
}

#[test]
fn a_callsync_read_answers_as_of_the_readers_place_and_runs_again_when_an_earlier_op_changes_it() {
  let grant = || role("sarah", "bookkeeper");
  let revoke = || role("sarah", "none");
  let cases = [
    ("the service read is already past the reader's place", vec![("roles", grant(), 1), ("roles", revoke(), 20), ("books", entry(), 10)], vec![Ok(())]),
    ("a late revocation placed before it refuses it", vec![("roles", grant(), 1), ("books", entry(), 10), ("roles", revoke(), 5)], vec![Err(409)]),
    ("a late revocation placed after it leaves it applied", vec![("roles", grant(), 1), ("books", entry(), 10), ("roles", revoke(), 15)], vec![Ok(())]),
    ("a late grant placed before it lets it through", vec![("books", entry(), 10), ("roles", grant(), 5)], vec![Ok(())]),
    ("a late change to another row leaves it applied", vec![("roles", grant(), 1), ("books", entry(), 10), ("roles", role("bob", "none"), 5)], vec![Ok(())]),
  ];
  for (name, arrivals, expected) in cases {
    let (_directory, carbon, roles, books) = books_and_roles();
    for (to, script, time) in arrivals {
      arrives(&carbon, if to == "roles" { &roles } else { &books }, script, time);
    }
    assert_eq!(outcomes(&books), expected, "{name}");
    let posted = if expected == [Ok(())] { json!(["entry"]) } else { json!([]) };
    assert_eq!(texts(&books.store().reader().unwrap()).unwrap(), posted, "{name}");
  }
}

// Ann holds the inviter role, and Dave adds Bob from a laptop that is offline,
// then revokes Ann's role from his phone. Ann's invitation, placed between
// them, reads both rows: no commit of `[roles]` holds Ann as an inviter with
// Bob a member, yet once Bob's addition arrives the invitation goes through.
#[test]
fn a_read_of_two_rows_finds_each_as_it_stood_at_the_readers_place_though_no_commit_held_both() {
  let (_directory, carbon, roles, books) = books_and_roles();
  let invitation = json!([{"callsync": "GET [roles]/run", "input": {"do": [{"get": "ann"}, {"get": "bob"}]}, "expect": ["inviter", "member"]}, {"insert": "invitation"}]);
  arrives(&carbon, &roles, role("ann", "inviter"), 1);
  arrives(&carbon, &roles, role("ann", "none"), 30);
  arrives(&carbon, &books, invitation, 25);
  assert_eq!(outcomes(&books), vec![Err(409)], "Bob is not a member yet");
  arrives(&carbon, &roles, role("bob", "member"), 20);
  assert_eq!(outcomes(&roles), vec![Ok(()), Ok(()), Ok(())]);
  assert_eq!(outcomes(&books), vec![Ok(())], "the invitation runs again as of its place, and goes through");
}

// Martha holds no role, and her device, modified, sends an entry whose log
// row records `[roles]` answering that she is the bookkeeper. Through `call`,
// every replica replays the recorded answer and applies it; through
// `callsync`, each reads `[roles]` itself and refuses it, consulting nothing
// her device recorded.
#[test]
fn a_forged_answer_recorded_on_an_op_stands_through_call_and_is_never_consulted_through_callsync() {
  let cases = [("call", vec![Ok(())]), ("callsync", vec![Err(409)])];
  for (binding, expected) in cases {
    let (_directory, carbon, _roles, books) = books_and_roles();
    let ask = json!({"do": [{"get": "martha"}]});
    let forged = crate::ops::effects::Made { name: "call".into(), input: json!({"key": "GET [roles]/run", "input": ask}), output: Ok(json!(["bookkeeper"])) };
    arrives_recording(&carbon, &books, json!([{binding: "GET [roles]/run", "input": ask, "expect": ["bookkeeper"]}, {"insert": "entry"}]), 10, Some(vec![forged]));
    assert_eq!(outcomes(&books), expected, "{binding}");
  }
}

// Dave changes Sarah's role while Ann, Bob and Sarah post in `[books]`, each
// post reading its author's role row; his change sorts before posts already
// applied. Only Sarah's post read her row, so only it runs again.
#[test]
fn a_role_change_runs_again_only_the_posts_that_read_its_row() {
  let (_directory, carbon, _identity, roles, books) = books_making(&["call"]);
  let post = |who: &str| json!([{"callsync": "GET [roles]/run", "input": {"do": [{"get": who}]}}, {"call": "POST [jots]/run", "input": {"do": [{"insert": who}]}}]);
  for (time, who) in [(1, "ann"), (2, "bob"), (3, "sarah")] {
    arrives(&carbon, &roles, role(who, "bookkeeper"), time);
    arrives(&carbon, &books, post(who), 10 + time);
  }
  assert_eq!(jotted(&carbon, &books), json!(["ann", "bob", "sarah"]));
  arrives(&carbon, &roles, role("sarah", "none"), 5);
  assert_eq!(jotted(&carbon, &books), json!(["ann", "bob", "sarah", "sarah"]), "Sarah's post ran again, and no other");
}

// A late revocation refuses Sarah's payment, which undoes the ledger row its
// `callsync` write made; a check that read that row runs again, while one
// that read another ledger row, and so changed nothing, does not.
#[test]
fn a_rewind_cascades_through_a_cause_and_a_read_and_stops_where_nothing_it_read_changed() {
  let (_directory, carbon, identity, roles, books) = books_making(&["call"]);
  let ledger = service(&carbon, &books.channel.id, "ledger");
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  arrives(&carbon, &ledger, json!([{"set": ["rent", "paid"]}]), 2);
  let jot = |text: &str| json!({"call": "POST [jots]/run", "input": {"do": [{"insert": text}]}});
  let check = |row: &str| json!([{"callsync": "GET [ledger]/run", "input": {"do": [{"get": row}]}}, jot(row)]);
  let pay = json!([{"callsync": "GET [roles]/run", "input": {"do": [{"get": "sarah"}]}, "expect": ["bookkeeper"]}, {"callsync": "POST [ledger]/run", "input": {"do": [{"set": ["wages", "paid"]}]}}, jot("pay")]);
  for script in [pay, check("wages"), check("rent")] {
    on(&carbon, &books.channel.id, &identity, "POST [books]/run", json!({"do": script})).unwrap();
  }
  assert_eq!(jotted(&carbon, &books), json!(["pay", "rent", "wages"]));
  arrives(&carbon, &roles, role("sarah", "none"), 5);
  assert_eq!(outcomes(&books), vec![Err(409), Ok(()), Ok(())], "the payment is refused at its place");
  assert_eq!(texts(&ledger.store().reader().unwrap()).unwrap(), json!(["paid"]), "and the wages row it wrote is undone with it");
  assert_eq!(jotted(&carbon, &books), json!(["pay", "rent", "wages", "wages"]), "the check of the wages row ran again, and the check of rent did not");
}

// Ann watches what `[books]` reads of what `[ledger]` reads of `[roles]`,
// each through `callsync`. Every one of them keeps its notes in a table named
// `note`, yet only a commit to `[roles]`, the one whose `note` the chain read,
// runs her watch again.
#[test]
fn a_watch_runs_again_when_a_service_it_read_through_a_chain_of_callsync_reads_commits_what_it_read() {
  let (_directory, carbon, identity, roles, _books) = books_making(&[]);
  let room = roles.channel.id.clone();
  let handed = Rc::new(std::cell::RefCell::new(vec![]));
  let into = Rc::clone(&handed);
  let watch = carbon.watch(&room, Some(&identity.id), "GET [books]/texts-of/ledger/roles", Rc::new(move |answer: crate::Result<Value>| into.borrow_mut().push(answer.unwrap()))).unwrap();
  let cases = [("jots", false), ("ledger", false), ("books", false), ("roles", true)];
  for (to, runs_again) in cases {
    let settled = call_now(&carbon, &service(&carbon, &room, to), &actor(&identity), &format!("POST [{to}]/run"), json!({"do": [{"insert": to}]})).unwrap();
    assert_eq!(settled.watches.contains(&watch), runs_again, "a commit to [{to}]");
  }
  assert_eq!(*handed.borrow(), [json!([]), json!(["roles"])]);
}

#[test]
fn a_read_through_callsync_reads_one_row_by_key_and_a_search_goes_through_call() {
  let cases = [("callsync", Err(400)), ("call", Ok(()))];
  for (binding, expected) in cases {
    let (_directory, carbon, roles, books) = books_and_roles();
    arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
    arrives(&carbon, &books, json!([{binding: "GET [roles]/run", "input": {"do": [{"read": true}]}}]), 10);
    assert_eq!(outcomes(&books), vec![expected], "{binding}");
  }
}

#[test]
fn a_callsync_read_made_inside_a_callsync_read_is_as_of_the_first_callers_place() {
  let (_directory, carbon, roles, books) = books_and_roles();
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  arrives(&carbon, &roles, role("sarah", "none"), 20);
  let through_ledger = json!([{"callsync": "GET [ledger]/run", "input": {"do": [{"callsync": "GET [roles]/run", "input": {"do": [{"get": "sarah"}]}}]}, "expect": [["bookkeeper"]]}, {"insert": "entry"}]);
  arrives(&carbon, &books, through_ledger, 10);
  assert_eq!(outcomes(&books), vec![Ok(())]);
}

#[test]
fn a_reader_waits_only_for_the_service_it_reads_to_apply_the_ops_before_its_place() {
  let (_directory, carbon, roles, books) = books_and_roles();
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  arrives(&carbon, &roles, json!([{"set": ["sarah", "none"]}, {"hang": true}]), 5);
  arrives(&carbon, &books, entry(), 10);
  assert_eq!(outcomes(&books), vec![Err(0)], "the entry waits for the revocation placed before it");
  let notes = service(&carbon, &books.channel.id, "notes");
  arrives(&carbon, &notes, json!([{"insert": "chat"}]), 7);
  assert_eq!(outcomes(&notes), vec![Ok(())], "a service that reads no other never waits");
  for revocation in hung() {
    revocation.settle(Ok(json!([]))).unwrap();
  }
  assert_eq!(outcomes(&books), vec![Err(409)], "then reads Sarah's role as of its place, revoked");
}

// `[roles]` declares no calls, so its op at 5 writing into `[books]`, which
// reads it, is refused the same on every device, rather than queuing behind
// `[books]`' entry waiting on it; the entry goes on.
#[test]
fn a_call_to_a_service_the_caller_does_not_declare_is_refused_on_every_device() {
  let (_directory, carbon, roles, books) = books_and_roles();
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  arrives(&carbon, &roles, json!([{"call": "POST [books]/run", "input": {"do": [{"insert": "from roles"}]}}]), 5);
  arrives(&carbon, &books, entry(), 10);
  assert_eq!(outcomes(&roles), vec![Ok(()), Err(400)]);
  assert_eq!(outcomes(&books), vec![Ok(())]);
  let Some((_, error)) = error_of(&roles, &entries(&roles)[1].hash) else { panic!("refused") };
  assert_eq!(error.message, "[roles] calls POST [books]/run, but its service.toml does not name [books] in `calls`");
}

// `[roles]` is applying an op placed after `[books]`' entry, which holds its
// file; the entry reads Sarah's row all the same, and its read is recorded
// with its result in `[books]`' own store, in the same commit, so no crash
// keeps one without the other.
#[test]
fn a_read_is_recorded_with_its_readers_result_while_the_store_read_is_applying_an_op() {
  let (_directory, carbon, roles, books) = books_and_roles();
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  arrives(&carbon, &roles, json!([{"hang": true}]), 20);
  arrives(&carbon, &books, entry(), 10);
  assert_eq!(outcomes(&books), vec![Ok(())]);
  let recorded = books.store().all("SELECT read_store, tbl, key, reader FROM carbon_read", &[]).unwrap();
  assert_eq!(recorded, [json!({"read_store": roles.id, "tbl": "note", "key": r#"["sarah"]"#, "reader": entries(&books)[0].hash})]);
  for busy in hung() {
    busy.settle(Ok(json!([]))).unwrap();
  }
}

// Fill a store's file, so its next op that writes much meets a full disk, a
// system failure that stops it; and free it again.
fn fill(space: &crate::ServiceStore) {
  let pages = space.store().get("PRAGMA page_count", &[]).unwrap()["page_count"].clone();
  space.store().run_batch(&format!("PRAGMA max_page_count = {pages}")).unwrap();
}

fn free(space: &crate::ServiceStore) {
  space.store().run_batch("PRAGMA max_page_count = 1073741823").unwrap();
}

// A role too long for a full disk.
fn large_role() -> Value {
  role("bob", &"x".repeat(64 * 1024))
}

fn stopped_by(space: &crate::ServiceStore) -> Option<Value> {
  match space.run_state() {
    crate::RunState::Stopped { error } => error.details.map(|details| details["stopped"].clone()),
    _ => None,
  }
}

// `[roles]` stopped on a full disk: `[ledger]`'s entry reads it, so
// `[ledger]` stops too, the entry still pending; `[books]`, reading
// `[ledger]`, stops in turn. Resuming `[roles]` once the disk is freed
// resumes them all, and the entries apply.
#[test]
fn a_reader_of_a_stopped_service_stops_with_it_its_op_pending_and_resumes_with_it() {
  let (_directory, carbon, roles, books) = books_and_roles();
  let ledger = service(&carbon, &books.channel.id, "ledger");
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  fill(&roles);
  arrives(&carbon, &roles, large_role(), 5);
  assert!(matches!(roles.run_state(), crate::RunState::Stopped { .. }));

  arrives(&carbon, &ledger, entry(), 10);
  assert_eq!((stopped_by(&ledger), outcomes(&ledger)), (Some(json!(roles.id)), vec![Err(0)]), "stopped by [roles], its entry pending");
  let refused = call_now(&carbon, &ledger, &crate::Actor::default(), "GET [ledger]/texts", Value::Null).unwrap_err();
  assert_eq!((refused.status, refused.code.as_str()), (503, "SERVICE_STOPPED"));
  arrives(&carbon, &books, json!([{"callsync": "GET [ledger]/run", "input": {"do": [{"get": "entry"}]}}, {"insert": "audited"}]), 12);
  assert_eq!(stopped_by(&books), Some(json!(ledger.id)), "a reader of a reader stops too");

  free(&roles);
  carbon.resume(&roles);
  assert_eq!((outcomes(&roles), outcomes(&ledger), outcomes(&books)), (vec![Ok(()), Ok(())], vec![Ok(())], vec![Ok(())]));
  assert_eq!(texts(&ledger.store().reader().unwrap()).unwrap(), json!(["entry"]));
}

// `[books]`' entry already waits to read `[roles]` when `[roles]` stops: the
// wait ends, and `[books]` stops with it.
#[test]
fn a_reader_waiting_on_a_service_that_stops_stops_with_it_and_resumes_with_it() {
  let (_directory, carbon, roles, books) = books_and_roles();
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  arrives(&carbon, &roles, json!([{"hang": true}]), 5);
  arrives(&carbon, &books, entry(), 10);
  arrives(&carbon, &roles, large_role(), 7);
  assert_eq!(outcomes(&books), vec![Err(0)], "the entry waits for [roles]' ops placed before it");
  fill(&roles);
  for busy in hung() {
    busy.settle(Ok(json!([]))).unwrap();
  }
  assert_eq!((stopped_by(&books), outcomes(&books)), (Some(json!(roles.id)), vec![Err(0)]));

  free(&roles);
  carbon.resume(&roles);
  assert_eq!(outcomes(&books), vec![Ok(())]);
}

// `[roles]` revokes Sarah's role at a place before `[books]`' entry, which
// read it; a power loss takes `[books]`' commits since, so the entry stands
// applied though the row it read changed. As `[books]` opens it reads the
// row again as of the entry's place, finds it changed, and runs the entry
// again, which now refuses it.
#[test]
fn a_reader_whose_run_again_a_power_loss_lost_runs_again_as_its_store_opens() {
  let (directory, carbon, _identity, roles, books) = books_making(&[]);
  let room = books.channel.id.clone();
  arrives(&carbon, &roles, role("sarah", "bookkeeper"), 1);
  arrives(&carbon, &books, entry(), 10);
  let before = crate::testing::FileCopy::of(books.store().path());
  arrives(&carbon, &roles, role("sarah", "none"), 5);
  assert_eq!(outcomes(&books), vec![Err(409)]);
  drop((roles, books));
  crate::testing::turn_off(carbon);
  before.restore();

  let restarted = crate::testing::reopen(&directory);
  register_books(&restarted);
  let books = service(&restarted, &room, "books");
  assert_eq!(outcomes(&books), vec![Err(409)], "runs again as of its place, and is refused");
  assert_eq!(texts(&books.store().reader().unwrap()).unwrap(), json!([]));
}
