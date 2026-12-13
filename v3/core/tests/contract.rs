use sproutg_core::{
    decide, Attempt, Delivery, Field, Identity, Intent, LookupError, Observation, Receipt,
    ReceiptStatus, RowIndex,
};
use std::collections::{BTreeMap, BTreeSet};

#[test]
fn inserted_rows_and_scattered_accounts_do_not_change_keys() {
    let mut index = RowIndex::default();
    let target = Identity::mcc("Профиль", "06").unwrap();
    index
        .insert(2, Identity::mcc(" Профиль ", "\u{feff}06").unwrap())
        .unwrap();
    index
        .insert(10002, Identity::mcc("Профиль", "6").unwrap())
        .unwrap();
    index.insert(3, Identity::o1("Профиль").unwrap()).unwrap();
    assert_eq!(index.resolve(&target), Ok(2));
    assert_eq!(
        index.resolve(&Identity::mcc("Профиль", "6").unwrap()),
        Ok(10002)
    );
    assert_eq!(index.resolve(&Identity::o1("Профиль").unwrap()), Ok(3));
    let mut shifted = RowIndex::default();
    shifted.insert(3, target.clone()).unwrap();
    shifted
        .insert(2, Identity::mcc("Вставка", "06").unwrap())
        .unwrap();
    assert_eq!(shifted.resolve(&target), Ok(3));
}

#[test]
fn ambiguous_missing_or_incomplete_rows_are_not_writable() {
    for key in [
        Identity::o1("A").unwrap(),
        Identity::mcc("A", "01").unwrap(),
    ] {
        let mut index = RowIndex::default();
        assert_eq!(index.insert(1, key.clone()), Err(LookupError::NotDataRow));
        assert_eq!(index.resolve(&key), Err(LookupError::Missing));
        for n in [2, 10001, 2] {
            index.insert(n, key.clone()).unwrap();
        }
        assert_eq!(index.resolve(&key), Err(LookupError::Ambiguous));
    }
    assert!(matches!(
        Identity::mcc("A", " "),
        Err(LookupError::Incomplete)
    ));
    assert!(matches!(
        Identity::o1("\u{feff}"),
        Err(LookupError::Incomplete)
    ));
}

fn attempt() -> Attempt<'static> {
    Attempt {
        endpoint: "sandbox",
        book: "book-1",
        target: Identity::mcc("Group", "06").unwrap(),
        writer: "desktop",
        write_id: "id-1",
        seq: 42,
    }
}

fn intent() -> Intent<'static> {
    Intent {
        attempt: attempt(),
        fields: BTreeMap::from([
            (
                "W",
                Field {
                    before: Some(""),
                    expected: "2026-12-13",
                },
            ),
            (
                "X",
                Field {
                    before: Some("0.00"),
                    expected: "9.50",
                },
            ),
        ]),
    }
}

fn observation(fields: BTreeMap<&'static str, &'static str>) -> Observation<'static> {
    Observation {
        target: attempt().target,
        fields,
    }
}

fn receipt() -> Receipt<'static> {
    Receipt {
        attempt: attempt(),
        applied: BTreeMap::from([("W", "2026-12-13"), ("X", "9.50")]),
        superseded: BTreeSet::new(),
        observed: Some(observation(BTreeMap::from([
            ("W", "2026-12-13"),
            ("X", "9.50"),
        ]))),
    }
}

#[test]
fn timeout_only_authorizes_a_status_query() {
    assert_eq!(
        decide(&intent(), ReceiptStatus::Unknown),
        Delivery::ProbeStatus
    );
    assert_eq!(
        decide(&intent(), ReceiptStatus::Rejected),
        Delivery::Conflict
    );
    assert_eq!(
        decide(&intent(), ReceiptStatus::Present(receipt())),
        Delivery::Confirmed
    );
}

#[test]
fn mismatched_reply_cannot_clear_a_pending_operation() {
    for id in [
        Attempt {
            endpoint: "other",
            ..attempt()
        },
        Attempt {
            book: "book-2",
            ..attempt()
        },
        Attempt {
            target: Identity::o1("Group").unwrap(),
            ..attempt()
        },
        Attempt {
            writer: "other",
            ..attempt()
        },
        Attempt {
            write_id: "other",
            ..attempt()
        },
        Attempt {
            seq: 43,
            ..attempt()
        },
    ] {
        let reply = Receipt {
            attempt: id,
            ..receipt()
        };
        assert_eq!(
            decide(&intent(), ReceiptStatus::Present(reply)),
            Delivery::ProbeStatus
        );
    }
}

#[test]
fn confirmation_requires_exact_and_disjoint_field_coverage() {
    let mut incomplete = receipt();
    incomplete.applied.remove("W");
    let mut wrong = receipt();
    wrong.applied.insert("X", "0.00");
    let mut duplicate = receipt();
    duplicate.superseded.insert("W");
    let mut excess = receipt();
    excess.applied.insert("Y", "extra");
    for reply in [incomplete, wrong, duplicate, excess] {
        assert_eq!(
            decide(&intent(), ReceiptStatus::Present(reply)),
            Delivery::Conflict
        );
    }
    let partial = Receipt {
        applied: BTreeMap::from([("X", "9.50")]),
        superseded: BTreeSet::from(["W"]),
        ..receipt()
    };
    assert_eq!(
        decide(&intent(), ReceiptStatus::Present(partial)),
        Delivery::PartlySuperseded
    );
    let stale = Receipt {
        applied: BTreeMap::new(),
        superseded: BTreeSet::from(["W", "X"]),
        ..receipt()
    };
    assert_eq!(
        decide(&intent(), ReceiptStatus::Present(stale)),
        Delivery::Superseded
    );
}

#[test]
fn absent_receipt_requires_unchanged_known_base_before_retry() {
    let before = BTreeMap::from([("W", ""), ("X", "0.00")]);
    for now in [
        BTreeMap::new(),
        BTreeMap::from([("W", ""), ("X", "manual")]),
        receipt().applied,
    ] {
        assert_eq!(
            decide(&intent(), ReceiptStatus::AbsentAfterRead(observation(now))),
            Delivery::Conflict
        );
    }
    assert_eq!(
        decide(
            &intent(),
            ReceiptStatus::AbsentAfterRead(observation(before.clone()))
        ),
        Delivery::RetrySameIntent
    );
    let mut unknown = intent();
    unknown.fields.get_mut("W").unwrap().before = None;
    assert_eq!(
        decide(
            &unknown,
            ReceiptStatus::AbsentAfterRead(observation(before))
        ),
        Delivery::Conflict
    );
}

#[test]
fn acknowledgment_alone_cannot_hide_a_concurrent_insert_or_manual_edit() {
    let unverified = Receipt {
        observed: None,
        ..receipt()
    };
    assert_eq!(
        decide(&intent(), ReceiptStatus::Present(unverified)),
        Delivery::VerifyTarget
    );
    let mut changed = observation(receipt().applied);
    changed.fields.insert("X", "manual");
    let mut moved = observation(receipt().applied);
    moved.target = Identity::mcc("Different", "06").unwrap();
    for now in [changed, moved] {
        let reply = Receipt {
            observed: Some(now),
            ..receipt()
        };
        assert_eq!(
            decide(&intent(), ReceiptStatus::Present(reply)),
            Delivery::Conflict
        );
    }
}
