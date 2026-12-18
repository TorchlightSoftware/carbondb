//! Probes: what replaying a scenario cost a replica. The bytes the channel's
//! log and each service's store take, by table and index, as SQLite's
//! `dbstat` counts their pages; the time its stores spent applying what its
//! frames brought; and the work they did, each run of a handler and each
//! rewind (`crate::channels::service::Work`); and, for a steady chat whose
//! replica prunes behind horizons, what it keeps at the end of a day: its
//! services' data apart from the core's history beside it (`Kept`).
//!
//! The bytes of a replay that decides no horizon are history as well as
//! state, since nothing is pruned. No replay holds a p2panda store, whose
//! copy of each op a run with nodes measures.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::generate::Spec;
use super::replay::{CHANNEL, Replica};
use super::scenario::Scenario;
use crate::Db;
use crate::channels::service::Work;
use crate::ops::oplog;
use crate::sql::authorizer::CORE;

// What replaying a scenario cost one replica.
#[derive(Debug, Clone, Serialize)]
pub struct Measure {
  pub ops: usize,
  // The bytes the ops' inputs take as JSON.
  pub payload: usize,
  // The bytes each table and index takes, named by its file: `log` or the service's.
  pub bytes: BTreeMap<String, u64>,
  // The size of the files' pages: a table holding anything takes one at least.
  pub page_size: u64,
  #[serde(serialize_with = "microseconds")]
  pub applying: Duration,
  pub work: Work,
}

// What a replica keeps of a channel at the end of a day: how many ops it
// applied so far and how many its log still holds, the bytes of the
// services' own tables, and the bytes of the history and bookkeeping the
// core keeps beside them.
#[derive(Debug, Clone, Serialize)]
pub struct Kept {
  pub day: u64,
  pub applied: usize,
  pub retained: usize,
  pub data: u64,
  pub history: u64,
}

fn microseconds<S: serde::Serializer>(duration: &Duration, serializer: S) -> Result<S::Ok, S::Error> {
  serializer.serialize_u128(duration.as_micros())
}

impl Measure {
  pub fn of(scenario: &Scenario, replica: &Replica) -> Measure {
    let log = replica.carbon.channel(CHANNEL).unwrap();
    let stores = replica.stores.iter().flat_map(|store| bytes(&store.runs.name, store.store()));
    let page_size = log.log().get("SELECT page_size FROM pragma_page_size", &[]).unwrap()["page_size"].as_u64().unwrap();
    Measure { ops: scenario.ops.len(), payload: scenario.payload(), bytes: bytes("log", log.log()).into_iter().chain(stores).collect(), page_size, applying: replica.applying, work: total(replica.stores.iter().map(|store| store.work())) }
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

impl Kept {
  // What a replica keeps at the end of a day, having applied so many ops.
  pub fn of(replica: &Replica, day: u64, applied: usize) -> Kept {
    let log = replica.carbon.channel(CHANNEL).unwrap();
    let retained = replica.stores.iter().map(|store| oplog::addressed(log.log(), &store.runs.name).unwrap().len()).sum();
    let all: u64 = std::iter::once(log.log()).chain(replica.stores.iter().map(|store| store.store())).map(|db| bytes("", db).values().sum::<u64>()).sum();
    let data = replica.stores.iter().map(|store| service_bytes(store.store())).sum();
    Kept { day, applied, retained, data, history: all - data }
  }
}

// The bytes each table and index of a database takes, named by its file.
fn bytes(file: &str, db: &dyn Db) -> BTreeMap<String, u64> {
  let rows = db.all("SELECT name, SUM(pgsize) AS bytes FROM dbstat GROUP BY name", &[]).unwrap();
  rows.iter().map(|row| (format!("{file}/{}", row["name"].as_str().unwrap()), row["bytes"].as_u64().unwrap())).collect()
}

// The bytes a service's own tables and their indexes take in its store:
// those its cell hash covers (`crate::store::cells`), every table but
// SQLite's and the core's.
fn service_bytes(db: &dyn Db) -> u64 {
  let sql = "SELECT COALESCE(SUM(d.pgsize), 0) AS bytes FROM dbstat d JOIN sqlite_schema s ON s.name = d.name WHERE s.tbl_name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND substr(s.tbl_name, 1, length(?1)) != ?1";
  db.get(sql, &[serde_json::json!(CORE)]).unwrap()["bytes"].as_u64().unwrap()
}

// The work of several stores together; the deepest undoing is the deepest of any.
pub fn total(works: impl Iterator<Item = Work>) -> Work {
  works.fold(Work::default(), |sum, work| Work {
    runs: sum.runs + work.runs,
    in_place: sum.in_place + work.in_place,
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

// A report of a load and what was measured of it, kept in
// `target/scenario-reports` to compare runs by; its path.
pub fn keep_report(spec: &Spec, measured: &impl Serialize) -> std::path::PathBuf {
  let path = crate::testing::in_target("scenario-reports").join(format!("{}.json", spec.name));
  std::fs::create_dir_all(path.parent().unwrap()).unwrap();
  let report: Value = serde_json::json!({"load": spec, "measured": measured});
  std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap() + "\n").unwrap();
  path
}
