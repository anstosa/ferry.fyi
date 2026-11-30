use super::*;

const FALL_2026: i64 = 1_793_523_600_000;
const SPRING_2026: i64 = 1_772_964_000_000;

/// Construct the stateless reviewed authority for one assertion group.
fn zones() -> ReviewedPublicForecastNamedZones {
    ReviewedPublicForecastNamedZones
}

/// Match installed aliases without making the spelling case-sensitive.
#[test]
fn installed_pacific_and_utc_aliases_match_the_reviewed_evidence() {
    let mut zones = zones();
    // check both sides of the real spring and fall transition instants
    for (instant, expected) in [
        (SPRING_2026 - 1, -28_800),
        (SPRING_2026, -25_200),
        (FALL_2026 - 1, -25_200),
        (FALL_2026, -28_800),
    ] {
        assert_eq!(
            zones.offset_seconds("america/los_angeles", instant),
            Ok(Some(expected))
        );
    }
    // every reviewed alias follows the same Pacific transition owner
    for alias in ["US/Pacific", "us/pacific-new", "PST"] {
        assert_eq!(zones.offset_seconds(alias, SPRING_2026), Ok(Some(-25_200)));
    }
    // installed UTC aliases remain fixed regardless of the supplied instant
    for alias in [
        "utc",
        "Etc/UCT",
        "universal",
        "Etc/Zulu",
        "GMT",
        "etc/gmt0",
        "Greenwich",
    ] {
        assert_eq!(zones.offset_seconds(alias, i64::MIN), Ok(Some(0)));
    }
}

/// Match IANA's reversed Etc/GMT signs and asymmetric installed bounds.
#[test]
fn fixed_etc_gmt_aliases_are_bounded_and_authoritative() {
    let mut zones = zones();
    assert_eq!(zones.offset_seconds("Etc/GMT+0", 0), Ok(Some(0)));
    assert_eq!(zones.offset_seconds("etc/gmt+12", 0), Ok(Some(-43_200)));
    assert_eq!(zones.offset_seconds("ETC/GMT-14", 0), Ok(Some(50_400)));
    // malformed and out-of-range members are known absent from this closed family
    for name in [
        "Etc/GMT+13",
        "Etc/GMT-15",
        "Etc/GMT+01",
        "Etc/GMT-01",
        "Etc/GMT+1x",
    ] {
        assert_eq!(zones.offset_seconds(name, 0), Ok(None));
    }
}

/// Fail closed for unknown names and times before the available Pacific evidence.
#[test]
fn other_named_zones_and_unreviewed_pacific_time_are_explicit() {
    let mut zones = zones();
    assert_eq!(
        zones.offset_seconds("Europe/Paris", 0),
        Err(PublicForecastNamedZoneError::UnsupportedNamedTimeZone)
    );
    assert_eq!(
        zones.offset_seconds("SystemV/PST8PDT", 0),
        Err(PublicForecastNamedZoneError::UnsupportedNamedTimeZone)
    );
    assert_eq!(
        zones.offset_seconds("éééé", 0),
        Err(PublicForecastNamedZoneError::UnsupportedNamedTimeZone)
    );
    assert_eq!(
        zones.offset_seconds("PST", REVIEWED_START_MILLIS - 1),
        Err(PublicForecastNamedZoneError::CalendarEvidence(
            ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence
        ))
    );
    assert_eq!(
        reviewed_public_pacific_offset(REVIEWED_END_MILLIS),
        Err(PublicForecastNamedZoneError::CalendarEvidence(
            ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence
        ))
    );
}

/// Check the installed Luxon offsets on both sides of the pinned continuation transitions.
#[test]
fn pacific_tzif_continuation_preserves_transition_sides_and_time_clip() {
    assert_eq!(
        gregorian_month_start(FIRST_CONTINUATION_YEAR, 1) * MILLIS_PER_DAY,
        REVIEWED_END_MILLIS
    );
    let mut zones = zones();
    // freeze installed America/Los_Angeles offset witnesses around each transition
    for (millis, seconds) in [
        (REVIEWED_END_MILLIS, -28_800),
        (2_152_173_599_999, -28_800),
        (2_152_173_600_000, -25_200),
        (2_172_733_199_999, -25_200),
        (2_172_733_200_000, -28_800),
        (LUXON_MAX_MILLIS as i64, -25_200),
    ] {
        assert_eq!(
            zones.offset_seconds("America/Los_Angeles", millis),
            Ok(Some(seconds))
        );
    }
}
