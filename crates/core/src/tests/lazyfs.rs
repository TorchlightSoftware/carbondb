//! A power loss as LazyFS simulates one (https://github.com/dsrhaslab/lazyfs):
//! a FUSE file system that keeps every write in a cache of its own until it
//! is synced, and loses whatever is not synced when it stops. A device writes
//! on it, in a process of its own, until it is killed mid-write and the file
//! system stopped; every call it answered must then be on disk, since an op
//! made here is logged at `FULL` before its call is answered
//! (`Store::on_disk`), and the identity it acts as is in the system database,
//! which commits at `FULL` throughout.
//!
//! A tool, for Linux with FUSE and a LazyFS build:
//! `CARBONDB_LAZYFS=<lazyfs>/lazyfs/build/lazyfs cargo test -p carbondb a_power_loss_keeps_every_call_a_device_answered -- --ignored --nocapture`.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::*;
use crate::testing::{config, directory, opened, register_notes, reopen, until, until_within};

// The LazyFS executable, as the tool is run with it.
const LAZYFS: &str = "CARBONDB_LAZYFS";

// The directory the writing device keeps its CarbonDB in, as the tool hands it to that device's process.
const WRITING_IN: &str = "CARBONDB_WRITING_IN";

// How many answered calls the device makes before it is killed, and how
// many it would make in all: far more, so it is still writing when killed.
const ANSWERED: usize = 100;
const WRITES: usize = 100 * ANSWERED;

#[test]
#[ignore = "a tool: needs FUSE and a LazyFS build, named by CARBONDB_LAZYFS"]
fn a_power_loss_keeps_every_call_a_device_answered() {
  let lazyfs = std::env::var(LAZYFS).unwrap_or_else(|_| panic!("{LAZYFS} names the LazyFS executable this tool runs"));
  let disk = directory();
  let (backing, mount) = (disk.path().join("backing"), disk.path().join("mount"));
  [&backing, &mount].iter().for_each(|path| std::fs::create_dir(path).unwrap());
  std::fs::write(backing.join("carbondb.toml"), config()).unwrap();
  let file_system = LazyFs::mount(Path::new(&lazyfs), &backing, &mount, disk.path());
  let answered = answered_until_killed(&mount);
  file_system.stop();

  let carbon = reopen(&backing);
  register_notes(&carbon);
  let personal = carbon.channel(&carbon.identity("alice").unwrap().personal).unwrap();
  let notes = opened(&carbon, &personal, "notes");
  until(|| crate::ops::pointers::next_pending(notes.store()).unwrap().is_none());
  let held: Vec<String> = serde_json::from_value(texts(&notes.store().reader().unwrap()).unwrap()).unwrap();
  let lost: Vec<&String> = answered.iter().filter(|text| !held.contains(text)).collect();
  assert!(lost.is_empty(), "{} of {} answered calls were lost: {lost:?}", lost.len(), answered.len());
}

// The device the tool kills mid-write: alice founds her identity on it, then
// it writes notes, telling each one as its call is answered.
#[test]
#[ignore = "run by a_power_loss_keeps_every_call_a_device_answered, in a process of its own"]
fn a_device_writing_until_killed() {
  let writing_in = std::env::var(WRITING_IN).unwrap_or_else(|_| panic!("{WRITING_IN} names the directory the device writes in"));
  let carbon = reopen(&writing_in);
  register_notes(&carbon);
  let identity = alice(&carbon);
  (0..WRITES).map(|count| format!("note {count}")).for_each(|text| {
    on(&carbon, &identity.personal, &identity, "POST [notes]/run", json!({"do": [{"insert": text}]})).unwrap();
    println!("answered {text}");
  });
}

// Run the writing device on the mounted file system, read what it answered
// until it has answered enough, and kill it while it writes on.
fn answered_until_killed(mount: &Path) -> Vec<String> {
  let mut device = Command::new(std::env::current_exe().unwrap())
    .args(["--ignored", "--exact", "tests::lazyfs::a_device_writing_until_killed", "--nocapture"])
    .env(WRITING_IN, mount)
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
  let lines = BufReader::new(device.stdout.take().unwrap()).lines();
  let answered: Vec<String> = lines.map_while(|line| line.ok()).filter_map(|line| line.strip_prefix("answered ").map(str::to_string)).take(ANSWERED).collect();
  device.kill().unwrap();
  device.wait().unwrap();
  assert_eq!(answered.len(), ANSWERED, "the device answered every call it was to make before it was killed");
  answered
}

// LazyFS mounted over a backing directory, running until stopped.
struct LazyFs {
  process: Child,
  mount: PathBuf,
}

impl LazyFs {
  // Mount it, with a cache large enough never to evict, and wait until it serves the mount.
  fn mount(lazyfs: &Path, backing: &Path, mount: &Path, beside: &Path) -> LazyFs {
    let settings = beside.join("lazyfs.toml");
    let faults = beside.join("faults.fifo");
    std::fs::write(&settings, format!("[faults]\nfifo_path={faults:?}\n[cache]\napply_eviction=false\n[cache.simple]\ncustom_size=\"1gb\"\nblocks_per_page=1\n[filesystem]\nlog_all_operations=false\nlogfile=\"\"\n")).unwrap();
    let subdir = format!("subdir={}", backing.display());
    let process = Command::new(lazyfs).arg(mount).arg("--config-path").arg(&settings).args(["-o", "modules=subdir", "-o", &subdir, "-f"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    until_within(Duration::from_secs(10), || mounted(mount));
    LazyFs { process, mount: mount.to_path_buf() }
  }

  // Stop it, as power goes: whatever its cache holds unsynced is lost.
  fn stop(mut self) {
    let unmounted = Command::new("fusermount3").arg("-u").arg(&self.mount).status().unwrap();
    assert!(unmounted.success(), "LazyFS unmounts");
    self.process.wait().unwrap();
  }
}

// Whether a FUSE file system serves a directory.
fn mounted(mount: &Path) -> bool {
  let mounts = std::fs::read_to_string("/proc/mounts").unwrap();
  let mount = mount.canonicalize().unwrap();
  mounts.lines().any(|line| line.split(' ').nth(1) == Some(mount.to_str().unwrap()) && line.contains("fuse"))
}
