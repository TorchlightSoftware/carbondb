//! A package's `service.toml`, CarbonDB's own manifest, behind the `manifest`
//! feature: the core reads the one a package carries when it is registered,
//! and packaging checks it. Also the hash of the sources a package was built
//! from, which tells when a committed package is stale.
//!
//! ```toml
//! name = "space"     # its canonical name; the name a host registers it under overrides it
//! quota = 20         # the work each call to it may do, in milliseconds of work on the
//!                    # reference machine, counted the same on every device; the core defaults it
//! calls = ["roles"]  # the other services it calls, through `call` or `callsync`, reads and
//!                    # writes alike, by the names a channel gives them; a channel's services
//!                    # and what they call form a graph with no cycle, and the core refuses a
//!                    # call to a service not named here
//! health = "/health" # a GET each of its spaces answers once set up; it is ready when the GET
//!                    # answers without an error, and ready once set up when it names none
//! startup_timeout = 10000 # milliseconds each of its spaces may take to start: compiling its
//!                    # package, its setup and its health check; the core defaults it
//!
//! [[sql]]
//! binding = "db"     # the storage it asks for; how it shapes it is its own `setup`'s concern
//!
//! [effects.fetch]     # an effect it makes, which it must declare, even with no settings;
//!                     # `call` alone needs no table, since `calls` names its targets
//! replicate = "never" # "never", the default, makes it on an op's first
//!                     # run only and replays its recorded output; "always" makes it on every run
//! timeout = 2000      # milliseconds it may take to answer; the core defaults it per effect
//! ```
//!
//! An effect left out of the manifest is refused when the service asks for it;
//! a setting left out of a declared one takes the default. A setting or a value
//! this CarbonDB does not know is refused, so a later one is an addition.
//!
//! A package's version is the hash of its bytes (`hash::of_bytes`); `version`
//! here hashes every file in a directory, so different code, migrations or
//! manifest hash differently.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use crate::hash::to_hex;

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
  pub name: String,
  #[serde(default)]
  pub quota: Option<u64>,
  #[serde(default)]
  pub calls: Vec<String>,
  #[serde(default)]
  pub health: Option<String>,
  #[serde(default)]
  pub startup_timeout: Option<u64>,
  #[serde(default)]
  pub sql: Vec<Sql>,
  #[serde(default)]
  pub effects: BTreeMap<String, Effect>,
}

// How a service makes one of its effects.
#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
  #[serde(default)]
  pub replicate: Replicate,
  #[serde(default)]
  pub timeout: Option<u64>,
}

// Whether an effect is made again on every run of an op on every replica, or
// only on its first run, every replay getting the output it recorded.
#[derive(Debug, Default, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Replicate {
  #[default]
  Never,
  Always,
}

// A `sql` binding: the storage a service asks for, by name.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sql {
  pub binding: String,
}

impl Manifest {
  pub fn parse(text: &str) -> Result<Manifest, String> {
    let manifest: Manifest = toml::from_str(text).map_err(|error| format!("Malformed service.toml: {error}"))?;
    if manifest.sql.len() > 1 {
      return Err("A service declares at most one sql binding, since its store is one SQLite file holding its tables beside the pointers to its ops and their results".into());
    }
    if let Some(name) = manifest.calls.iter().find(|name| name.is_empty() || name.starts_with('@') || name.contains(['[', ']', '/'])) {
      return Err(format!("A service calls other services by the names a channel gives them, such as \"roles\", not \"{name}\"; `[@carbon]` needs no naming"));
    }
    if manifest.health.as_ref().is_some_and(|path| !path.starts_with('/')) {
      return Err("A service's health check is a path on it, starting with /, such as \"/health\"".into());
    }
    Ok(manifest)
  }

  // The manifest a package keeps at this path.
  pub fn read(path: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    Manifest::parse(&text)
  }

  // The name of its one `sql` binding, if it asks for storage.
  pub fn binding(&self) -> Option<&str> {
    self.sql.first().map(|sql| sql.binding.as_str())
  }

  // The effects it may make, by name: each it declares under `[effects]`, and
  // `call`, whose targets `calls` declares (`[@carbon]` needs no naming).
  pub fn effects_declared(&self) -> BTreeSet<String> {
    self.effects.keys().cloned().chain(["call".to_string()]).collect()
  }

  // The effects it makes again on every run, by name.
  pub fn replicated_always(&self) -> Vec<String> {
    self.effects.iter().filter(|(_, effect)| effect.replicate == Replicate::Always).map(|(name, _)| name.clone()).collect()
  }

  // The milliseconds each effect it names a timeout for may take, by name.
  pub fn effect_timeouts(&self) -> BTreeMap<String, u64> {
    self.effects.iter().filter_map(|(name, effect)| effect.timeout.map(|timeout| (name.clone(), timeout))).collect()
  }
}

// What a package is made of: every file under its directory, by its path
// within it, in path order. Installed dependencies are not the package's own.
pub fn files(root: &Path) -> Result<Vec<String>, String> {
  let mut found = vec![];
  gather(root, root, &mut found)?;
  found.sort();
  Ok(found)
}

fn gather(root: &Path, directory: &Path, found: &mut Vec<String>) -> Result<(), String> {
  let entries = std::fs::read_dir(directory).map_err(|error| format!("Cannot read {}: {error}", directory.display()))?;
  for path in entries.filter_map(|entry| entry.ok().map(|entry| entry.path())) {
    if path.file_name().is_some_and(|name| name == "node_modules") {
      continue;
    }
    if path.is_dir() {
      gather(root, &path, found)?;
    } else {
      let within = path.strip_prefix(root).unwrap_or(&path);
      found.push(within.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
    }
  }
  Ok(())
}

// The hash of a directory's files: the BLAKE3 hash of each, its path and its
// bytes, in path order. A root that is a file is hashed as that one file, by its name.
pub fn version(root: &Path) -> Result<String, String> {
  let (directory, files) = match root.is_file() {
    true => (root.parent().unwrap_or(Path::new("")), vec![root.file_name().unwrap_or_default().to_string_lossy().into_owned()]),
    false => (root, files(root)?),
  };
  let mut hasher = blake3::Hasher::new();
  for file in files {
    let bytes = std::fs::read(directory.join(&file)).map_err(|error| format!("Cannot read {file}: {error}"))?;
    for part in [file.as_bytes(), &bytes] {
      hasher.update(&(part.len() as u64).to_le_bytes());
      hasher.update(part);
    }
  }
  Ok(to_hex(hasher.finalize().as_bytes()))
}

// The hash of several directories' and files' contents: of the sources a
// package was built from, such as a service and the bindings it builds with.
pub fn sources(roots: &[impl AsRef<Path>]) -> Result<String, String> {
  let versions = roots.iter().map(|root| version(root.as_ref())).collect::<Result<Vec<_>, _>>()?;
  Ok(to_hex(blake3::hash(versions.join("\n").as_bytes()).as_bytes()))
}

// Record beside a package the hash of the sources it was built from, then
// each source on a line of its own, as `<package>.source`, so a check can
// hash them again and tell when a committed package is stale.
pub fn record_sources(package: &Path, roots: &[impl AsRef<Path>]) -> Result<(), String> {
  let path = package.with_extension("source");
  let listed: Vec<String> = roots.iter().map(|root| root.as_ref().display().to_string()).collect();
  std::fs::write(&path, format!("{}\n{}\n", sources(roots)?, listed.join("\n"))).map_err(|error| format!("Cannot write {}: {error}", path.display()))
}

// Whether the sources a package's `.source` lists, found from `base`, still
// hash to what it recorded: false once one changed, and the package is stale.
pub fn sources_unchanged(package: &Path, base: &Path) -> Result<bool, String> {
  let path = package.with_extension("source");
  let recorded = std::fs::read_to_string(&path).map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
  let (hash, roots) = recorded.split_once('\n').ok_or_else(|| format!("{} records no sources", path.display()))?;
  let roots: Vec<_> = roots.lines().map(|root| base.join(root)).collect();
  Ok(hash == sources(&roots)?)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn reads_a_name_a_quota_the_services_it_calls_and_at_most_one_sql_binding_by_name() {
    let manifest = Manifest::parse("name = \"space\"\nquota = 50\ncalls = [\"roles\"]\n[[sql]]\nbinding = \"db\"\n").unwrap();
    assert_eq!(manifest, Manifest { name: "space".into(), quota: Some(50), calls: vec!["roles".into()], health: None, startup_timeout: None, sql: vec![Sql { binding: "db".into() }], effects: BTreeMap::new() });
    assert_eq!(manifest.binding(), Some("db"));
    let bare = Manifest::parse("name = \"carbon\"\n").unwrap();
    assert_eq!((bare.quota, bare.binding()), (None, None));
    let refused = [
      "",
      "name = \"space\"\nvars = {}\n",
      "name = \"space\"\nquota = \"20ms\"\n",
      "name = \"space\"\ntimeout = 200\n",
      "name = \"space\"\ncalls = \"roles\"\n",
      "name = \"space\"\ncalls = [\"@carbon\"]\n",
      "name = \"space\"\ncalls = [\"[roles]\"]\n",
      "name = \"space\"\n[effects.call]\ntimeout = \"200ms\"\n",
      "name = \"space\"\n[[sql]]\nbinding = \"db\"\nmigrations_dir = \"migrations\"\n",
      "name = \"space\"\n[[sql]]\nbinding = \"a\"\n[[sql]]\nbinding = \"b\"\n",
      "name = \"space\"\n[effects.fetch]\nreplicate = \"sometimes\"\n",
      "name = \"space\"\n[effects.fetch]\nquorum = 3\n",
    ];
    for text in refused {
      assert!(Manifest::parse(text).is_err(), "{text}");
    }
  }

  #[test]
  fn reads_a_health_check_as_a_path_on_the_service() {
    let manifest = Manifest::parse("name = \"identity\"\nhealth = \"/health\"\nstartup_timeout = 2000\n").unwrap();
    assert_eq!((manifest.health.as_deref(), manifest.startup_timeout), (Some("/health"), Some(2000)));
    assert!(Manifest::parse("name = \"identity\"\nhealth = \"health\"\n").is_err(), "a path starts with /");
  }

  #[test]
  fn reads_each_effect_whether_it_is_made_again_on_every_run_and_its_timeout() {
    let manifest = Manifest::parse("name = \"chat\"\n[effects.fetch]\nreplicate = \"always\"\ntimeout = 5000\n[effects.call]\ntimeout = 500\n[effects.mail]\nreplicate = \"never\"\n").unwrap();
    let settings: Vec<(&str, Replicate)> = manifest.effects.iter().map(|(name, effect)| (name.as_str(), effect.replicate)).collect();
    assert_eq!(settings, [("call", Replicate::Never), ("fetch", Replicate::Always), ("mail", Replicate::Never)]);
    assert_eq!(manifest.replicated_always(), ["fetch"]);
    assert_eq!(manifest.effect_timeouts(), BTreeMap::from([("call".to_string(), 500), ("fetch".to_string(), 5000)]));
  }

  #[test]
  fn declares_the_effects_it_names_and_call_whose_targets_calls_names() {
    let declared = |text: &str| Manifest::parse(text).unwrap().effects_declared().into_iter().collect::<Vec<_>>();
    assert_eq!(declared("name = \"chat\"\n"), ["call"], "`[@carbon]` needs no naming, so `call` is always declared");
    assert_eq!(declared("name = \"chat\"\n[effects.fetch]\n[effects.mail]\ntimeout = 100\n"), ["call", "fetch", "mail"]);
  }

  #[test]
  fn the_version_changes_with_any_file_in_the_package_but_not_its_installed_dependencies() {
    // Under the repository's target/, on disk, as every test's data is.
    let test_data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-data");
    std::fs::create_dir_all(&test_data).unwrap();
    let root = tempfile::tempdir_in(test_data).unwrap();
    let write = |path: &str, text: &str| {
      let path = root.path().join(path);
      std::fs::create_dir_all(path.parent().unwrap()).unwrap();
      std::fs::write(path, text).unwrap();
    };
    write("service.toml", "name = \"chat\"\n");
    write("migrations/0001_create.sql", "CREATE TABLE a (id TEXT PRIMARY KEY) WITHOUT ROWID");
    write("node_modules/zod/index.js", "one");
    assert_eq!(files(root.path()).unwrap(), ["migrations/0001_create.sql", "service.toml"]);
    let before = version(root.path()).unwrap();
    assert_eq!(before, version(root.path()).unwrap());
    write("node_modules/zod/index.js", "two");
    assert_eq!(before, version(root.path()).unwrap());
    write("migrations/0001_create.sql", "CREATE TABLE b (id TEXT PRIMARY KEY) WITHOUT ROWID");
    assert_ne!(before, version(root.path()).unwrap());
  }

  // A package built from a directory and a file beside it, as a JS service's
  // `src/` and its `service.toml`, whose directory also holds the build.
  #[test]
  fn sources_hash_files_as_well_as_directories() {
    let test_data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-data");
    std::fs::create_dir_all(&test_data).unwrap();
    let root = tempfile::tempdir_in(test_data).unwrap();
    let write = |path: &str, text: &str| {
      let path = root.path().join(path);
      std::fs::create_dir_all(path.parent().unwrap()).unwrap();
      std::fs::write(path, text).unwrap();
    };
    write("src/index.js", "export {}");
    write("service.toml", "name = \"chat\"\n");
    let roots = [root.path().join("src"), root.path().join("service.toml")];
    let before = sources(&roots).unwrap();
    write("chat.wasm", "built");
    assert_eq!(before, sources(&roots).unwrap(), "only the roots count");
    write("service.toml", "name = \"chat\"\nquota = 50\n");
    assert_ne!(before, sources(&roots).unwrap());
  }
}
