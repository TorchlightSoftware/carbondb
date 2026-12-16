//! A scenario: the ops some devices made in one channel running the services
//! it names, and how each replica of the channel receives them. It pins
//! everything that varies, each op's time and device and each replica's
//! frames, so nothing is random when it is replayed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
  // The packages its channel runs, each as the service of its own name.
  pub services: Vec<String>,
  pub ops: Vec<Made>,
  // How each replica receives the ops.
  pub replicas: Vec<Delivery>,
}

// An op one device made: when, as which identity, its call and its input. A
// path parameter names an earlier op by its index, and stands for the first
// id that op drew, such as the id of the message a post made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Made {
  pub time: u64,
  pub author: String,
  pub device: String,
  pub key: String,
  #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
  pub path: BTreeMap<String, usize>,
  pub input: Value,
}

// How one replica receives the ops: frames in turn, each what one sync
// brings, its ops logged as they arrive and applied together, in the shared
// order, once it ends. An op held back by a partition arrives in a later frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
  pub frames: Vec<Vec<usize>>,
}

impl Delivery {
  // Each op as it was made, for ops made in the shared order: how a replica online throughout receives them.
  pub fn live(ops: usize) -> Delivery {
    Delivery { frames: (0..ops).map(|op| vec![op]).collect() }
  }

  // The ops it delivers, in the order they arrive.
  pub fn arrivals(&self) -> impl Iterator<Item = usize> + '_ {
    self.frames.iter().flatten().copied()
  }
}

impl Scenario {
  pub fn read(path: &Path) -> Scenario {
    let text = std::fs::read_to_string(path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{} is no scenario: {error}", path.display()))
  }

  pub fn write(&self, path: &Path) {
    std::fs::create_dir_all(path.parent().expect("a scenario's file sits in a directory")).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(self).unwrap() + "\n").unwrap();
  }

  // Whether every replica receives every op exactly once, and every op names only ops made before it.
  pub fn is_whole(&self) -> bool {
    let every: Vec<usize> = (0..self.ops.len()).collect();
    let received = |delivery: &Delivery| {
      let mut arrivals: Vec<usize> = delivery.arrivals().collect();
      arrivals.sort_unstable();
      arrivals == every
    };
    let named_earlier = self.ops.iter().enumerate().all(|(at, made)| made.path.values().all(|named| *named < at));
    !self.replicas.is_empty() && self.replicas.iter().all(received) && named_earlier
  }

  // The bytes its ops' inputs take as JSON: what the devices wrote.
  pub fn payload(&self) -> usize {
    self.ops.iter().map(|made| made.input.to_string().len()).sum()
  }
}

// Where the scenarios every test run replays are kept.
pub fn corpus() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/scenarios")
}

// The scenarios kept there, by file name.
pub fn kept() -> Vec<(String, Scenario)> {
  let mut paths: Vec<PathBuf> = std::fs::read_dir(corpus()).map_or_else(|_| vec![], |entries| entries.map(|entry| entry.unwrap().path()).collect());
  paths.retain(|path| path.extension().is_some_and(|extension| extension == "json"));
  paths.sort();
  paths.into_iter().map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), Scenario::read(&path))).collect()
}
