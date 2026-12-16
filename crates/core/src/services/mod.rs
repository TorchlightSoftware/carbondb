//! The services this device runs: the local services the core implements
//! itself, `[@carbon]` and `[@error]`; the builtin packages `[channel]`, `[identity]` and `[list]`; and the app
//! services the runtime registers at startup. A service is its name, whether
//! it is local (`[@name]`, run once on this device) or replicated, its
//! version, its `sql` binding, its quota, the work each call to it may do
//! (`quota`), the other services it calls, the effects it may make, how long
//! each may take, the effects it makes again on every run, the `setup` that sets
//! up its schema, and its entry point. Each space runs one service; CarbonDB routes a
//! call to that service's entry point, which routes method and resource itself.
//!
//! Every service but the core's own is a package, a component the WASM host runs
//! (`crate::wasm`), registered under the name the app gives it, which
//! overrides the canonical name in its service.toml. A package is registered
//! as soon as it is read, so ops on it carry its version, but it is ready
//! only once its component has compiled: until then no space sets it up.

pub mod carbon;
pub mod error;
pub mod quota;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::Duration;

use serde_json::json;

use crate::error::{Result, bad_request, conflict, not_found};
use crate::calls::service_call::ServiceCall;
use crate::{Db, HandlerContext};
use quota::Quota;

// The packages CarbonDB ships, embedded in the library as the components
// `scripts/build-components` built and packaged from `crates/services/`. Each
// is versioned by the hash of its bytes, so devices on different releases of
// CarbonDB agree whenever a builtin is unchanged.
pub const BUILTINS: [(&str, &[u8]); 3] = [
  ("channel", include_bytes!("../../builtins/channel.wasm")),
  ("identity", include_bytes!("../../builtins/identity.wasm")),
  ("list", include_bytes!("../../builtins/list.wasm")),
];

// How long a side effect may take to answer when its service.toml names no
// timeout for it: conservative, so a service that needs longer says so.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(200);

// How long a `fetch` may take when its service.toml names no timeout for it.
pub const DEFAULT_FETCH_TIMEOUT: Duration = Duration::from_millis(2000);

// How long each of a service's side effects may take to answer, by name: what
// its service.toml names, or the core's default for the effect.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Timeouts(BTreeMap<String, Duration>);

impl Timeouts {
  // From the milliseconds a service.toml names, by effect.
  pub fn of(named: BTreeMap<String, u64>) -> Timeouts {
    Timeouts(named.into_iter().map(|(name, milliseconds)| (name, Duration::from_millis(milliseconds))).collect())
  }

  // The same timeouts, with one effect's set.
  pub fn with(mut self, effect: &str, timeout: Duration) -> Timeouts {
    self.0.insert(effect.to_string(), timeout);
    self
  }

  pub fn of_effect(&self, effect: &str) -> Duration {
    self.0.get(effect).copied().unwrap_or(match effect {
      "fetch" => DEFAULT_FETCH_TIMEOUT,
      _ => DEFAULT_TIMEOUT,
    })
  }
}

// The effects a service may make: a package, those its service.toml declares
// (`Manifest::effects_declared`); host code, which no sandbox confines, any.
#[derive(Debug, Clone, PartialEq)]
pub enum Effects {
  Any,
  Declared(BTreeSet<String>),
}

impl Effects {
  pub fn declares(&self, effect: &str) -> bool {
    match self {
      Effects::Any => true,
      Effects::Declared(names) => names.contains(effect),
    }
  }
}

// How long each space of a service may take to start when its service.toml names no time.
pub const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_millis(10000);

// A service's startup timeout, from the milliseconds its service.toml names.
pub(crate) fn startup_timeout(milliseconds: Option<u64>) -> Duration {
  milliseconds.map_or(DEFAULT_STARTUP_TIMEOUT, Duration::from_millis)
}

// What sets up a service's schema, given its `db` binding.
pub type Setup = Rc<dyn Fn(Rc<dyn Db>) -> Result<()>>;

// An entry point written against ServiceBindings, running here as host code,
// as the core's tests run theirs; a package's runs on the WASM host.
pub type Entry = Rc<dyn Fn(Rc<dyn HandlerContext>)>;

pub struct Service {
  pub name: String,
  // The hash of the package that handles its calls, which every op on it carries.
  pub version: String,
  pub binding: Option<String>,
  // The work each call to it may do, counted the same on every device.
  pub quota: Quota,
  // The other services it calls, by the names a channel gives them: a call to
  // any other is refused, and a channel's services and what they call form a
  // graph with no cycle (`carbondb_svc_channel::calls`).
  pub calls: Vec<String>,
  // The effects it may make; any other is refused.
  pub effects: Effects,
  // How long each of its side effects may take to answer.
  pub timeouts: Timeouts,
  // The effects it makes again on every run of an op, by name; every other is
  // made on an op's first run only.
  pub always: Vec<String>,
  // Its health check, a path its spaces answer a GET on once set up before
  // they are ready; none, ready once set up.
  pub health: Option<String>,
  // How long each of its spaces may take to start: its package compiling, its
  // setup and its health check.
  pub startup: Duration,
  pub setup: Setup,
  // Every service but `[@carbon]` sees its service call only as a handler context.
  pub(crate) entry: Rc<dyn Fn(Rc<ServiceCall>)>,
}

impl Service {
  pub fn replicated(name: &str, version: &str, binding: Option<&str>, timeouts: Timeouts, setup: Setup, entry: Entry) -> Service {
    Service {
      name: name.into(),
      version: version.into(),
      binding: binding.map(str::to_string),
      quota: quota::DEFAULT_QUOTA,
      calls: vec![],
      effects: Effects::Any,
      timeouts,
      always: vec![],
      health: None,
      startup: DEFAULT_STARTUP_TIMEOUT,
      setup,
      entry: Rc::new(move |call: Rc<ServiceCall>| entry(call)),
    }
  }

  // One of the core's own local services, host code rather than a package,
  // answering in every channel as `[@name]`. No peer checks its version, so
  // its version is the core's own, and no quota meters its work.
  pub(crate) fn core(name: &str, entry: impl Fn(Rc<ServiceCall>) + 'static) -> Service {
    Service {
      name: name.into(),
      version: concat!("carbondb@", env!("CARGO_PKG_VERSION")).into(),
      binding: None,
      quota: quota::DEFAULT_QUOTA,
      calls: vec![],
      effects: Effects::Any,
      timeouts: Timeouts::default(),
      always: vec![],
      health: None,
      startup: DEFAULT_STARTUP_TIMEOUT,
      setup: Rc::new(|_: Rc<dyn Db>| Ok(())),
      entry: Rc::new(entry),
    }
  }
}

#[derive(Default)]
pub struct Services {
  registered: RefCell<BTreeMap<String, Rc<Service>>>,
  // The registered services whose component is still compiling.
  compiling: RefCell<BTreeSet<String>>,
}

impl Services {
  // What every CarbonDB starts with: `[@carbon]` and `[@error]`; the builtin
  // packages are registered as they compile, as an app's are.
  pub fn builtin() -> Result<Services> {
    let services = Services::default();
    services.register(carbon::service())?;
    services.register(error::service())?;
    Ok(services)
  }

  // Register a service ready to run.
  pub fn register(&self, service: Service) -> Result<Rc<Service>> {
    let mut registered = self.registered.borrow_mut();
    if registered.contains_key(&service.name) {
      return Err(conflict(format!("A service '{}' is already registered on this device", service.name)));
    }
    let service = Rc::new(service);
    registered.insert(service.name.clone(), Rc::clone(&service));
    Ok(service)
  }

  // Register a service whose component is still compiling.
  pub fn register_compiling(&self, service: Service) -> Result<Rc<Service>> {
    let name = service.name.clone();
    let service = self.register(service)?;
    self.compiling.borrow_mut().insert(name);
    Ok(service)
  }

  // A service's component has compiled: it is ready, or, failing, not registered after all.
  pub fn compiled(&self, name: &str, result: &Result<()>) {
    self.compiling.borrow_mut().remove(name);
    if result.is_err() {
      self.registered.borrow_mut().remove(name);
    }
  }

  // Whether a service is registered but still compiling.
  pub fn is_compiling(&self, name: &str) -> bool {
    self.compiling.borrow().contains(name)
  }

  // A registered service, compiled or still compiling.
  pub fn find(&self, name: &str) -> Option<Rc<Service>> {
    self.registered.borrow().get(name).cloned()
  }

  // A service a channel names, which this device must run.
  pub fn get(&self, name: &str) -> Result<Rc<Service>> {
    self.find(name).ok_or_else(|| missing(name))
  }

  // Refuse a new service of a package this device cannot run.
  pub fn require_registered(&self, names: &[String]) -> Result<()> {
    let missing: Vec<&String> = names.iter().filter(|name| self.find(name).is_none()).collect();
    if missing.is_empty() {
      return Ok(());
    }
    let list = missing.iter().map(|name| name.as_str()).collect::<Vec<_>>().join(", ");
    Err(bad_request(format!("Services not registered on this device: {list}")).with_details(json!({"services": missing})))
  }

  // The version an op on a service carries: the registered service's, or
  // SERVICE_MISSING when this device does not run it.
  pub fn version(&self, name: &str) -> String {
    self.find(name).map_or_else(|| SERVICE_MISSING.to_string(), |service| service.version.clone())
  }
}

// The version of an op made on this device for a service it does not run. No
// handler sees it: the op is refused when its turn comes, which also keeps it
// from running again and from being published.
pub const SERVICE_MISSING: &str = "service missing";

// Where a service a channel names leads when this device does not run it.
pub fn missing(name: &str) -> crate::error::ServiceError {
  not_found(format!("Service '{name}' is not registered on this device")).with_details(json!({"service": name}))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn service(name: &str) -> Service {
    replicated(name, Some("db"))
  }

  fn replicated(name: &str, binding: Option<&str>) -> Service {
    Service::replicated(name, "v1", binding, Timeouts::default(), Rc::new(|_: Rc<dyn Db>| Ok(())), Rc::new(|_| {}))
  }

  #[test]
  fn starts_with_carbon_and_registers_each_name_once() {
    let services = Services::builtin().unwrap();
    let carbon = services.get("carbon").unwrap();
    assert_eq!((carbon.name.as_str(), carbon.binding.clone()), ("carbon", None));
    services.register(service("chat")).unwrap();
    for name in ["chat", "carbon"] {
      assert_eq!(services.register(service(name)).err().unwrap().status, 409, "{name}");
    }
    assert_eq!(services.version("chat"), "v1");
  }

  #[test]
  fn a_service_still_compiling_is_registered_but_not_ready_and_is_dropped_if_it_fails() {
    let services = Services::builtin().unwrap();
    for name in ["chat", "crm"] {
      services.register_compiling(service(name)).unwrap();
    }
    assert!(services.require_registered(&["chat".into()]).is_ok());
    assert_eq!((services.version("chat"), services.is_compiling("chat")), ("v1".into(), true), "ops on it carry its version");
    services.compiled("chat", &Ok(()));
    assert_eq!((services.find("chat").is_some(), services.is_compiling("chat")), (true, false));
    services.compiled("crm", &Err(bad_request("not a component")));
    assert_eq!((services.find("crm").is_none(), services.is_compiling("crm")), (true, false));
  }

  #[test]
  fn an_effect_takes_its_named_timeout_or_the_cores_default_for_it() {
    let timeouts = Timeouts::of(BTreeMap::from([("call".to_string(), 500)]));
    let cases = [("call", 500), ("fetch", 2000), ("create", 200)];
    for (effect, milliseconds) in cases {
      assert_eq!(timeouts.of_effect(effect), Duration::from_millis(milliseconds), "{effect}");
    }
  }

  #[test]
  fn names_what_is_missing() {
    let services = Services::builtin().unwrap();
    services.register(service("channel")).unwrap();
    assert!(services.require_registered(&["channel".into()]).is_ok());
    let error = services.require_registered(&["channel".into(), "crm".into()]).unwrap_err();
    assert_eq!((error.status, error.details), (400, Some(json!({"services": ["crm"]}))));
    assert_eq!(services.get("crm").err().unwrap().details, Some(json!({"service": "crm"})));
  }
}
