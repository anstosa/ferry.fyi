use super::*;
use ospi_school_window::Zone;

struct PacificOnly;

impl OffsetSource for PacificOnly {
    // supply a fixed winter offset for small synthetic examples
    fn offset_seconds(&self, zone: &str, _instant_ms: i64) -> Option<i32> {
        (zone == "America/Los_Angeles").then_some(-28_800)
    }
}

#[test]
// start from pacific midnight before applying month and year differences
fn default_uses_seattle_day_and_clamps_month_end() {
    let prepared = resolve(&PacificOnly, 0, None, None).unwrap();
    let window = prepared.window();
    assert_eq!(window.from_date, "1969-11-30");
    assert_eq!(window.from_year, 1969);
    assert_eq!(window.from_ms, -2_736_000_000);
    assert_eq!(window.to_date, "1970-12-31");
    assert_eq!(window.to_year, 1970);
    assert_eq!(window.to_ms, 31_478_400_000);
}

#[test]
// keep each explicit endpoint's original local day and signed instant
fn explicit_offsets_do_not_get_converted_or_reordered() {
    let prepared = resolve(
        &PacificOnly,
        0,
        Some(Zoned {
            millis: 1_001,
            zone: Zone::FixedSeconds(50_400),
        }),
        Some(Zoned {
            millis: 2,
            zone: Zone::FixedSeconds(-28_800),
        }),
    )
    .unwrap();
    let window = prepared.window();
    assert_eq!(
        (window.from_date, window.from_year, window.from_ms),
        ("1970-01-01", 1970, 1_001)
    );
    assert_eq!(
        (window.to_date, window.to_year, window.to_ms),
        ("1969-12-31", 1969, 2)
    );
}

#[test]
// expose the shared expanded iso dates to the sports coordinator
fn extended_years_survive_preparation() {
    let prepared = resolve(
        &PacificOnly,
        0,
        Some(Zoned {
            millis: -62_177_587_200_000,
            zone: Zone::FixedSeconds(0),
        }),
        Some(Zoned {
            millis: 253_423_555_200_000,
            zone: Zone::FixedSeconds(0),
        }),
    )
    .unwrap();
    let window = prepared.window();
    assert_eq!((window.from_year, window.from_date), (-1, "-000001-09-03"));
    assert_eq!((window.to_year, window.to_date), (10000, "+010000-09-03"));
}

#[test]
// cross year zero with calendar months without truncating the negative quotient
fn month_shift_uses_floor_division() {
    let calendar = Calendar::new(&PacificOnly, 0).unwrap();
    let before = Zoned {
        millis: -62_167_219_200_000,
        zone: Zone::FixedSeconds(0),
    };
    assert_eq!(endpoint(&calendar, before).unwrap().date, "0000-01-01");
    let shifted = Zoned {
        millis: calendar.shift_months(before, -1).unwrap(),
        ..before
    };
    assert_eq!(endpoint(&calendar, shifted).unwrap().date, "-000001-12-01");
}

#[test]
// keep an absent named offset distinct from any valid fixed offset
fn missing_explicit_zone_is_an_error() {
    assert_eq!(
        resolve(
            &PacificOnly,
            0,
            None,
            Some(Zoned {
                millis: 0,
                zone: Zone::Named("America/New_York")
            })
        ),
        Err(Error::MissingOffset)
    );
}
