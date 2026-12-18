//! Scenarios: the ops some devices made in one channel, and how each replica
//! of it receives them, kept as JSON so a replay runs the same every time.
//!
//! The generator draws scenarios from a workload and a seed (`generate`); a
//! replay delivers one to fresh replicas in one process, with no network,
//! and reads what each ends up holding (`replay`), which must be the same on
//! every replica; probes measure what the replay cost (`probes`), which the
//! performance doc publishes (`performance`); and a scenario that fails is
//! shrunk to the smallest that still fails before it is kept (`shrink`).

mod generate;
pub mod performance;
mod probes;
mod replay;
mod scenario;
mod shrink;

pub use generate::*;
pub use probes::*;
pub use replay::*;
pub use scenario::*;
pub use shrink::*;
