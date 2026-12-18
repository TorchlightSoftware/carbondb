//! One path for every call, whoever makes it and whichever service answers it.
//!
//! A call submitted to a service's store either reads or writes. A GET reads
//! on its own snapshot of committed state: at once, or, while its store
//! initializes, once it is ready (`crate::channels::lifecycle`). Anything else
//! is an op: stamped as it arrives, written to its channel's log, pointed to
//! by the store's OpWriter, and applied in one transaction, which commits its
//! result with its writes. An op that does not apply rolls back and keeps only
//! its result. Either way the call is routed by service name to the service's
//! entry point, which settles it. What became of each op is also its outcome
//! in the channel's log, applied, an error or denied, recorded with its
//! effects before its store keeps its result, and why one did not apply goes
//! to the channel's `[@error]` (`crate::services::error`) at the same point.
//!
//! A call does as much work as its service's quota allows, counted the same
//! on every device (`services::quota`); no clock decides what becomes of an
//! op. Only side effects are timed: a call another service posts, as its
//! `call` effect, must settle within that effect's timeout. One deadline, armed
//! when the call is taken (`crate::calls::deadline`), covers it wherever it
//! waits and every call it makes inside it; when it passes, the core answers
//! the caller with a timeout, rolling the op back like any other failure or
//! refusing one still waiting in the log, and drops whatever its handler
//! answers later. The op, an error on its first run, is never published.
//!
//! Which op applies next is read from the store's pointers: the first of the
//! pending ops, the pointers minus results, in the shared order. They apply
//! one at a time, and only once the store is ready. An op that sorts before
//! ops already applied is late: it is tried in place, and when that run
//! would not match applying it at its place the store rewinds (`rewind`). An
//! op's first run makes its effects and records them on its row; every later
//! run, here after a rewind or on another device, replays them
//! (`ops::effects`). The first run of an op that did not apply deletes what
//! its effects created.
//!
//! An op made by another op's `callsync` write is bound to it, its cause: it
//! fails once its cause has failed, and when what became of an op
//! changes, the ops its calls made are taken up again, undone where they
//! applied (`reconsider`), so a cause's calls follow it on every replica.
//!
//! An op that read another service through `callsync` is that service's
//! reader (`ops::reads`): when an op placed before it is applied or undone
//! there, changing a row it read, it is taken up again the same way in its own
//! store, and reads again as of its place.
//!
//! A system failure stops the space: the file or disk failed, not the op. It
//! neither logs nor applies another op, and every call to it fails with a 503,
//! until the problem is fixed by hand and the space is resumed. So does a
//! space that cannot become ready (`crate::channels::lifecycle`). Writing an op
//! to the log or its result is never refused as the op's own failure. A space
//! whose op reads a stopped space through `callsync` stops too, its op still
//! pending, and resumes with it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use crate::carbon::Carbon;
use crate::calls::deadline::Deadline;
use crate::error::{Result, ServiceError, conflict, not_found, stopped};
use crate::ops::effects::{EffectLog, Made};
use crate::ops::op::actor;
use crate::ops::oplog::{LogRow, Outcome};
use crate::ops::results::OpResult;
use crate::sql::authorizer::Read;
use crate::ops::access;
use crate::ops::rewind::{self, Recorded, Sets};
use crate::calls::service_call::{CallRecord, Conn, Run, ServiceCall, Settle};
use crate::services::quota::Account;
use crate::services::{self, SERVICE_MISSING, Service};
use crate::services::error::{By, Noted};
use crate::channels::service::{CaughtUp, RunState, ServiceStore, Undoing};
use crate::store::{Store, tables_read};
use crate::store::changeset::tables;
use crate::calls::watch::{StoreTable, WatchId, owed_once};
use crate::ops::pointers::Pointer;
use crate::ops::reads::{self, ReadRecord, Reading};
use crate::store::changeset::Row;
use crate::ops::{oplog, pointers, results};
use crate::channels::{cause_failed, pointer_to};
use crate::{Actor, Call, Routing, HandlerContext, Op};

// What a call settled with; the tables it read or wrote in its own store,
// and those a GET read in other services through `callsync`, for watch; and
// the watches its commit owes a run, which a call from the app waits for. A
// GET commits nothing, so it owes none.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Settled {
  pub value: Value,
  pub tables: Vec<String>,
  pub callsync_reads: Vec<StoreTable>,
  pub watches: Vec<WatchId>,
}

// How a submitted call answers whoever submitted it.
pub type Reply = Box<dyn FnOnce(Result<Settled>)>;

// A call the core has taken: who makes it, what it asks, the op whose call
// made it, if one did, the deadline it must settle by when another service's
// `call` effect posted it, and where it answers.
pub(crate) struct Taken {
  pub(crate) actor: Actor,
  pub(crate) call: Call,
  pub(crate) input: Value,
  pub(crate) cause: Option<String>,
  pub(crate) deadline: Option<Rc<Deadline>>,
  pub(crate) reply: Reply,
}

impl Carbon {
  // Take a call on a space: a GET reads once the space is ready, anything
  // else is an op that waits its turn.
  pub fn submit(self: &Rc<Self>, space: &Rc<ServiceStore>, actor: Actor, call: Call, input: Value, reply: Reply) {
    self.take(space, Taken { actor, call, input, cause: None, deadline: None, reply })
  }

  // Take a call another service's `call` effect makes, under the effect's
  // timeout: a deadline that begins once the space is ready, which answering
  // it cancels.
  #[allow(clippy::too_many_arguments)]
  pub(crate) fn post(self: &Rc<Self>, space: &Rc<ServiceStore>, actor: Actor, call: Call, input: Value, cause: Option<String>, timeout: Duration, reply: Reply) {
    let deadline = Deadline::new(call.key(), timeout);
    let answering = Rc::clone(&deadline);
    let reply: Reply = Box::new(move |settled| {
      answering.answered();
      reply(settled)
    });
    self.take(space, Taken { actor, call, input, cause, deadline: Some(deadline), reply })
  }

  // A call taken: refused by a stopped space; a GET held while its space
  // initializes and read once it is ready; an op queued in the log. Its
  // deadline, if it has one, begins now, unless its space is still starting.
  pub(crate) fn take(self: &Rc<Self>, space: &Rc<ServiceStore>, taken: Taken) {
    if let Err(error) = accepting(space) {
      return (taken.reply)(Err(error));
    }
    if let Some(deadline) = taken.deadline.as_ref().filter(|_| !matches!(space.run_state(), RunState::Initializing { .. })) {
      deadline.begin(self);
    }
    match (taken.call.writes(), space.run_state()) {
      (true, _) => self.queue(space, taken),
      (false, RunState::Initializing { .. }) => self.hold(space, taken),
      (false, _) => self.read(space, taken),
    }
  }

  // Log an op to wait its turn; should its caller's deadline pass first, the
  // caller is answered and the op refused when its turn comes.
  fn queue(self: &Rc<Self>, space: &Rc<ServiceStore>, taken: Taken) {
    let Taken { actor, call, input, cause, deadline, reply } = taken;
    let op = self.stamp(&actor, &call, &input, &space.runs.package);
    if let Some(deadline) = &deadline {
      let (here, hash) = (Rc::clone(space), op.hash.clone());
      deadline.waiting(Box::new(move |error| here.give_up(&hash, error)));
    }
    space.wait_for(&op.hash, reply, deadline);
    self.log_made(space, LogRow::caused(op, cause));
  }

  // Log an op made here, on disk before its call is answered: no other
  // device holds it yet, so nothing could bring it back. When its store
  // cannot point to it, the op was never taken, so its row leaves the
  // channel's log again, and the store stops.
  fn log_made(self: &Rc<Self>, space: &Rc<ServiceStore>, row: LogRow) {
    let logged = space.channel.log().on_disk(|log| oplog::append(log, &row));
    match logged.and_then(|logged| point_logged(space, &row, logged)) {
      Ok(()) => self.drain(space),
      Err(failure) => {
        let failure = oplog::remove(space.channel.log(), &row.op.hash).map_or_else(|other| other, |_| failure);
        self.stop(space, failure)
      }
    }
  }

  // Log a row another device sent, then apply what is pending, now or with
  // the channel's frame (`crate::nodes::frames`). A store that cannot point
  // to it stops, and takes it up when resumed.
  pub(crate) fn log(self: &Rc<Self>, space: &Rc<ServiceStore>, row: LogRow) {
    if let Err(error) = point(space, &row) {
      return self.stop(space, error);
    }
    let access_changed = row.effects.as_deref().is_some_and(access::carried);
    if access_changed {
      space.channel.access_changed();
    }
    self.run_received(space, access_changed)
  }

  // Apply a space's pending ops in turn, until one is still applying, none is
  // pending, or the space is not ready.
  pub(crate) fn drain(self: &Rc<Self>, space: &Rc<ServiceStore>) {
    if space.draining.replace(true) {
      return;
    }
    while space.run_state() == RunState::Idle {
      if let Err(failure) = self.between_turns(space) {
        self.stop(space, failure);
        break;
      }
      match next_row(space) {
        Ok(Some(row)) => self.apply(space, row),
        Ok(None) => break,
        Err(failure) => self.stop(space, failure),
      }
    }
    space.draining.set(false);
    self.wake_readers(space);
  }

  // Go on with a `callsync` read of a store once it has applied every op it
  // holds before the reader's place, now or after a later turn; one with no
  // place goes on at once. A store that is stopped, or stops while the read
  // waits, stops the reader's store too (`read_stopped`).
  pub(crate) fn when_caught_up(self: &Rc<Self>, space: &Rc<ServiceStore>, reading: Option<Reading>, then: CaughtUp) {
    let Some(reading) = reading else { return then(Ok(())) };
    if let RunState::Stopped { error } = space.run_state() {
      return self.read_stopped(space, &reading, &error, then);
    }
    match caught_up(space, &reading.place) {
      Ok(true) => then(Ok(())),
      Ok(false) => space.wait_to_read(reading, then),
      Err(failure) => then(Err(failure)),
    }
  }

  // A `callsync` read of a stopped store: the reader's store meets it as a
  // system failure of its own, so it stops once its op ends, the op still
  // pending, and resumes when the store it read does (`resume`).
  fn read_stopped(self: &Rc<Self>, space: &ServiceStore, reading: &Reading, error: &ServiceError, then: CaughtUp) {
    let failure = stopped(&space.called(), error).with_details(json!({"failure": error, "stopped": space.id}));
    if let Some(reader) = self.opened(&reading.store) {
      reader.store().fail(failure.clone());
    }
    then(Err(failure))
  }

  // Go on with the reads waiting on a store that has now caught up with their places.
  fn wake_readers(self: &Rc<Self>, space: &Rc<ServiceStore>) {
    for (reading, then) in space.waiting_to_read() {
      self.when_caught_up(space, Some(reading), then);
    }
  }

  // Apply one op, with the version of its service it was made for: a first
  // run, or a replay of the effects its row carries. The core fails an op its
  // caller gave up on with what the caller got, and one whose cause failed
  // with that, and denies one its channel's access denies (`crate::ops::access`).
  fn apply(self: &Rc<Self>, space: &Rc<ServiceStore>, row: LogRow) {
    if let Some(expired) = space.expired(&row.op.hash) {
      return self.refuse(space, &row.op, Failure::error(expired));
    }
    match self.refused_before_run(space, &row) {
      Ok(Some(refused)) => return self.refuse(space, &row.op, refused),
      Ok(None) => {}
      Err(failure) => return self.stop(space, failure),
    }
    let call = match Call::from_key(&row.op.key) {
      Ok(call) => call,
      Err(error) => return self.refuse(space, &row.op, Failure::error(error)),
    };
    match self.same_version(space, &call, &row.op) {
      Ok(()) => {
        let deadline = space.deadline_of(&row.op.hash);
        if let Some(service_call) = self.begin(space, row.op, call, row.effects) {
          self.start(service_call, deadline);
        }
      }
      Err(error) => self.refuse(space, &row.op, Failure::error(error)),
    }
  }

  // Open an op's transaction, and the service call it runs as, which settles
  // it. The ops after it in the shared order are read first: when there are
  // any, the op is late, and is tried in place.
  fn begin(self: &Rc<Self>, space: &Rc<ServiceStore>, op: Op, call: Call, recorded: Option<Vec<Made>>) -> Option<Rc<ServiceCall>> {
    let later = match rewind::after(space.store(), &op) {
      Ok(later) => later,
      Err(failure) => {
        self.stop(space, failure);
        return None;
      }
    };
    if let Err(failure) = space.store().begin_write() {
      self.stop(space, failure);
      return None;
    }
    self.set_run_state(space, RunState::Applying { op: op.hash.clone() });
    space.ran();
    let live = Rc::new(Cell::new(true));
    let effects = Rc::new(RefCell::new(EffectLog::of(recorded)));
    let read_records: Rc<RefCell<Vec<ReadRecord>>> = Rc::default();
    let (carbon, here, ended, applied, kept, read) = (Rc::clone(self), Rc::clone(space), Rc::clone(&live), op.clone(), Rc::clone(&effects), Rc::clone(&read_records));
    let settle: Settle = Box::new(move |result, calls, by| {
      ended.set(false);
      carbon.finish(&here, &applied, &later, (result, by), (calls, read.take()), kept.take());
      carbon.drain(&here);
    });
    let reading = Reading { place: place_of(&op), store: space.id.clone() };
    let account = account_for(space, &call);
    let run = Run { carbon: Rc::clone(self), effects, live, account, reading: Some(reading), callsync_reads: Rc::default(), read_records };
    Some(ServiceCall::new(space, actor(&op), call, op.input.clone(), Conn::Writer(op), run, settle))
  }

  // An op settled, with what its run's effects did, and who settled it. A
  // late op whose run would not match applying it at its place rolls back and
  // rewinds the store; any other ends its transaction with its result and
  // answers whoever waits on it, once the watches its commit owes a run have
  // run, those of `[@error]`, and those its `call` effects' commits owe.
  fn finish(self: &Rc<Self>, space: &Rc<ServiceStore>, op: &Op, later: &[Recorded], (result, by): (Result<Value>, By), (calls, read): (Vec<CallRecord>, Vec<ReadRecord>), effects: EffectLog) {
    let ran = Ran::of(space.store(), result.is_ok(), calls, read);
    let ran = match ran {
      Ok(ran) => ran,
      Err(failure) => return self.stop(space, failure),
    };
    if !rewind::fits_in_place(&ran.sets, later) {
      return self.rewind(space, op, effects.made().map(<[Made]>::to_vec), later);
    }
    if !later.is_empty() {
      space.fit_in_place();
    }
    let ended = self.end(space, op, &ran, result.map_err(|error| Failure { outcome: Outcome::Error, by, error, noted: true }), effects.made());
    match ended.and_then(|(settled, kept)| self.unmake_refused(&settled, effects.made()).map(|_| (settled, kept))) {
      Ok((settled, kept)) => {
        self.set_run_state(space, RunState::Idle);
        let noted = self.noted(kept.noted);
        self.outcome_changed(space, &op.hash, kept.before, if settled.is_ok() { Outcome::Applied } else { Outcome::Error });
        if let Err(failure) = self.reread(space, &[(place_of(op), ran.sets.write_set.iter().cloned().collect())]) {
          return self.stop(space, failure);
        }
        let settled = settled.map(|settled| Settled { watches: owed_once(&[self.committed(&space.id, &settled.tables).as_slice(), &noted, effects.owed()]), ..settled });
        space.answer(&op.hash, settled);
      }
      Err(failure) => self.stop(space, failure),
    }
  }

  // Keep what became of an op where it outlives its store's transaction,
  // before the store keeps its result, which settles its outcome: the
  // effects its first run made on its row in the channel's log, and in
  // `[@error]` why it did not apply, or that it now did. A crash before its
  // result is kept leaves the op pending, to run again replaying its effects.
  fn keep_outside(self: &Rc<Self>, space: &ServiceStore, hash: &str, made: Option<&[Made]>, failure: Option<&Failure>) -> Result<Option<Noted>> {
    made.iter().try_for_each(|made| record_effects(space.channel.log(), hash, made))?;
    match failure {
      Some(failure) if !failure.noted => Ok(None),
      _ => self.note_outcome(&space.channel, hash, failure.map(|failure| (failure.by, &failure.error))),
    }
  }

  // The first run of an op that did not apply leaves nothing behind: what it created is deleted.
  fn unmake_refused(self: &Rc<Self>, settled: &Result<Settled>, made: Option<&[Made]>) -> Result<()> {
    match (settled, made) {
      (Err(_), Some(made)) => self.unmake(made),
      _ => Ok(()),
    }
  }

  // What became of an op changed: a revocation or a welcome it carries counts
  // or stops counting (`crate::calls::access`), and the ops its calls made
  // follow it, each taken up again in its store (`reconsider`). Calls apply
  // while their cause is still running, as though it applied, so an op
  // settling applied for the first time changes nothing for them.
  fn outcome_changed(self: &Rc<Self>, space: &ServiceStore, hash: &str, before: Option<Outcome>, now: Outcome) {
    if before != Some(now) {
      self.when_access_settled(space, hash);
      self.when_horizon_settled(space, hash);
    }
    if before.is_none_or(Outcome::applied) == now.applied() {
      return;
    }
    let calls = match oplog::calls(space.channel.log(), hash) {
      Ok(calls) => calls,
      Err(failure) => return eprintln!("[carbondb] the calls of {hash} are not taken up again: {}", failure.message),
    };
    for (call, service) in calls {
      if let Ok(store) = self.named_store(&Rc::clone(&space.channel), &service) {
        store.reconsider(&call);
        self.drain(&store);
      }
    }
  }

  // Take up an op again whose cause's outcome changed: when it has run here,
  // undo it and every later op that touched this store's tables, newest
  // first, forgetting their results, so they are pending again and re-run in
  // order, each keeping its last outcome until its run settles; at its turn
  // it is refused if its cause has failed.
  fn reconsider_now(self: &Rc<Self>, space: &ServiceStore, hash: &str) -> Result<()> {
    let Some(pointer) = pointers::get(space.store(), hash)? else { return Ok(()) };
    let run = rewind::from(space.store(), &pointer)?;
    if run.first().is_none_or(|first| first.hash != hash) {
      return Ok(());
    }
    let undone = rewind::undo_from(&run);
    let hashes: Vec<String> = undone.iter().map(|op| op.hash.clone()).collect();
    let changed = changed_by(space.store(), &undone)?;
    let (_, changeset) = space.store().write(|store| {
      undone.iter().try_for_each(|op| store.undo(&op.changeset))?;
      results::forget(store, &hashes)
    })?;
    space.undid(Undoing::TakenUp, undone.len());
    self.committed(&space.id, &tables(&changeset)?);
    self.reread(space, &changed)
  }

  // Take up again, in their own stores, the readers placed after ops here
  // that read rows those ops changed: they read them as they no longer stand.
  // Each store of the channel open here is asked for its readers; one not
  // open finds its own as it opens, by the hashes of the rows they read
  // (`crate::calls::recovery`). A reader's records go as it is undone.
  pub(crate) fn reread(self: &Rc<Self>, space: &ServiceStore, changed: &[(Pointer, Vec<Row>)]) -> Result<()> {
    let stores = self.open_stores().into_iter().filter(|store| store.channel.id == space.channel.id);
    for store in stores {
      let found = changed.iter().map(|(place, rows)| reads::readers_of(store.store(), &space.id, rows, place)).collect::<Result<Vec<Vec<Pointer>>>>()?;
      let readers = found.concat();
      readers.iter().for_each(|reader| store.reconsider(&reader.hash));
      if !readers.is_empty() {
        self.drain(&store);
      }
    }
    Ok(())
  }

  // Roll back a late op's run, then undo the later ops that touched the
  // space's tables, and forget their results, in one transaction: they are
  // pending again, so the late op applies next at its place, and they re-run
  // after it. Their outcomes are forgotten too, since they will see what the
  // late op changed, and so the channel's access is read again: a removal
  // that is undecided counts. Effects its first run made are kept on its row,
  // so its run at its place replays them rather than making them again.
  fn rewind(self: &Rc<Self>, space: &Rc<ServiceStore>, op: &Op, made: Option<Vec<Made>>, later: &[Recorded]) {
    if let Err(failure) = space.store().end_write(false) {
      return self.stop(space, failure);
    }
    self.set_run_state(space, RunState::Idle);
    let undone = rewind::undo_set(later);
    let hashes: Vec<String> = undone.iter().map(|op| op.hash.clone()).collect();
    let changed = match changed_by(space.store(), &undone) {
      Ok(changed) => changed,
      Err(failure) => return self.stop(space, failure),
    };
    let undo = made.iter().try_for_each(|made| record_effects(space.channel.log(), &op.hash, made)).and_then(|_| {
      space.store().write(|store| {
        undone.iter().try_for_each(|op| store.undo(&op.changeset))?;
        results::forget(store, &hashes)?;
        results::forget_outcomes(store, &hashes)
      })
    });
    space.channel.access_changed();
    match undo.and_then(|(_, changeset)| tables(&changeset)) {
      Ok(tables) => {
        space.undid(Undoing::Rewind, undone.len());
        self.committed(&space.id, &tables);
        if let Err(failure) = self.reread(space, &changed) {
          self.stop(space, failure);
        }
      }
      Err(failure) => self.stop(space, failure),
    }
  }

  // Refuse an op before it applies, keeping its result and its outcome.
  fn refuse(self: &Rc<Self>, space: &ServiceStore, op: &Op, failure: Failure) {
    let unapplied = OpResult::failed(failure.outcome, &failure.error.code, json!([]));
    let kept = self.keep_outside(space, &op.hash, None, Some(&failure)).and_then(|noted| record_failed(space, &op.hash, &unapplied, &Ran::refused()).map(|before| Kept { before, noted }));
    match kept {
      Ok(kept) => {
        self.noted(kept.noted);
        self.outcome_changed(space, &op.hash, kept.before, failure.outcome);
        space.answer(&op.hash, Err(failure.error))
      }
      Err(stopping) => self.stop(space, stopping),
    }
  }

  // Stop a space after a system failure: hold nothing more for the log,
  // answer everyone waiting on its ops with the failure, and stop the stores
  // whose ops wait to read it through `callsync`.
  pub(crate) fn stop(self: &Rc<Self>, space: &ServiceStore, failure: ServiceError) {
    space.op_writer.discard();
    self.set_run_state(space, RunState::Stopped { error: failure.clone() });
    space.answer_all(&stopped(&space.called(), &failure));
    for (reading, then) in space.waiting_to_read() {
      self.read_stopped(space, &reading, &failure, then);
    }
    self.release(&space.id);
  }

  // Resume a stopped space once its failure is fixed: one never set up
  // initializes again; any other applies its pending ops again from the
  // first, the op that was applying when it stopped included. The stores
  // that stopped because their ops read it resume with it. Returns the
  // watches it ran again.
  pub fn resume(self: &Rc<Self>, space: &Rc<ServiceStore>) -> Vec<WatchId> {
    if !matches!(space.run_state(), RunState::Stopped { .. }) {
      return vec![];
    }
    let mut rerun = self.resume_alone(space);
    for reader in self.open_stores().into_iter().filter(|reader| stopped_reading(reader, &space.id)) {
      rerun.extend(self.resume(&reader));
    }
    rerun
  }

  fn resume_alone(self: &Rc<Self>, space: &Rc<ServiceStore>) -> Vec<WatchId> {
    space.store().clear_failure();
    if space.service().is_none() {
      return self.initialize(space);
    }
    if let Err(failure) = take_up(space) {
      self.stop(space, failure);
      return vec![];
    }
    let rerun = self.set_run_state(space, RunState::Idle);
    self.drain(space);
    rerun
  }

  // An op applies only with the version of the service it was made for.
  fn same_version(&self, space: &ServiceStore, call: &Call, op: &Op) -> Result<()> {
    if op.version == SERVICE_MISSING {
      return Err(not_found(format!("[{}] was not registered on this device when {} was made", call.service, op.key)).with_details(json!({"service": call.service})));
    }
    let service = answering(self, space, call)?;
    if service.version == op.version {
      return Ok(());
    }
    Err(conflict(format!("{} was made with version {} of [{}], and this device runs version {}", op.key, op.version, service.name, service.version)))
  }

  // Run a GET on its own snapshot of committed state, under its deadline when
  // another service's `call` effect posted it. A system failure met on the
  // way stops the space, as an op's would.
  pub(crate) fn read(self: &Rc<Self>, space: &Rc<ServiceStore>, taken: Taken) {
    let Taken { actor, call, input, deadline, reply, .. } = taken;
    let reader = match space.store().reader() {
      Ok(reader) => Rc::new(reader),
      Err(error) => return self.answer_read(space, reply, Err(error)),
    };
    let live = Rc::new(Cell::new(true));
    let effects = Rc::new(RefCell::new(EffectLog::of(None)));
    let callsync_reads: Rc<RefCell<Vec<StoreTable>>> = Rc::default();
    let (carbon, here, snapshot, ended, elsewhere) = (Rc::clone(self), Rc::clone(space), Rc::clone(&reader), Rc::clone(&live), Rc::clone(&callsync_reads));
    let settle: Settle = Box::new(move |result, _calls, _| {
      ended.set(false);
      let tables = snapshot.end().map(|reads| tables_read(&reads));
      carbon.answer_read(&here, reply, result.and_then(|value| Ok(Settled { value, tables: tables?, callsync_reads: elsewhere.take(), watches: vec![] })));
    });
    let account = account_for(space, &call);
    let run = Run { carbon: Rc::clone(self), effects, live, account, reading: None, callsync_reads, read_records: Rc::default() };
    self.start(ServiceCall::new(space, actor, call, input, Conn::Reader(reader), run, settle), deadline);
  }

  fn answer_read(self: &Rc<Self>, space: &ServiceStore, reply: Reply, settled: Result<Settled>) {
    if let Some(failure) = space.store().failure() {
      self.stop(space, failure);
    }
    reply(settled)
  }

  // Hand a call to its service, under its caller's deadline when another
  // service's `call` effect posted it.
  fn start(&self, service_call: Rc<ServiceCall>, deadline: Option<Rc<Deadline>>) {
    if let Some(deadline) = deadline {
      service_call.set_deadline(deadline);
    }
    self.route(service_call);
  }

  // Hand a call to the entry point of the service that answers it here.
  pub(crate) fn route(&self, service_call: Rc<ServiceCall>) {
    match answering(self, service_call.space(), &service_call.call) {
      Ok(service) => (service.entry)(service_call),
      Err(error) => {
        let _ = service_call.settle(Err(error));
      }
    }
  }
}

// The service a call reaches: the space's own, set up here, by the name it
// goes by. The system answers `[@carbon]` only.
fn answering(carbon: &Carbon, space: &ServiceStore, call: &Call) -> Result<Rc<Service>> {
  match (space.answers(call), space.service()) {
    (true, Some(service)) => Ok(service),
    (true, None) => Err(services::missing(&space.runs.package)),
    (false, _) if space.id == carbon.system.id => Err(not_found(format!("The system answers only [@carbon], not {}", call.key()))),
    (false, _) => Err(not_found(format!("{} is not this space's service, [{}]", call.key(), space.runs.name))),
  }
}

// The `call` effect: a call to another service, posted to its store as the
// caller's actor, or, for `[@carbon]`, as the actor it names. The store is
// the one named, or the one the caller's channel names for the call's
// service. A write made through `callsync` within the caller's channel is
// bound to the op making it, its cause; one through `call`, or into another
// channel, is a message no cause binds. It must settle within the caller's
// timeout for `call`. No call waits on itself: a service calls only the
// services it declares, and a channel's services and what they call form a
// graph with no cycle (`carbondb_svc_channel::calls`).
pub(crate) fn call_effect(caller: Rc<ServiceCall>, input: Value, timeout: Duration, reply: crate::Reply) {
  let carbon = Rc::clone(caller.carbon());
  let made = Call::from_key(input["key"].as_str().unwrap_or_default()).and_then(|call| {
    let actor = match input.get("as").filter(|_| caller.call.confined) {
      Some(actor) => serde_json::from_value(actor.clone())?,
      None => caller.actor.clone(),
    };
    let space = match input["space"].as_str() {
      Some(space) => space.to_string(),
      None => caller.space().channel.id.clone(),
    };
    Ok((call, actor, space))
  });
  let (call, actor, space) = match made {
    Ok(made) => made,
    Err(error) => return reply(Err(error)),
  };
  match carbon.service_space(&space, &call) {
    Ok(target) => {
      let cause = caller.cause_of(&target).filter(|_| input["caused"] == json!(true));
      carbon.post(&target, actor, call, input["input"].clone(), cause, timeout, Box::new(move |settled| {
        if let Ok(settled) = &settled {
          caller.owe(&settled.watches);
        }
        reply(settled.map(|settled| settled.value))
      }))
    }
    Err(error) => reply(Err(error)),
  }
}

// The account a top-level call's work is charged to, filled by its service's
// quota; none for `[@carbon]`, the core's own.
fn account_for(space: &ServiceStore, call: &Call) -> Option<Account> {
  (!call.confined).then(|| Account::new(space.service().map_or(services::quota::DEFAULT_QUOTA, |service| service.quota)))
}

// Whether a store stopped because its op read the space `id` through
// `callsync` while that space was stopped.
fn stopped_reading(reader: &ServiceStore, id: &str) -> bool {
  matches!(reader.run_state(), RunState::Stopped { error } if error.details.as_ref().is_some_and(|details| details["stopped"] == json!(id)))
}

// Calls to a stopped space fail with the failure that stopped it, and so do rows received for it.
pub(crate) fn accepting(space: &ServiceStore) -> Result<()> {
  match space.run_state() {
    RunState::Stopped { error } => Err(stopped(&space.called(), &error)),
    _ => Ok(()),
  }
}

// Between two ops: write the pointers that arrived while the last applied,
// and take up again the ops whose cause's outcome changed meanwhile.
impl Carbon {
  fn between_turns(self: &Rc<Self>, space: &Rc<ServiceStore>) -> Result<()> {
    space.op_writer.write_held(space.store())?;
    space.reconsidering().iter().try_for_each(|hash| self.reconsider_now(space, hash))?;
    space.store().failure().map_or(Ok(()), Err)
  }
}

// Record the effects an op's first run made on its row, which carries them
// to every replica. Effects it made are on disk before anything follows from
// them: made outside the device, they are never made again. A first run that
// made none left nothing outside to keep, so its empty list commits as the
// log's other commits do. Lost to a power loss, the row carries no list, and
// whichever replica runs the op next runs it as its first run, at the same
// place, which makes none again.
fn record_effects(log: &Store, hash: &str, made: &[Made]) -> Result<()> {
  match made.is_empty() {
    true => log.write(|log| oplog::record_effects(log, hash, made)).map(|_| ()),
    false => log.on_disk(|log| oplog::record_effects(log, hash, made)),
  }
}

// Write a row to its channel's log, and the store's pointer to it.
fn point(space: &ServiceStore, row: &LogRow) -> Result<()> {
  point_logged(space, row, oplog::append(space.channel.log(), row)?)
}

// Point to a row just written to the log; one already logged is a duplicate.
fn point_logged(space: &ServiceStore, row: &LogRow, logged: bool) -> Result<()> {
  match logged {
    true => space.op_writer.write(space.store(), space.is_applying(), pointer_to(row)),
    false => Ok(()),
  }
}

// Point to every op the channel's log addresses to a store, as it opens or resumes.
pub(crate) fn take_up(space: &ServiceStore) -> Result<()> {
  let addressed = oplog::pointers(space.channel.log(), &space.runs.name)?;
  addressed.into_iter().try_for_each(|pointer| space.op_writer.write(space.store(), false, pointer))
}

// Whether a store has applied every op it holds before a place: it is idle
// or applying, and no op before the place is pending, pointed to or held.
fn caught_up(space: &ServiceStore, place: &Pointer) -> Result<bool> {
  if !matches!(space.run_state(), RunState::Idle | RunState::Applying { .. }) || space.op_writer.holds_before(place) {
    return Ok(false);
  }
  space.store().unrecorded(|store| pointers::pending_before(store, place)).map(|pending| !pending)
}

// Where an op sits in the shared order.
fn place_of(op: &Op) -> Pointer {
  Pointer { hash: op.hash.clone(), time: op.time, device: op.device.clone() }
}

// What ops about to be undone changed: each by its place, with the rows it wrote.
fn changed_by(store: &Store, undone: &[&Recorded]) -> Result<Vec<(Pointer, Vec<Row>)>> {
  undone.iter().filter_map(|op| pointers::get(store, &op.hash).transpose().map(|place| place.map(|place| (place, op.sets.write_set.iter().cloned().collect())))).collect()
}

// The next pending op's row, read from the channel's log.
fn next_row(space: &ServiceStore) -> Result<Option<LogRow>> {
  let Some(hash) = pointers::next_pending(space.store())? else { return Ok(None) };
  oplog::row(space.channel.log(), &hash)?.map(Some).ok_or_else(|| crate::error::internal(format!("{} points to op {hash}, which its channel's log lacks", space.called())))
}

impl Carbon {
  // Why the core refuses an op before it runs, if it does: its cause failed
  // here, a horizon refuses it, or its channel's access denies it.
  fn refused_before_run(self: &Rc<Self>, space: &ServiceStore, row: &LogRow) -> Result<Option<Failure>> {
    if let Some(failed) = self.cause_failed_for(space, row)? {
      return Ok(Some(Failure::error(failed)));
    }
    if let Some(behind) = self.horizons(&space.channel)?.refuses(row) {
      let own = row.op.device.is_some() && row.op.device == self.device_in(&space.channel)?;
      return Ok(Some(Failure::behind(behind, own)));
    }
    Ok(self.access(&space.channel)?.denies(row).map(Failure::denied))
  }

  // Why an op fails before it runs because its cause did not apply here, if it did not.
  fn cause_failed_for(self: &Rc<Self>, space: &ServiceStore, row: &LogRow) -> Result<Option<ServiceError>> {
    let Some(cause) = &row.cause else { return Ok(None) };
    Ok(self.outcome_of(&space.channel, cause)?.is_some_and(|outcome| !outcome.applied()).then(|| cause_failed(cause)))
  }
}

// Why an op did not apply: an error or a denial, who made it, the error,
// and whether `[@error]` notes it here.
pub(crate) struct Failure {
  outcome: Outcome,
  by: By,
  error: ServiceError,
  noted: bool,
}

impl Failure {
  // An error the core made, refusing an op before or instead of its handler.
  fn error(error: ServiceError) -> Failure {
    Failure { outcome: Outcome::Error, by: By::Core, error, noted: true }
  }

  fn denied(error: ServiceError) -> Failure {
    Failure { outcome: Outcome::Denied, by: By::Core, error, noted: true }
  }

  // An op a horizon refuses: noted only on the device that made it, whose app decides what becomes of it; its peers drop it.
  fn behind(error: ServiceError, own: bool) -> Failure {
    Failure { noted: own, ..Failure::error(error) }
  }
}

// What keeping an op's outcome found and wrote: what became of it before,
// and the write to `[@error]` whose watches wait for the op to settle.
struct Kept {
  before: Option<Outcome>,
  noted: Option<Noted>,
}

// What an op's run did, read from its open transaction: its read set, and
// its changeset, empty when it is refused and its writes roll back; and,
// kept either way, the calls it made and the rows it read in other stores
// through `callsync`.
struct Ran {
  read_set: Vec<Read>,
  changeset: Vec<u8>,
  sets: Sets,
  calls: Vec<CallRecord>,
  read: Vec<ReadRecord>,
}

impl Ran {
  fn of(store: &Store, applied: bool, calls: Vec<CallRecord>, read: Vec<ReadRecord>) -> Result<Ran> {
    let read_set = store.read_set();
    let changeset = if applied { store.changeset()? } else { vec![] };
    let sets = Sets::of(&read_set, &changeset)?;
    Ok(Ran { read_set, changeset, sets, calls, read })
  }

  // An op refused before it runs, which reads, writes and calls nothing.
  fn refused() -> Ran {
    Ran { read_set: vec![], changeset: vec![], sets: Sets::default(), calls: vec![], read: vec![] }
  }
}

// Settle an op that did not apply with its result, outside any open
// transaction, as one commit, answering what had become of it before.
fn record_failed(space: &ServiceStore, hash: &str, result: &OpResult, ran: &Ran) -> Result<Option<Outcome>> {
  space.store().write(|store| results::record(store, hash, result, &ran.read_set, &[], &ran.read)).map(|(before, _)| before)
}

impl Carbon {
  // End an op's transaction: commit it with its result when it applied, or
  // roll it back and keep only its result, why going to `[@error]`. Either
  // result settles its outcome, and keeps the op's read set and changeset and
  // the rows it read in other stores; on its first run the effects it made
  // are kept before the result (`keep_outside`). Fails, leaving the op
  // pending, when the store met a system failure or the result could not be
  // written: then the space stops.
  fn end(self: &Rc<Self>, space: &ServiceStore, op: &Op, ran: &Ran, result: std::result::Result<Value, Failure>, made: Option<&[Made]>) -> Result<(Result<Settled>, Kept)> {
    let store = space.store();
    // Rolling back while stopping: the store stops with the first failure,
    // whatever the rollback meets.
    if let Some(failure) = store.failure() {
      let _ = store.end_write(false);
      return Err(failure);
    }
    match result {
      Ok(value) => {
        let applied = OpResult::applied(value.clone(), json!(ran.calls));
        let kept = self.keep_outside(space, &op.hash, made, None).and_then(|noted| results::record(store, &op.hash, &applied, &ran.read_set, &ran.changeset, &ran.read).map(|before| Kept { before, noted }));
        let kept = match kept {
          Ok(kept) => kept,
          Err(failure) => {
            let _ = store.end_write(false);
            return Err(failure);
          }
        };
        store.end_write(true)?;
        Ok((Ok(Settled { value, tables: ran.sets.written().into_iter().collect(), callsync_reads: vec![], watches: vec![] }), kept))
      }
      // Rolled back first, so the op's own store is free should `[@error]` be it.
      Err(failure) => {
        store.end_write(false)?;
        let noted = self.keep_outside(space, &op.hash, made, Some(&failure))?;
        let before = record_failed(space, &op.hash, &OpResult::failed(failure.outcome, &failure.error.code, json!(ran.calls)), ran)?;
        Ok((Err(failure.error), Kept { before, noted }))
      }
    }
  }
}
