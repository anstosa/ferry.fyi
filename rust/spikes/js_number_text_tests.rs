use super::*;

// assert the exact byte spelling independently of float equality
fn check(input: f64, expected: &str) {
    let formatted = number_to_string(input).unwrap();
    assert_eq!(
        formatted.as_str(),
        expected,
        "bits {:016x}",
        input.to_bits()
    );
}

#[test]
// preserve the javascript special number spellings
fn reserves_one_spelling_for_special_values() {
    check(0.0, "0");
    check(-0.0, "0");
    check(f64::from_bits(0xfff8_1234_0000_0001), "NaN");
    check(f64::INFINITY, "Infinity");
    check(f64::NEG_INFINITY, "-Infinity");
}

#[test]
// pick exact integer notation only inside its established domain
fn exact_integer_path_and_integer_boundary() {
    check(37.0, "37");
    check(-72.0, "-72");
    check(9_007_199_254_740_991.0, "9007199254740991");
    check(9_007_199_254_740_992.0, "9007199254740992");
    check(1_000_000_000_000_000_128.0, "1000000000000000100");
}

#[test]
// apply javascript's plain notation interval rather than rust display cutoffs
fn decimal_notation_boundaries() {
    check(1e-7, "1e-7");
    check(1e-6, "0.000001");
    check(1e20, "100000000000000000000");
    check(1e21, "1e+21");
    check(-5.25e-7, "-5.25e-7");
    check(0.000001234567890123456, "0.000001234567890123456");
}

#[test]
// select the even coefficient when both nearest decimals round trip
fn resolves_a_shortest_midpoint_the_same_way_as_node() {
    check(
        f64::from_bits(0x3e60_0000_0000_0000),
        "2.9802322387695312e-8",
    );
    check(f64::from_bits(0x4300_0000_0000_0002), "562949953421312.2");
    check(f64::from_bits(0x4310_0000_0000_0001), "1125899906842624.2");
}

#[test]
// keep the nearest legal representation at an asymmetric rounding interval
fn does_not_choose_an_out_of_interval_nearest_decimal() {
    let input = f64::from_bits(0x0060_0000_0000_0000);
    assert!(!same_number("7.120236347223044e-307", input));
    check(input, "7.120236347223045e-307");
    check(f64::from_bits(1), "5e-324");
    check(f64::MAX, "1.7976931348623157e+308");
}

#[test]
// keep invalid formatter evidence and capacity failures explicit
fn refuses_noncanonical_formatter_components() {
    assert!(matches!(
        Decimal::scientific("12e3"),
        Err(Error::FormatterContract)
    ));
    assert!(matches!(
        Decimal::scientific("1.e3"),
        Err(Error::FormatterContract)
    ));
    assert!(matches!(
        Decimal::scientific("1e500"),
        Err(Error::FormatterContract)
    ));
    assert!(AsciiNumber::empty().write_str("é").is_err());
}
