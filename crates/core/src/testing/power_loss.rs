//! A power loss, as it leaves a SQLite file in WAL mode that commits without
//! syncing (`synchronous = NORMAL`): its last commits gone, never a torn
//! one. A copy of the file and its WAL taken between two commits is such a
//! state; putting it back once the device has stopped loses every commit
//! made since, as a power loss then would.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::Carbon;

// Stop a CarbonDB as the device turning off would, once its caller has let
// go of its stores: nothing holds its files open after.
pub fn turn_off(carbon: Rc<Carbon>) {
  let stopped = Rc::downgrade(&carbon);
  drop(carbon);
  assert!(stopped.upgrade().is_none(), "nothing holds the stopped CarbonDB's files open");
}

// A SQLite file as it stood when copied, with its WAL.
pub struct FileCopy {
  path: PathBuf,
  copies: tempfile::TempDir,
}

impl FileCopy {
  // Copy a file as it stands, between two of its commits.
  pub fn of(path: &Path) -> FileCopy {
    let copies = super::directory();
    for (from, name) in parts(path) {
      if from.exists() {
        std::fs::copy(&from, copies.path().join(name)).unwrap();
      }
    }
    FileCopy { path: path.to_path_buf(), copies }
  }

  // Put the file back as it stood when copied, once nothing has it open:
  // its WAL as it was, or none, and no shared memory, which SQLite rebuilds.
  pub fn restore(&self) {
    for (to, name) in parts(&self.path) {
      let copy = self.copies.path().join(name);
      match copy.exists() {
        true => std::fs::copy(&copy, &to).map(drop).unwrap(),
        false => std::fs::remove_file(&to).or_else(absent).unwrap(),
      }
    }
    std::fs::remove_file(with_suffix(&self.path, "-shm")).or_else(absent).unwrap();
  }
}

// A file's database and its WAL, each with the name its copy takes.
fn parts(path: &Path) -> [(PathBuf, &'static str); 2] {
  [(path.to_path_buf(), "db"), (with_suffix(path, "-wal"), "wal")]
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
  let mut named = path.as_os_str().to_owned();
  named.push(suffix);
  PathBuf::from(named)
}

fn absent(error: std::io::Error) -> std::io::Result<()> {
  match error.kind() {
    std::io::ErrorKind::NotFound => Ok(()),
    _ => Err(error),
  }
}
