use super::*;

struct Offsets;

impl OffsetSource for Offsets {
    // resolve only the exact pacific transition used by the local fixture
    fn offset_seconds(&self, zone: &str, millis: i64) -> Option<i32> {
        (zone == "America/Los_Angeles").then_some(if millis < 1_730_624_400_000 {
            -25_200
        } else {
            -28_800
        })
    }
}

const UTC: Zone<'static> = Zone::FixedSeconds(0);

const VESSELS: [Vessel<'static>; 3] = [
    Vessel {
        id: "3",
        name: "Common",
        vehicle_capacity: 30.0,
    },
    Vessel {
        id: "1",
        name: "Common",
        vehicle_capacity: 45.0,
    },
    Vessel {
        id: "2",
        name: "Exact",
        vehicle_capacity: 60.0,
    },
];

// prepare a cancellation with explicit presence and fixed route direction
fn cancel<'a>(
    time: f64,
    id: Option<&'a str>,
    name: Option<&'a str>,
    pos: Option<f64>,
) -> Cancellation<'a> {
    Cancellation {
        time,
        departure_id: "17",
        arrival_id: "11",
        vessel_id: id,
        vessel_name: name,
        position: pos,
    }
}

// use only fixture data with no live route, model or local timezone access
fn input<'a>(
    slots: &'a [f64],
    cancellations: &'a [Cancellation<'a>],
    routes: &'a [Route<'a>],
) -> Input<'a> {
    Input {
        zone: UTC,
        terminal_id: "17",
        mate_id: "11",
        vessels: &VESSELS,
        routes,
        slots,
        cancellations,
    }
}

// preserve exact id precedence, first registry name match, and nullish blank metadata
#[test]
fn resolves_id_name_and_nullish_defaults() {
    let cancellations = [
        cancel(100.0, Some("2"), Some("Common"), None),
        cancel(101.0, Some("99"), Some("Common"), None),
        cancel(102.0, Some(""), Some(""), None),
        cancel(103.0, None, None, None),
    ];
    let output = project(input(&[], &cancellations, &[]), &Offsets, || 0, 16).unwrap();
    assert_eq!(output.actions[0].vessel, VesselChoice::Registry(2));
    assert_eq!(output.actions[1].vessel, VesselChoice::Registry(0));
    assert_eq!(
        output.actions[2].vessel,
        VesselChoice::Synthetic {
            id: "",
            name: "",
            abbreviation: ""
        }
    );
    assert_eq!(
        output.actions[3].vessel,
        VesselChoice::Synthetic {
            id: "cancelled",
            name: "Cancelled sailing",
            abbreviation: "Cancelled"
        }
    );
    assert_eq!(output.actions[0].crossing.total_capacity, 60.0);
    assert_eq!(output.actions[1].crossing.total_capacity, 30.0);
    assert_eq!(output.actions[2].crossing.total_capacity, 0.0);
    let crossing = output.actions[0].crossing;
    assert_eq!(
        (crossing.departure_id, crossing.arrival_id, crossing.time),
        ("17", "11", 100.0)
    );
    assert_eq!(
        (
            crossing.drive_up_capacity,
            crossing.reservable_capacity,
            crossing.departure_delta
        ),
        (0, 0, 0)
    );
    assert!(!crossing.has_drive_up && !crossing.has_reservations && crossing.is_cancelled);
}

// avoid replacing arrival or first metadata after an exact-time duplicate
#[test]
fn derives_initial_fields_only_on_insertions() {
    let time = 8.0 * 3600.0 + 9.0 * 60.0;
    let cancellations = [
        cancel(0.0, None, None, Some(2.0)),
        cancel(time, Some("2"), None, Some(-0.0)),
        cancel(time, Some("3"), None, Some(8.0)),
        cancel(time + 60.0, None, None, Some(1.0)),
    ];
    let routes = [
        Route {
            terminal_ids: &["11", "99"],
            crossing_minutes: Some(10.0),
        },
        Route {
            terminal_ids: &["17", "11"],
            crossing_minutes: Some(0.0),
        },
        Route {
            terminal_ids: &["11", "17"],
            crossing_minutes: Some(30.0),
        },
    ];
    let mut samples = 0;
    let output = project(
        input(&[0.0, -0.0], &cancellations, &routes),
        &Offsets,
        || {
            samples += 1;
            (time as i64 * 1000) + i64::from(samples - 1) * 60_000 + i64::from(samples - 1)
        },
        25,
    )
    .unwrap();
    assert_eq!(samples, 2);
    let [existing, coalesced, later] = &output.slots[..] else {
        unreachable!()
    };
    assert_eq!(existing.origin, Origin::Existing(1));
    assert!(existing.metadata.is_none());
    assert_eq!(coalesced.origin, Origin::Synthetic(1));
    assert_eq!(coalesced.last_cancellation, Some(2));
    let meta = coalesced.metadata.unwrap();
    assert_eq!(meta.arrival_time, None);
    assert_eq!(meta.position.unwrap().to_bits(), (-0.0f64).to_bits());
    assert_eq!(&meta.wuid, b"CCC-08-09");
    assert_eq!(meta.mate_id, "11");
    assert!(!meta.has_passed);
    assert!(meta.allows_passengers && meta.allows_vehicles);
    assert!(later.metadata.unwrap().has_passed);
}

// keep negative and fractional crossing times instead of applying a positivity rule
#[test]
fn matches_numeric_arrival_projection() {
    let cancellations = [cancel(100.5, None, None, None)];
    let routes = [Route {
        terminal_ids: &["17", "11"],
        crossing_minutes: Some(-0.25),
    }];
    let output = project(input(&[], &cancellations, &routes), &Offsets, || 100_500, 8).unwrap();
    assert_eq!(output.slots[0].metadata.unwrap().arrival_time, Some(85.5));
    assert!(!output.slots[0].metadata.unwrap().has_passed);
}

// use the local hour and minute, preserving the observed literal CCC
#[test]
fn projects_pacific_fold_and_fractional_clock_edges() {
    let pacific = Zone::Named("America/Los_Angeles");
    assert_eq!(
        wuid(&Offsets, pacific, 1_730_622_600_000.0),
        Ok(*b"CCC-01-30")
    );
    assert_eq!(
        wuid(&Offsets, pacific, 1_730_626_200_000.0),
        Ok(*b"CCC-01-30")
    );
    assert_eq!(wuid(&Offsets, UTC, -0.5), Ok(*b"CCC-00-00"));
    assert_eq!(wuid(&Offsets, UTC, -1.5), Ok(*b"CCC-23-59"));
    assert_eq!(
        wuid(&Offsets, Zone::Named("not available"), 0.0),
        Err(Error::MissingOffset)
    );
}

// prevent typed local limits from constructing a partial projection
#[test]
fn distinguishes_bounds_and_unsupported_timestamps() {
    let cancellations = [cancel(2.0, None, None, None)];
    assert!(matches!(
        project(input(&[], &cancellations, &[]), &Offsets, || 0, 3),
        Err(Error::Limit)
    ));
    assert!(matches!(
        project(input(&[f64::NAN], &[], &[]), &Offsets, || 0, 8),
        Err(Error::Plan(wsf_tide_schedule::Error::NonFiniteTime))
    ));
    assert_eq!(wuid(&Offsets, UTC, f64::MAX), Err(Error::Time));
}
