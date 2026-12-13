//! SproutG Desktop domain rules and local persistence.
//! No credentials, timers or Google transport.
#![forbid(unsafe_code)]

mod bridge;
mod desktop;
mod identity;
mod queue;
mod receipt;
mod score;
mod values;
pub mod wal;
pub use desktop::command;

pub use identity::{Identity, LookupError, RowIndex};
pub use receipt::{decide, Attempt, Delivery, Field, Intent, Observation, Receipt, ReceiptStatus};
