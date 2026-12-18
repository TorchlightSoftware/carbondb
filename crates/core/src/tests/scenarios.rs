//! Scenarios (`crate::testing::scenarios`): ops a workload draws, delivered
//! to replicas in different orders and frames, converge on the same ops,
//! outcomes and cell hashes; what each replay cost is measured.
//!
//! The ignored tests are tools: `write_the_scenario_corpus` writes the
//! corpus `fixtures/workloads.json` names into `fixtures/scenarios`;
//! `measure_the_light_loads` and `measure_the_heavy_loads` replay the loads
//! its light or heavy reports name, and write what they cost into their
//! regions of `docs/performance.md` (the pre-commit hook runs the light ones
//! when a commit changes the core, and the heavy ones when it stamps a
//! release); and `search_for_divergence` draws scenarios from many seeds. A
//! scenario that diverges is shrunk and kept in `fixtures/scenarios`, so
//! every later run replays it. Run one with
//! `cargo test -p carbondb --release measure_the_light_loads -- --ignored --nocapture`,
//! and only some loads with `CARBONDB_LOADS=chat-text-100,chat-text-1000`,
//! which prints their numbers and leaves the doc as it is.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use crate::Db;
use crate::testing::scenarios::performance::{self, Report, Tier};
use crate::testing::scenarios::*;

fn talk() -> Talk {
  Talk { members: 3, devices: 2, text: 20, edits: 15, deletes: 5 }
}

fn chat(ops: usize) -> Chat {
  Chat { talk: talk(), ops, replicas: 2, late: Late::Partitions { frame: 6, late: 15 } }
}

fn spec(seed: u64, chat: Chat) -> Spec {
  drawn(seed, Workload::Chat(chat))
}

fn drawn(seed: u64, workload: Workload) -> Spec {
  Spec { name: format!("drawn-{seed}"), seed, workload, settings: Settings::default() }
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
  converged_on(name, scenario, &Settings::default())
}

// The same, on devices set up so.
fn converged_on(name: &str, scenario: &Scenario, settings: &Settings) -> Vec<Replica> {
  let replicas = replay(scenario, settings);
  if let Some(replica) = diverging(&replicas) {
    let shrunk = shrink(scenario.clone(), |candidate| diverging(&replay(candidate, settings)).is_some());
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
  let cases = [("small", spec(1, chat(40))), ("larger", spec(2, chat(200))), ("mostly late, one op a frame", spec(3, Chat { late: Late::Partitions { frame: 1, late: 80 }, ..chat(50) }))];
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

// Optimistic: a replica receiving every op as it is made, in the shared
// order, runs each once, and no op arrives late to it; a replica catching
// up receives some late, to fit in place or rewind.
#[test]
fn a_replica_online_throughout_runs_each_op_once_and_never_rewinds() {
  let scenario = generate(&spec(7, chat(40)));
  let replicas = converged("online throughout", &scenario);
  let (live, late) = (replicas[0].stores[0].work(), replicas[1].stores[0].work());
  assert_eq!((live.runs, live.rewinds, live.in_place, live.undone), (40, 0, 0, 0));
  assert!(late.in_place + late.rewinds > 0, "a replica catching up receives ops late: {late:?}");
}

// A late op that conflicts with no op applied after it fits in place, and
// is counted so.
#[test]
fn a_late_op_that_fits_in_place_is_counted_and_one_that_conflicts_rewinds() {
  let fits = converged("fits", &post_post_edit(vec![vec![0], vec![2], vec![1]]));
  let rewinds = converged("rewinds", &post_edit_delete(vec![vec![0], vec![2], vec![1]]));
  let work = |replicas: &[Replica]| (replicas[1].stores[0].work().in_place, replicas[1].stores[0].work().rewinds);
  assert_eq!(work(&fits), (1, 0), "the second member's late post fits beside the edit");
  assert_eq!(work(&rewinds), (0, 1), "the late edit conflicts with the delete applied after it");
}

// Worst case and the rewind gradients: a hot row's late replica rewinds
// exactly as its arrival promises. Reversed, every edit undoes every edit
// made after it, the most any order can undo.
#[test]
fn a_hot_rows_late_replica_rewinds_as_its_arrival_promises() {
  let cases = [
    ("reversed", 8, Arrival::Reversed, Rewound { rewinds: 7, undone: 28, deepest: 7 }),
    ("in blocks of three", 9, Arrival::Blocks { size: 3 }, Rewound { rewinds: 3, undone: 6, deepest: 2 }),
    ("one block of five", 5, Arrival::Blocks { size: 5 }, Rewound { rewinds: 1, undone: 4, deepest: 4 }),
    ("a last block of one rewinds nothing", 7, Arrival::Blocks { size: 3 }, Rewound { rewinds: 2, undone: 4, deepest: 2 }),
  ];
  for (why, edits, arrival, promised) in cases {
    assert_eq!(arrival.rewound(edits), promised, "{why}");
    let scenario = generate(&drawn(1, Workload::HotRow(HotRow { edits, text: 5, arrival })));
    let late = converged(why, &scenario)[1].stores[0].work();
    assert_eq!(Rewound { rewinds: late.rewinds, undone: late.undone, deepest: late.deepest }, promised, "{why}");
  }
}

// A device offline for a stretch: its own ops arrive as it makes them, and
// every other device's from the stretch together, once it is back.
#[test]
fn a_device_offline_receives_what_others_made_meanwhile_together() {
  let scenario = generate(&spec(8, Chat { replicas: 1, late: Late::Offline { from: 25, to: 75 }, ..chat(40) }));
  assert!(scenario.is_whole());
  let frames = &scenario.replicas[1].frames;
  let together = frames.iter().find(|frame| frame.len() > 1).expect("the stretch's ops from others arrive in one frame");
  assert!(together.iter().all(|op| (10..30).contains(op) && scenario.ops[*op].device != "member-0-device-0"), "{together:?}");
  let alone: Vec<usize> = frames.iter().filter(|frame| frame.len() == 1).map(|frame| frame[0]).collect();
  assert!(alone.iter().filter(|op| (10..30).contains(*op)).all(|op| scenario.ops[*op].device == "member-0-device-0"), "within the stretch only its own arrive alone");
  assert_eq!(together.len() + alone.len(), 40);
}

// A steady chat's replica keeps every op until a horizon passes it, then
// prunes the ops older than the window from its log: its history levels off
// while its data stays.
#[test]
fn a_steady_chats_replica_prunes_what_falls_behind_the_window() {
  let steady = Steady { talk: talk(), per_day: 48, days: 3, window_hours: 24, measured_on: vec![1, 3] };
  let scenario = generate(&drawn(9, Workload::Steady(steady.clone())));
  let kept = kept_over_time(&scenario, &steady, &Settings::default());
  let end = |day: u64| scenario.ops[0].time + day * DAY_MS;
  let made = |from: u64, before: u64| scenario.ops.iter().filter(|made| made.time >= from && made.time < before).count();
  assert_eq!((kept[0].day, kept[0].applied, kept[0].retained), (1, made(0, end(1)), made(0, end(1))), "nothing is behind the window on the first day");
  assert_eq!((kept[1].day, kept[1].applied), (3, made(0, end(3))));
  let window = |hours: u64| made(end(3) - hours * HOUR_MS, end(3));
  assert!((window(24)..=window(26)).contains(&kept[1].retained), "the log keeps the window and at most an interval more: {} of {}", kept[1].retained, kept[1].applied);
  assert!(kept[1].data > 0 && kept[1].history > 0);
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
  let scenario = generate(&spec(6, Chat { late: Late::Partitions { frame: 6, late: 40 }, ..chat(40) }));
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

// The loads a tier's reports name, or of them those `CARBONDB_LOADS`
// names, comma-separated: one load alone is what a profiler runs.
fn loads_to_measure(workloads: &Workloads, tier: Tier) -> Vec<Spec> {
  let named: BTreeSet<&str> = workloads.reports.iter().filter(|report| report.tier == tier).flat_map(|report| report.rows.iter().map(|row| row.load.as_str())).collect();
  let chosen: Option<BTreeSet<String>> = std::env::var("CARBONDB_LOADS").ok().map(|names| names.split(',').map(|name| name.trim().to_string()).collect());
  if let Some(chosen) = &chosen {
    assert!(chosen.iter().all(|name| named.contains(name.as_str())), "CARBONDB_LOADS names a load no report of this tier does: {chosen:?}");
  }
  let wanted = |spec: &&Spec| named.contains(spec.name.as_str()) && chosen.as_ref().is_none_or(|chosen| chosen.contains(&spec.name));
  workloads.loads.iter().filter(wanted).cloned().collect()
}

// A load replayed on the devices its settings describe, and what was
// measured of it, kept as JSON in `target/scenario-reports`: what each
// replica's replay cost, or for a steady chat what a replica kept each day.
fn measured(spec: Spec) -> performance::Load {
  let scenario = generate(&spec);
  let measured = match &spec.workload {
    Workload::Steady(steady) => performance::Measured::Kept(kept_over_time(&scenario, steady, &spec.settings)),
    _ => performance::Measured::Replicas(converged_on(&spec.name, &scenario, &spec.settings).iter().map(|replica| Measure::of(&scenario, replica)).collect()),
  };
  println!("{}: report kept at {}", spec.name, keep_report(&spec, &measured).display());
  let load = performance::Load { spec, measured };
  keeps_its_promises(&load);
  load
}

// What the doc's words for a load promise, checked against what it
// measured: the replica online throughout runs each op once and never
// rewinds (optimistic), and a hot row's late replica rewinds exactly as its
// arrival says (the worst case, and the rewind gradients).
fn keeps_its_promises(load: &performance::Load) {
  let performance::Measured::Replicas(measures) = &load.measured else { return };
  let (name, live) = (&load.spec.name, measures[0].work);
  assert_eq!((live.runs, live.rewinds, live.in_place), (measures[0].ops as u64, 0, 0), "{name}: the replica online throughout runs each op once");
  if let Workload::HotRow(hot) = &load.spec.workload {
    let late = measures[1].work;
    assert_eq!(Rewound { rewinds: late.rewinds, undone: late.undone, deepest: late.deepest }, hot.arrival.rewound(hot.edits), "{name}: the late replica rewinds as its arrival says");
  }
}

// Measure a tier's loads, print its regions, and write them into the
// performance doc, leaving every other tier's regions as they are.
fn measure(tier: Tier) {
  let workloads = Workloads::read();
  let loads = loads_to_measure(&workloads, tier).into_iter().map(|spec| (spec.name.clone(), measured(spec))).collect();
  let reports: Vec<&Report> = workloads.reports.iter().filter(|report| report.tier == tier).collect();
  let regions = performance::regions(&performance::Run::here(), &reports, &loads);
  for (name, contents) in &regions {
    println!("\n{name}:\n{contents}");
  }
  let doc = performance::path();
  if let Some(why) = unpublished(cfg!(debug_assertions), std::env::var_os("CARBONDB_LOADS").is_some()) {
    println!("\n{} left as it is: {why}", doc.display());
    return;
  }
  let spliced = performance::splice(&std::fs::read_to_string(&doc).unwrap(), &regions).unwrap_or_else(|why| panic!("{}: {why}", doc.display()));
  std::fs::write(&doc, spliced).unwrap();
  println!("\n{} written", doc.display());
}

// Why a run leaves the performance doc as it is, if it does: its numbers
// must be a release build's, for every load.
fn unpublished(debug: bool, some_loads: bool) -> Option<&'static str> {
  match (debug, some_loads) {
    (true, _) => Some("a debug build's times are many times a release build's; run with --release"),
    (_, true) => Some("CARBONDB_LOADS measured only some loads"),
    _ => None,
  }
}

#[test]
#[ignore = "a tool, run before each commit that changes the core: replays the loads the light reports in fixtures/workloads.json name and writes them into docs/performance.md; CARBONDB_LOADS picks some by name"]
fn measure_the_light_loads() {
  measure(Tier::Light);
}

#[test]
#[ignore = "a tool, run when a release is stamped: replays the loads the heavy reports in fixtures/workloads.json name and writes them into docs/performance.md; CARBONDB_LOADS picks some by name"]
fn measure_the_heavy_loads() {
  measure(Tier::Heavy);
}

// Two chats, each online throughout on one replica and catching up on
// another, and a steady chat kept for three days: a load for every kind of
// table.
fn sample_loads() -> BTreeMap<String, performance::Load> {
  use crate::channels::service::Work;
  let measure = |payload: usize, oplog: u64, applying: u64, work: Work| Measure {
    ops: 10,
    payload,
    bytes: [("log/carbon_oplog".to_string(), oplog), ("chat/carbon_meta".to_string(), 4096)].into(),
    page_size: 4096,
    applying: std::time::Duration::from_millis(applying),
    work,
  };
  let (live, late) = (Work { runs: 10, ..Work::default() }, Work { runs: 25, in_place: 1, rewinds: 2, taken_up: 1, undone: 14, deepest: 9 });
  let chat = |name: &str| Spec { name: name.into(), ..spec(1, chat(10)) };
  let replicas = |text: usize| performance::Measured::Replicas(vec![measure(text * 10, 20_000, 33, live), measure(text * 10, 30_000, 50, late)]);
  let steady = Steady { talk: talk(), per_day: 48, days: 3, window_hours: 24, measured_on: vec![1, 3] };
  let kept = vec![Kept { day: 1, applied: 48, retained: 48, data: 30_000, history: 120_000 }, Kept { day: 3, applied: 144, retained: 60, data: 90_000, history: 2_500_000 }];
  let loads = [
    performance::Load { spec: chat("small"), measured: replicas(10) },
    performance::Load { spec: chat("large"), measured: replicas(100) },
    performance::Load { spec: Spec { name: "steady".into(), ..drawn(1, Workload::Steady(steady)) }, measured: performance::Measured::Kept(kept) },
  ];
  loads.into_iter().map(|load| (load.spec.name.clone(), load)).collect()
}

// A report of every kind of table on the sample loads.
fn sample_reports() -> Vec<Report> {
  let row = |label: Option<&str>, load: &str, replica: Option<usize>, day: Option<u64>| performance::Row { label: label.map(str::to_string), load: load.into(), replica, day };
  let both = || vec![row(None, "small", None, None), row(None, "large", None, None)];
  let report = |region: &str, table: performance::Table, rows: Vec<performance::Row>| Report { region: region.into(), tier: Tier::Light, table, rows };
  vec![
    report("run", performance::Table::Run, vec![]),
    report("fit", performance::Table::Fit, both()),
    report("cost", performance::Table::Cost, both()),
    report("catching-up", performance::Table::CatchingUp, vec![row(Some("Optimistic"), "small", Some(0), None), row(Some("Typical"), "small", Some(1), None)]),
    report("bytes", performance::Table::Bytes, both()),
    report("storage", performance::Table::Storage, vec![row(Some("Quiet group"), "steady", None, Some(3))]),
  ]
}

fn sample_regions(reports: &[Report]) -> BTreeMap<String, String> {
  performance::regions(&sample_run(), &reports.iter().collect::<Vec<_>>(), &sample_loads())
}

fn sample_run() -> performance::Run {
  performance::Run { commit: "abc1234".into(), changed: false, date: "2026-12-17".into(), machine: "a test".into() }
}

fn filled(regions: &[(&str, &str)]) -> BTreeMap<String, String> {
  regions.iter().map(|(name, contents)| (name.to_string(), contents.to_string())).collect()
}

#[test]
fn splicing_replaces_only_what_lies_between_a_regions_markers() {
  let doc = "# Title\n\nProse before.\n\n<!-- measured: run -->\nold numbers\n<!-- /measured: run -->\n\nProse after.\n";
  let regions = filled(&[("run", "new numbers")]);
  let spliced = performance::splice(doc, &regions).unwrap();
  assert_eq!(spliced, "# Title\n\nProse before.\n\n<!-- measured: run -->\n\nnew numbers\n\n<!-- /measured: run -->\n\nProse after.\n");
  assert_eq!(performance::splice(&spliced, &regions).unwrap(), spliced, "splicing again changes nothing");
}

// The light run, the heavy run and later the network runs each fill their
// own regions of the one doc.
#[test]
fn splicing_fills_the_regions_given_and_keeps_every_other() {
  let doc = "<!-- measured: light -->\nold light\n<!-- /measured: light -->\n<!-- measured: heavy -->\nold heavy\n<!-- /measured: heavy -->\n";
  let spliced = performance::splice(doc, &filled(&[("light", "new light")])).unwrap();
  assert_eq!(spliced, "<!-- measured: light -->\n\nnew light\n\n<!-- /measured: light -->\n<!-- measured: heavy -->\nold heavy\n<!-- /measured: heavy -->\n");
  assert_eq!(performance::regions_in(&spliced), BTreeSet::from(["light".to_string(), "heavy".to_string()]));
}

#[test]
fn splicing_refuses_a_doc_lacking_a_region_given() {
  let cases = [("a region the doc never opens", "prose only\n"), ("a region never closed", "<!-- measured: run -->\nold\n")];
  for (why, doc) in cases {
    assert!(performance::splice(doc, &filled(&[("run", "numbers")])).is_err(), "{why}");
  }
}

// The cells of a markdown table's rows, after its header and rule.
fn cells(table: &str) -> Vec<Vec<&str>> {
  table.lines().skip(2).map(|row| row.trim_matches('|').split('|').map(str::trim).collect()).collect()
}

#[test]
fn each_kind_of_table_renders_a_row_for_each_of_its_rows() {
  let regions = sample_regions(&sample_reports());
  let cases: [(&str, usize, Vec<&str>); 4] = [
    ("cost", 0, vec!["small", "defaults", "10", "2410", "3.3", "5.0"]),
    ("catching-up", 1, vec!["Typical", "10", "25", "2", "14", "9", "1", "50", "2.00"]),
    ("bytes", 0, vec!["`log/carbon_oplog`", "2000", "2000"]),
    ("storage", 0, vec!["Quiet group", "48", "24 h", "3", "144", "60", "90 KB", "2.5 MB", "2.6 MB"]),
  ];
  for (region, row, expected) in cases {
    let rows = cells(&regions[region]);
    assert_eq!(rows[row], expected, "{region}:\n{}", regions[region]);
    assert!(rows.iter().all(|cells| cells.len() == expected.len()), "{region}: every row as wide as its header");
  }
  assert_eq!(cells(&regions["catching-up"])[0][..4], ["Optimistic", "10", "10", "0"]);
  assert_eq!(regions["run"], "Measured 2026-12-17 on a test, from a release build of commit `abc1234`.");
  assert!(regions["fit"].contains("about **2410 bytes, plus 0.0 bytes"), "{}", regions["fit"]);
}

// A table no load grew past the one page SQLite gives every table reads as
// bytes per op but is a fixed page: it gets no line.
#[test]
fn the_bytes_table_leaves_out_a_table_holding_one_page_in_every_load() {
  let bytes = &sample_regions(&sample_reports())["bytes"];
  assert_eq!(cells(bytes).len(), 1, "{bytes}");
  assert!(!bytes.contains("carbon_meta"), "{bytes}");
}

#[test]
fn a_fit_needs_two_loads_and_a_report_needs_every_load_it_names() {
  let reports: Vec<Report> = sample_reports().into_iter().map(|report| Report { rows: report.rows.into_iter().take(1).collect(), ..report }).collect();
  assert!(!sample_regions(&reports).contains_key("fit"), "one load fits no line");
  let unmeasured = Report { rows: vec![performance::Row { label: None, load: "gone".into(), replica: None, day: None }], ..sample_reports().remove(2) };
  assert!(sample_regions(&[unmeasured]).is_empty(), "a load not measured leaves its report's region as it is");
}

#[test]
fn only_a_release_build_measuring_every_load_writes_the_doc() {
  let cases = [((false, false), true), ((true, false), false), ((false, true), false), ((true, true), false)];
  for ((debug, some_loads), written) in cases {
    assert_eq!(unpublished(debug, some_loads).is_none(), written, "debug {debug}, some loads {some_loads}");
  }
}

#[test]
fn the_performance_doc_holds_the_regions_the_reports_name_and_no_other() {
  let doc = std::fs::read_to_string(performance::path()).unwrap();
  let named: BTreeSet<String> = Workloads::read().reports.into_iter().map(|report| report.region).collect();
  assert_eq!(performance::regions_in(&doc), named);
}

// Every row of a report names a load, and what it shows of it: a replica
// the load has, or a day a steady chat is measured on.
#[test]
fn every_report_row_names_a_load_and_what_it_shows_of_it() {
  let workloads = Workloads::read();
  let loads: BTreeMap<&str, &Spec> = workloads.loads.iter().map(|spec| (spec.name.as_str(), spec)).collect();
  for report in &workloads.reports {
    for row in &report.rows {
      let spec = loads.get(row.load.as_str()).unwrap_or_else(|| panic!("{}: no load {}", report.region, row.load));
      let shown = match (&spec.workload, report.table) {
        (Workload::Steady(steady), performance::Table::Storage) => row.day.is_some_and(|day| steady.measured_on.contains(&day)),
        (Workload::Steady(_), _) | (_, performance::Table::Storage) => false,
        (_, performance::Table::CatchingUp) => row.replica.is_some_and(|replica| replica < generate(spec).replicas.len()),
        _ => true,
      };
      assert!(shown, "{}: {} shows nothing a load of its kind has", report.region, row.load);
    }
  }
}
