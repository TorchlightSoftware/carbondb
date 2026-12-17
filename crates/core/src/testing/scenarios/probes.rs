//! Probes: what replaying a scenario cost a replica. The bytes the channel's
//! log and each service's store take, by table and index, as SQLite's
//! `dbstat` counts their pages; the time its stores spent applying what its
//! frames brought; and the work they did, each run of a handler and each
//! rewind (`crate::channels::service::Work`).
//!
//! The bytes are history as well as state: the replay prunes nothing, as a
//! device does once a horizon is decided, and holds no p2panda store, whose
//! copy of each op a run with nodes measures.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::generate::Spec;
use super::replay::Replica;
use super::scenario::Scenario;
use crate::Db;
use crate::channels::service::Work;

// What replaying a scenario cost one replica.
#[derive(Debug, Clone, Serialize)]
pub struct Measure {
  pub ops: usize,
  // The bytes the ops' inputs take as JSON.
  pub payload: usize,
  // The bytes each table and index takes, named by its file: `log` or the service's.
  pub bytes: BTreeMap<String, u64>,
  #[serde(serialize_with = "microseconds")]
  pub applying: Duration,
  pub work: Work,
}

fn microseconds<S: serde::Serializer>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
  serializer.serialize_u128(duration.as_micros())
}

impl Measure {
  pub fn of(scenario: &Scenario, replica: &Replica) -> Measure {
    let log = replica.stores.first().map(|store| bytes("log", store.channel.log())).unwrap_or_default();
    let stores = replica.stores.iter().flat_map(|store| bytes(&store.runs.name, store.store()));
    Measure { ops: scenario.ops.len(), payload: scenario.payload(), bytes: log.into_iter().chain(stores).collect(), applying: replica.applying, work: total(replica.stores.iter().map(|store| store.work())) }
  }

  // The bytes every table and index takes, per op.
  pub fn bytes_per_op(&self) -> f64 {
    self.bytes.values().sum::<u64>() as f64 / self.ops as f64
  }

  // The bytes of input per op.
  pub fn payload_per_op(&self) -> f64 {
    self.payload as f64 / self.ops as f64
  }

  // The time its stores spent applying, per op.
  pub fn applying_per_op(&self) -> Duration {
    self.applying / self.ops as u32
  }
}

// The bytes each table and index of a database takes, named by its file.
fn bytes(file: &str, db: &dyn Db) -> BTreeMap<String, u64> {
  let rows = db.all("SELECT name, SUM(pgsize) AS bytes FROM dbstat GROUP BY name", &[]).unwrap();
  rows.iter().map(|row| (format!("{file}/{}", row["name"].as_str().unwrap()), row["bytes"].as_u64().unwrap())).collect()
}

// The work of several stores together; the deepest undoing is the deepest of any.
pub fn total(works: impl Iterator<Item = Work>) -> Work {
  works.fold(Work::default(), |sum, work| Work {
    runs: sum.runs + work.runs,
    rewinds: sum.rewinds + work.rewinds,
    taken_up: sum.taken_up + work.taken_up,
    undone: sum.undone + work.undone,
    deepest: sum.deepest.max(work.deepest),
  })
}

// The line through points by least squares, as its value at zero and its
// slope: bytes per op against payload per op gives the bytes every op costs
// whatever it holds, and the bytes each byte of payload costs.
pub fn fit(points: &[(f64, f64)]) -> (f64, f64) {
  let n = points.len() as f64;
  let (sum_x, sum_y) = points.iter().fold((0.0, 0.0), |(x, y), point| (x + point.0, y + point.1));
  let (mean_x, mean_y) = (sum_x / n, sum_y / n);
  let (covariance, variance) = points.iter().fold((0.0, 0.0), |(c, v), (x, y)| (c + (x - mean_x) * (y - mean_y), v + (x - mean_x) * (x - mean_x)));
  let slope = covariance / variance;
  (mean_y - slope * mean_x, slope)
}

// A report of a load, what each replica's replay cost, kept in
// `target/scenario-reports` to compare runs by; its path.
pub fn keep_report(spec: &Spec, measures: &[Measure]) -> std::path::PathBuf {
  let path = crate::testing::in_target("scenario-reports").join(format!("{}.json", spec.name));
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  let report: Value = serde_json::json!({"load": spec, "replicas": measures});
  std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap() + "\n").unwrap();
  path
}
