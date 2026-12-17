//! The generator: a scenario drawn from a workload and a seed. Its numbers
//! come from `Dice`, a SplitMix64 sequence of its own, so a seed draws the
//! same scenario on every machine and with every version of the `rand`
//! crate; changing the generator itself changes what a seed draws, which is
//! why a failing scenario is kept as its file.
//!
//! The workloads and seeds the tests use are named in
//! `fixtures/workloads.json`: the corpus, written out as scenario files and
//! replayed on every test run, and the loads, drawn afresh each time they are
//! measured.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::scenario::{Delivery, Made, Scenario};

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
#[serde(rename_all = "lowercase")]
pub enum Workload {
  Chat(Chat),
}

// A chat: members post messages in the `[chat]` service from their devices,
// edit and delete their own, and each replica beside the one online
// throughout receives them in frames, some held back by partitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
  pub members: usize,
  // Each member's.
  pub devices: usize,
  pub ops: usize,
  // The characters each message holds.
  pub text: usize,
  // In a hundred ops, how many edit or delete one of the author's messages.
  pub edits: u32,
  pub deletes: u32,
  // The replicas besides the one online throughout.
  pub replicas: usize,
  // The most ops one frame brings.
  pub frame: usize,
  // In a hundred ops, how many a partition holds back from a replica.
  pub late: u32,
}

// A workload drawn with a seed, by name, and the SQLite pragmas its replay
// sets on every store, to measure what they cost (`crate::store::tuning`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
  pub name: String,
  pub seed: u64,
  pub workload: Workload,
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub pragmas: BTreeMap<String, String>,
}

// The workloads the tests draw: the corpus, kept as files, and the loads, measured.
#[derive(Debug, Clone, Deserialize)]
pub struct Workloads {
  pub corpus: Vec<Spec>,
  pub loads: Vec<Spec>,
}

impl Workloads {
  pub fn read() -> Workloads {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/workloads.json");
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|error| panic!("{} names no workloads: {error}", path.display()))
  }
}

// When the first op of a generated scenario is made, in milliseconds: a fixed time long past, so every replica admits it.
const FIRST: u64 = 1_700_000_000_000;

// The scenario a spec draws.
pub fn generate(spec: &Spec) -> Scenario {
  let mut dice = Dice::new(spec.seed);
  match &spec.workload {
    Workload::Chat(chat) => chat_scenario(chat, &mut dice),
  }
}

fn chat_scenario(chat: &Chat, dice: &mut Dice) -> Scenario {
  let ops = chat_ops(chat, dice);
  let late = (0..chat.replicas).map(|_| partitioned(ops.len(), chat, dice));
  let replicas = std::iter::once(Delivery::live(ops.len())).chain(late).collect();
  Scenario { services: vec!["chat".into()], ops, replicas }
}

// The ops of a chat, made one after another: each a post, or an edit or
// delete of one of its author's earlier messages, when it has one.
fn chat_ops(chat: &Chat, dice: &mut Dice) -> Vec<Made> {
  let mut ops: Vec<Made> = Vec::with_capacity(chat.ops);
  let mut time = FIRST;
  for _ in 0..chat.ops {
    time += 1 + dice.below(1000) as u64;
    let member = dice.below(chat.members);
    let (author, device) = (format!("member-{member}"), format!("member-{member}-device-{}", dice.below(chat.devices)));
    let posts: Vec<usize> = ops.iter().enumerate().filter(|(_, made)| made.author == author && made.key == "POST [chat]/messages").map(|(at, _)| at).collect();
    let roll = dice.below(100) as u32;
    let made = match posts.is_empty() {
      false if roll < chat.edits => Made { time, author, device, key: "PUT [chat]/messages/:id".into(), path: [("id".into(), posts[dice.below(posts.len())])].into(), input: json!({"text": text(chat.text, dice)}) },
      false if roll < chat.edits + chat.deletes => Made { time, author, device, key: "DELETE [chat]/messages/:id".into(), path: [("id".into(), posts[dice.below(posts.len())])].into(), input: json!({}) },
      _ => Made { time, author, device, key: "POST [chat]/messages".into(), path: Default::default(), input: json!({"text": text(chat.text, dice)}) },
    };
    ops.push(made);
  }
  ops
}

// Text of so many lowercase letters.
fn text(characters: usize, dice: &mut Dice) -> String {
  (0..characters).map(|_| (b'a' + dice.below(26) as u8) as char).collect()
}

// A replica's delivery: each op arrives a little after it was made, or, held
// back by a partition, well after; then the arrivals are cut into frames.
fn partitioned(ops: usize, chat: &Chat, dice: &mut Dice) -> Delivery {
  let mut arrivals: Vec<(usize, usize)> = (0..ops).map(|op| (op + held_back(ops, chat, dice), op)).collect();
  arrivals.sort_unstable();
  let mut arriving = arrivals.into_iter().map(|(_, op)| op).peekable();
  let mut frames = vec![];
  while arriving.peek().is_some() {
    let size = 1 + dice.below(chat.frame);
    frames.push(arriving.by_ref().take(size).collect());
  }
  Delivery { frames }
}

// How many ops later than it was made an op arrives.
fn held_back(ops: usize, chat: &Chat, dice: &mut Dice) -> usize {
  match dice.chance(chat.late) {
    true => ops / 4 + dice.below(ops / 2 + 1),
    false => dice.below(3),
  }
}
