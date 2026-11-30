use super::*;

struct Pacific;

impl OffsetSource for Pacific {
    // provide the fixed standard-time offset for these fixture instants
    fn offset_seconds(&self, zone: &str, _: i64) -> Option<i32> {
        assert_eq!(zone, "America/Los_Angeles");
        Some(-28_800)
    }
}

struct MissingZone;

impl OffsetSource for MissingZone {
    // refuse any unexpected lookup so route short-circuiting remains observable
    fn offset_seconds(&self, _: &str, _: i64) -> Option<i32> {
        None
    }
}

// admit only the two exact route spellings
#[test]
fn skips_unsupported_pairs_before_time_and_limit_checks() {
    let rows = [Sailing {
        departure_id: "11",
        arrival_id: "17",
        epoch_seconds: i64::MAX,
    }];
    assert!(route_allowed("11", "17"));
    assert!(route_allowed("17", "11"));
    assert!(!route_allowed("11", "017"));
    assert!(!route_allowed(" 11", "17"));
    assert!(!route_allowed("11:17", ""));
    assert_eq!(
        filter(&MissingZone, "not a date", "11", "11", &rows, 0),
        Ok(vec![])
    );
    assert_eq!(
        filter(&MissingZone, "2024-01-01", "11", "17", &rows, 1),
        Err(Error::TimestampOverflow)
    );
}

// preserve pacific midnight and input order rather than sorting times
#[test]
fn selects_exact_pacific_service_day_and_direction() {
    const MIDNIGHT: i64 = 1_704_096_000;
    let rows = [
        Sailing {
            departure_id: "11",
            arrival_id: "17",
            epoch_seconds: MIDNIGHT + 60,
        },
        Sailing {
            departure_id: "17",
            arrival_id: "11",
            epoch_seconds: MIDNIGHT,
        },
        Sailing {
            departure_id: "11",
            arrival_id: "17",
            epoch_seconds: MIDNIGHT - 1,
        },
        Sailing {
            departure_id: "11",
            arrival_id: "17",
            epoch_seconds: MIDNIGHT,
        },
        Sailing {
            departure_id: "11",
            arrival_id: "17",
            epoch_seconds: MIDNIGHT + 86_400,
        },
    ];
    assert_eq!(
        filter(&Pacific, "2024-01-01", "11", "17", &rows, 5),
        Ok(vec![0, 3])
    );
    assert_eq!(
        filter(&Pacific, "2024-01-01", "17", "11", &rows, 5),
        Ok(vec![1])
    );
    assert_eq!(
        filter(&Pacific, "2024-1-01", "11", "17", &rows, 5),
        Ok(vec![])
    );
    assert_eq!(
        filter(&Pacific, "2024-01-01", "11", "17", &rows, 4),
        Err(Error::Limit)
    );
}

// keep the formatter's expanded-year behavior separate from iso date spelling
#[test]
fn checks_the_exact_luxon_year_spelling() {
    assert_eq!(canonical_day("0001-01-02"), Date::new(1, 1, 2));
    assert_eq!(canonical_day("-0001-01-02"), Date::new(-1, 1, 2));
    assert_eq!(canonical_day("10000-01-02"), Date::new(10000, 1, 2));
    assert_eq!(canonical_day("0000-02-29"), Date::new(0, 2, 29));
    // reject strings that do not occur as formatted calendar dates
    for invalid in [
        "+010000-01-02",
        "010000-01-02",
        "-0000-02-29",
        "2025-02-29",
        "2025-4-01",
        "2024-01-01 ",
    ] {
        assert_eq!(canonical_day(invalid), None, "{invalid}");
    }
}

// report each operation even when later records supersede it
#[test]
fn retains_initial_provenance_and_last_cancellation() {
    let plan = plan_merge(&[30.0, -0.0, 30.0, 2.5], &[0.0, 4.5, 4.5, 30.0], 8).unwrap();
    assert_eq!(
        plan.operations,
        [
            Operation {
                cancellation: 0,
                inserts: false
            },
            Operation {
                cancellation: 1,
                inserts: true
            },
            Operation {
                cancellation: 2,
                inserts: false
            },
            Operation {
                cancellation: 3,
                inserts: false
            },
        ]
    );
    assert_eq!(
        plan.slots,
        [
            PlannedSlot {
                origin: Origin::Existing(1),
                last_cancellation: Some(0)
            },
            PlannedSlot {
                origin: Origin::Existing(3),
                last_cancellation: None
            },
            PlannedSlot {
                origin: Origin::Synthetic(1),
                last_cancellation: Some(2)
            },
            PlannedSlot {
                origin: Origin::Existing(2),
                last_cancellation: Some(3)
            },
        ]
    );
}

// reject unsupported numbers and input budgets without publishing a partial plan
#[test]
fn keeps_local_holds_distinct_from_an_empty_plan() {
    assert_eq!(plan_merge(&[], &[], 0).unwrap().slots, []);
    assert_eq!(plan_merge(&[1.0, 1.0], &[], 1), Err(Error::Limit));
    assert_eq!(plan_merge(&[f64::NAN], &[], 1), Err(Error::NonFiniteTime));
    assert_eq!(
        plan_merge(&[1.0], &[f64::INFINITY], 2),
        Err(Error::NonFiniteTime)
    );
}
