//! Exact live/historical capacity blending with preserved historical custody.

use super::forecast_capacity_reporting::{
    CapacityReportingCrossing, CapacityReportingGate,
    select_uninformative_full_live_capacity_classifier,
};

/// Carry the forecast-owned numeric capacity pair produced by live or blended paths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastCapacityPair {
    pub drive_up_capacity: f64,
    pub reservable_capacity: Option<f64>,
}

/// Project capacity fields from a complete caller-owned historical estimate.
pub trait ForecastHistoricalCapacity {
    /// Return the historical drive-up capacity without cloning the estimate.
    fn drive_up_capacity(&self) -> f64;

    /// Return the nullable historical reservable capacity.
    fn reservable_capacity(&self) -> Option<f64>;
}

/// Preserve historical object identity on fallback and project only newly created pairs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForecastCapacityBlend<'a, Historical> {
    Blended(ForecastCapacityPair),
    Historical(&'a Historical),
    Live(ForecastCapacityPair),
    None,
}

/// Reproduce JavaScript Math.round including negative-zero and positive-tie behavior.
fn javascript_math_round(input: f64) -> f64 {
    // non-finite, integral, and signed-zero values are already rounded
    if !input.is_finite() || input == 0.0 || input.fract() == 0.0 {
        return input;
    }
    let lower = input.floor();
    let rounded = if input - lower < 0.5 {
        lower
    } else {
        lower + 1.0
    };
    // JavaScript retains negative zero for negative values rounding to zero
    if rounded == 0.0 && input.is_sign_negative() {
        return -0.0;
    }
    rounded
}

/// Apply the shared default round helper's binary64 epsilon adjustment.
pub fn round_forecast_capacity(input: f64) -> f64 {
    javascript_math_round(input + f64::EPSILON)
}

/// Reproduce JavaScript Math.min NaN and signed-zero behavior for two values.
fn javascript_math_min(left: f64, right: f64) -> f64 {
    // JavaScript propagates NaN instead of selecting the other operand
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // either negative zero wins when both operands compare equal to zero
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    if left < right { left } else { right }
}

/// Select the source's exact profile from injected DateTime epoch milliseconds.
pub fn forecast_live_capacity_weight(slot_time_milliseconds: f64, now_milliseconds: f64) -> f64 {
    let hours_until_departure =
        (slot_time_milliseconds - now_milliseconds) / (60.0 * 60.0 * 1_000.0);
    // imminent sailings use eighty percent live capacity through thirty minutes
    if hours_until_departure <= 0.5 {
        return 0.8;
    }
    // near-term sailings use sixty-five percent live capacity through two hours
    if hours_until_departure <= 2.0 {
        return 0.65;
    }
    0.45
}

/// Blend one live crossing from epoch milliseconds while preserving fallback custody.
pub fn blend_forecast_capacity<'a, Historical>(
    historical: Option<&'a Historical>,
    crossing: Option<&CapacityReportingCrossing>,
    slot_time_milliseconds: f64,
    now_milliseconds: f64,
    total_capacity: f64,
    gate: CapacityReportingGate,
) -> ForecastCapacityBlend<'a, Historical>
where
    Historical: ForecastHistoricalCapacity,
{
    let classifier = select_uninformative_full_live_capacity_classifier(gate);
    let slot_time_seconds = slot_time_milliseconds / 1_000.0;
    let now_seconds = now_milliseconds / 1_000.0;
    // stateful mode always suppresses placeholders while legacy requires history
    if (gate == CapacityReportingGate::On || historical.is_some())
        && classifier(crossing, slot_time_seconds, now_seconds, total_capacity)
    {
        return match historical {
            Some(historical) => ForecastCapacityBlend::Historical(historical),
            None => ForecastCapacityBlend::None,
        };
    }
    // absent live data falls back to the complete historical object or null
    let Some(crossing) = crossing else {
        return match historical {
            Some(historical) => ForecastCapacityBlend::Historical(historical),
            None => ForecastCapacityBlend::None,
        };
    };
    let live = ForecastCapacityPair {
        drive_up_capacity: crossing.drive_up_capacity,
        reservable_capacity: crossing.reservable_capacity,
    };
    // live-only output retains nullable reservable capacity without projection loss
    let Some(historical) = historical else {
        return ForecastCapacityBlend::Live(live);
    };
    let live_weight = forecast_live_capacity_weight(slot_time_milliseconds, now_milliseconds);
    let history_weight = 1.0 - live_weight;
    let drive_up_capacity = javascript_math_min(
        live.drive_up_capacity,
        round_forecast_capacity(
            live.drive_up_capacity * live_weight + historical.drive_up_capacity() * history_weight,
        ),
    );
    let live_reservable = live.reservable_capacity.unwrap_or(0.0);
    let historical_reservable = historical.reservable_capacity().unwrap_or(0.0);
    let reservable_capacity = javascript_math_min(
        live_reservable,
        round_forecast_capacity(
            live_reservable * live_weight + historical_reservable * history_weight,
        ),
    );
    ForecastCapacityBlend::Blended(ForecastCapacityPair {
        drive_up_capacity,
        reservable_capacity: Some(reservable_capacity),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORECAST_SOURCE: &str = include_str!("../../../server/lib/forecast.ts");
    const MATH_SOURCE: &str = include_str!("../../../shared/lib/math.ts");
    const NODE_ORACLE: &str = include_str!("forecast_capacity_blend_oracle.cjs");
    const NOW_MS: f64 = 1_750_000_000_000.0;
    const NOW_SECONDS: f64 = NOW_MS / 1_000.0;

    /// Retain extra historical fields to prove fallback object custody.
    #[derive(Debug, PartialEq)]
    struct HistoricalEstimate {
        drive_up_capacity: f64,
        label: &'static str,
        reservable_capacity: Option<f64>,
    }

    impl ForecastHistoricalCapacity for HistoricalEstimate {
        /// Project the historical drive-up field only when a blend is required.
        fn drive_up_capacity(&self) -> f64 {
            self.drive_up_capacity
        }

        /// Project the nullable historical reservation field only for a blend.
        fn reservable_capacity(&self) -> Option<f64> {
            self.reservable_capacity
        }
    }

    /// Construct one established fresh live crossing with explicit capacities.
    fn crossing(
        drive_up_capacity: f64,
        reservable_capacity: Option<f64>,
    ) -> CapacityReportingCrossing {
        CapacityReportingCrossing {
            capacity_report_updated_at_seconds: Some(NOW_SECONDS - 60.0),
            capacity_reporting_started_at_seconds: Some(NOW_SECONDS - 7_200.0),
            drive_up_capacity,
            is_cancelled: false,
            reservable_capacity,
        }
    }

    /// Bind weight thresholds, source guards, min, and shared rounding to current files.
    #[test]
    fn source_contract_preserves_blend_and_round_boundaries() {
        assert!(FORECAST_SOURCE.contains("if (hoursUntilDeparture <= 0.5)"));
        assert!(FORECAST_SOURCE.contains("if (hoursUntilDeparture <= 2)"));
        assert!(FORECAST_SOURCE.contains("const historyWeight = 1 - liveWeight"));
        assert!(FORECAST_SOURCE.contains("Math.min("));
        assert!(MATH_SOURCE.contains("Math.round((input + Number.EPSILON) * scale) / scale"));
        assert!(NODE_ORACLE.contains("forecast capacity blend oracle: 16 cases passed"));
    }

    /// Preserve both inclusive weight thresholds and every outer profile region.
    #[test]
    fn live_weight_uses_exact_inclusive_thresholds() {
        assert_eq!(forecast_live_capacity_weight(NOW_MS - 1.0, NOW_MS), 0.8);
        let exact_imminent_boundary = NOW_MS + 1_800_000.0;
        assert_eq!(
            forecast_live_capacity_weight(exact_imminent_boundary, NOW_MS),
            0.8
        );
        assert_eq!(
            forecast_live_capacity_weight(exact_imminent_boundary + 1.0, NOW_MS),
            0.65
        );
        assert_eq!(
            forecast_live_capacity_weight(NOW_MS + 7_200_000.0, NOW_MS),
            0.65
        );
        assert_eq!(
            forecast_live_capacity_weight(NOW_MS + 7_200_001.0, NOW_MS),
            0.45
        );
    }

    /// Preserve JavaScript positive ties, negative ties, signed zero, and NaN.
    #[test]
    fn default_round_matches_javascript_binary64_policy() {
        assert_eq!(round_forecast_capacity(2.5), 3.0);
        assert_eq!(round_forecast_capacity(-1.5), -1.0);
        assert_eq!(round_forecast_capacity(2.499_999_999_999_999_6), 3.0);
        assert_eq!(
            round_forecast_capacity(-0.5).to_bits(),
            (-0.0_f64).to_bits()
        );
        assert!(round_forecast_capacity(f64::NAN).is_nan());
        assert_eq!(round_forecast_capacity(f64::INFINITY), f64::INFINITY);
    }

    /// Preserve complete historical identity and gate-dependent placeholder fallback.
    #[test]
    fn placeholder_and_absent_paths_keep_historical_custody() {
        let historical = HistoricalEstimate {
            drive_up_capacity: 40.0,
            label: "complete historical estimate",
            reservable_capacity: Some(5.0),
        };
        let never_started = CapacityReportingCrossing {
            capacity_reporting_started_at_seconds: None,
            ..crossing(120.0, Some(0.0))
        };
        let stateful = blend_forecast_capacity(
            Some(&historical),
            Some(&never_started),
            NOW_MS + 1_800_000.0,
            NOW_MS,
            120.0,
            CapacityReportingGate::On,
        );
        let ForecastCapacityBlend::Historical(retained) = stateful else {
            panic!("stateful placeholder must preserve historical custody")
        };
        assert!(std::ptr::eq(retained, &historical));
        assert_eq!(retained.label, "complete historical estimate");

        assert_eq!(
            blend_forecast_capacity::<HistoricalEstimate>(
                None,
                Some(&never_started),
                NOW_MS + 1_800_000.0,
                NOW_MS,
                120.0,
                CapacityReportingGate::On,
            ),
            ForecastCapacityBlend::None
        );
        assert_eq!(
            blend_forecast_capacity(
                Some(&historical),
                None,
                NOW_MS + 1_800_000.0,
                NOW_MS,
                120.0,
                CapacityReportingGate::Off,
            ),
            ForecastCapacityBlend::Historical(&historical)
        );
        assert_eq!(
            blend_forecast_capacity::<HistoricalEstimate>(
                None,
                Some(&never_started),
                NOW_MS + 1_800_000.0,
                NOW_MS,
                120.0,
                CapacityReportingGate::Off,
            ),
            ForecastCapacityBlend::Live(ForecastCapacityPair {
                drive_up_capacity: 120.0,
                reservable_capacity: Some(0.0),
            })
        );
    }

    /// Blend nullable fields, cap at live values, and propagate source NaN policy.
    #[test]
    fn blend_projects_only_new_capacity_pairs() {
        let historical = HistoricalEstimate {
            drive_up_capacity: 40.0,
            label: "history",
            reservable_capacity: None,
        };
        assert_eq!(
            blend_forecast_capacity(
                Some(&historical),
                Some(&crossing(80.0, Some(20.0))),
                NOW_MS + 3_600_000.0,
                NOW_MS,
                120.0,
                CapacityReportingGate::On,
            ),
            ForecastCapacityBlend::Blended(ForecastCapacityPair {
                drive_up_capacity: 66.0,
                reservable_capacity: Some(13.0),
            })
        );
        assert_eq!(
            blend_forecast_capacity(
                Some(&HistoricalEstimate {
                    drive_up_capacity: 200.0,
                    label: "higher history",
                    reservable_capacity: Some(40.0),
                }),
                Some(&crossing(80.0, None)),
                NOW_MS + 3_600_000.0,
                NOW_MS,
                120.0,
                CapacityReportingGate::On,
            ),
            ForecastCapacityBlend::Blended(ForecastCapacityPair {
                drive_up_capacity: 80.0,
                reservable_capacity: Some(0.0),
            })
        );

        let nan = blend_forecast_capacity(
            Some(&historical),
            Some(&crossing(f64::NAN, Some(20.0))),
            NOW_MS + 3_600_000.0,
            NOW_MS,
            120.0,
            CapacityReportingGate::Off,
        );
        let ForecastCapacityBlend::Blended(pair) = nan else {
            panic!("NaN live input remains on the source blend path")
        };
        assert!(pair.drive_up_capacity.is_nan());
    }
}
