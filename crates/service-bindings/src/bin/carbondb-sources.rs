//! Record beside a package already built, as a JavaScript service's, the hash
//! of the sources it was built from, so a check can tell when a committed
//! package is stale; or tell whether it is.
//!
//!   carbondb-sources <package.wasm> <source>...
//!   carbondb-sources --unchanged <package.wasm>
//!
//! The first writes `<package>.source`; a source is a directory or a file.
//! The second exits 0 while the sources it lists hash as recorded, 1 once one
//! changed or none is recorded.

use std::path::Path;

use carbondb_service_bindings::manifest::{record_sources, sources_unchanged};

fn main() {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let done = match args.as_slice() {
    [flag, package] if flag == "--unchanged" => match sources_unchanged(Path::new(package), Path::new("")) {
      Ok(true) => return,
      Ok(false) => std::process::exit(1),
      Err(error) => Err(error),
    },
    [package, sources @ ..] if !sources.is_empty() => record_sources(Path::new(package), sources),
    _ => {
      eprintln!("usage: carbondb-sources <package.wasm> <source>... | --unchanged <package.wasm>");
      std::process::exit(2);
    }
  };
  if let Err(error) = done {
    eprintln!("{error}");
    std::process::exit(1);
  }
}
