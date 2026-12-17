//! What became of a channel's ops, read from each op's store, where its
//! outcome commits with its result (`crate::ops::results`): the log names the
//! service each op is addressed to, and so the store that keeps it. An op
//! pending for the first time, or addressed to a service the channel does
//! not name yet, has none.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::carbon::Carbon;
use crate::channels::channel::Channel;
use crate::channels::service::ServiceStore;
use crate::error::Result;
use crate::ops::horizons::unsettled_in_log_before;
use crate::ops::oplog::{self, LogRow, Outcome};
use crate::ops::pointers::Pointer;
use crate::ops::results::{self, Outcomes};

impl Carbon {
  // What last became of each of the ops given, from their stores.
  pub(crate) fn outcomes_of(self: &Rc<Self>, channel: &Rc<Channel>, rows: &[LogRow]) -> Result<Outcomes> {
    let mut by_service: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in rows {
      by_service.entry(row.service()?).or_default().push(row.op.hash.clone());
    }
    let mut found = Outcomes::new();
    for (service, hashes) in by_service {
      if let Some(store) = self.store_named(channel, &service)? {
        found.extend(results::outcomes(store.store(), &hashes)?);
      }
    }
    Ok(found)
  }

  // What last became of one op of a channel, from its store.
  pub(crate) fn outcome_of(self: &Rc<Self>, channel: &Rc<Channel>, hash: &str) -> Result<Option<Outcome>> {
    let Some(row) = oplog::row(channel.log(), hash)? else { return Ok(None) };
    Ok(self.outcomes_of(channel, &[row])?.remove(hash))
  }

  // The ops of a channel denied here, from every store of it.
  pub(crate) fn denied_in(self: &Rc<Self>, channel: &Rc<Channel>) -> Result<Vec<String>> {
    Ok(self.stores_in(channel)?.iter().map(|store| results::denied(store.store())).collect::<Result<Vec<_>>>()?.concat())
  }

  // Whether every op a channel's log holds timed before a time has settled
  // here and has its seq: this device's own once published, which a horizon
  // would otherwise refuse. Each store says from its index of pending ops,
  // and from the pointers it holds while an op applies.
  pub(crate) fn settled_before(self: &Rc<Self>, channel: &Rc<Channel>, as_of: u64) -> Result<bool> {
    let stores = self.stores_in(channel)?;
    let services: Vec<String> = stores.iter().map(|store| store.runs.name.clone()).collect();
    if unsettled_in_log_before(channel.log(), as_of, &services)? {
      return Ok(false);
    }
    let place = Pointer { hash: String::new(), time: as_of, device: None };
    for store in &stores {
      if store.op_writer.holds_before(&place) || results::unsettled_before(store.store(), as_of)? {
        return Ok(false);
      }
    }
    Ok(true)
  }

  // A channel's store for a service by the name the log addresses it by, if
  // the channel names one.
  fn store_named(self: &Rc<Self>, channel: &Rc<Channel>, service: &str) -> Result<Option<Rc<ServiceStore>>> {
    match self.named_store(channel, service) {
      Ok(store) => Ok(Some(store)),
      Err(error) if error.status == 404 => Ok(None),
      Err(error) => Err(error),
    }
  }
}
