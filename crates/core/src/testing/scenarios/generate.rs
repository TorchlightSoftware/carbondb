//! The generator: a scenario drawn from a workload and a seed. Its numbers
//! come from `Dice`, a SplitMix64 sequence of its own, so a seed draws the
//! same scenario on every machine and with every version of the `rand`
//! crate; changing the generator itself changes what a seed draws, which is
//! why a failing scenario is kept as its file.
//!
//! The workloads and seeds the tests use are named in
//! `fixtures/workloads.json`: the corpus, written out as scenario files and
//! replayed on every test run; the loads, drawn afresh each time they are
//! measured; and the reports, the tables of `docs/performance.md` the loads
//! fill (`super::performance`).
//!
//! Three workloads: a chat, its late replicas catching up through
//! partitions or after a stretch offline; a hot row, one message edited
//! over and over, its late replica receiving the edits in an order that
//! makes it rewind a known amount; and a steady chat over days, which the
//! replay decides horizons for so a device prunes as it goes.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::performance::Report;
use super::scenario::{Delivery, Made, Scenario};
use crate::config::Sqlite;

// A sequence of numbers drawn from a seed.
pub struct Dice(u64);

impl Dice {
  pub fn new(seed: u64) -> Dice {
    Dice(seed)
  }

  // The next number, by SplitMix64.
  pub fn next(&mut self) -> u64 {
    self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = self.0;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
  }

  // A number below `n`, which is above zero.
  pub fn below(&mut self, n: usize) -> usize {
    (self.next() % n as u64) as usize
  }

  // Whether something with this chance in a hundred happens.
  pub fn chance(&mut self, percent: u32) -> bool {
    self.below(100) < percent as usize
  }
}

// A workload a scenario is drawn from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Workload {
  Chat(Chat),
  HotRow(HotRow),
  Steady(Steady),
}

// Who talks in a chat, and how: members post messages in the `[chat]`
// service from their devices, and edit and delete their own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Talk {
  pub members: usize,
  // Each member's.
  pub devices: usize,
  // The characters each message holds.
  pub text: usize,
  // In a hundred ops, how many edit or delete one of the author's messages.
  pub edits: u32,
  pub deletes: u32,
}

// A chat of so many ops, each a little after the last, and the replicas
// besides the one online throughout, which receive them late.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
  #[serde(flatten)]
  pub talk: Talk,
  pub ops: usize,
  pub replicas: usize,
  pub late: Late,
}

// How the replicas besides the one online throughout receive a chat's ops.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Late {
  // In frames of at most `frame` ops, `late` in a hundred held back by a partition.
  Partitions { frame: usize, late: u32 },
  // As the first member's first device, offline from `from` to `to` in a
  // hundred of the ops: its own ops arrive as it makes them, and everyone
  // else's from that stretch together once it is back.
  Offline { from: u32, to: u32 },
}

// One member posts a message and edits it over and over from one device;
// the replica besides the one online throughout receives the post first,
// then the edits in an order that makes it rewind as `arrival` says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HotRow {
  pub edits: usize,
  pub text: usize,
  pub arrival: Arrival,
}

// The order a hot row's edits arrive in, each alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrival {
  // Newest first: every edit arrives before the ones made after it, and
  // rewinds every one of them; no order makes a store rewind more.
  Reversed,
  // In blocks of `size` edits, each block's first edit arriving after the
  // rest of its block: one rewind a block, undoing the rest of it.
  Blocks { size: usize },
}

// What a late replica's rewinds come to: how many, the ops they undid in
// all, and the most one undid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rewound {
  pub rewinds: u64,
  pub undone: u64,
  pub deepest: u64,
}

// A chat at a steady rate for days, its channel deciding a horizon every
// hour as of `window_hours` before, so a device prunes as it goes; measured
// at the end of each day `measured_on` names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Steady {
  #[serde(flatten)]
  pub talk: Talk,
  pub per_day: u64,
  pub days: u64,
  pub window_hours: u64,
  pub measured_on: Vec<u64>,
}

// A workload drawn with a seed, by name, and how each replica's device is set up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
  pub name: String,
  pub seed: u64,
  pub workload: Workload,
  #[serde(default, skip_serializing_if = "Settings::is_default")]
  pub settings: Settings,
}

// How a replica's device is set up: its `carbondb.toml`'s `[sqlite]`, and
// the page size SQLite creates its files with, which only a test sets
// (`crate::store::tuning`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
  #[serde(default)]
  pub sqlite: Sqlite,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub page_size: Option<u32>,
}

impl Settings {
  pub fn is_default(&self) -> bool {
    *self == Settings::default()
  }
}

// What `fixtures/workloads.json` names: the corpus, kept as files; the
// loads, measured; and the reports the loads fill.
#[derive(Debug, Clone, Deserialize)]
pub struct Workloads {
  pub corpus: Vec<Spec>,
  pub loads: Vec<Spec>,
  pub reports: Vec<Report>,
}

impl Workloads {
  pub fn read() -> Workloads {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/workloads.json");
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|error| panic!("{} names no workloads: {error}", path.display()))
  }
}

// When the first op of a generated scenario is made, in milliseconds: a fixed time long past, so every replica admits it.
const FIRST: u64 = 1_700_000_000_000;

pub const HOUR_MS: u64 = 60 * 60 * 1000;
pub const DAY_MS: u64 = 24 * HOUR_MS;

// The scenario a spec draws.
pub fn generate(spec: &Spec) -> Scenario {
  let mut dice = Dice::new(spec.seed);
  match &spec.workload {
    Workload::Chat(chat) => chat_scenario(chat, &mut dice),
    Workload::HotRow(hot) => hot_row_scenario(hot, &mut dice),
    Workload::Steady(steady) => steady_scenario(steady, &mut dice),
  }
}

fn chat_scenario(chat: &Chat, dice: &mut Dice) -> Scenario {
  let ops = chat_ops(&chat.talk, chat.ops, 1000, dice);
  let late: Vec<Delivery> = (0..chat.replicas).map(|_| late_delivery(&ops, &chat.late, dice)).collect();
  let replicas = std::iter::once(Delivery::live(ops.len())).chain(late).collect();
  Scenario { services: vec!["chat".into()], ops, replicas }
}

fn steady_scenario(steady: &Steady, dice: &mut Dice) -> Scenario {
  let gap = (2 * DAY_MS / steady.per_day) as usize;
  let ops = chat_ops(&steady.talk, (steady.per_day * steady.days) as usize, gap, dice);
  Scenario { services: vec!["chat".into()], replicas: vec![Delivery::live(ops.len())], ops }
}

// The ops of a chat, made one after another, each at most `gap`
// milliseconds after the last: each a post, or an edit or delete of one of
// its author's earlier messages, when it has one.
fn chat_ops(talk: &Talk, count: usize, gap: usize, dice: &mut Dice) -> Vec<Made> {
  let mut ops: Vec<Made> = Vec::with_capacity(count);
  let mut time = FIRST;
  for _ in 0..count {
    time += 1 + dice.below(gap) as u64;
    let member = dice.below(talk.members);
    let (author, device) = (format!("member-{member}"), format!("member-{member}-device-{}", dice.below(talk.devices)));
    let posts: Vec<usize> = ops.iter().enumerate().filter(|(_, made)| made.author == author && made.key == "POST [chat]/messages").map(|(at, _)| at).collect();
    let roll = dice.below(100) as u32;
    let made = match posts.is_empty() {
      false if roll < talk.edits => Made { time, author, device, key: "PUT [chat]/messages/:id".into(), path: [("id".into(), posts[dice.below(posts.len())])].into(), input: json!({"text": text(talk.text, dice)}) },
      false if roll < talk.edits + talk.deletes => Made { time, author, device, key: "DELETE [chat]/messages/:id".into(), path: [("id".into(), posts[dice.below(posts.len())])].into(), input: json!({}) },
      _ => Made { time, author, device, key: "POST [chat]/messages".into(), path: Default::default(), input: json!({"text": text(talk.text, dice)}) },
    };
    ops.push(made);
  }
  ops
}

// Text of so many lowercase letters.
fn text(characters: usize, dice: &mut Dice) -> String {
  (0..characters).map(|_| (b'a' + dice.below(26) as u8) as char).collect()
}

fn late_delivery(ops: &[Made], late: &Late, dice: &mut Dice) -> Delivery {
  match late {
    Late::Partitions { frame, late } => partitioned(ops.len(), *frame, *late, dice),
    Late::Offline { from, to } => offline(ops, *from, *to),
  }
}

// A replica's delivery: each op arrives a little after it was made, or, held
// back by a partition, well after; then the arrivals are cut into frames.
fn partitioned(ops: usize, frame: usize, late: u32, dice: &mut Dice) -> Delivery {
  let mut arrivals: Vec<(usize, usize)> = (0..ops).map(|op| (op + held_back(ops, late, dice), op)).collect();
  arrivals.sort_unstable();
  let mut arriving = arrivals.into_iter().map(|(_, op)| op).peekable();
  let mut frames = vec![];
  while arriving.peek().is_some() {
    let size = 1 + dice.below(frame);
    frames.push(arriving.by_ref().take(size).collect());
  }
  Delivery { frames }
}

// How many ops later than it was made an op arrives.
fn held_back(ops: usize, late: u32, dice: &mut Dice) -> usize {
  match dice.chance(late) {
    true => ops / 4 + dice.below(ops / 2 + 1),
    false => dice.below(3),
  }
}

// The delivery of the first member's first device, offline from `from` to
// `to` in a hundred of the ops: each op arrives alone as it is made, but
// another device's from that stretch wait, and arrive together in one frame
// when it ends.
fn offline(ops: &[Made], from: u32, to: u32) -> Delivery {
  let (start, end) = (ops.len() * from as usize / 100, ops.len() * to as usize / 100);
  let own = |op: &usize| ops[*op].device == "member-0-device-0";
  let (made_here, waiting): (Vec<usize>, Vec<usize>) = (start..end).partition(own);
  let before = (0..start).map(|op| vec![op]);
  let during = made_here.into_iter().map(|op| vec![op]);
  let after = (end..ops.len()).map(|op| vec![op]);
  Delivery { frames: before.chain(during).chain((!waiting.is_empty()).then_some(waiting)).chain(after).collect() }
}

// A post and its edits, one a second, by one device; the late replica
// receives the post, then the edits as `arrival` orders them.
fn hot_row_scenario(hot: &HotRow, dice: &mut Dice) -> Scenario {
  let made = |at: usize, key: &str, path: Option<usize>, text: String| Made {
    time: FIRST + 1000 * at as u64,
    author: "member-0".into(),
    device: "member-0-device-0".into(),
    key: key.into(),
    path: path.map(|post| [("id".to_string(), post)].into()).unwrap_or_default(),
    input: json!({"text": text}),
  };
  let post = made(0, "POST [chat]/messages", None, text(hot.text, dice));
  let edits = (1..=hot.edits).map(|at| made(at, "PUT [chat]/messages/:id", Some(0), text(hot.text, dice)));
  let ops: Vec<Made> = std::iter::once(post).chain(edits).collect();
  let late = std::iter::once(0).chain(hot.arrival.order(hot.edits).into_iter().map(|edit| edit + 1)).map(|op| vec![op]).collect();
  Scenario { services: vec!["chat".into()], replicas: vec![Delivery::live(ops.len()), Delivery { frames: late }], ops }
}

impl Arrival {
  // The order so many edits arrive in, by their index among the edits.
  fn order(&self, edits: usize) -> Vec<usize> {
    match self {
      Arrival::Reversed => (0..edits).rev().collect(),
      Arrival::Blocks { size } => blocks(edits, *size).flat_map(|block| block.clone().skip(1).chain(std::iter::once(block.start))).collect(),
    }
  }

  // What a late replica's rewinds come to when so many edits of one row
  // arrive in this order: each edit arriving before edits made after it
  // that already applied rewinds, undoing all of them.
  pub fn rewound(&self, edits: usize) -> Rewound {
    let depths: Vec<u64> = match self {
      Arrival::Reversed => (1..edits as u64).collect(),
      Arrival::Blocks { size } => blocks(edits, *size).map(|block| block.len() as u64 - 1).filter(|depth| *depth > 0).collect(),
    };
    Rewound { rewinds: depths.len() as u64, undone: depths.iter().sum(), deepest: depths.iter().copied().max().unwrap_or(0) }
  }
}

// Edits cut into consecutive blocks of at most `size`.
fn blocks(edits: usize, size: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
  (0..edits).step_by(size).map(move |start| start..(start + size).min(edits))
}
