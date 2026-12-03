use super::*;

const CAP: usize = 256;

#[test]
// collapse only ecmascript spaces and enforce the raw byte ceiling
fn normalization_preserves_the_source_boundary() {
    let spaces = "\u{9}\u{a}\u{b}\u{c}\u{d} \u{a0}\u{1680}\u{2000}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";
    assert_eq!(
        normalize(&format!("{spaces}Port{spaces}Townsend{spaces}"), CAP),
        Ok("Port Townsend".into())
    );
    assert_eq!(
        normalize("a\u{85}\u{200b}b", CAP),
        Ok("a\u{85}\u{200b}b".into())
    );
    assert_eq!(normalize("  ", 2), Ok(String::new()));
    assert_eq!(normalize("\u{a0}", 1), Err(Error::ByteLimit));
}

#[test]
// preserve first-match ascii word boundaries and the zero-year guard
fn year_matches_the_javascript_capture_order() {
    assert_eq!(year("Tidal cancellations 2026"), Some(2026));
    assert_eq!(year("é2024é"), Some(2024));
    assert_eq!(year("x2024 2025"), Some(2025));
    assert_eq!(year("20240 2025"), Some(2025));
    assert_eq!(year("0000 then 2025"), None);
    assert_eq!(year("_2025"), None);
}

#[test]
// retain greedy captures and leave calendar validity to later composition
fn month_day_matches_without_calendar_filtering() {
    assert_eq!(month_day("Date 12/31 suffix"), Some((12, 31)));
    assert_eq!(month_day("é1/2é"), Some((1, 2)));
    assert_eq!(month_day("00/99"), Some((0, 99)));
    assert_eq!(month_day("x1/2 03/04"), Some((3, 4)));
    assert_eq!(month_day("1/234 5/6"), Some((5, 6)));
    assert_eq!(month_day("123/4"), None);
}

#[test]
// apply only the anchored grammar and the source am-pm arithmetic
fn clock_preserves_out_of_range_values() {
    assert_eq!(clock("1:02", false), Some((1, 2)));
    assert_eq!(clock("1:02", true), Some((13, 2)));
    assert_eq!(clock("12:00", false), Some((0, 0)));
    assert_eq!(clock("12:00", true), Some((12, 0)));
    assert_eq!(clock("00:99", true), Some((12, 99)));
    assert_eq!(clock("99:99", true), Some((99, 99)));
    assert_eq!(clock(" 1:02", false), None);
    assert_eq!(clock("1:2", false), None);
}

#[test]
// borrow only the first exact numeric vessel parameter capture
fn vessel_id_matches_the_resolved_href_regex() {
    assert_eq!(vessel_id("https://x.test/?VESSEL_ID=003&x=1"), Some("003"));
    assert_eq!(
        vessel_id("https://x.test/?x=1&vessel_id=12tail"),
        Some("12")
    );
    assert_eq!(vessel_id("https://x.test/#?vessel_id=8"), Some("8"));
    assert_eq!(vessel_id("https://x.test/vessel_id=7"), None);
    assert_eq!(vessel_id("https://x.test/?vessel_id="), None);
    assert_eq!(vessel_id("https://x.test/?vessel_id=１２"), None);
}

#[test]
// distinguish omitted positions from present javascript numeric results
fn vessel_position_uses_shared_number_coercion() {
    assert_eq!(vessel_position("", CAP), Ok(None));
    assert_eq!(vessel_position("03", CAP), Ok(Some(3.0)));
    assert_eq!(vessel_position("0x10", CAP), Ok(Some(16.0)));
    assert!(
        vessel_position("not numeric", CAP)
            .unwrap()
            .is_some_and(f64::is_nan)
    );
    assert_eq!(
        vessel_position("123", 2),
        Err(Error::Number(js_string_number::Error::InputLimit))
    );
}
