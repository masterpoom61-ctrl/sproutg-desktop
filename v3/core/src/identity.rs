use std::collections::HashMap;

/// Same trimming as String.trim() in the Apps Script V8 runtime.
fn label(value: &str) -> Result<String, LookupError> {
    let name = crate::values::trim(value);
    if name.is_empty() {
        return Err(LookupError::Incomplete);
    }
    Ok(name.to_owned())
}

/// Use exact, case-sensitive display text. A row number is never part of a key.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Identity(Key);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    O1(String),
    Mcc(String, String),
}

impl Identity {
    pub fn o1(profile: &str) -> Result<Self, LookupError> {
        Ok(Self(Key::O1(label(profile)?)))
    }

    pub fn mcc(profile: &str, account: &str) -> Result<Self, LookupError> {
        Ok(Self(Key::Mcc(label(profile)?, label(account)?)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupError {
    Incomplete,
    Missing,
    Ambiguous,
    NotDataRow,
}

/// One full B (O1) or B:C (MCC) snapshot per book. Discard after a revision
/// change. Never build this index from the last 5,000 rows of the overview.
#[derive(Default)]
pub struct RowIndex(HashMap<Identity, Result<u32, LookupError>>);

impl RowIndex {
    pub fn insert(&mut self, row: u32, key: Identity) -> Result<(), LookupError> {
        if row < 2 {
            return Err(LookupError::NotDataRow);
        }
        let entry = self.0.entry(key).or_insert(Ok(row));
        if *entry != Ok(row) {
            *entry = Err(LookupError::Ambiguous);
        }
        Ok(())
    }

    /// The caller still needs to recheck the resolved row on the server.
    pub fn resolve(&self, key: &Identity) -> Result<u32, LookupError> {
        self.0
            .get(key)
            .copied()
            .unwrap_or(Err(LookupError::Missing))
    }
}
