//! The performance doc, `docs/performance.md`: prose written by hand for
//! people judging whether CarbonDB fits their app, around regions that the
//! measuring tools fill. Each region sits between `<!-- measured: name -->`
//! and `<!-- /measured: name -->`, and a run rewrites only what lies between
//! the markers of the regions it measured, so the light tests (on every
//! commit changing the core), the heavy ones (when a release is stamped) and
//! later the network tests each keep their own.
//!
//! `fixtures/workloads.json` names the reports: each a region, the tier that
//! measures it, the kind of table it is and its rows, each naming a load.
//! Rendering the regions and splicing them in are pure; gathering the run
//! they came from reads the machine and the repository.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use super::generate::{Spec, Workload};
use super::probes::{Kept, Measure, fit};

// A region of the doc, what fills it, and which run measures it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Report {
  pub region: String,
  pub tier: Tier,
  pub table: Table,
  #[serde(default)]
  pub rows: Vec<Row>,
}

// Which run measures a report: light on every commit changing the core,
// heavy when a release is stamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
  Light,
  Heavy,
}

// What a region holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Table {
  // Where and from what the tier's numbers came.
  Run,
  // The bytes an op stores, as a fixed part and a part per byte of payload.
  Fit,
  // Per load, an op's payload, the bytes it stores, and the time it takes
  // to apply in order and when catching up.
  Cost,
  // Per row, the work one replica did catching up, and how long it took.
  CatchingUp,
  // The bytes per op each table and index takes, one column per row.
  Bytes,
  // What a replica of a steady chat keeps on a day, by data and history.
  Storage,
}

// A row of a report: a load by name, how the doc calls it, and which of its
// replicas or days it shows, where the table needs one.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Row {
  #[serde(default)]
  pub label: Option<String>,
  pub load: String,
  #[serde(default)]
  pub replica: Option<usize>,
  #[serde(default)]
  pub day: Option<u64>,
}

// What was measured of a load: what each replica's replay cost, the first
// online throughout; or what a replica of a steady chat kept day by day.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Measured {
  Replicas(Vec<Measure>),
  Kept(Vec<Kept>),
}

// A load and what was measured of it.
pub struct Load {
  pub spec: Spec,
  pub measured: Measured,
}

// Where the numbers came from: the build's commit, whether the code had
// changed since, the day, and the machine.
pub struct Run {
  pub commit: String,
  pub changed: bool,
  pub date: String,
  pub machine: String,
}

pub fn path() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/performance.md")
}

// Each region's markdown, by name: every report whose loads were all
// measured, and that has something to show.
pub fn regions(run: &Run, reports: &[&Report], loads: &BTreeMap<String, Load>) -> BTreeMap<String, String> {
  reports.iter().filter_map(|report| render(report, run, loads).map(|markdown| (report.region.clone(), markdown))).collect()
}

fn render(report: &Report, run: &Run, loads: &BTreeMap<String, Load>) -> Option<String> {
  let rows: Vec<(&Row, &Load)> = report.rows.iter().map(|row| loads.get(&row.load).map(|load| (row, load))).collect::<Option<_>>()?;
  match report.table {
    Table::Run => Some(run_line(run)),
    Table::Fit => fit_line(&rows),
    Table::Cost => Some(cost_table(&rows)),
    Table::CatchingUp => Some(catching_up_table(&rows)),
    Table::Bytes => Some(bytes_table(&rows)),
    Table::Storage => Some(storage_table(&rows)),
  }
}

// The doc with each region given filled, and the rest of it kept; refused
// when the doc does not open and close a region given.
pub fn splice(doc: &str, regions: &BTreeMap<String, String>) -> Result<String, String> {
  regions.iter().try_fold(doc.to_string(), |doc, (name, contents)| fill(&doc, name, contents))
}

const OPENING: &str = "<!-- measured: ";

// The names of the regions a doc opens.
pub fn regions_in(doc: &str) -> BTreeSet<String> {
  doc.match_indices(OPENING).map(|(at, _)| &doc[at + OPENING.len()..]).map(|rest| rest[..rest.find(" -->").unwrap_or(rest.len())].to_string()).collect()
}

// The doc with one region's contents replaced, set off by blank lines so a
// table in it ends before the closing marker.
fn fill(doc: &str, name: &str, contents: &str) -> Result<String, String> {
  let (open, close) = (format!("{OPENING}{name} -->"), format!("<!-- /measured: {name} -->"));
  let start = doc.find(&open).map(|at| at + open.len()).ok_or_else(|| format!("the doc never opens the region {name}"))?;
  let end = doc[start..].find(&close).map(|at| start + at).ok_or_else(|| format!("the doc never closes the region {name}"))?;
  Ok(format!("{}\n\n{}\n\n{}", &doc[..start], contents.trim(), &doc[end..]))
}

fn run_line(run: &Run) -> String {
  let changed = if run.changed { ", with changes not yet committed" } else { "" };
  format!("Measured {} on {}, from a release build of commit `{}`{changed}.", run.date, run.machine, run.commit)
}

// The bytes every op stores, as a fixed part and a part per byte of
// payload, fitted over the rows' loads on the replica online throughout;
// none with fewer than two.
fn fit_line(rows: &[(&Row, &Load)]) -> Option<String> {
  let sizes: Vec<(f64, f64)> = rows.iter().filter_map(|(_, load)| online(load)).map(|live| (live.payload_per_op(), live.bytes_per_op())).collect();
  (sizes.len() > 1).then(|| fit(&sizes)).map(|(fixed, per_byte)| format!("At the default settings, an op stores about **{fixed:.0} bytes, plus {per_byte:.1} bytes for each byte of its payload**."))
}

// Per load, an op's payload and the bytes it stores, and the time it takes
// to apply on the replica online throughout and, on average, on the others.
fn cost_table(rows: &[(&Row, &Load)]) -> String {
  let lines = rows.iter().filter_map(|(row, load)| replicas(load).map(|measures| (row, load, measures))).map(|(row, load, measures)| {
    let late: Vec<f64> = measures[1..].iter().map(|measure| milliseconds(measure.applying_per_op())).collect();
    let catching_up = if late.is_empty() { String::new() } else { format!("{:.1}", late.iter().sum::<f64>() / late.len() as f64) };
    vec![name(row, load), settings(&load.spec), format!("{:.0}", measures[0].payload_per_op()), format!("{:.0}", measures[0].bytes_per_op()), format!("{:.1}", milliseconds(measures[0].applying_per_op())), catching_up]
  });
  table(&["Load", "Settings", "Payload, bytes per op", "Stored, bytes per op", "In order, ms per op", "Catching up, ms per op"], 2, lines.collect())
}

// Per row, the work one replica did, the first by default, and how long its
// stores spent applying.
fn catching_up_table(rows: &[(&Row, &Load)]) -> String {
  let lines = rows.iter().filter_map(|(row, load)| replicas(load).map(|measures| (row, load, &measures[row.replica.unwrap_or(0)]))).map(|(row, load, measure)| {
    let (work, applying) = (measure.work, milliseconds(measure.applying));
    vec![name(row, load), measure.ops.to_string(), work.runs.to_string(), work.rewinds.to_string(), work.undone.to_string(), work.deepest.to_string(), work.in_place.to_string(), format!("{applying:.0}"), format!("{:.2}", applying / work.runs as f64)]
  });
  table(&["Case", "Ops", "Runs", "Rewinds", "Ops undone", "Deepest rewind", "Late ops in place", "Applying, ms", "ms per run"], 1, lines.collect())
}

// The bytes per op each table and index takes on the replica online
// throughout, one column per row; a table holding no more than its one page
// in every load gets no line, its few bytes per op a fixed page.
fn bytes_table(rows: &[(&Row, &Load)]) -> String {
  let live: Vec<(String, &Measure)> = rows.iter().filter_map(|(row, load)| online(load).map(|measure| (name(row, load), measure))).collect();
  let names: BTreeSet<&String> = live.iter().flat_map(|(_, measure)| measure.bytes.keys()).collect();
  let grown = names.into_iter().filter(|name| live.iter().any(|(_, measure)| measure.bytes.get(*name).is_some_and(|bytes| *bytes > measure.page_size)));
  let lines = grown.map(|name| {
    let cells = live.iter().map(|(_, measure)| measure.bytes.get(name).map_or(String::new(), |bytes| format!("{:.0}", *bytes as f64 / measure.ops as f64)));
    std::iter::once(format!("`{name}`")).chain(cells).collect()
  });
  let header: Vec<&str> = std::iter::once("Table or index").chain(live.iter().map(|(name, _)| name.as_str())).collect();
  table(&header, 1, lines.collect())
}

// Per row, what a replica of a steady chat keeps at the end of a day.
fn storage_table(rows: &[(&Row, &Load)]) -> String {
  let lines = rows.iter().filter_map(|(row, load)| {
    let Workload::Steady(steady) = &load.spec.workload else { return None };
    let Measured::Kept(days) = &load.measured else { return None };
    let kept = days.iter().find(|kept| Some(kept.day) == row.day)?;
    Some(vec![name(row, load), steady.per_day.to_string(), window(steady.window_hours), kept.day.to_string(), kept.applied.to_string(), kept.retained.to_string(), size(kept.data), size(kept.history), size(kept.data + kept.history)])
  });
  table(&["Case", "Ops a day", "Window", "Day", "Ops applied", "Ops in the log", "Your data", "History", "Total"], 1, lines.collect())
}

fn replicas(load: &Load) -> Option<&Vec<Measure>> {
  match &load.measured {
    Measured::Replicas(measures) => Some(measures),
    Measured::Kept(_) => None,
  }
}

fn online(load: &Load) -> Option<&Measure> {
  replicas(load).and_then(|measures| measures.first())
}

fn name(row: &Row, load: &Load) -> String {
  row.label.clone().unwrap_or_else(|| load.spec.name.clone())
}

fn milliseconds(duration: std::time::Duration) -> f64 {
  duration.as_secs_f64() * 1000.0
}

fn settings(spec: &Spec) -> String {
  let synchronous = (spec.settings.sqlite != Default::default()).then(|| format!("synchronous = {:?}", spec.settings.sqlite.synchronous).to_lowercase());
  let page_size = spec.settings.page_size.map(|size| format!("page_size = {size}"));
  let set: Vec<String> = synchronous.into_iter().chain(page_size).collect();
  if set.is_empty() { "defaults".into() } else { set.join(", ") }
}

// A window as the doc's prose names it: in hours up to two days, in days past that.
fn window(hours: u64) -> String {
  match hours > 48 && hours.is_multiple_of(24) {
    true => format!("{} days", hours / 24),
    false => format!("{hours} h"),
  }
}

// Bytes as a person reads them: KB and MB of 1000.
fn size(bytes: u64) -> String {
  match bytes {
    0..1_000_000 => format!("{:.0} KB", bytes as f64 / 1e3),
    _ => format!("{:.1} MB", bytes as f64 / 1e6),
  }
}

// A markdown table, padded so it reads in a terminal too: its first `text`
// columns aligned left, the numbers after them right.
fn table(header: &[&str], text: usize, rows: Vec<Vec<String>>) -> String {
  let widths: Vec<usize> = (0..header.len()).map(|column| rows.iter().map(|row| row[column].chars().count()).chain([header[column].chars().count(), 3]).max().unwrap()).collect();
  let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
  let padded = |cells: Vec<String>| line(cells.into_iter().enumerate().map(|(column, cell)| if column < text { format!("{cell:<0$}", widths[column]) } else { format!("{cell:>0$}", widths[column]) }).collect());
  let rule = line(widths.iter().enumerate().map(|(column, width)| if column < text { format!(":{}", "-".repeat(width - 1)) } else { format!("{}:", "-".repeat(width - 1)) }).collect());
  let header = padded(header.iter().map(|cell| cell.to_string()).collect());
  [header, rule].into_iter().chain(rows.into_iter().map(padded)).collect::<Vec<_>>().join("\n")
}

impl Run {
  // This run: the commit checked out, whether the code differs from it, today, and this machine.
  pub fn here() -> Run {
    let commit = output("git", &["rev-parse", "--short", "HEAD"]);
    let changed = !output("git", &["status", "--porcelain", "--untracked-files=no", "--", "."]).is_empty();
    Run { commit, changed, date: output("date", &["-u", "+%Y-%m-%d"]), machine: machine() }
  }
}

// What a command prints, trimmed, run in the core's directory.
fn output(program: &str, args: &[&str]) -> String {
  let ran = Command::new(program).args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap_or_else(|error| panic!("{program} did not run: {error}"));
  String::from_utf8_lossy(&ran.stdout).trim().to_string()
}

// The processor's name where Linux gives it, and the system.
fn machine() -> String {
  let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
  let cpu = cpuinfo.lines().find_map(|line| line.strip_prefix("model name").and_then(|rest| rest.split_once(':')).map(|(_, name)| name.trim().to_string()));
  format!("{} ({} {})", cpu.unwrap_or_else(|| std::env::consts::ARCH.into()), std::env::consts::OS, std::env::consts::ARCH)
}
