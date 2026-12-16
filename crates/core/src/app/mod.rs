//! The core as an app reaches it: on a thread of its own (`runtime`), a call
//! as an identity on this device, by its service key; a ref found at once by
//! its channel name, read straight from `[channel]`'s table, or from the
//! system handle, an identity on this device; and a service's RunState by the
//! name its channel gives it. Watches are in `crate::calls::watch`.

pub mod runtime;

use std::rc::Rc;

use serde_json::{Value, json};

use crate::calls::watch::{RunStateListener, WatchId};
use crate::sql::call_window::CallWindow;
use crate::carbon::Carbon;
use crate::error::{Result, bad_request, not_found};
use crate::services::carbon as local;
use crate::store::Reader;
use crate::{Actor, Call, Db, Identity, Routing, RunState};

// How a call from the app answers it, once.
pub type Answer = Box<dyn FnOnce(Result<Value>)>;

// A channel name's kind and slug: `team:sales` is the kind `team` and the slug `sales`.
fn kind_and_slug(name: &str) -> Result<(&str, &str)> {
  match name.split(':').collect::<Vec<_>>()[..] {
    [kind, slug] if !kind.is_empty() && !slug.is_empty() => Ok((kind, slug)),
    _ => Err(bad_request(format!("'{name}' is not a channel name, which is kind:slug"))),
  }
}

impl Carbon {
  // A call from the app, by its service key, on a channel's handle or, with
  // none, the system handle; made as the identity named, or as no one. On a
  // channel, `[name]` reaches the service the channel names, and `[@carbon]`
  // the channel's `[@carbon]` store. A write answers once the watches its commit
  // owes a run have run; a GET at once.
  pub fn call(self: &Rc<Self>, space: Option<&str>, identity: Option<&str>, key: &str, input: Value, answer: Answer) {
    let made = self.actor(identity).and_then(|actor| Ok((actor, Call::from_key(key)?)));
    let (actor, call) = match made {
      Ok(made) => made,
      Err(error) => return answer(Err(error)),
    };
    let reached = match space {
      Some(id) => self.service_space(id, &call),
      None => Ok(Rc::clone(self.system())),
    };
    let space = match reached {
      Ok(space) => space,
      Err(error) => return answer(Err(error)),
    };
    let settling = Rc::clone(self);
    self.submit(&space, actor, call, input, Box::new(move |settled| {
      let owed = settled.as_ref().map_or_else(|_| vec![], |settled| settled.watches.clone());
      settling.when_run(owed, Box::new(move || answer(settled.map(|settled| settled.value))))
    }));
  }

}

impl Carbon {
  // Resume a service a system failure stopped, by the name a channel gives
  // it, once the failure is fixed; answers once the watches on it have run again.
  pub fn resume_service(self: &Rc<Self>, channel: &str, service: &str, answer: Answer) {
    let space = match self.named(channel, service) {
      Ok(space) => space,
      Err(error) => return answer(Err(error)),
    };
    let carbon = Rc::clone(self);
    Rc::clone(self).with_store(&space, Box::new(move |opened| match opened {
      Ok(space) => {
        let rerun = carbon.resume(&space);
        carbon.when_run(rerun, Box::new(move || answer(Ok(Value::Null))));
      }
      Err(error) => answer(Err(error)),
    }));
  }

  // Who acts for a call from the app: an identity on this device, from the
  // device it holds here; or no one.
  pub fn actor(&self, identity: Option<&str>) -> Result<Actor> {
    let Some(id) = identity else { return Ok(Actor::default()) };
    let acting = local::acting(&self.system().store().reader()?, id)?;
    Ok(Actor { identity: Some(acting.id), device: Some(acting.device) })
  }

  // The ref in a channel to a channel name, `kind:slug`: the channel it points to, its kind, name and slug.
  pub fn find_ref(self: &Rc<Self>, channel: &str, name: &str) -> Result<Value> {
    let (kind, slug) = kind_and_slug(name)?;
    let found = self.read_tables(channel, |db| db.get("SELECT channel, kind, name, slug FROM ref WHERE kind = ? AND slug = ?", &[json!(kind), json!(slug)]))?;
    match found.is_null() {
      true => Err(not_found(format!("No ref to {name} here"))),
      false => Ok(found),
    }
  }

  // The ref from the system handle to a channel name: the system holds
  // identities only, so `identity:slug` names an identity on this device.
  pub fn system_ref(&self, name: &str) -> Result<Identity> {
    match kind_and_slug(name)? {
      ("identity", slug) => self.identity(slug),
      _ => Err(not_found(format!("The system holds identities only, not {name}"))),
    }
  }

  // The RunState of a service by the name a channel gives it; the channel's own for `channel`.
  pub fn service_run_state(self: &Rc<Self>, channel: &str, service: &str) -> Result<RunState> {
    Ok(self.run_state(&self.named(channel, service)?))
  }

  // Hear every change of a service's RunState, by the name a channel gives it. The id stops it.
  pub fn watch_service_run_state(self: &Rc<Self>, channel: &str, service: &str, listener: RunStateListener) -> Result<WatchId> {
    Ok(self.watch_run_state(&self.named(channel, service)?, listener))
  }

  // Read a space's service tables directly, read-only and over committed
  // state, at once: the one way the core reads a service's records without
  // calling it, for an answer an app needs synchronously.
  pub fn read_tables<T>(self: &Rc<Self>, space: &str, work: impl FnOnce(&dyn Db) -> Result<T>) -> Result<T> {
    let path = self.store(space)?.store().path().to_path_buf();
    let window = CallWindow { service: true, op: None, account: None };
    let reader = Reader::open(&path)?;
    let read = work(&reader.scoped(window));
    reader.end()?;
    read
  }

}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::{alice, carbon, now};

  #[test]
  fn a_call_acts_as_an_identity_on_this_device_from_the_device_it_holds_here() {
    let (_directory, carbon) = carbon();
    let identity = alice(&carbon);
    assert_eq!(carbon.actor(Some(&identity.id)).unwrap(), Actor { identity: Some(identity.id.clone()), device: Some(identity.device.clone()) });
    assert_eq!(carbon.actor(None).unwrap(), Actor::default());
    assert_eq!(carbon.actor(Some("elsewhere")).unwrap_err().status, 404);
    let made = now(|answer| carbon.call(Some(&identity.personal), Some(&identity.id), "POST [notes]/run", json!({"do": []}), answer));
    assert!(made.is_ok());
    let refused = [(Some("elsewhere"), "GET [channel]/refs", 404), (Some(identity.id.as_str()), "not a key", 400)];
    for (acting, key, status) in refused {
      assert_eq!(now(|answer| carbon.call(Some(&identity.personal), acting, key, Value::Null, answer)).unwrap_err().status, status, "{key}");
    }
  }

  #[test]
  fn finds_a_ref_at_once_in_the_channel_table_by_its_name_and_refuses_one_that_is_not_there() {
    let (_directory, carbon) = carbon();
    let identity = alice(&carbon);
    let found = carbon.find_ref(&identity.channel, "personal:alice").unwrap();
    assert_eq!(found["channel"], json!(identity.personal));
    let refused = [
      ("a ref the channel does not hold", identity.channel.as_str(), "channel:lobby", 404),
      ("a channel this device does not hold", "nowhere", "channel:lobby", 404),
      ("a name without its kind", identity.channel.as_str(), "lobby", 400),
      ("a name with an empty kind", identity.channel.as_str(), ":lobby", 400),
      ("a name with an empty slug", identity.channel.as_str(), "channel:", 400),
      ("a name with more than a kind and a slug", identity.channel.as_str(), "channel:lobby:2", 400),
    ];
    for (why, channel, name, status) in refused {
      assert_eq!(carbon.find_ref(channel, name).unwrap_err().status, status, "{why}");
    }
  }

  #[test]
  fn the_system_refs_only_the_identities_on_this_device() {
    let (_directory, carbon) = carbon();
    let identity = alice(&carbon);
    assert_eq!(carbon.system_ref("identity:alice").unwrap(), identity);
    let refused = [("identity:sally", 404), ("personal:alice", 404), ("alice", 400)];
    for (name, status) in refused {
      assert_eq!(carbon.system_ref(name).unwrap_err().status, status, "{name}");
    }
  }

  #[test]
  fn reads_watches_and_resumes_a_service_by_the_name_its_channel_gives_it() {
    let (_directory, carbon) = carbon();
    let identity = alice(&carbon);
    for service in ["notes", "channel"] {
      assert_eq!(carbon.service_run_state(&identity.personal, service).unwrap(), RunState::Idle, "{service}");
      assert!(carbon.watch_service_run_state(&identity.personal, service, Rc::new(|_: &RunState| {})).is_ok(), "{service}");
      assert_eq!(now(|answer| carbon.resume_service(&identity.personal, service, answer)).unwrap(), Value::Null, "{service}");
    }
    assert_eq!(carbon.service_run_state(&identity.personal, "chat").unwrap_err().status, 404);
    assert_eq!(carbon.watch_service_run_state(&identity.personal, "chat", Rc::new(|_: &RunState| {})).unwrap_err().status, 404);
    assert_eq!(now(|answer| carbon.resume_service(&identity.personal, "chat", answer)).unwrap_err().status, 404);
  }
}
