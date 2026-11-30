use crate::jobs::{
    forecast_demand_shock_signal::ForecastDemandShockPow2Port,
    forecast_v8_pow2::{ForecastV8Pow2, pow2},
};

/// Require exact binary64 results at the known native-Rust divergence points.
#[test]
fn matches_observed_one_ulp_divergences() {
    let cases = [
        (-1179.0 / 5400.0, 0x3feb_817f_7df7_4cd7),
        (-82.0 / 604800.0, 0x3fef_ff3a_ec29_4d9f),
        (-7373.0 / 15552000.0, 0x3fef_fd4e_f6bf_8d23),
    ];
    // compare complete payloads instead of approximate values
    for (exponent, expected) in cases {
        assert_eq!(pow2(exponent).to_bits(), expected);
    }
}

/// Require exact nonfinite, signed-zero and folded V8 boundaries.
#[test]
fn preserves_v8_exceptional_boundaries() {
    let cases = [
        (0.0, 0x3ff0_0000_0000_0000),
        (-0.0, 0x3ff0_0000_0000_0000),
        (0.5, 0x3ff6_a09e_667f_3bcd),
        (2.0, 0x4010_0000_0000_0000),
        (f64::INFINITY, 0x7ff0_0000_0000_0000),
        (f64::NEG_INFINITY, 0x0000_0000_0000_0000),
        (f64::from_bits(0x7ff0_0000_0000_0001), 0x7ff8_0000_0000_0000),
        (f64::from_bits(0xfff8_0000_0000_0042), 0x7ff8_0000_0000_0000),
    ];
    // preserve every pinned exceptional payload
    for (exponent, expected) in cases {
        assert_eq!(pow2(exponent).to_bits(), expected);
    }
}

/// Require correct normal-to-subnormal and underflow reconstruction.
#[test]
fn preserves_subnormal_output_boundaries() {
    let cases = [
        (-1022.0, 0x0010_0000_0000_0000),
        (-1023.0, 0x0008_0000_0000_0000),
        (-1073.0, 0x0000_0000_0000_0002),
        (-1074.0, 0x0000_0000_0000_0001),
        (-1075.0, 0x0000_0000_0000_0000),
    ];
    // compare the exact gradual-underflow sequence
    for (exponent, expected) in cases {
        assert_eq!(pow2(exponent).to_bits(), expected);
    }
}

/// Require the concrete port to satisfy the existing forecast injection boundary.
#[test]
fn implements_forecast_pow2_port() {
    let mut port = ForecastV8Pow2;
    assert_eq!(port.pow2(-0.5).to_bits(), 0x3fe6_a09e_667f_3bcd);
}
