use super::*;

/// Valid Date.getTime() values retain the exact TimeClip boundaries.
#[test]
fn date_timeclip_boundary() {
    assert_eq!(
        JavaScriptDateInstant::from_date_value(8_640_000_000_000_000.0).epoch_milliseconds(),
        Some(8_640_000_000_000_000)
    );
    assert_eq!(
        JavaScriptDateInstant::from_date_value(-8_640_000_000_000_000.0).epoch_milliseconds(),
        Some(-8_640_000_000_000_000)
    );
    assert_eq!(
        JavaScriptDateInstant::from_date_value(f64::NAN).epoch_milliseconds(),
        None
    );
    assert_eq!(
        JavaScriptDateInstant::from_date_value(8_640_000_000_000_001.0).epoch_milliseconds(),
        None
    );
    assert_eq!(
        JavaScriptDateInstant::from_date_value(1.5).epoch_milliseconds(),
        None
    );
}

/// The refresh window literals retain exact Pacific civil-time classes.
#[test]
fn refresh_window_literal_domain() {
    assert_eq!(
        SsrRefreshWindowClassification::parse("03:00"),
        Some(SsrRefreshWindowClassification::Value0300)
    );
    assert_eq!(
        SsrRefreshWindowClassification::parse("15:00"),
        Some(SsrRefreshWindowClassification::Value1500)
    );
    assert_eq!(SsrRefreshWindowClassification::parse("03:01"), None);
}
