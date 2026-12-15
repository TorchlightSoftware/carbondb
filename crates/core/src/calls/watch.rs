//! Watches: a GET that runs now and again after every commit that writes a
//! table it read, handing each answer to whoever watches, and the listeners of
//! a space's RunState. The core keeps both; a runtime only registers them and
//! hands each answer to the app.
//!
//! A GET reads its own store, and through `callsync` other services in its
//! channel, which may read others in turn: its read set holds each table it
//! read with the store it is in, as the service that read it reports it, so a
//! commit to any of them runs it again, and the GET's service never sees
//! another's tables. Each service names its own tables, so `note` in one
//! store is not `note` in another.
//!
//! A run's snapshot is taken when it starts, but its read set is known only
//! when it answers, so a commit landing in between cannot be judged on
//! arrival. While a run is in flight, the tables such commits wrote anywhere
//! in its channel, the furthest its `callsync` reads reach, are kept, and
//! judged against the fresh read set when the run answers. The rule, then: a
//! watch runs again exactly when a commit after its last run started wrote a
//! table that run read.
//!
//! Stopping or resuming a space changes what every GET answers, so every
//! watch on it runs again; and any change of a space's RunState runs again
//! every watch on its channel's `[@carbon]`, whose status reports it. A write
//! from the app is answered only once the
//! watches its commit owes a run have run, so after the call every watched
//! view already shows it: those that read a table it wrote, and those in
//! flight when it landed, which are judged when they answer. A GET commits
//! nothing, so it answers at once.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::Value;

use crate::carbon::Carbon;
use crate::calls::dispatch::{Reply, Settled};
use crate::error::Result;
use crate::channels::service::{RunState, ServiceStore};
use crate::{Actor, Call, Routing};

// Stops a watch or a RunState listener.
pub type WatchId = u32;

// Hands a watch each answer: its GET's value, or its error.
pub type Delivery = Rc<dyn Fn(Result<Value>)>;

// Called with a space's RunState each time it changes.
pub type RunStateListener = Rc<dyn Fn(&RunState)>;

// A call from the app waiting for the watches its commit owes a run.
type Waiting = Box<dyn FnOnce()>;

// The watches one call's commits owe a run, each once: its own commit and
// those of its `call` effects are in one channel, so they may owe the same.
pub(crate) fn owed_once(owed: &[&[WatchId]]) -> Vec<WatchId> {
  owed.concat().into_iter().collect::<BTreeSet<_>>().into_iter().collect()
}

// A table in a service's store: the store's id, and the table's name there.
pub type StoreTable = (String, String);

// When a watch must run again, as data: `read`, the read set of its last
// answer; `stale`, whether it must run again; and `in_flight`, the tables
// written since the running run's snapshot, or none when no run is in flight.
#[derive(Debug, Clone, PartialEq)]
struct Reads {
  read: BTreeSet<StoreTable>,
  stale: bool,
  in_flight: Option<BTreeSet<StoreTable>>,
}

impl Reads {
  // A new watch, which runs first.
  fn unseen() -> Reads {
    Reads { read: BTreeSet::new(), stale: true, in_flight: None }
  }

  // A run starts: it reads everything committed so far.
  fn started(&self) -> Reads {
    Reads { stale: false, in_flight: Some(BTreeSet::new()), ..self.clone() }
  }

  // A commit wrote these tables.
  fn committed(&self, tables: &[StoreTable]) -> Reads {
    match &self.in_flight {
      Some(in_flight) => Reads { in_flight: Some(in_flight.iter().chain(tables).cloned().collect()), ..self.clone() },
      None => Reads { stale: self.stale || meets(&self.read, tables.iter()), ..self.clone() },
    }
  }

  // The run in flight finished, with the tables it read; a failed GET reports
  // none, and the last read set stands.
  fn finished(&self, tables: Option<&[StoreTable]>) -> Reads {
    let read = tables.map_or_else(|| self.read.clone(), |tables| tables.iter().cloned().collect());
    let stale = self.stale || meets(&read, self.in_flight.iter().flatten());
    Reads { read, stale, in_flight: None }
  }

  // Something changed what every GET answers, such as the space stopping.
  fn outdated(&self) -> Reads {
    Reads { stale: true, ..self.clone() }
  }

  // Whether a run is still owed: it must run again, or the run in flight is
  // judged only when it answers.
  fn owed(&self) -> bool {
    self.stale || self.in_flight.is_some()
  }

  // Whether to start a run now: it must run again, and none is in flight.
  fn due(&self) -> bool {
    self.stale && self.in_flight.is_none()
  }
}

fn meets<'a>(read: &BTreeSet<StoreTable>, mut tables: impl Iterator<Item = &'a StoreTable>) -> bool {
  tables.any(|table| read.contains(table))
}

// One watch: who reads what in which space, of which channel, and where its runs stand.
struct Watch {
  space: String,
  channel: String,
  actor: Actor,
  call: Call,
  deliver: Delivery,
  reads: RefCell<Reads>,
  stopped: Cell<bool>,
}

impl Watch {
  // Whether it has run against every commit so far, or no longer runs.
  fn settled(&self) -> bool {
    self.stopped.get() || !self.reads.borrow().owed()
  }
}

// Every watch and RunState listener on this device, and the calls waiting for
// the watches their commits owe a run.
#[derive(Default)]
pub struct Watches {
  next: Cell<WatchId>,
  gets: RefCell<BTreeMap<WatchId, Rc<Watch>>>,
  run_states: RefCell<BTreeMap<WatchId, (String, RunStateListener)>>,
  waiting: RefCell<Vec<(Vec<WatchId>, Waiting)>>,
}

impl Watches {
  fn id(&self) -> WatchId {
    let id = self.next.get();
    self.next.set(id + 1);
    id
  }

  fn on(&self, space: &str) -> Vec<(WatchId, Rc<Watch>)> {
    self.matching(|watch| watch.space == space)
  }

  fn in_channel(&self, channel: &str) -> Vec<(WatchId, Rc<Watch>)> {
    self.matching(|watch| watch.channel == channel)
  }

  fn matching(&self, keep: impl Fn(&Watch) -> bool) -> Vec<(WatchId, Rc<Watch>)> {
    self.gets.borrow().iter().filter(|(_, watch)| keep(watch)).map(|(id, watch)| (*id, Rc::clone(watch))).collect()
  }

  fn listening(&self, space: &str) -> Vec<RunStateListener> {
    self.run_states.borrow().values().filter(|(on, _)| on == space).map(|(_, listener)| Rc::clone(listener)).collect()
  }

  // Whether each of these watches has run, or no longer runs.
  fn ran(&self, ids: &[WatchId]) -> bool {
    let gets = self.gets.borrow();
    ids.iter().all(|id| gets.get(id).is_none_or(|watch| watch.settled()))
  }

  // The calls whose watches have all run, no longer waiting.
  fn ready(&self) -> Vec<Waiting> {
    let waiting = self.waiting.take();
    let (ready, still): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(ids, _)| self.ran(ids));
    self.waiting.replace(still);
    ready.into_iter().map(|(_, answer)| answer).collect()
  }
}

impl Carbon {
  // Run a GET on a space now, by its service key and as the identity named, and
  // again after every commit that writes a table it read, handing each answer
  // to `deliver`. The id stops it.
  pub fn watch(self: &Rc<Self>, space: &str, identity: Option<&str>, key: &str, deliver: Delivery) -> Result<WatchId> {
    let call = Call::from_key(key)?;
    let store = self.service_space(space, &call)?;
    let watch = Rc::new(Watch {
      space: store.id.clone(),
      channel: store.channel.id.clone(),
      actor: self.actor(identity)?,
      call,
      deliver,
      reads: RefCell::new(Reads::unseen()),
      stopped: Cell::new(false),
    });
    let id = self.watches.id();
    self.watches.gets.borrow_mut().insert(id, Rc::clone(&watch));
    self.rerun(&watch);
    Ok(id)
  }

  // Hear every change of a space's RunState, whether or not it is open yet. The id stops it.
  pub fn watch_run_state(&self, space: &str, listener: RunStateListener) -> WatchId {
    let id = self.watches.id();
    self.watches.run_states.borrow_mut().insert(id, (space.to_string(), listener));
    id
  }

  // Stop a watch or a RunState listener.
  pub fn unwatch(&self, id: WatchId) {
    self.watches.run_states.borrow_mut().remove(&id);
    let watch = self.watches.gets.borrow_mut().remove(&id);
    if let Some(watch) = watch {
      watch.stopped.set(true);
      self.settle();
    }
  }

  // Answer once these watches have run.
  pub(crate) fn when_run(&self, watches: Vec<WatchId>, answer: Waiting) {
    if self.watches.ran(&watches) {
      return answer();
    }
    self.watches.waiting.borrow_mut().push((watches, answer));
  }

  // A commit to a space wrote these tables: each watch in its channel that
  // read one runs again, and when the space syncs, what it applied of this
  // device's is published, a channel whose members changed matches its
  // p2panda space to them, and the messages held are offered again
  // (`crate::nodes`). Returns the watches it owes a run.
  pub(crate) fn committed(self: &Rc<Self>, space: &str, tables: &[String]) -> Vec<WatchId> {
    let channel = self.opened(space).map(|store| {
      self.publish(&store.channel.id);
      if store.channel.id == space && tables.iter().any(|table| table == "member") {
        self.converge_members(space);
      }
      if store.channel.id == space && tables.iter().any(|table| table == "horizon") {
        self.horizons_changed(&store.channel);
      }
      store.channel.id.clone()
    });
    self.offer_all_held();
    let written: Vec<StoreTable> = tables.iter().map(|table| (space.to_string(), table.clone())).collect();
    let watches = channel.map(|channel| self.watches.in_channel(&channel)).unwrap_or_default();
    let owed = watches
      .iter()
      .filter_map(|(id, watch)| {
        watch.reads.replace_with(|reads| reads.committed(&written));
        watch.reads.borrow().owed().then_some(*id)
      })
      .collect();
    for (_, watch) in &watches {
      self.rerun(watch);
    }
    owed
  }

  // Move a space to a RunState and tell whoever listens. A change runs again
  // the watches on its channel's `[@carbon]`, whose status reports it; stopping
  // or resuming changes what every GET answers, so every watch on the space
  // runs again too. Returns the watches on the space it ran again.
  pub(crate) fn set_run_state(self: &Rc<Self>, space: &ServiceStore, state: RunState) -> Vec<WatchId> {
    let before = space.run_state();
    space.set_run_state(state.clone());
    for listener in self.watches.listening(&space.id) {
      listener(&state);
    }
    if before != state {
      self.rerun_all(&space.channel.carbon());
    }
    if is_stopped(&before) == is_stopped(&state) {
      return vec![];
    }
    self.rerun_all(&space.id)
  }

  // Run every watch on a space again, now that what all its GETs answer has
  // changed. Returns the watches it ran again.
  fn rerun_all(self: &Rc<Self>, space: &str) -> Vec<WatchId> {
    let watches = self.watches.on(space);
    for (_, watch) in &watches {
      watch.reads.replace_with(|reads| reads.outdated());
      self.rerun(watch);
    }
    watches.into_iter().map(|(id, _)| id).collect()
  }

  // Run a watch's GET when a commit since its last run started wrote what it read.
  fn rerun(self: &Rc<Self>, watch: &Rc<Watch>) {
    if watch.stopped.get() || !watch.reads.borrow().due() {
      return self.settle();
    }
    watch.reads.replace_with(|reads| reads.started());
    let (carbon, running) = (Rc::clone(self), Rc::clone(watch));
    let answered: Reply = Box::new(move |settled| carbon.answered(&running, settled));
    let (carbon, actor, call) = (Rc::clone(self), watch.actor.clone(), watch.call.clone());
    self.with_store(&watch.space, Box::new(move |space| match space {
      Ok(space) => carbon.submit(&space, actor, call, Value::Null, answered),
      Err(error) => answered(Err(error)),
    }));
  }

  // A watch's GET answered: hand over the answer, then run again if a commit
  // since it started wrote what it read.
  fn answered(self: &Rc<Self>, watch: &Rc<Watch>, settled: Result<Settled>) {
    if watch.stopped.get() {
      return self.settle();
    }
    let read = settled.as_ref().ok().map(|settled| read_set(&watch.space, settled));
    watch.reads.replace_with(|reads| reads.finished(read.as_deref()));
    (watch.deliver)(settled.map(|settled| settled.value));
    self.rerun(watch);
  }

  // Answer the calls whose watches have all run.
  fn settle(&self) {
    for answer in self.watches.ready() {
      answer();
    }
  }
}

// What a GET on a space read: the tables of its own store, and those it read
// in others through `callsync`.
fn read_set(space: &str, settled: &Settled) -> Vec<StoreTable> {
  let own = settled.tables.iter().map(|table| (space.to_string(), table.clone()));
  own.chain(settled.callsync_reads.iter().cloned()).collect()
}

fn is_stopped(state: &RunState) -> bool {
  matches!(state, RunState::Stopped { .. })
}

#[cfg(test)]
mod tests {
  use super::*;

  // Tables as `store/table`: `[notes]`'s, and `[jots]`'s, whose `note` is another table.
  const WRITES: [&[&str]; 4] = [&["notes/note"], &["notes/tag"], &["notes/note", "notes/tag"], &["jots/note"]];
  const READ_SETS: [&[&str]; 5] = [&[], &["notes/note"], &["notes/tag"], &["notes/note", "notes/tag"], &["notes/tag", "jots/note"]];

  #[derive(Clone, Copy, Debug, PartialEq)]
  enum Slot {
    Before,
    During,
    After,
  }

  type Commit = (&'static [&'static str], Slot);

  fn tables(names: &[&str]) -> Vec<StoreTable> {
    names.iter().map(|name| name.split_once('/').map(|(store, table)| (store.to_string(), table.to_string())).unwrap()).collect()
  }

  // Every list of up to `n` commits, each with the tables it wrote and when it landed.
  fn commit_lists(n: usize) -> Vec<Vec<Commit>> {
    if n == 0 {
      return vec![vec![]];
    }
    let shorter = commit_lists(n - 1);
    let longer: Vec<Vec<Commit>> = shorter
      .iter()
      .filter(|list| list.len() == n - 1)
      .flat_map(|list| WRITES.iter().flat_map(move |written| [Slot::Before, Slot::During, Slot::After].map(|slot| [list.clone(), vec![(*written, slot)]].concat())))
      .collect();
    [shorter, longer].concat()
  }

  // The watch after its previous answer, one run, and the commits around it.
  fn replay(previous: &[&str], fresh: &[&str], commits: &[Commit]) -> Reads {
    let at = |slot: Slot| commits.iter().filter(move |(_, landed)| *landed == slot).map(|(written, _)| tables(written));
    let mut reads = Reads::unseen().started().finished(Some(&tables(previous)));
    for written in at(Slot::Before) {
      reads = reads.committed(&written);
    }
    reads = reads.started();
    for written in at(Slot::During) {
      reads = reads.committed(&written);
    }
    reads = reads.finished(Some(&tables(fresh)));
    for written in at(Slot::After) {
      reads = reads.committed(&written);
    }
    reads
  }

  // The rule itself: run again exactly when a commit after the run started wrote a table the run read.
  fn model(fresh: &[&str], commits: &[Commit]) -> bool {
    commits.iter().any(|(written, slot)| *slot != Slot::Before && written.iter().any(|table| fresh.contains(table)))
  }

  #[test]
  fn runs_again_exactly_when_a_commit_after_its_run_started_wrote_a_table_that_run_read() {
    let mut cases = 0;
    for previous in READ_SETS {
      for fresh in READ_SETS {
        for commits in commit_lists(3) {
          assert_eq!(replay(previous, fresh, &commits).stale, model(fresh, &commits), "{previous:?} {fresh:?} {commits:?}");
          cases += 1;
        }
      }
    }
    assert_eq!(cases, 25 * (1 + 12 + 144 + 1728));
  }

  // What each watch on the personal channel has been handed, by its GET.
  #[test]
  fn hands_over_its_get_now_and_after_each_commit_that_wrote_what_it_read_until_stopped() {
    use crate::testing::{alice, carbon, now};
    use serde_json::json;

    let (_directory, carbon) = carbon();
    let identity = alice(&carbon);
    let watching = |key: &str| {
      let handed = Rc::new(RefCell::new(vec![]));
      let into = Rc::clone(&handed);
      let id = carbon.watch(&identity.personal, Some(&identity.id), key, Rc::new(move |answer: Result<Value>| into.borrow_mut().push(answer.unwrap()))).unwrap();
      (id, handed)
    };
    let post = |text: &str| now(|answer| carbon.call(Some(&identity.personal), Some(&identity.id), "POST [notes]/run", json!({"do": [{"insert": text}]}), answer)).unwrap();
    let (texts, notes) = watching("GET [notes]/texts");
    let (_refs, refs) = watching("GET [channel]/refs");
    post("a");
    carbon.unwatch(texts);
    post("b");
    assert_eq!(*notes.borrow(), [json!([]), json!(["a"])]);
    assert_eq!(refs.borrow().len(), 1);
  }

  #[test]
  fn a_write_waits_for_the_watches_its_commit_owes_a_run_and_a_get_for_none() {
    use crate::testing::{actor, alice, call_now, hung, later, personal_notes, timed};
    use serde_json::json;

    let (_directory, carbon, timers) = timed();
    let identity = alice(&carbon);
    let personal = personal_notes(&carbon, &identity);
    let (space, acting) = (Some(identity.personal.as_str()), Some(identity.id.as_str()));
    let answers = Rc::new(RefCell::new(vec![]));
    let watching = |key: &str| {
      let into = Rc::clone(&answers);
      carbon.watch(&identity.personal, acting, key, Rc::new(move |answer: Result<Value>| into.borrow_mut().push(answer.map_err(|error| error.status)))).unwrap()
    };
    let insert = |text: &str| json!({"do": [{"insert": text}]});
    let (texts, refs) = (watching("GET [notes]/texts"), watching("GET [channel]/refs"));
    let post = |text: &str| call_now(&carbon, &personal, &actor(&identity), "POST [notes]/run", insert(text)).unwrap();
    assert_eq!(post("a").watches, [texts, refs], "a first run still in flight anywhere in the channel may read what it wrote through `callsync`");
    assert_eq!(post("c").watches, [texts], "once each has answered, only the watch that read what it wrote");
    assert_eq!(call_now(&carbon, &personal, &actor(&identity), "GET [notes]/texts", Value::Null).unwrap().watches, Vec::<WatchId>::new());

    hung();
    watching("GET [notes]/hang");
    let write = later(|answer| carbon.call(space, acting, "POST [notes]/run", insert("b"), answer));
    let read = later(|answer| carbon.call(space, acting, "GET [notes]/texts", Value::Null, answer));
    assert!(write.borrow().is_none(), "a write waits for a watch in flight, judged only when it answers");
    assert_eq!(read.borrow_mut().take().unwrap().unwrap(), json!(["a", "b", "c"]), "a GET answers at once");
    assert!(timers.delays().is_empty(), "a watch's GET has no deadline: its quota bounds a component's");
    let [watched] = hung().try_into().ok().unwrap();
    watched.settle(Ok(json!("late"))).unwrap();
    assert_eq!(answers.borrow().last(), Some(&Ok(json!("late"))), "the watch answers when its GET does");
    assert!(write.borrow_mut().take().unwrap().is_ok(), "which frees the write");
  }

  // `[@carbon]` writes a channel's ref through its `POST [channel]/ref` call
  // effect, a commit in another store; its answer waits for what that owes.
  #[test]
  fn a_write_waits_for_the_watches_its_call_effects_commits_owe_a_run() {
    use crate::testing::{actor, alice, call_now, carbon};
    use serde_json::json;

    let (_directory, carbon) = carbon();
    let identity = alice(&carbon);
    let refs = carbon.watch(&identity.personal, Some(&identity.id), "GET [channel]/refs", Rc::new(|_: Result<Value>| {})).unwrap();
    let create = Call::from_key("POST [@carbon]/channel").unwrap();
    let here = carbon.service_space(&identity.personal, &create).unwrap();
    let settled = call_now(&carbon, &here, &actor(&identity), "POST [@carbon]/channel", json!({"name": "Lobby"})).unwrap();
    assert_eq!(settled.watches, [refs]);
  }

  #[test]
  fn runs_first_keeps_its_read_set_when_a_run_fails_and_runs_again_once_outdated() {
    assert!(Reads::unseen().stale);
    let read = Reads::unseen().started().finished(Some(&tables(&["notes/note"])));
    let failed = read.started().committed(&tables(&["notes/note"])).finished(None);
    assert_eq!((failed.read, failed.stale), (tables(&["notes/note"]).into_iter().collect(), true));
    assert!(Reads::unseen().started().finished(Some(&[])).outdated().stale);
  }
}
