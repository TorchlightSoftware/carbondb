//! Effects: what a service does outside its own tables, such as calling
//! another service or sending a request to the world outside.
//!
//! Every replica re-runs each op's handler, but an effect happens once: on the
//! op's first run, on the device that made it. Its output, success or
//! failure, is recorded on the op's log row in the order the handler asked for
//! it, whatever order the outputs came back in, and travels with the op;
//! every later run, a replay on another device or after a rewind here, gets
//! the recorded outputs in order instead, even when the handler now asks for
//! something different. A replay asking for more effects than the first run
//! made gets an unreachable failure, the same on every replica. The core
//! records and hands back outputs without interpreting them: whether one is a
//! failure for the business is the service's decision.
//!
//! A service may declare an effect `replicate = "always"` in its service.toml;
//! such an effect is made again on every run on every replica, and never
//! recorded.
//!
//! Effects are what a call times: each must answer within the timeout its
//! service's service.toml names for it, or the core's default for it
//! (`services::Timeouts`), or it answers with a 504, recorded like any other
//! output. A `call` hands its timeout to the call it posts, which lets go of
//! it when it passes (`calls::deadline`); every other effect is `timed`.
//!
//! `KNOWN` is the effects this device carries out, by name, and who may ask
//! for each: `call` and `fetch` any service; `create` (a channel or a
//! service's store) and `sign` (what a service records only on `[@carbon]`'s
//! word) only `[@carbon]`, whose ops replay on every replica like any other,
//! these effects with them; and the effects by which devices join identities
//! and identities channels (`crate::nodes::pairing`), and `[list]` publishes,
//! only the builtin services and `[@carbon]`, never an app's. Any other effect
//! has no handler here, and fails as unreachable.
//!
//! A package makes only the effects its service.toml declares; any other is
//! refused with a 403, the same on every replica, since the manifest is part
//! of the package's version. The core's own host code makes any.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::calls::watch::WatchId;
use crate::carbon::Carbon;
use crate::error::{Result, ServiceError, forbidden, timed_out};
use crate::calls::service_call::ServiceCall;
use crate::services::DEFAULT_TIMEOUT;
use crate::Reply;

// An effect made on an op's first run: its name, its input and its output.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
  pub name: String,
  pub input: Value,
  pub output: Result<Value>,
}

// As it is kept: `{name, input, output}`, or `{name, input, error}` for a failure.
impl Serialize for Made {
  fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
    let kept = match &self.output {
      Ok(output) => json!({"name": self.name, "input": self.input, "output": output}),
      Err(error) => json!({"name": self.name, "input": self.input, "error": error}),
    };
    kept.serialize(serializer)
  }
}

impl<'de> Deserialize<'de> for Made {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Made, D::Error> {
    #[derive(Deserialize)]
    struct Kept {
      name: String,
      input: Value,
      output: Option<Value>,
      error: Option<ServiceError>,
    }
    let kept = Kept::deserialize(deserializer)?;
    let output = match kept.error {
      Some(error) => Err(error),
      None => Ok(kept.output.unwrap_or(Value::Null)),
    };
    Ok(Made { name: kept.name, input: kept.input, output })
  }
}

// The effects of one op's run: on a first run, those asked for so far, each
// in the slot it took when asked, holding its output once it came back; on a
// replay, the recorded ones still to hand back. Either way, the watches that
// the commits its `call` effects made owe a run, which the op's own answer
// waits for as well.
#[derive(Debug, Default)]
pub(crate) struct EffectLog {
  replaying: Option<VecDeque<Made>>,
  made: Vec<Made>,
  owed: Vec<WatchId>,
}

// What an effect asked for gets on this run.
pub(crate) enum Turn {
  // Make it, keeping its output in this slot: this is the op's first run.
  Make(usize),
  // The output its first run recorded.
  Recorded(Result<Value>),
}

impl EffectLog {
  // The log of a run: a replay of the recorded effects, or a first run when none are recorded.
  pub(crate) fn of(recorded: Option<Vec<Made>>) -> EffectLog {
    EffectLog { replaying: recorded.map(VecDeque::from), made: vec![], owed: vec![] }
  }

  // Whether this run records what it makes, being the op's first.
  pub(crate) fn first_run(&self) -> bool {
    self.replaying.is_none()
  }

  // What the next recorded effect gets: on a first run, the next slot, which
  // holds that the effect never came back until its output does; on a
  // replay, its recorded output, or an unreachable failure past the end of
  // the recording.
  pub(crate) fn next(&mut self, name: &str, input: &Value) -> Turn {
    match &mut self.replaying {
      None => {
        self.made.push(Made { name: name.to_string(), input: input.clone(), output: Err(unfinished(name)) });
        Turn::Make(self.made.len() - 1)
      }
      Some(recorded) => Turn::Recorded(recorded.pop_front().map_or_else(|| Err(beyond(name)), |made| made.output)),
    }
  }

  // What the effect asked for in this slot was made with, and its output, kept for its row.
  pub(crate) fn keep(&mut self, slot: usize, input: Value, output: Result<Value>) {
    self.made[slot] = Made { input, output, ..self.made[slot].clone() };
  }

  // What the first run made, in the order it was asked for, to write onto its row; none on a replay.
  pub(crate) fn made(&self) -> Option<&[Made]> {
    self.first_run().then_some(self.made.as_slice())
  }

  // A commit one of its `call` effects made owes these watches a run.
  pub(crate) fn owe(&mut self, watches: &[WatchId]) {
    self.owed.extend_from_slice(watches);
  }

  // The watches the commits its `call` effects made owe a run.
  pub(crate) fn owed(&self) -> &[WatchId] {
    &self.owed
  }
}

// What an effect still out when its op's row was written records: the op
// ended, failing or timing out, before its output came back.
fn unfinished(name: &str) -> ServiceError {
  ServiceError::new(503, "UNFINISHED", format!("The effect {name} had not answered when its op ended"))
}

// What a replay asking for an effect its first run never made gets.
fn beyond(name: &str) -> ServiceError {
  unreachable(&format!("The effect {name}, which this op's first run never made,"))
}

// An effect this device cannot carry out, the same wherever it is asked for.
pub fn unreachable(what: &str) -> ServiceError {
  ServiceError::new(503, "UNREACHABLE", format!("{what} cannot be reached from this device"))
}

// How an effect is carried out: given the service call that asks for it, its
// input, the time it has to answer, and where to answer.
pub type Handler = fn(Rc<ServiceCall>, Value, Duration, Reply);

// Who may ask for an effect.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Asker {
  Any,
  Carbon,
  Builtin,
}

impl Asker {
  // Whether a service call may ask: `[@carbon]` for its own and the
  // builtins' effects, a builtin package's service for the builtins'.
  fn admits(self, call: &ServiceCall) -> bool {
    let builtin = || call.space().service().is_some_and(|service| crate::services::BUILTINS.iter().any(|(name, _)| *name == service.name));
    match self {
      Asker::Any => true,
      Asker::Carbon => call.call.confined,
      Asker::Builtin => call.call.confined || builtin(),
    }
  }
}

// The effects this device carries out, by name, with who may ask for each.
const KNOWN: [(&str, Asker, Handler); 12] = [
  ("call", Asker::Any, crate::calls::dispatch::call_effect),
  ("fetch", Asker::Any, crate::ops::fetch::fetch_effect),
  ("create", Asker::Carbon, crate::services::carbon::create_effect),
  ("sign", Asker::Carbon, crate::services::carbon::sign_effect),
  ("publish", Asker::Builtin, crate::nodes::pairing::publish_effect),
  ("invite", Asker::Builtin, crate::nodes::pairing::invite_effect),
  ("uninvite", Asker::Builtin, crate::nodes::pairing::end_effect),
  ("welcome", Asker::Builtin, crate::nodes::pairing::welcome_effect),
  ("request", Asker::Builtin, crate::nodes::pairing::request_effect),
  ("unrequest", Asker::Builtin, crate::nodes::pairing::end_effect),
  ("accept", Asker::Builtin, crate::nodes::pairing::accept_effect),
  ("revoke", Asker::Builtin, crate::nodes::removals::revoke_effect),
];

// Carry out an effect within the time its service gives it, refuse it to a
// service that does not declare it or may not ask for it, or answer that it
// cannot be reached from here.
pub(crate) fn make(call: Rc<ServiceCall>, name: &str, input: Value, reply: Reply) {
  let service = call.space().service();
  match (service.as_ref().is_none_or(|service| service.effects.declares(name)), KNOWN.iter().find(|(known, _, _)| *known == name)) {
    (false, _) => reply(Err(forbidden(format!("A service makes only the effects its service.toml declares, and this one does not declare {name}")))),
    (true, Some((_, asker, _))) if !asker.admits(&call) => reply(Err(forbidden(format!("Only {} makes the effect {name}", match asker { Asker::Carbon => "[@carbon]", _ => "a builtin service" })))),
    (true, Some((_, _, handler))) => {
      let timeout = service.map_or(DEFAULT_TIMEOUT, |service| service.timeouts.of_effect(name));
      handler(call, input, timeout, reply)
    }
    (true, None) => reply(Err(unreachable(&format!("The effect {name}")))),
  }
}

// Where an effect answers, within `timeout`: its output, or a 504 once the
// time has passed, whichever comes first; what comes after is dropped.
pub(crate) fn timed(carbon: &Carbon, name: &str, timeout: Duration, reply: Reply) -> Reply {
  let once = Rc::new(RefCell::new(Some(reply)));
  let (late, effect) = (Rc::clone(&once), format!("The effect {name}"));
  let cancel = carbon.after(timeout, Box::new(move || {
    if let Some(reply) = late.borrow_mut().take() {
      reply(Err(timed_out(&effect, timeout)))
    }
  }));
  Box::new(move |output| {
    cancel();
    if let Some(reply) = once.borrow_mut().take() {
      reply(output)
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::error::conflict;

  fn made(name: &str, output: Result<Value>) -> Made {
    Made { name: name.into(), input: json!({"n": 1}), output }
  }

  #[test]
  fn an_effect_is_kept_with_its_output_or_its_failure() {
    let cases = [made("call", Ok(json!(["red"]))), made("call", Err(conflict("taken")))];
    for made in cases {
      let kept = serde_json::to_value(&made).unwrap();
      assert_eq!(kept.get("output").is_some(), made.output.is_ok());
      assert_eq!(serde_json::from_value::<Made>(kept).unwrap(), made);
    }
  }

  #[test]
  fn a_first_run_records_its_effects_in_the_order_it_asked_for_them() {
    let mut first = EffectLog::of(None);
    let slots: Vec<usize> = ["call", "fetch", "call"]
      .iter()
      .map(|name| match first.next(name, &json!({"n": 1})) {
        Turn::Make(slot) => slot,
        Turn::Recorded(_) => panic!("a first run makes its effects"),
      })
      .collect();
    first.keep(slots[1], json!({"n": 2}), Ok(json!("second")));
    first.keep(slots[0], json!({"n": 1}), Ok(json!("first")));
    let outputs: Vec<std::result::Result<Value, String>> = first.made().unwrap().iter().map(|made| made.output.clone().map_err(|error| error.code)).collect();
    assert_eq!(outputs, [Ok(json!("first")), Ok(json!("second")), Err("UNFINISHED".to_string())], "in asked order, whatever order they came back in");
  }

  #[test]
  fn a_replay_hands_back_the_recorded_outputs_in_order() {
    let mut replay = EffectLog::of(Some(vec![made("call", Ok(json!(1))), made("fetch", Err(conflict("no")))]));
    let outputs: Vec<std::result::Result<Value, u16>> = ["fetch", "call", "call"]
      .iter()
      .map(|name| match replay.next(name, &Value::Null) {
        Turn::Recorded(output) => output.map_err(|error| error.status),
        Turn::Make(_) => panic!("a replay makes nothing"),
      })
      .collect();
    assert_eq!(outputs, [Ok(json!(1)), Err(409), Err(503)], "by order, whatever the name, and unreachable past the end");
    assert_eq!(replay.made(), None, "a replay writes nothing onto the row");
  }
}
