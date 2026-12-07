//! A service's quota: the work each call to it may do, counted the same on
//! every device, so a call over it is refused alike everywhere and no device
//! decides an op by how fast it happens to be.
//!
//! Work is what a handler computes, counted by wasmtime as fuel, and what its
//! statements do, counted by SQLite as VM steps; nothing else a call does costs
//! it any, since its side effects are recorded on its first run and replayed
//! elsewhere. Both are charged to one account, in fuel, a VM step costing
//! `FUEL_PER_STEP`. A quota names it in milliseconds of work on the reference
//! machine, an Intel i7-7700HQ, which spends about 5 million fuel and 100,000
//! VM steps a millisecond, as measured by the op-budgets spike
//! (<https://github.com/TorchlightSoftware/carbondb/tree/efff10cfa0affe5548d4d983d20aa26cadcedb48/spikes/op-budgets>):
//! a sense of cost for whoever writes a service, not a clock. Its default, 20 ms, is a tenth of the
//! 200 ms a call is meant to take, since services mostly wait on I/O rather
//! than compute.
//!
//! A call and every call it makes inside its op, to its own service or as a
//! `callsync` read, share one account: each instance's fuel is charged to it
//! whenever the instance meets the core, and the instance carries on with what
//! is left (`crate::wasm`). A `call` to another service is an op there, under
//! that service's quota.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

use crate::error::ServiceError;

// What a millisecond of work on the reference machine is, in fuel.
pub const FUEL_PER_MS: u64 = 5_000_000;

// What one SQLite VM step costs, in fuel: 100,000 steps a millisecond.
pub const FUEL_PER_STEP: u64 = 50;

// How many VM steps a service's statement runs between charges to its
// account: the granularity of what its statements cost.
pub const STEPS_PER_CHARGE: i32 = 100;

// The longest text or blob a service's statement may make or read, as
// Cloudflare D1 allows. One VM step can build a value up to it, so it bounds
// the work one step does; CarbonDB keeps communication and records, not files.
pub const LONGEST_VALUE: i32 = 2_000_000;

// The work each call may do, in milliseconds of work on the reference machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quota(pub u64);

// A service's quota when its service.toml names none.
pub const DEFAULT_QUOTA: Quota = Quota(20);

impl Quota {
  pub fn of(milliseconds: Option<u64>) -> Quota {
    milliseconds.map_or(DEFAULT_QUOTA, Quota)
  }

  pub fn fuel(self) -> u64 {
    self.0.saturating_mul(FUEL_PER_MS)
  }
}

// The work a call has left, in fuel, shared by every call it makes inside its
// op. SQLite charges it from a progress handler, which must be Send.
#[derive(Debug, Clone)]
pub struct Account {
  left: Arc<AtomicU64>,
  quota: Quota,
}

impl Account {
  pub fn new(quota: Quota) -> Account {
    Account { left: Arc::new(AtomicU64::new(quota.fuel())), quota }
  }

  pub fn left(&self) -> u64 {
    self.left.load(Ordering::Relaxed)
  }

  // Charge work done; false once it was more than was left, which leaves nothing.
  pub fn charge(&self, fuel: u64) -> bool {
    let left = self.left();
    self.left.store(left.saturating_sub(fuel), Ordering::Relaxed);
    fuel <= left
  }

  // Whether the call has used its whole quota.
  pub fn spent(&self) -> bool {
    self.left() == 0
  }

  // What a call that used its whole quota fails with.
  pub fn exceeded(&self) -> ServiceError {
    exceeded(self.quota)
  }
}

// What a call fails with when it does more work than its service's quota
// allows: the same on every device, so an op is refused alike everywhere.
pub fn exceeded(quota: Quota) -> ServiceError {
  ServiceError::new(422, "QUOTA_EXCEEDED", format!("The call did more work than its service's quota of {} ms allows", quota.0)).with_details(json!({"quota": quota.0}))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_account_is_charged_until_it_has_nothing_left() {
    let account = Account::new(Quota(1));
    assert!(account.charge(FUEL_PER_MS - 10));
    assert_eq!((account.left(), account.spent()), (10, false));
    assert!(account.charge(10), "exactly what was left");
    assert!(account.spent());
    assert!(!account.charge(1), "more than was left");
    assert_eq!(account.left(), 0);
  }

  #[test]
  fn a_quota_defaults_to_a_tenth_of_the_time_a_call_is_meant_to_take() {
    assert_eq!(Quota::of(None), Quota(20));
    assert_eq!(Quota::of(Some(50)).fuel(), 250_000_000);
    assert_eq!(Account::new(Quota(20)).exceeded().code, "QUOTA_EXCEEDED");
  }
}
