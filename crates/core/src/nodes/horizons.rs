//! Voting rounds on horizons as this device takes part (`voting`), in each
//! channel it follows whose `[channel]` sets a horizon policy. Devices talk
//! on an ephemeral p2panda topic the channel names: signed by their node,
//! which is their device key, gossiped, never stored, heard only by those
//! online. So an initiator asks again every turn while it gathers, and a
//! device that comes online hears the round where it stands.
//!
//! Each channel ticks every interval its policy sets. On a tick this device
//! prunes behind the last decided horizon, if it can (`crate::calls::horizons`),
//! then looks whether a horizon is due: its `as_of`, now less the window, is
//! past the last one's, at least `min_ops` ops fall between them, and every
//! op before it has settled here. When one is due and this device votes, it
//! waits its turn in the round's order, unless it hears an initiator ask, and
//! then proposes what it holds before `as_of`; it ticks every turn until the
//! horizon is decided. A voter keeps its promise in the channel's log before
//! its endorsement goes out. Whoever proposes and gathers a majority mints
//! the horizon op, `POST [channel]/horizon`; a horizon decided starts the
//! next round.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use carbondb_service_bindings::signature::all_verify;
use carbondb_svc_channel::horizons::{self as chain, Horizon, Policy, Proposal, Signed, endorsing};
use p2panda::{Hash, Topic};
use serde_json::json;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_stream::StreamExt;

use super::voting::{Answer, Round, Step, View, Vote, answer};
use crate::calls::horizons::HORIZON;
use crate::carbon::{Cancel, Carbon};
use crate::channels::channel::Channel;
use crate::error::Result;
use crate::keys;
use crate::ops::clock::wall;
use crate::ops::horizons::{self, held_after, ops_between};
use crate::ops::pointers::Pointer;
use crate::ops::reads::Reading;
use crate::ops::results;
use crate::services::carbon as local;
use crate::sql::call_window::CallWindow;
use crate::Db;

// The longest a device waits for the one ranked before it, and between asks while it gathers.
const TURN: Duration = Duration::from_secs(30);

// How far a proposal's `as_of` may sit past now less the window, for clocks apart.
const CLOCK_SLACK_MS: u64 = 5 * 60 * 1000;

// A channel's voting: the way to say something on its topic, the task on
// the nodes' runtime that holds the topic, the round after its last decided
// horizon, and its next tick.
#[derive(Default)]
pub(crate) struct Voting {
  saying: RefCell<Option<UnboundedSender<Vote>>>,
  talking: RefCell<Option<tokio::task::AbortHandle>>,
  round: RefCell<Option<Round>>,
  tick: RefCell<Option<Cancel>>,
}

// The voting in each channel followed here, and the way what is said on their topics reaches the core.
pub(crate) struct Votes {
  by_channel: RefCell<HashMap<String, Rc<Voting>>>,
  arrivals: UnboundedSender<(String, String, Vote)>,
  arriving: RefCell<Option<UnboundedReceiver<(String, String, Vote)>>>,
}

impl Default for Votes {
  fn default() -> Votes {
    let (arrivals, arriving) = unbounded_channel();
    Votes { by_channel: RefCell::default(), arrivals, arriving: RefCell::new(Some(arriving)) }
  }
}

// The ephemeral topic a channel's voting rounds are held on.
fn topic(channel: &str) -> Topic {
  Topic::from(Hash::digest(format!("carbondb horizons {channel}")))
}

// How long one turn is under a policy: `TURN`, or a quarter of its interval when that is shorter.
fn turn(policy: &Policy) -> Duration {
  TURN.min(Duration::from_millis(policy.interval_ms / 4))
}

// How long a device waits between ticks when no round is under way.
fn idle(policy: Option<&Policy>) -> Duration {
  Duration::from_millis(policy.map_or_else(|| Policy::default().interval_ms, |policy| policy.interval_ms))
}

impl Carbon {
  // Take what is said on every channel's voting topic on the core's thread, as long as this CarbonDB is open.
  pub(crate) fn take_vote_arrivals(self: &Rc<Self>) {
    let Some(mut arriving) = self.nodes.votes.arriving.borrow_mut().take() else { return };
    let carbon = Rc::downgrade(self);
    let _ = self.spawn(Box::pin(async move {
      while let Some((channel, author, vote)) = arriving.recv().await {
        let Some(carbon) = carbon.upgrade() else { return };
        if let Err(failure) = carbon.heard(&channel, &author, vote) {
          eprintln!("[carbondb] {channel}: a vote on its horizon was not taken: {}", failure.message);
        }
      }
    }));
  }

  // Take part in a followed channel's voting rounds: hold its topic by the
  // node following it, on the nodes' runtime, and tick.
  pub(crate) fn vote_on_horizons(self: &Rc<Self>, space: &str) {
    let Some(followed) = self.followed(space) else { return };
    let voting = Rc::new(Voting::default());
    self.nodes.votes.by_channel.borrow_mut().insert(space.to_string(), Rc::clone(&voting));
    let (carbon, channel, arrivals) = (Rc::clone(self), space.to_string(), self.nodes.votes.arrivals.clone());
    self.with_node(&followed.identity, Box::new(move |node| {
      let Ok(node) = node else { return };
      let (saying, said) = unbounded_channel();
      *voting.saying.borrow_mut() = Some(saying);
      *voting.talking.borrow_mut() = Some(super::runtime().spawn(talk(node, channel.clone(), said, arrivals)).abort_handle());
      carbon.tick_after(&channel, Duration::ZERO);
    }));
  }

  // Stop taking part in a channel's voting rounds, as when it is no longer followed.
  pub(crate) fn stop_voting(&self, space: &str) {
    let Some(voting) = self.nodes.votes.by_channel.borrow_mut().remove(space) else { return };
    if let Some(cancel) = voting.tick.borrow_mut().take() {
      cancel();
    }
    if let Some(talking) = voting.talking.borrow_mut().take() {
      talking.abort();
    }
  }

  // A channel decided a horizon, or its chain changed: the round after it starts now.
  pub(crate) fn round_ended(self: &Rc<Self>, space: &str) {
    let Some(voting) = self.voting(space) else { return };
    voting.round.borrow_mut().take();
    self.tick_after(space, Duration::ZERO);
  }

  fn voting(&self, space: &str) -> Option<Rc<Voting>> {
    self.nodes.votes.by_channel.borrow().get(space).cloned()
  }

  // Tick a channel's voting after a delay, in place of the tick set before.
  fn tick_after(self: &Rc<Self>, space: &str, delay: Duration) {
    let Some(voting) = self.voting(space) else { return };
    let (carbon, channel) = (Rc::downgrade(self), space.to_string());
    let cancel = self.after(delay, Box::new(move || {
      if let Some(carbon) = carbon.upgrade() {
        carbon.tick(&channel);
      }
    }));
    if let Some(earlier) = voting.tick.borrow_mut().replace(cancel) {
      earlier();
    }
  }

  // Prune what a decided horizon lets this device, then take the round a step on, and tick again.
  fn tick(self: &Rc<Self>, space: &str) {
    let next = self.channel(space).and_then(|channel| {
      self.prune(&channel)?;
      self.step(&channel)
    });
    match next {
      Ok(next) => self.tick_after(space, next),
      Err(failure) => {
        eprintln!("[carbondb] {space}: its horizon round did not go on: {}", failure.message);
        self.tick_after(space, idle(None));
      }
    }
  }

  // Take a channel's round a step on, answering how long until the next.
  fn step(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<Duration> {
    let (Some(voting), Some(followed)) = (self.voting(&channel.id), self.followed(&channel.id)) else { return Ok(idle(None)) };
    let Some(policy) = self.read_tables(&channel.id, chain::policy)? else { return Ok(idle(None)) };
    let turn = turn(&policy);
    self.start_round(channel, &voting, &policy)?;
    let now = wall();
    let due = self.due(channel, &policy, now)?;
    let step = voting.round.borrow_mut().as_mut().unwrap().step(&followed.device, now, due, turn.as_millis() as u64);
    match step {
      Step::Idle => return Ok(idle(Some(&policy))),
      Step::Wait => {}
      Step::Ask(proposing) => self.ask(&voting, &proposing),
      Step::Propose(as_of) => self.propose(channel, &voting, as_of)?,
    }
    Ok(turn)
  }

  // The round after a channel's last decided horizon, made when there is none, or the last one went before it.
  fn start_round(self: &Rc<Self>, channel: &Channel, voting: &Voting, policy: &Policy) -> Result<()> {
    let (last, electorate) = self.read_tables(&channel.id, |db| {
      let links = chain::chain(db)?;
      let last = links.last().map(|link| link.hash.clone()).unwrap_or_default();
      let (excluded, double_signers) = chain::left_out(db, &last)?;
      Ok((last, chain::electorate(&links, policy, &excluded, &double_signers)))
    })?;
    let mut round = voting.round.borrow_mut();
    if round.as_ref().is_none_or(|round| round.last_horizon != last) {
      *round = Some(Round::new(&last, electorate));
    }
    Ok(())
  }

  // The `as_of` of the horizon due in a channel now, if one is: past the
  // last one's, with enough ops between them, every one before it settled here.
  fn due(self: &Rc<Self>, channel: &Rc<Channel>, policy: &Policy, now: u64) -> Result<Option<u64>> {
    let as_of = now.saturating_sub(policy.window_ms);
    let last = self.read_tables(&channel.id, |db| Ok(chain::chain(db)?.last().map(|link| link.as_of)))?.unwrap_or_default();
    let log = channel.log();
    let due = as_of > last && ops_between(log, last, as_of)? >= policy.min_ops && self.settled_before(channel, as_of)?;
    Ok(due.then_some(as_of))
  }

  // What this device holds in a channel before a time, after its chain's
  // last link, as a proposal states it.
  fn view(self: &Rc<Self>, channel: &Rc<Channel>, as_of: u64) -> Result<View> {
    let last = self.read_tables(&channel.id, |db| Ok(chain::chain(db)?.pop()))?;
    let (cutline, heads) = held_after(channel.log(), last.as_ref(), as_of)?;
    let place = Pointer { hash: String::new(), time: as_of, device: None };
    let mut stores = BTreeMap::new();
    for store in self.replicated_stores_in(channel)? {
      stores.insert(store.runs.name.clone(), results::cells_as_of(store.store(), Some(&place))?.to_hex());
    }
    let channel_store = self.store(&channel.id)?;
    let as_it_stood = channel_store.store().reader_as_of(Reading { place, store: channel.id.clone() })?;
    let origin = as_it_stood.scoped(CallWindow { service: true, op: None, account: None }).all("SELECT manage FROM origin WHERE one = 1", &[]);
    as_it_stood.end()?;
    let managers = origin?.first().and_then(|row| row["manage"].as_str().map(serde_json::from_str)).transpose()?.unwrap_or_default();
    Ok(View { cutline, heads, stores, managers })
  }

  // Propose what this device holds before a time, or the proposal already
  // endorsed most, endorse it, and ask the electorate.
  fn propose(self: &Rc<Self>, channel: &Rc<Channel>, voting: &Voting, as_of: u64) -> Result<()> {
    let (adopted, last) = {
      let round = voting.round.borrow();
      let round = round.as_ref().unwrap();
      (round.adopted().cloned(), round.last_horizon.clone())
    };
    let proposal = match adopted {
      Some(adopted) => adopted,
      None => self.view(channel, as_of)?.proposal(&last, as_of, self.evidence_to_carry(channel)?),
    };
    let hash = proposal.hash();
    voting.round.borrow_mut().as_mut().unwrap().proposing = Some(hash.clone());
    self.endorse(channel, voting, &proposal)?;
    self.ask(voting, &hash);
    self.mint_if_decided(channel, voting)
  }

  // The evidence this device holds of double signers the chain does not yet know.
  fn evidence_to_carry(self: &Rc<Self>, channel: &Channel) -> Result<Vec<chain::Evidence>> {
    let known = self.read_tables(&channel.id, |db| chain::devices(db, "SELECT device FROM double_signer", &[]))?;
    Ok(horizons::evidence(channel.log())?.into_iter().filter(|found| !known.contains(&found.device)).collect())
  }

  // Ask the electorate to endorse the proposal this device gathers for, showing the endorsements it holds.
  fn ask(&self, voting: &Voting, hash: &str) {
    let round = voting.round.borrow();
    let Some(round) = round.as_ref() else { return };
    let Some(proposal) = round.proposal(hash).cloned() else { return };
    self.say(voting, Vote::Propose { proposal, endorsements: round.endorsements(hash) });
  }

  // Endorse a proposal as this device: kept as its promise first, once, then
  // gathered here and said on the topic.
  fn endorse(self: &Rc<Self>, channel: &Channel, voting: &Voting, proposal: &Proposal) -> Result<()> {
    let Some(followed) = self.followed(&channel.id) else { return Ok(()) };
    if horizons::promised(channel.log(), &proposal.last_horizon)?.is_none() {
      channel.log().on_disk(|log| log.write(|log| horizons::promise(log, proposal)))?;
    }
    let credentials = local::credentials(&self.system.store().reader()?, &followed.identity)?;
    let endorsement = Signed { device: followed.device.clone(), signature: keys::sign(&credentials, &endorsing(&proposal.last_horizon, &proposal.hash())) };
    voting.round.borrow_mut().as_mut().unwrap().gather(proposal, std::slice::from_ref(&endorsement), &all_verify);
    self.say(voting, Vote::Endorse { proposal: proposal.clone(), endorsement });
    Ok(())
  }

  // Say something on a channel's voting topic.
  fn say(&self, voting: &Voting, vote: Vote) {
    if let Some(saying) = voting.saying.borrow().as_ref() {
      let _ = saying.send(vote);
    }
  }

  // Something said on a channel's voting topic, by a device.
  fn heard(self: &Rc<Self>, space: &str, author: &str, vote: Vote) -> Result<()> {
    let (Some(voting), Some(followed)) = (self.voting(space), self.followed(space)) else { return Ok(()) };
    let channel = self.channel(space)?;
    if voting.round.borrow().is_none() {
      return Ok(());
    }
    match vote {
      Vote::Propose { proposal, endorsements } => {
        {
          let mut round = voting.round.borrow_mut();
          let round = round.as_mut().unwrap();
          if proposal.last_horizon != round.last_horizon {
            return Ok(());
          }
          round.asked_at = Some(wall());
          round.gather(&proposal, &endorsements, &all_verify);
        }
        let votes = voting.round.borrow().as_ref().unwrap().electorate.contains(&followed.device);
        if votes {
          self.answer(&channel, &voting, &proposal)?;
        }
      }
      Vote::Endorse { proposal, endorsement } => voting.round.borrow_mut().as_mut().unwrap().gather(&proposal, &[endorsement], &all_verify),
      Vote::Differs { proposal, why, .. } => {
        if voting.round.borrow().as_ref().unwrap().proposing.as_deref() == Some(proposal.as_str()) {
          eprintln!("[carbondb] {space}: {author} does not endorse horizon {proposal}: {why}");
        }
      }
    }
    self.keep_found_evidence(&channel, &voting)?;
    self.adopt(&voting);
    self.mint_if_decided(&channel, &voting)
  }

  // Answer an initiator as a voter: with this device's promise, or by
  // endorsing what it asks, unless what this device holds differs.
  fn answer(self: &Rc<Self>, channel: &Rc<Channel>, voting: &Voting, asked: &Proposal) -> Result<()> {
    let promised = horizons::promised(channel.log(), &asked.last_horizon)?;
    let differs = match promised {
      Some(_) => None,
      None => self.differs(channel, asked)?,
    };
    match answer(promised, asked, differs) {
      Answer::Endorse(proposal) => self.endorse(channel, voting, &proposal),
      Answer::Differs(why) => {
        self.say(voting, Vote::Differs { last_horizon: asked.last_horizon.clone(), proposal: asked.hash(), why });
        Ok(())
      }
    }
  }

  // Why a proposal differs from what this device holds, if it does: its
  // `as_of` is not past the last horizon's or too recent for the window,
  // an op before it has not settled here, or what it states differs.
  fn differs(self: &Rc<Self>, channel: &Rc<Channel>, asked: &Proposal) -> Result<Option<String>> {
    let (policy, last) = self.read_tables(&channel.id, |db| Ok((chain::policy(db)?, chain::chain(db)?.last().map(|link| link.as_of))))?;
    let Some(policy) = policy else { return Ok(Some("This channel mints no horizons".into())) };
    if asked.as_of <= last.unwrap_or_default() || asked.as_of > (wall() + CLOCK_SLACK_MS).saturating_sub(policy.window_ms) {
      return Ok(Some(format!("Its as_of, {}, is not in the window this device sees", asked.as_of)));
    }
    if !self.settled_before(channel, asked.as_of)? {
      return Ok(Some(format!("Not every op before {} has settled on this device", asked.as_of)));
    }
    Ok(self.view(channel, asked.as_of)?.differs(asked))
  }

  // Keep the evidence of double signing this round found, for a later horizon to carry.
  fn keep_found_evidence(&self, channel: &Channel, voting: &Voting) -> Result<()> {
    let found = voting.round.borrow().as_ref().unwrap().evidence();
    if found.is_empty() {
      return Ok(());
    }
    channel.log().on_disk(|log| log.write(|log| found.iter().try_for_each(|evidence| horizons::keep_evidence(log, evidence)))).map(|_| ())
  }

  // As an initiator, gather for the proposal endorsed most.
  fn adopt(&self, voting: &Voting) {
    let mut round = voting.round.borrow_mut();
    let Some(round) = round.as_mut() else { return };
    if round.proposing.is_some()
      && let Some(adopted) = round.adopted().map(Proposal::hash)
    {
      round.proposing = Some(adopted);
    }
  }

  // As an initiator holding a majority's endorsements, mint the horizon op, once.
  fn mint_if_decided(self: &Rc<Self>, channel: &Channel, voting: &Voting) -> Result<()> {
    let Some(followed) = self.followed(&channel.id) else { return Ok(()) };
    let horizon: Option<Horizon> = {
      let mut round = voting.round.borrow_mut();
      let Some(round) = round.as_mut() else { return Ok(()) };
      let decided = round.proposing.as_deref().filter(|_| !round.minted).and_then(|hash| round.decided(hash));
      round.minted |= decided.is_some();
      decided
    };
    let Some(horizon) = horizon else { return Ok(()) };
    let (carbon, space) = (Rc::downgrade(self), channel.id.clone());
    self.call(Some(&channel.id), Some(&followed.identity), HORIZON, json!(horizon), Box::new(move |minted| {
      let (Err(failure), Some(carbon)) = (minted, carbon.upgrade()) else { return };
      eprintln!("[carbondb] {space}: the horizon it gathered was not minted: {}", failure.message);
      if let Some(voting) = carbon.voting(&space)
        && let Some(round) = voting.round.borrow_mut().as_mut()
      {
        round.minted = false;
      }
    }));
    Ok(())
  }
}

// Hold a channel's voting topic by a node: say what the core says, and
// forward what is heard to the core, with who said it. The topic's handles
// stay on the nodes' runtime, where p2panda drops them.
async fn talk(node: Arc<p2panda::Node>, channel: String, mut said: UnboundedReceiver<Vote>, arrivals: UnboundedSender<(String, String, Vote)>) {
  let (publisher, mut subscription) = match node.ephemeral_stream::<Vote>(topic(&channel)).await {
    Ok(opened) => opened,
    Err(error) => return eprintln!("[carbondb] {channel}: it votes on no horizon: {error}"),
  };
  loop {
    tokio::select! {
      heard = subscription.next() => match heard {
        Some(message) => if arrivals.send((channel.clone(), message.author().to_hex(), message.body().clone())).is_err() {
          return;
        },
        None => return,
      },
      vote = said.recv() => match vote {
        Some(vote) => if let Err(error) = publisher.publish(vote).await {
          eprintln!("[carbondb] {channel}: a vote was not said: {error}");
        },
        None => return,
      },
    }
  }
}
