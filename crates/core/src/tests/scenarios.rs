//! Scenarios (`crate::testing::scenarios`): ops a workload draws, delivered
//! to replicas in different orders and frames, converge on the same ops,
//! outcomes and cell hashes; what each replay cost is measured.
//!
//! The ignored tests are tools: `write_the_scenario_corpus` writes the
//! corpus `fixtures/workloads.json` names into `fixtures/scenarios`;
//! `measure_the_loads` replays its loads and reports what they cost; and
//! `search_for_divergence` draws scenarios from many seeds. A scenario that
//! diverges is shrunk and kept in `fixtures/scenarios`, so every later run
//! replays it. Run one with
//! `cargo test -p carbondb --release measure_the_loads -- --ignored --nocapture`,
//! and only some loads with `CARBONDB_LOADS=chat-text-100,chat-text-1000`.

use std::collections::BTreeSet;

use serde_json::json;

use crate::Db;
use crate::testing::scenarios::*;

fn chat(ops: usize) -> Chat {
  Chat { members: 3, devices: 2, ops, text: 20, edits: 15, deletes: 5, replicas: 2, frame: 6, late: 15 }
}

fn spec(seed: u64, chat: Chat) -> Spec {
  Spec { name: format!("chat-{seed}"), seed, workload: Workload::Chat(chat), pragmas: Default::default() }
}

// An op of a hand-made chat scenario, made at `time` by a member's only device.
fn made(time: u64, member: usize, key: &str, named: Option<usize>, input: serde_json::Value) -> Made {
  let path = named.map(|op| [("id".to_string(), op)].into()).unwrap_or_default();
  Made { time, author: format!("member-{member}"), device: format!("member-{member}-device"), key: key.into(), path, input }
}

// A member posts, edits her post and deletes it: the edit and the delete
// each read and write the message's row.
fn post_edit_delete(late: Vec<Vec<usize>>) -> Scenario {
  let ops = vec![
    made(1_000, 0, "POST [chat]/messages", None, json!({"text": "first"})),
    made(2_000, 0, "PUT [chat]/messages/:id", Some(0), json!({"text": "first, edited"})),
    made(3_000, 0, "DELETE [chat]/messages/:id", Some(0), json!({})),
  ];
  Scenario { services: vec!["chat".into()], ops, replicas: vec![Delivery::live(3), Delivery { frames: late }] }
}

// Two members post, then the first edits her post.
fn post_post_edit(late: Vec<Vec<usize>>) -> Scenario {
  let ops = vec![
    made(1_000, 0, "POST [chat]/messages", None, json!({"text": "first"})),
    made(2_000, 1, "POST [chat]/messages", None, json!({"text": "second"})),
    made(3_000, 0, "PUT [chat]/messages/:id", Some(0), json!({"text": "first, edited"})),
  ];
  Scenario { services: vec!["chat".into()], ops, replicas: vec![Delivery::live(3), Delivery { frames: late }] }
}

// Replay a scenario, and fail when its replicas diverge, keeping the
// scenario shrunk in the corpus for every later run to replay.
fn converged(name: &str, scenario: &Scenario) -> Vec<Replica> {
  let replicas = replay(scenario);
  if let Some(replica) = diverging(&replicas) {
    let shrunk = shrink(scenario.clone(), |candidate| diverging(&replay(candidate)).is_some());
    let kept = corpus().join(format!("{name}-diverged.json"));
    shrunk.write(&kept);
    panic!("{name}: replica {replica} diverged from the first; shrunk to {} ops and kept at {}", shrunk.ops.len(), kept.display());
  }
  replicas
}

#[test]
fn dice_draw_the_same_numbers_from_a_seed_everywhere() {
  let mut dice = Dice::new(0);
  assert_eq!([dice.next(), dice.next(), dice.next()], [0xe220_a839_7b1d_cdaf, 0x6e78_9e6a_a1b9_65f4, 0x06c4_5d18_8009_454f], "SplitMix64's own sequence");
}

#[test]
fn a_spec_draws_the_same_whole_scenario_every_time() {
  let cases = [("small", spec(1, chat(40))), ("larger", spec(2, chat(200))), ("mostly late, one op a frame", spec(3, Chat { late: 80, frame: 1, ..chat(50) }))];
  for (why, spec) in cases {
    let drawn = generate(&spec);
    assert_eq!(drawn, generate(&spec), "{why}: drawn again");
    assert!(drawn.is_whole(), "{why}: every replica receives every op once");
    assert_eq!(drawn.replicas[0], Delivery::live(drawn.ops.len()), "{why}: the first replica is online throughout");
    assert_eq!(drawn.replicas.len(), 3, "{why}");
  }
}

#[test]
fn a_chat_edits_and_deletes_only_its_authors_own_earlier_posts() {
  let drawn = generate(&spec(4, chat(300)));
  let changes: Vec<&Made> = drawn.ops.iter().filter(|made| !made.path.is_empty()).collect();
  assert!(changes.iter().any(|made| made.key.starts_with("PUT")) && changes.iter().any(|made| made.key.starts_with("DELETE")));
  for change in changes {
    let post = &drawn.ops[change.path["id"]];
    assert_eq!((post.key.as_str(), &post.author), ("POST [chat]/messages", &change.author));
  }
}

#[test]
fn dropping_an_op_drops_the_ops_naming_it_and_renumbers_the_rest() {
  let scenario = post_post_edit(vec![vec![0], vec![2, 1]]);
  let cases = [
    ("the post the edit names", BTreeSet::from([0]), vec!["second"], vec![vec![0]]),
    ("the other post", BTreeSet::from([1]), vec!["first", "first, edited"], vec![vec![0], vec![1]]),
    ("the edit", BTreeSet::from([2]), vec!["first", "second"], vec![vec![0], vec![1]]),
  ];
  for (why, dropped, texts, frames) in cases {
    let smaller = without_ops(&scenario, &dropped);
    assert_eq!(smaller.ops.iter().map(|made| made.input["text"].as_str().unwrap()).collect::<Vec<_>>(), texts, "{why}");
    assert_eq!(smaller.replicas[1].frames, frames, "{why}: frames left empty are dropped");
    assert!(smaller.is_whole(), "{why}");
  }
}

#[test]
fn shrinking_cuts_a_scenario_down_while_it_still_fails() {
  let drawn = generate(&spec(5, chat(60)));
  let fails = |scenario: &Scenario| scenario.ops.iter().any(|made| made.key.starts_with("PUT"));
  let shrunk = shrink(drawn, fails);
  assert_eq!(shrunk.ops.iter().map(|made| made.key.as_str()).collect::<Vec<_>>(), vec!["POST [chat]/messages", "PUT [chat]/messages/:id"], "an edit, and the post it names");
  assert_eq!(shrunk.replicas.len(), 2);
  assert!(shrunk.is_whole());
}

#[test]
fn a_line_fit_finds_the_bytes_every_op_costs_and_each_byte_of_payload() {
  let points: Vec<(f64, f64)> = [10.0, 100.0, 1000.0].iter().map(|payload| (*payload, 600.0 + 3.0 * payload)).collect();
  let (fixed, per_byte) = fit(&points);
  assert!((fixed - 600.0).abs() < 1e-6 && (per_byte - 3.0).abs() < 1e-9, "{fixed} + {per_byte} per byte");
}

#[test]
fn an_edit_names_the_message_its_post_made() {
  let replicas = converged("an edit", &post_post_edit(vec![vec![0, 1, 2]]));
  let held = replicas[0].held();
  let outcomes: Vec<&str> = held["chat"]["ops"].as_array().unwrap().iter().map(|op| op[1].as_str().unwrap()).collect();
  assert_eq!(outcomes, vec!["Applied"; 3]);
  let texts = replicas[1].stores[0].store().all("SELECT text FROM message ORDER BY sent_at", &[]).unwrap();
  assert_eq!(texts, vec![json!({"text": "first, edited"}), json!({"text": "second"})]);
}

#[test]
fn a_late_edit_rewinds_the_delete_of_its_message_unless_they_arrive_in_one_frame() {
  let cases = [
    ("the edit arrives after the delete applied", vec![vec![0], vec![2], vec![1]], 1),
    ("the edit arrives in the delete's frame", vec![vec![0], vec![2, 1]], 0),
    ("in the shared order", vec![vec![0], vec![1], vec![2]], 0),
  ];
  for (why, frames, rewinds) in cases {
    let replicas = converged(why, &post_edit_delete(frames));
    let (live, late) = (replicas[0].stores[0].work(), replicas[1].stores[0].work());
    assert_eq!((live.runs, live.rewinds), (3, 0), "{why}: the replica online throughout runs each op once");
    // A rewind costs the late op's run in place, rolled back, and a run again of each op it undid.
    assert_eq!((late.rewinds, late.undone, late.runs), (rewinds, rewinds, 3 + 2 * rewinds), "{why}");
  }
}

#[test]
fn a_late_post_of_another_message_applies_in_place_beside_an_edit() {
  let replicas = converged("a late post", &post_post_edit(vec![vec![0], vec![2], vec![1]]));
  assert_eq!(replicas[1].stores[0].work().rewinds, 0, "the edit looked its message up by its whole key, so another row's insert fits in place");
}

#[test]
fn a_replay_measures_the_bytes_of_the_log_and_each_service_table() {
  let scenario = post_post_edit(vec![vec![0, 1, 2]]);
  let replicas = converged("measured", &scenario);
  let measure = Measure::of(&scenario, &replicas[0]);
  for table in ["log/carbon_oplog", "chat/message", "chat/carbon_result", "chat/carbon_write"] {
    assert!(measure.bytes.get(table).is_some_and(|bytes| *bytes > 0), "{table} in {:?}", measure.bytes.keys());
  }
  assert_eq!((measure.ops, measure.payload), (3, scenario.payload()));
  assert!(measure.applying > std::time::Duration::ZERO);
}

// A replica that receives its ops late, in frames, loses the last commits
// of its log, of its store, or of both to different points, once they have
// all arrived; it starts again on what its files hold, receives every op
// again, and holds what the replica online throughout does: its store
// forgets the ops its log lost and applies them again in their turn, and
// takes up those it lost from its log.
#[test]
fn a_replica_that_lost_its_last_commits_to_a_power_loss_converges_once_its_ops_arrive_again() {
  let scenario = generate(&spec(6, Chat { late: 40, ..chat(40) }));
  let late = &scenario.replicas[1];
  let frames = late.frames.len();
  let chat = || File::Store("chat".into());
  let cases = [
    ("its log loses half its frames", vec![(File::Log, frames / 2)]),
    ("its store loses half its frames", vec![(chat(), frames / 2)]),
    ("its log loses more than its store", vec![(File::Log, frames / 3), (chat(), 2 * frames / 3)]),
    ("its store loses more than its log", vec![(chat(), frames / 3), (File::Log, 2 * frames / 3)]),
    ("both lose all but the first frame", vec![(File::Log, 0), (chat(), 0)]),
  ];
  let online = converged("online throughout", &Scenario { replicas: vec![scenario.replicas[0].clone()], ..scenario.clone() });
  assert!(frames >= 6, "enough frames to lose some: {frames}");
  for (why, files) in cases {
    let restarted = after_power_loss(&scenario, late, &PowerLoss { files });
    assert_eq!(restarted.held(), online[0].held(), "{why}");
  }
}

#[test]
fn every_scenario_kept_converges() {
  let kept = kept();
  assert!(!kept.is_empty(), "the corpus in {} is empty", corpus().display());
  for (name, scenario) in kept {
    converged(&name, &scenario);
  }
}

#[test]
#[ignore = "a tool: writes the corpus fixtures/workloads.json names"]
fn write_the_scenario_corpus() {
  for spec in Workloads::read().corpus {
    generate(&spec).write(&corpus().join(format!("{}.json", spec.name)));
  }
}

#[test]
#[ignore = "a tool: draws scenarios from many seeds, keeping any that diverges; CARBONDB_SEARCH says how many"]
fn search_for_divergence() {
  let seeds: u64 = std::env::var("CARBONDB_SEARCH").map_or(20, |count| count.parse().unwrap());
  for seed in 1..=seeds {
    let spec = spec(1_000 + seed, chat(40));
    converged(&spec.name, &generate(&spec));
  }
}

// The loads `CARBONDB_LOADS` names, comma-separated, or every load when it
// names none: one load alone is what a profiler runs.
fn loads_to_measure() -> Vec<Spec> {
  let loads = Workloads::read().loads;
  let Ok(names) = std::env::var("CARBONDB_LOADS") else { return loads };
  let names: BTreeSet<&str> = names.split(',').map(str::trim).collect();
  let chosen: Vec<Spec> = loads.into_iter().filter(|spec| names.contains(spec.name.as_str())).collect();
  assert_eq!(chosen.len(), names.len(), "CARBONDB_LOADS names a load fixtures/workloads.json does not: {names:?}");
  chosen
}

#[test]
#[ignore = "a tool: replays the loads fixtures/workloads.json names and reports what they cost; CARBONDB_LOADS picks some by name"]
fn measure_the_loads() {
  let mut sizes = vec![];
  println!("{:<28} {:>7} {:>4} {:>9} {:>9} {:>10} {:>6} {:>7} {:>8} {:>7} {:>7}", "load", "replica", "ops", "payload", "bytes", "µs apply", "runs", "rewinds", "taken up", "undone", "deepest");
  for spec in loads_to_measure() {
    let scenario = generate(&spec);
    let measures: Vec<Measure> = crate::store::tuning::with(&spec.pragmas, || converged(&spec.name, &scenario).iter().map(|replica| Measure::of(&scenario, replica)).collect());
    for (at, measure) in measures.iter().enumerate() {
      let work = measure.work;
      println!("{:<28} {:>7} {:>4} {:>9.0} {:>9.0} {:>10} {:>6} {:>7} {:>8} {:>7} {:>7}", spec.name, at, measure.ops, measure.payload_per_op(), measure.bytes_per_op(), measure.applying_per_op().as_micros(), work.runs, work.rewinds, work.taken_up, work.undone, work.deepest);
    }
    let live = &measures[0];
    for (table, bytes) in &live.bytes {
      println!("    {table:<40} {:>9.0} bytes per op", *bytes as f64 / live.ops as f64);
    }
    if spec.pragmas.is_empty() {
      sizes.push((live.payload_per_op(), live.bytes_per_op()));
    }
    println!("    report kept at {}", keep_report(&spec, &measures).display());
  }
  if sizes.len() > 1 {
    let (fixed, per_byte) = fit(&sizes);
    println!("bytes per op on the replica online throughout, at SQLite's defaults: {fixed:.0} + {per_byte:.2} per byte of payload");
  }
}
