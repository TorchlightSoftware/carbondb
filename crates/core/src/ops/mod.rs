//! Ops: a service call that writes, stamped (`op`) with its time from this
//! device's clock (`clock`), written to its channel's log (`oplog`) and
//! pointed to by the service it is addressed to (`pointers`, `op_writer`),
//! applied in the shared order with what became of it kept as its result
//! (`results`), and undone and re-run when an op arrives late, or when its
//! cause fails (`rewind`). A channel denies the ops of devices whose access a
//! revocation took away (`access`), and refuses those written past its
//! window that a horizon covers (`horizons`), and prunes its history behind
//! a decided horizon (`prune`), a device catching up from a snapshot of its stores there (`snapshots`). What an op does outside its service's own tables are its
//! effects (`effects`), made on its first run and replayed after, an HTTP request
//! to the outside world among them (`fetch`). An op reads another service of
//! its channel as of its own place (`reads`). How replicas
//! order, rewind and replay ops is told in docs/architecture.md.

pub mod access;
pub mod clock;
pub mod effects;
pub mod fetch;
pub mod horizons;
pub mod op;
pub mod op_writer;
pub mod pointers;
pub mod prune;
pub mod oplog;
pub mod published;
pub mod reads;
pub mod results;
pub mod rewind;
pub mod snapshots;
