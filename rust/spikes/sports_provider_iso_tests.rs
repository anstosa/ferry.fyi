use super::*;

const NOW: i64 = 1_784_162_700_000;

struct Zones;

impl OffsetSource for Zones {
    // keep a fixed pacific offset for isolated parser behavior tests
    fn offset_seconds(&self, zone: &str, _instant_ms: i64) -> Option<i32> {
        (zone == "America/Los_Angeles").then_some(-28_800)
    }
}

impl Lookup for Zones {
    // avoid treating an unknown zone as a valid abbreviation or a default
    fn named_zone<'a>(&self, name: &'a str) -> Result<Option<Zone<'a>>, Error> {
        match name {
            "UTC" => Ok(Some(Zone::FixedSeconds(0))),
            "America/Los_Angeles" => Ok(Some(Zone::Named(name))),
            "Mars/Olympus" => Ok(None),
            _ => Err(Error::UnknownZone),
        }
    }
}

#[test]
// select calendar syntax before an ambiguous four-digit time
fn date_shape_precedes_time_only() {
    assert_eq!(
        decode(&Zones, NOW, "2026"),
        Ok(Start::Millis(1_767_254_400_000))
    );
    assert_eq!(
        decode(&Zones, NOW, "202601"),
        decode(&Zones, NOW, "2026-01-01")
    );
    assert_eq!(decode(&Zones, NOW, "2026-13"), Ok(Start::Invalid));
}

#[test]
// distinguish the independent offset and recognized bracket outcomes
fn bracket_zone_controls_the_absolute_instant() {
    assert_eq!(
        decode(&Zones, NOW, "1970-01-01T00:00:00-08:30[UTC]"),
        Ok(Start::Millis(0))
    );
    assert_eq!(
        decode(&Zones, NOW, "1970-01-01T00:00:00-00:30"),
        Ok(Start::Millis(1_800_000))
    );
    assert_eq!(
        decode(&Zones, NOW, "1970-01-01T00Z[Mars/Olympus]"),
        Ok(Start::Invalid)
    );
    assert_eq!(
        decode(&Zones, NOW, "1970-01-01T00Z[Unknown/Future]"),
        Err(Error::UnknownZone)
    );
}

#[test]
// preserve the arithmetic and accepted punctuation of elapsed clock fields
fn fractions_and_midnight_rollover_match_luxon() {
    assert_eq!(
        decode(&Zones, NOW, "1970-01-01T00:00:00,1234567Z"),
        Ok(Start::Millis(123))
    );
    assert_eq!(
        decode(&Zones, NOW, "1970-01-01T00:00:00.99999999999999999999Z"),
        Ok(Start::Invalid)
    );
    assert_eq!(
        decode(&Zones, NOW, "1970-01-01t2400z"),
        Ok(Start::Millis(DAY_MS))
    );
    assert_eq!(decode(&Zones, NOW, "1970-01-01T24:01Z"), Ok(Start::Invalid));
    assert_eq!(
        decode(&Zones, NOW, "0099-12-31T24:00Z"),
        decode(&Zones, NOW, "0099-12-31T00:00Z")
    );
}

#[test]
// convert ordinal and week addresses through a single civil timeline
fn ordinal_and_week_dates_validate_boundaries() {
    let leap_day = decode(&Zones, NOW, "2024-02-29T12:00Z");
    assert_eq!(decode(&Zones, NOW, "2024060T1200Z"), leap_day);
    assert_eq!(decode(&Zones, NOW, "2024-W09-4T12Z"), leap_day);
    assert_eq!(decode(&Zones, NOW, "2023-366"), Ok(Start::Invalid));
    assert_eq!(decode(&Zones, NOW, "2021-W53-1"), Ok(Start::Invalid));
    assert_eq!(decode(&Zones, NOW, "0000-W00"), decode(&Zones, NOW, "00"));
    assert_eq!(decode(&Zones, NOW, "0000-W00-0"), decode(&Zones, NOW, "00"));
    assert_eq!(decode(&Zones, NOW, "0000-W00-1"), Ok(Start::Invalid));
}

#[test]
// reject whole-input syntax violations without normalizing the text
fn bad_syntax_remains_invalid() {
    // these lexemes must not be trimmed, filled or loosely parsed
    for value in [
        "",
        "2026-01-01\n",
        "T15:20",
        "2026-1-01",
        "2026W08T0545[Bad:]",
    ] {
        assert_eq!(decode(&Zones, NOW, value), Ok(Start::Invalid));
    }
}

#[test]
// keep broken clock input separate from the provider's value
fn unusable_clock_is_typed() {
    assert_eq!(
        decode(&Zones, i64::MAX, "15:45"),
        Err(Error::ReferenceClock)
    );
    assert_eq!(
        decode(&Zones, i64::MAX, "not an iso time"),
        Ok(Start::Invalid)
    );
}
