//! Pure live-capacity placeholder classification with an injected rollout gate.

pub const CAPACITY_REPORT_STALE_SECONDS: f64 = 30.0 * 60.0;
pub const LEGACY_EARLY_PLACEHOLDER_CAPACITY_HOURS: f64 = 4.0;

/// Select the current durable reporting classifier without reading process state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityReportingGate {
    Off,
    On,
}

/// Carry only crossing fields consulted by the pure capacity classifiers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapacityReportingCrossing {
    pub capacity_report_updated_at_seconds: Option<f64>,
    pub capacity_reporting_started_at_seconds: Option<f64>,
    pub drive_up_capacity: f64,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<f64>,
}

/// Name the common callable shape returned by the source selector.
pub type UninformativeFullLiveCapacityClassifier =
    fn(Option<&CapacityReportingCrossing>, f64, f64, f64) -> bool;

/// Add drive-up and nullable reservable space with JavaScript nullish semantics.
fn available_capacity(crossing: &CapacityReportingCrossing) -> f64 {
    crossing.drive_up_capacity + crossing.reservable_capacity.unwrap_or(0.0)
}

/// Preserve missing, falsey, future, and strict thirty-minute report freshness.
fn has_stale_capacity_report(crossing: &CapacityReportingCrossing, now_seconds: f64) -> bool {
    let Some(updated_at_seconds) = crossing.capacity_report_updated_at_seconds else {
        return true;
    };
    // JavaScript treats zero and NaN timestamps as missing at this guard
    if updated_at_seconds == 0.0 || updated_at_seconds.is_nan() {
        return true;
    }
    now_seconds - updated_at_seconds > CAPACITY_REPORT_STALE_SECONDS
}

/// Apply the shared existence, future-sailing, and cancellation guards.
fn should_classify_full_live_capacity(
    crossing: Option<&CapacityReportingCrossing>,
    slot_time_seconds: f64,
    now_seconds: f64,
) -> bool {
    let Some(crossing) = crossing else {
        return false;
    };
    // passed sailings never classify live capacity as a future placeholder
    if slot_time_seconds <= now_seconds {
        return false;
    }
    // cancelled sailings preserve their live values for disruption handling
    if crossing.is_cancelled {
        return false;
    }
    true
}

/// Preserve the pre-rollout four-hour placeholder and stale-report behavior.
pub fn is_uninformative_full_live_capacity_legacy(
    crossing: Option<&CapacityReportingCrossing>,
    slot_time_seconds: f64,
    now_seconds: f64,
    total_capacity: f64,
) -> bool {
    // shared guards precede every capacity or timestamp read
    if !should_classify_full_live_capacity(crossing, slot_time_seconds, now_seconds) {
        return false;
    }
    let crossing = crossing.expect("shared guard proves crossing presence");
    let hours_until_departure = (slot_time_seconds - now_seconds) / (60.0 * 60.0);
    let full = available_capacity(crossing) >= total_capacity;
    // an exact four-hour full report remains informative under legacy behavior
    if full && hours_until_departure > LEGACY_EARLY_PLACEHOLDER_CAPACITY_HOURS {
        return true;
    }
    full && has_stale_capacity_report(crossing, now_seconds)
}

/// Classify full capacity through durable reporting-start state and freshness.
pub fn is_uninformative_full_live_capacity_stateful(
    crossing: Option<&CapacityReportingCrossing>,
    slot_time_seconds: f64,
    now_seconds: f64,
    total_capacity: f64,
) -> bool {
    // shared guards precede every capacity or timestamp read
    if !should_classify_full_live_capacity(crossing, slot_time_seconds, now_seconds) {
        return false;
    }
    let crossing = crossing.expect("shared guard proves crossing presence");
    // partial reports remain informative even when their timestamp is stale
    if available_capacity(crossing) < total_capacity {
        return false;
    }
    let reporting_started = crossing
        .capacity_reporting_started_at_seconds
        .is_some_and(f64::is_finite);
    // missing, infinite, or NaN start state identifies a never-started placeholder
    if !reporting_started {
        return true;
    }
    has_stale_capacity_report(crossing, now_seconds)
}

/// Return the independent legacy or stateful classifier selected by the gate.
pub const fn select_uninformative_full_live_capacity_classifier(
    gate: CapacityReportingGate,
) -> UninformativeFullLiveCapacityClassifier {
    match gate {
        CapacityReportingGate::On => is_uninformative_full_live_capacity_stateful,
        CapacityReportingGate::Off => is_uninformative_full_live_capacity_legacy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORECAST_SOURCE: &str = include_str!("../../../server/lib/forecast.ts");
    const NODE_ORACLE: &str = include_str!("forecast_capacity_reporting_oracle.cjs");
    const NOW: f64 = 1_750_000_000.0;

    /// Construct one default full, fresh, established live crossing.
    fn crossing() -> CapacityReportingCrossing {
        CapacityReportingCrossing {
            capacity_report_updated_at_seconds: Some(NOW - 60.0),
            capacity_reporting_started_at_seconds: Some(NOW - 7_200.0),
            drive_up_capacity: 120.0,
            is_cancelled: false,
            reservable_capacity: Some(0.0),
        }
    }

    /// Bind strict thresholds, finite reporting state, and selector branches to source.
    #[test]
    fn source_contract_preserves_current_classifier_boundaries() {
        assert!(FORECAST_SOURCE.contains("const CAPACITY_REPORT_STALE_SECONDS = 30 * 60"));
        assert!(FORECAST_SOURCE.contains("const LEGACY_EARLY_PLACEHOLDER_CAPACITY_HOURS = 4"));
        assert!(FORECAST_SOURCE.contains("hoursUntilDeparture >"));
        assert!(FORECAST_SOURCE.contains("reportAgeSeconds > CAPACITY_REPORT_STALE_SECONDS"));
        assert!(
            FORECAST_SOURCE.contains("!Number.isFinite(liveCrossing.capacityReportingStartedAt)")
        );
        assert!(FORECAST_SOURCE.contains("gate === \"on\""));
        assert!(NODE_ORACLE.contains("forecast capacity reporting oracle: 16 cases passed"));
    }

    /// Preserve the legacy four-hour and strict report-age thresholds.
    #[test]
    fn legacy_thresholds_match_pre_rollout_behavior() {
        let current = crossing();
        assert!(!is_uninformative_full_live_capacity_legacy(
            Some(&current),
            NOW + 4.0 * 3_600.0,
            NOW,
            120.0,
        ));
        assert!(is_uninformative_full_live_capacity_legacy(
            Some(&current),
            NOW + 4.0 * 3_600.0 + 1.0,
            NOW,
            120.0,
        ));

        let exact_stale_boundary = CapacityReportingCrossing {
            capacity_report_updated_at_seconds: Some(NOW - 1_800.0),
            ..current
        };
        assert!(!is_uninformative_full_live_capacity_legacy(
            Some(&exact_stale_boundary),
            NOW + 1_800.0,
            NOW,
            120.0,
        ));
        let stale = CapacityReportingCrossing {
            capacity_report_updated_at_seconds: Some(NOW - 1_801.0),
            ..current
        };
        assert!(is_uninformative_full_live_capacity_legacy(
            Some(&stale),
            NOW + 1_800.0,
            NOW,
            120.0,
        ));
    }

    /// Preserve partial, outlier, absent, future, and falsey reporting states.
    #[test]
    fn stateful_reporting_distinguishes_capacity_and_freshness_states() {
        let current = crossing();
        let never_started = CapacityReportingCrossing {
            capacity_reporting_started_at_seconds: None,
            ..current
        };
        assert!(is_uninformative_full_live_capacity_stateful(
            Some(&never_started),
            NOW + 900.0,
            NOW,
            120.0,
        ));
        let partial_stale = CapacityReportingCrossing {
            capacity_report_updated_at_seconds: None,
            drive_up_capacity: 119.0,
            ..current
        };
        assert!(!is_uninformative_full_live_capacity_stateful(
            Some(&partial_stale),
            NOW + 900.0,
            NOW,
            120.0,
        ));
        let above_maximum = CapacityReportingCrossing {
            capacity_reporting_started_at_seconds: None,
            drive_up_capacity: 121.0,
            ..current
        };
        assert!(is_uninformative_full_live_capacity_stateful(
            Some(&above_maximum),
            NOW + 900.0,
            NOW,
            120.0,
        ));
        let absent_update = CapacityReportingCrossing {
            capacity_report_updated_at_seconds: None,
            ..current
        };
        assert!(is_uninformative_full_live_capacity_stateful(
            Some(&absent_update),
            NOW + 900.0,
            NOW,
            120.0,
        ));
        let future_update = CapacityReportingCrossing {
            capacity_report_updated_at_seconds: Some(NOW + 60.0),
            ..current
        };
        assert!(!is_uninformative_full_live_capacity_stateful(
            Some(&future_update),
            NOW + 900.0,
            NOW,
            120.0,
        ));
        let falsey_update = CapacityReportingCrossing {
            capacity_report_updated_at_seconds: Some(0.0),
            ..current
        };
        assert!(is_uninformative_full_live_capacity_stateful(
            Some(&falsey_update),
            NOW + 900.0,
            NOW,
            120.0,
        ));
    }

    /// Preserve shared guards and inject the gate without any environment lookup.
    #[test]
    fn selector_keeps_off_legacy_and_on_stateful_distinct() {
        let never_started = CapacityReportingCrossing {
            capacity_reporting_started_at_seconds: None,
            ..crossing()
        };
        let off = select_uninformative_full_live_capacity_classifier(CapacityReportingGate::Off);
        let on = select_uninformative_full_live_capacity_classifier(CapacityReportingGate::On);
        assert!(!off(Some(&never_started), NOW + 1_800.0, NOW, 120.0));
        assert!(on(Some(&never_started), NOW + 1_800.0, NOW, 120.0));
        assert!(!on(None, NOW + 1_800.0, NOW, 120.0));
        assert!(!on(Some(&never_started), NOW, NOW, 120.0));
        let cancelled = CapacityReportingCrossing {
            is_cancelled: true,
            ..never_started
        };
        assert!(!on(Some(&cancelled), NOW + 1_800.0, NOW, 120.0));
    }
}
