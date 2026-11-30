// verify exact demand-shock indexing, Pacific buckets and range selection

use crate::forecast_demand_shock_history::*;
use crate::forecast_demand_shock_history::{
    get_comparable_demand_rows_with_anchor, validate_demand_shock_projection_identity,
};

const NOVEMBER_ANCHOR: f64 = 1_794_132_000.0;
const NOVEMBER_NEWER_HOUR_ZERO: f64 = 1_794_126_600.0;
const NOVEMBER_FOLD_EARLY: f64 = 1_793_521_800.0;
const NOVEMBER_FOLD_LATE: f64 = 1_793_525_400.0;
const JANUARY_BEFORE_SERVICE_DAY: f64 = 1_767_609_000.0;
const JANUARY_AFTER_SERVICE_DAY: f64 = 1_767_610_800.0;
const DISTINCT_TARGET: f64 = 1_770_062_400.0;

/// project only held Luxon Pacific vectors and one inert numeric fallback
struct FakePacificProjection {
    identity: u8,
    identity_after_projection: Option<u8>,
    calls: Vec<f64>,
}

impl FakePacificProjection {
    /// construct one stable held projection table
    fn new() -> Self {
        Self {
            identity: 7,
            identity_after_projection: None,
            calls: Vec::new(),
        }
    }
}

impl DemandShockPacificProjection for FakePacificProjection {
    type Error = &'static str;
    type Identity = u8;

    /// identify the fixed held Pacific vector table
    fn identity(&self) -> Self::Identity {
        self.identity
    }

    /// return one actual Luxon-derived Pacific service calendar
    fn project_pacific_service_calendar(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error> {
        self.calls.push(epoch_seconds);
        let calendar = match epoch_seconds as i64 {
            1_794_132_000 => service_calendar(2, 11, "2026-11-07", 6),
            1_794_126_600 => service_calendar(0, 11, "2026-11-07", 6),
            1_793_521_800 | 1_793_525_400 => service_calendar(1, 11, "2026-10-31", 6),
            1_767_609_000 => service_calendar(2, 1, "2026-01-04", 7),
            1_767_610_800 => service_calendar(3, 1, "2026-01-05", 1),
            1_770_062_400 => service_calendar(12, 2, "2026-02-02", 1),
            _ if epoch_seconds.is_finite() => service_calendar(12, 1, "1970-01-01", 4),
            _ => None,
        };
        // simulate one projection-side authority replacement
        if let Some(identity) = self.identity_after_projection {
            self.identity = identity;
        }
        Ok(calendar)
    }
}

/// construct one validated held service calendar
fn service_calendar(
    hour: u8,
    month: u8,
    service_date: &str,
    weekday: u8,
) -> Option<DemandShockPacificServiceCalendar> {
    DemandShockPacificServiceCalendar::new(hour, month, service_date.to_owned(), weekday)
}

/// construct one raw crossing with an occurrence label encoded by source order
fn crossing(
    departure_id: DemandShockRouteId,
    arrival_id: DemandShockRouteId,
    departure_time: f64,
    departure_delta: Option<f64>,
    is_cancelled: bool,
    total_capacity: f64,
) -> DemandShockCrossing {
    DemandShockCrossing {
        arrival_id,
        departure_id,
        departure_delta,
        departure_time,
        drive_up_capacity: 10.0,
        is_cancelled,
        reservable_capacity: None,
        total_capacity,
    }
}

/// construct one canonical string target direction
fn target(departure_time: f64) -> DemandShockTarget {
    DemandShockTarget {
        arrival_id: "14".to_owned(),
        departure_id: "5".to_owned(),
        departure_time,
    }
}

/// shorten one text route identifier
fn text(value: &str) -> DemandShockRouteId {
    DemandShockRouteId::Text(value.to_owned())
}

/// collect original source positions without changing selector order
fn source_indices(rows: &[&DemandShockIndexedCrossing<'_>]) -> Vec<usize> {
    rows.iter().map(|row| row.source_index()).collect()
}

/// build the held before-03:00, fold and newer-hour-zero comparable history
fn comparable_history() -> Vec<DemandShockCrossing> {
    vec![
        crossing(
            text("5"),
            text("14"),
            NOVEMBER_NEWER_HOUR_ZERO,
            None,
            false,
            100.0,
        ),
        crossing(
            text("5"),
            text("14"),
            NOVEMBER_FOLD_EARLY,
            None,
            false,
            100.0,
        ),
        crossing(
            text("5"),
            text("14"),
            NOVEMBER_FOLD_LATE,
            None,
            false,
            100.0,
        ),
        crossing(
            text("5"),
            text("14"),
            NOVEMBER_FOLD_LATE + 1.0,
            None,
            true,
            100.0,
        ),
        crossing(
            text("5"),
            text("14"),
            NOVEMBER_FOLD_LATE + 2.0,
            None,
            false,
            0.0,
        ),
        crossing(
            text("7"),
            text("14"),
            NOVEMBER_FOLD_EARLY,
            None,
            false,
            100.0,
        ),
        crossing(
            text("5"),
            text("14"),
            DISTINCT_TARGET,
            Some(NOVEMBER_FOLD_EARLY - DISTINCT_TARGET),
            false,
            100.0,
        ),
        crossing(text("5"), text("14"), f64::NEG_INFINITY, None, false, 100.0),
    ]
}

/// encode one number over the portable exact binary64 domain
fn number_token(value: f64) -> String {
    format!("x{:016x}", value.to_bits())
}

/// encode one bucket in the source field order
fn bucket_token(bucket: &DemandShockBucket) -> String {
    let hour = match bucket.hour() {
        DemandShockHour::Valid(value) => value.to_string(),
        DemandShockHour::Invalid => "NaN".to_owned(),
    };
    let weekday = match bucket.weekday() {
        DemandShockWeekday::Valid(value) => value.to_string(),
        DemandShockWeekday::Invalid => "NaN".to_owned(),
    };
    format!(
        "daypart={};hour={hour};service={};weekday={weekday}",
        bucket.daypart().as_str(),
        bucket.service_date(),
    )
}

/// build every exact differential protocol line in declaration order
fn protocol_lines() -> Vec<String> {
    let adjusted_negative = crossing(text("5"), text("14"), 100.0, Some(-20.0), false, 1.0);
    let adjusted_positive = crossing(text("5"), text("14"), 100.0, Some(20.0), false, 1.0);
    let stable_history = vec![
        crossing(text("5"), text("14"), 30.0, None, false, 1.0),
        crossing(text("5"), text("14"), 10.0, None, false, 1.0),
        crossing(text("5"), text("14"), 20.0, None, false, 1.0),
        crossing(text("5"), text("14"), 15.0, Some(5.0), false, 1.0),
    ];
    let mut projection = FakePacificProjection::new();
    let stable_index = create_demand_shock_history_index(&stable_history, &mut projection).unwrap();
    let stable_order = stable_index
        .rows()
        .map(|row| row.source_index().to_string())
        .collect::<Vec<_>>()
        .join(",");

    let bucket_history = vec![
        crossing(
            text("5"),
            text("14"),
            JANUARY_BEFORE_SERVICE_DAY,
            None,
            false,
            1.0,
        ),
        crossing(
            text("5"),
            text("14"),
            JANUARY_AFTER_SERVICE_DAY,
            None,
            false,
            1.0,
        ),
        crossing(text("5"), text("14"), NOVEMBER_FOLD_EARLY, None, false, 1.0),
        crossing(text("5"), text("14"), NOVEMBER_FOLD_LATE, None, false, 1.0),
    ];
    let mut projection = FakePacificProjection::new();
    let bucket_index = create_demand_shock_history_index(&bucket_history, &mut projection).unwrap();
    let buckets = bucket_index.rows().collect::<Vec<_>>();

    let eligible_history = vec![
        crossing(
            DemandShockRouteId::Int4(5),
            DemandShockRouteId::Int4(14),
            100.0,
            None,
            false,
            100.0,
        ),
        crossing(text("5"), text("14"), 777.0, Some(20.0), false, 100.0),
        crossing(text("5"), text("14"), 300.0, None, true, 100.0),
        crossing(text("5"), text("14"), 301.0, None, false, 0.0),
        crossing(text("5"), text("14"), 1_400.0, None, false, 100.0),
        crossing(text("5"), text("14"), 1_399.0, None, false, 100.0),
        crossing(text("7"), text("14"), 200.0, None, false, 100.0),
        crossing(text("5"), text("14"), 500.0, None, false, 100.0),
        crossing(text("5"), text("14"), 500.0, None, false, 100.0),
    ];
    let mut projection = FakePacificProjection::new();
    let eligible_index =
        create_demand_shock_history_index(&eligible_history, &mut projection).unwrap();
    let eligible = get_eligible_direction_rows(&eligible_index, &target(777.0), 2_000.0).unwrap();
    let eligible_nan_start =
        get_eligible_direction_rows_from(&eligible_index, &target(777.0), 2_000.0, f64::NAN)
            .unwrap();
    let eligible_nan_as_of =
        get_eligible_direction_rows(&eligible_index, &target(777.0), f64::NAN).unwrap();
    let eligible_nan_target =
        get_eligible_direction_rows(&eligible_index, &target(f64::NAN), 2_000.0).unwrap();

    let comparable_history = comparable_history();
    let mut projection = FakePacificProjection::new();
    let comparable_index =
        create_demand_shock_history_index(&comparable_history, &mut projection).unwrap();
    let comparable = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    let empty = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        NOVEMBER_FOLD_EARLY,
        NOVEMBER_FOLD_EARLY,
        &mut projection,
    )
    .unwrap();
    let reversed = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        NOVEMBER_NEWER_HOUR_ZERO,
        NOVEMBER_FOLD_EARLY,
        &mut projection,
    )
    .unwrap();
    let comparable_nan_start = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NAN,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    let comparable_nan_end = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::NAN,
        &mut projection,
    )
    .unwrap();
    let comparable_nan_target = get_comparable_demand_rows(
        &comparable_index,
        &target(f64::NAN),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    let comparable_invalid_anchor = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        f64::NAN,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();

    vec![
        format!(
            "supported/adjusted/negative={}",
            number_token(get_adjusted_departure_time(&adjusted_negative).unwrap())
        ),
        format!(
            "supported/adjusted/positive={}",
            number_token(get_adjusted_departure_time(&adjusted_positive).unwrap())
        ),
        "supported/adjusted/nan=unsupported".to_owned(),
        format!("supported/index/stable={stable_order}"),
        format!(
            "supported/bucket/before={}",
            bucket_token(buckets[0].bucket())
        ),
        format!(
            "supported/bucket/after={}",
            bucket_token(buckets[1].bucket())
        ),
        format!(
            "supported/bucket/fold-early={}",
            bucket_token(buckets[2].bucket())
        ),
        format!(
            "supported/bucket/fold-late={}",
            bucket_token(buckets[3].bucket())
        ),
        format!(
            "supported/eligible={}",
            source_indices(&eligible)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        format!(
            "supported/comparable={}",
            source_indices(&comparable)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        format!("supported/comparable/empty={}", empty.len()),
        format!("supported/comparable/reversed={}", reversed.len()),
        format!(
            "supported/eligible/nan-start={}",
            source_indices(&eligible_nan_start)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        format!("supported/eligible/nan-as-of={}", eligible_nan_as_of.len()),
        format!(
            "supported/eligible/nan-target={}",
            source_indices(&eligible_nan_target)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        format!(
            "supported/comparable/nan-start={}",
            source_indices(&comparable_nan_start)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        format!("supported/comparable/nan-end={}", comparable_nan_end.len()),
        format!(
            "supported/comparable/nan-target={}",
            source_indices(&comparable_nan_target)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
        format!(
            "supported/comparable/invalid-anchor={}",
            source_indices(&comparable_invalid_anchor)
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(",")
        ),
    ]
}

/// match every held TypeScript and Luxon differential vector
#[test]
fn closed_oracle_vectors() {
    let lines = protocol_lines();
    assert_eq!(lines.len(), 19);
    // emit only when the isolated checker requests the protocol
    if std::env::var_os("FORECAST_DEMAND_SHOCK_HISTORY_EMIT_ORACLE").is_some() {
        println!("forecast demand shock history oracle begin");
        // retain one complete vector per line
        for line in lines {
            println!("{line}");
        }
        println!("forecast demand shock history oracle end");
    }
}

/// prove NaN adjusted times are explicit rather than inventing V8 sort order
#[test]
fn adjusted_time_rejects_nan_sort_domain() {
    let nan_delta = crossing(text("5"), text("14"), 1.0, Some(f64::NAN), false, 1.0);
    assert_eq!(
        get_adjusted_departure_time(&nan_delta),
        Err(DemandShockAdjustedDepartureTimeError::NaN)
    );
    let opposite_infinities = crossing(
        text("5"),
        text("14"),
        f64::NEG_INFINITY,
        Some(f64::INFINITY),
        false,
        1.0,
    );
    assert_eq!(
        get_adjusted_departure_time(&opposite_infinities),
        Err(DemandShockAdjustedDepartureTimeError::NaN)
    );
    let history = [nan_delta];
    let mut projection = FakePacificProjection::new();
    let error = create_demand_shock_history_index(&history, &mut projection).unwrap_err();
    assert_eq!(
        error,
        DemandShockHistoryError::NaNAdjustedDepartureTime { source_index: 0 }
    );
    assert!(projection.calls.is_empty());
}

/// prove chronological sorting is stable and preserves infinities
#[test]
fn index_stably_sorts_every_non_nan_adjusted_time() {
    let history = vec![
        crossing(text("5"), text("14"), 20.0, None, false, 1.0),
        crossing(text("5"), text("14"), f64::INFINITY, None, false, 1.0),
        crossing(text("5"), text("14"), -0.0, None, false, 1.0),
        crossing(text("5"), text("14"), 15.0, Some(5.0), false, 1.0),
        crossing(text("5"), text("14"), f64::NEG_INFINITY, None, false, 1.0),
        crossing(text("5"), text("14"), 0.0, None, false, 1.0),
    ];
    let mut projection = FakePacificProjection::new();
    let index = create_demand_shock_history_index(&history, &mut projection).unwrap();
    assert_eq!(
        index
            .rows()
            .map(|row| row.source_index())
            .collect::<Vec<_>>(),
        [4, 2, 5, 0, 3, 1]
    );
    assert_eq!(index.len(), history.len());
    assert!(!index.is_empty());
}

/// prove service-day buckets use actual hour but the prior date before 03:00
#[test]
fn pacific_service_bucket_preserves_boundary_and_fold() {
    let history = vec![
        crossing(
            text("5"),
            text("14"),
            JANUARY_BEFORE_SERVICE_DAY,
            None,
            false,
            1.0,
        ),
        crossing(
            text("5"),
            text("14"),
            JANUARY_AFTER_SERVICE_DAY,
            None,
            false,
            1.0,
        ),
        crossing(text("5"), text("14"), NOVEMBER_FOLD_EARLY, None, false, 1.0),
        crossing(text("5"), text("14"), NOVEMBER_FOLD_LATE, None, false, 1.0),
    ];
    let mut projection = FakePacificProjection::new();
    let index = create_demand_shock_history_index(&history, &mut projection).unwrap();
    let rows = index.rows().collect::<Vec<_>>();
    assert_eq!(rows[0].bucket().service_date(), "2026-01-04");
    assert_eq!(rows[0].bucket().weekday(), DemandShockWeekday::Valid(7));
    assert_eq!(rows[0].bucket().hour(), DemandShockHour::Valid(2));
    assert_eq!(rows[0].bucket().daypart(), DemandShockDaypart::Overnight);
    assert_eq!(rows[1].bucket().service_date(), "2026-01-05");
    assert_eq!(rows[1].bucket().weekday(), DemandShockWeekday::Valid(1));
    assert_eq!(rows[2].bucket(), rows[3].bucket());
}

/// prove actual direction indexing selects int4 IDs through interpolation
#[test]
fn eligible_rows_use_interpolated_direction_without_strict_helper() {
    let history = vec![
        crossing(
            DemandShockRouteId::Int4(5),
            DemandShockRouteId::Int4(14),
            100.0,
            None,
            false,
            100.0,
        ),
        crossing(text("5"), text("14"), 777.0, Some(20.0), false, 100.0),
        crossing(text("5"), text("14"), 300.0, None, true, 100.0),
        crossing(text("5"), text("14"), 301.0, None, false, 0.0),
        crossing(text("5"), text("14"), 1_400.0, None, false, 100.0),
        crossing(text("5"), text("14"), 1_399.0, None, false, 100.0),
        crossing(text("7"), text("14"), 200.0, None, false, 100.0),
        crossing(text("5"), text("14"), 500.0, None, false, 100.0),
        crossing(text("5"), text("14"), 500.0, None, false, 100.0),
    ];
    let mut projection = FakePacificProjection::new();
    let index = create_demand_shock_history_index(&history, &mut projection).unwrap();
    let eligible = get_eligible_direction_rows(&index, &target(777.0), 2_000.0).unwrap();
    assert_eq!(source_indices(&eligible), [0, 7, 8, 5]);
    assert!(!source_indices(&eligible).contains(&1));
    assert!(!source_indices(&eligible).contains(&4));
}

/// prove half-open lower bounds preserve empty and reversed source slices
#[test]
fn eligible_ranges_are_half_open_and_reversed_safe() {
    let history = vec![
        crossing(text("5"), text("14"), 100.0, None, false, 1.0),
        crossing(text("5"), text("14"), 200.0, None, false, 1.0),
        crossing(text("5"), text("14"), 300.0, None, false, 1.0),
    ];
    let mut projection = FakePacificProjection::new();
    let index = create_demand_shock_history_index(&history, &mut projection).unwrap();
    let bounded = get_eligible_direction_rows_from(&index, &target(999.0), 900.0, 200.0).unwrap();
    assert_eq!(source_indices(&bounded), [1]);
    let empty = get_eligible_direction_rows_from(&index, &target(999.0), 800.0, 200.0).unwrap();
    assert!(empty.is_empty());
    let reversed = get_eligible_direction_rows_from(&index, &target(999.0), 700.0, 500.0).unwrap();
    assert!(reversed.is_empty());
}

/// prove comparable buckets concatenate offset order instead of globally merging
#[test]
fn comparable_rows_preserve_offset_then_bucket_order() {
    let history = comparable_history();
    let mut projection = FakePacificProjection::new();
    let index = create_demand_shock_history_index(&history, &mut projection).unwrap();
    let target_bucket = get_demand_bucket(DISTINCT_TARGET, &mut projection).unwrap();
    let anchor_bucket = get_demand_bucket(NOVEMBER_ANCHOR, &mut projection).unwrap();
    assert_ne!(target_bucket.daypart(), anchor_bucket.daypart());
    assert_ne!(target_bucket.weekday(), anchor_bucket.weekday());
    let comparable = get_comparable_demand_rows(
        &index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    assert_eq!(source_indices(&comparable), [0, 1, 2]);
    assert!(comparable[0].adjusted_departure_time() > comparable[1].adjusted_departure_time());
    assert!(comparable[1].adjusted_departure_time() < comparable[2].adjusted_departure_time());
    projection.calls.clear();
    let anchored = get_comparable_demand_rows_with_anchor(
        &index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    assert_eq!(source_indices(&anchored.rows), [0, 1, 2]);
    assert_eq!(anchored.anchor_hour, DemandShockHour::Valid(2));
    assert_eq!(anchored.anchor_month, DemandShockMonth::Valid(11));
    assert_eq!(projection.calls, [NOVEMBER_ANCHOR]);
}

/// prove NaN query values retain deterministic source comparison behavior
#[test]
fn nan_query_values_do_not_expand_the_sort_domain() {
    let eligible_history = vec![
        crossing(
            DemandShockRouteId::Int4(5),
            DemandShockRouteId::Int4(14),
            100.0,
            None,
            false,
            100.0,
        ),
        crossing(text("5"), text("14"), 777.0, Some(20.0), false, 100.0),
        crossing(text("5"), text("14"), 300.0, None, true, 100.0),
        crossing(text("5"), text("14"), 301.0, None, false, 0.0),
        crossing(text("5"), text("14"), 1_400.0, None, false, 100.0),
        crossing(text("5"), text("14"), 1_399.0, None, false, 100.0),
        crossing(text("7"), text("14"), 200.0, None, false, 100.0),
        crossing(text("5"), text("14"), 500.0, None, false, 100.0),
        crossing(text("5"), text("14"), 500.0, None, false, 100.0),
    ];
    let mut projection = FakePacificProjection::new();
    let eligible_index =
        create_demand_shock_history_index(&eligible_history, &mut projection).unwrap();
    let nan_start =
        get_eligible_direction_rows_from(&eligible_index, &target(777.0), 2_000.0, f64::NAN)
            .unwrap();
    assert_eq!(source_indices(&nan_start), [0, 7, 8, 5]);
    let nan_as_of = get_eligible_direction_rows(&eligible_index, &target(777.0), f64::NAN).unwrap();
    assert!(nan_as_of.is_empty());
    let nan_target =
        get_eligible_direction_rows(&eligible_index, &target(f64::NAN), 2_000.0).unwrap();
    assert_eq!(source_indices(&nan_target), [0, 7, 8, 1, 5]);

    let comparable_history = comparable_history();
    let mut projection = FakePacificProjection::new();
    let comparable_index =
        create_demand_shock_history_index(&comparable_history, &mut projection).unwrap();
    let nan_start = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NAN,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    assert_eq!(source_indices(&nan_start), [0, 1, 2]);
    let nan_end = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::NAN,
        &mut projection,
    )
    .unwrap();
    assert!(nan_end.is_empty());
    let nan_target = get_comparable_demand_rows(
        &comparable_index,
        &target(f64::NAN),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    assert_eq!(source_indices(&nan_target), [0, 1, 6, 2]);
    let invalid_anchor = get_comparable_demand_rows(
        &comparable_index,
        &target(DISTINCT_TARGET),
        f64::NAN,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    assert_eq!(source_indices(&invalid_anchor), [7, 7, 7, 7, 7]);
    let invalid_anchor = get_comparable_demand_rows_with_anchor(
        &comparable_index,
        &target(DISTINCT_TARGET),
        f64::NAN,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap();
    assert_eq!(invalid_anchor.anchor_hour, DemandShockHour::Invalid);
    assert_eq!(invalid_anchor.anchor_month, DemandShockMonth::Invalid);
}

/// prove projection binding fails without reinterpreting the held bucket
#[test]
fn selection_rejects_mixed_projection() {
    let history = comparable_history();
    let mut projection = FakePacificProjection::new();
    let index = create_demand_shock_history_index(&history, &mut projection).unwrap();
    projection.identity = 8;
    assert_eq!(
        validate_demand_shock_projection_identity(&index, &projection),
        Err(DemandShockHistoryError::ProjectionIdentityMismatch)
    );
    let error = get_comparable_demand_rows(
        &index,
        &target(DISTINCT_TARGET),
        NOVEMBER_ANCHOR,
        f64::NEG_INFINITY,
        f64::INFINITY,
        &mut projection,
    )
    .unwrap_err();
    assert_eq!(error, DemandShockHistoryError::ProjectionIdentityMismatch);
}

/// prove invalid Pacific projections retain the source invalid bucket spelling
#[test]
fn infinite_times_use_luxon_invalid_bucket_without_nan_sorting() {
    let history = vec![
        crossing(text("5"), text("14"), f64::NEG_INFINITY, None, false, 1.0),
        crossing(text("5"), text("14"), f64::INFINITY, None, false, 1.0),
    ];
    let mut projection = FakePacificProjection::new();
    let index = create_demand_shock_history_index(&history, &mut projection).unwrap();
    let rows = index.rows().collect::<Vec<_>>();
    assert_eq!(rows[0].bucket().hour(), DemandShockHour::Invalid);
    assert_eq!(rows[0].bucket().weekday(), DemandShockWeekday::Invalid);
    assert_eq!(rows[0].bucket().daypart(), DemandShockDaypart::Evening);
    assert_eq!(rows[0].month(), DemandShockMonth::Invalid);
    assert_eq!(rows[1].bucket(), rows[0].bucket());
}
