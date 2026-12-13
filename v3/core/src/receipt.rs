use crate::Identity;
use std::collections::{BTreeMap, BTreeSet};

/// Bound to the durable request before sending. Writer and sequence are
/// carried by the request context, even when a v2 reply echoes only writeId.
#[derive(PartialEq, Eq)]
pub struct Attempt<'a> {
    pub endpoint: &'a str,
    pub book: &'a str,
    pub target: Identity,
    pub writer: &'a str,
    pub write_id: &'a str,
    pub seq: u64,
}

/// Both values must already use the protocol's canonical representation.
/// None means the previous value (including type/formula) is unknown.
pub struct Field<'a> {
    pub before: Option<&'a str>,
    pub expected: &'a str,
}

pub struct Intent<'a> {
    pub attempt: Attempt<'a>,
    pub fields: BTreeMap<&'a str, Field<'a>>,
}

/// One fresh server observation, after resolving a unique logical key. A cached
/// profile or the row number returned by writeStatus is insufficient.
pub struct Observation<'a> {
    pub target: Identity,
    pub fields: BTreeMap<&'a str, &'a str>,
}

pub struct Receipt<'a> {
    pub attempt: Attempt<'a>,
    pub applied: BTreeMap<&'a str, &'a str>,
    pub superseded: BTreeSet<&'a str>,
    pub observed: Option<Observation<'a>>,
}

pub enum ReceiptStatus<'a> {
    /// Includes a timeout and an inconclusive batch-level complete:false.
    Unknown,
    /// No receipt for this operation. Only use after a fresh, unique server
    /// identity check and a read of all affected cells.
    AbsentAfterRead(Observation<'a>),
    Present(Receipt<'a>),
    Rejected,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Delivery {
    ProbeStatus,
    VerifyTarget,
    RetrySameIntent,
    Confirmed,
    Superseded,
    PartlySuperseded,
    Conflict,
}

/// Reconcile an *already sent* operation. Never acknowledge from a matching
/// cell alone, and never retry a changed base automatically.
pub fn decide(intent: &Intent<'_>, status: ReceiptStatus<'_>) -> Delivery {
    let id = &intent.attempt;
    if intent.fields.is_empty()
        || id.book.trim().is_empty()
        || id.endpoint.trim().is_empty()
        || id.writer.trim().is_empty()
        || id.write_id.trim().is_empty()
        || !(1..=9_007_199_254_740_991).contains(&id.seq)
    {
        return Delivery::Conflict;
    }
    match status {
        ReceiptStatus::Unknown => Delivery::ProbeStatus,
        ReceiptStatus::Rejected => Delivery::Conflict,
        ReceiptStatus::AbsentAfterRead(now) => {
            if now.target == id.target
                && intent.fields.iter().all(|(col, field)| {
                    field.before.is_some() && now.fields.get(col).copied() == field.before
                })
            {
                Delivery::RetrySameIntent
            } else {
                Delivery::Conflict
            }
        }
        ReceiptStatus::Present(receipt) => {
            if receipt.attempt != *id {
                return Delivery::ProbeStatus;
            }
            if receipt.applied.len() + receipt.superseded.len() != intent.fields.len()
                || !intent.fields.iter().all(|(col, field)| {
                    match (receipt.applied.get(col), receipt.superseded.contains(col)) {
                        (Some(value), false) => *value == field.expected,
                        (None, true) => true,
                        _ => false,
                    }
                })
            {
                return Delivery::Conflict;
            }
            if receipt.applied.is_empty() {
                return Delivery::Superseded;
            }
            let Some(now) = receipt.observed else {
                return Delivery::VerifyTarget;
            };
            if now.target != id.target
                || receipt
                    .applied
                    .iter()
                    .any(|(col, value)| now.fields.get(col) != Some(value))
            {
                return Delivery::Conflict;
            }
            if receipt.superseded.is_empty() {
                Delivery::Confirmed
            } else {
                Delivery::PartlySuperseded
            }
        }
    }
}
