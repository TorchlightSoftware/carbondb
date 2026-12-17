//! Calls: a service key parsed into what the core routes on (`call`), the
//! one path every call takes (`dispatch`), a call running in the core as its
//! service's handler context (`service_call`), the deadline it settles within
//! (`deadline`), what became of a channel's ops, read from their stores
//! (`outcomes`), the ops a channel's access reconsiders (`access`) and those
//! its horizons refuse, with its history pruned behind them (`horizons`),
//! what a store checks as it opens after a crash or a power loss
//! (`recovery`), and the GETs that run again after every commit that writes
//! what they read (`watch`).

pub mod access;
pub mod call;
pub mod deadline;
pub mod dispatch;
pub mod horizons;
pub mod outcomes;
pub mod recovery;
pub mod service_call;
pub mod watch;
