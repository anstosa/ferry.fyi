//! Forecast-only snapshot capture and guarded live-cache merge projection.

use super::forecast_estimate_refresh::{
    ForecastSchedule, ForecastScheduleSnapshot, ForecastSlotSnapshot, apply_forecast_snapshots,
};

/// Capture only forecast-owned slot fields and the schedule source revision.
pub fn create_forecast_snapshots<Estimate: Clone, Tide: Clone, Weather: Clone>(
    schedules: &[ForecastSchedule<Estimate, Tide, Weather>],
) -> Vec<ForecastScheduleSnapshot<Estimate, Tide, Weather>> {
    // preserve source schedule order while projecting only worker-returned fields
    schedules
        .iter()
        .map(|schedule| ForecastScheduleSnapshot {
            key: schedule.key.clone(),
            // preserve source slot order and optional forecast values exactly
            slots: schedule
                .slots
                .iter()
                .map(|slot| ForecastSlotSnapshot {
                    forecast: slot.forecast.clone(),
                    time: slot.time,
                })
                .collect(),
            source_updated_at: schedule.source_updated_at,
        })
        .collect()
}

/// Apply only matching forecast-owned fields through the existing guarded merger.
pub fn merge_forecast_snapshots<Estimate: Clone, Tide: Clone, Weather: Clone>(
    schedules: &mut [ForecastSchedule<Estimate, Tide, Weather>],
    snapshots: &[ForecastScheduleSnapshot<Estimate, Tide, Weather>],
) {
    apply_forecast_snapshots(schedules, snapshots);
}

#[cfg(test)]
mod tests {
    use super::super::forecast_estimate_refresh::{
        ForecastSchedule, ForecastScheduleSnapshot, ForecastSlot, ForecastSlotFields,
        ForecastSlotSnapshot,
    };
    use super::*;

    const FORECAST_SOURCE: &str = include_str!("../../../server/lib/forecastIsolation.ts");
    const NODE_ORACLE: &str = include_str!("forecast_snapshot_merge_oracle.cjs");

    type TestSchedule = ForecastSchedule<&'static str, &'static str, &'static str>;
    type TestSnapshot = ForecastScheduleSnapshot<&'static str, &'static str, &'static str>;

    /// Construct one explicit combination of optional forecast-owned values.
    fn fields(
        estimate: Option<&'static str>,
        tide: Option<&'static str>,
        weather: Option<&'static str>,
    ) -> ForecastSlotFields<&'static str, &'static str, &'static str> {
        ForecastSlotFields {
            estimate,
            tide,
            weather,
        }
    }

    /// Construct one schedule without representing unrelated model-owned fields.
    fn schedule(key: &str, revision: Option<i64>, forecast: &'static str) -> TestSchedule {
        ForecastSchedule {
            forecast_source_updated_at: Some(5),
            key: key.to_owned(),
            slots: vec![
                ForecastSlot {
                    forecast: fields(Some(forecast), Some(forecast), Some(forecast)),
                    time: 100,
                },
                ForecastSlot {
                    forecast: fields(Some("unmatched"), None, Some("retained")),
                    time: 200,
                },
            ],
            source_updated_at: revision,
        }
    }

    /// Bind capture and merge field selection to the current TypeScript helpers.
    #[test]
    fn source_contract_projects_only_forecast_fields_and_exact_guards() {
        assert!(FORECAST_SOURCE.contains("export const createForecastSnapshots"));
        assert!(FORECAST_SOURCE.contains("estimate: slot.estimate"));
        assert!(FORECAST_SOURCE.contains("tide: slot.tide"));
        assert!(FORECAST_SOURCE.contains("weather: slot.weather"));
        assert!(FORECAST_SOURCE.contains("new Map(\n    snapshots.map"));
        assert!(FORECAST_SOURCE.contains("new Map(\n      snapshot.slots.map"));
        assert!(FORECAST_SOURCE.contains("snapshot.sourceUpdatedAt !== schedule.sourceUpdatedAt"));
        assert!(FORECAST_SOURCE.contains("slot.estimate = forecast.estimate"));
        assert!(FORECAST_SOURCE.contains("slot.tide = forecast.tide"));
        assert!(FORECAST_SOURCE.contains("slot.weather = forecast.weather"));
        assert!(NODE_ORACLE.contains("last duplicate schedule and slot win"));
    }

    /// Clone optional forecast fields without copying schedule freshness markers into slots.
    #[test]
    fn capture_preserves_optional_values_and_source_revision() {
        let schedules = vec![schedule("route-date", Some(10), "current")];

        assert_eq!(
            create_forecast_snapshots(&schedules),
            vec![ForecastScheduleSnapshot {
                key: "route-date".to_owned(),
                slots: vec![
                    ForecastSlotSnapshot {
                        forecast: fields(Some("current"), Some("current"), Some("current")),
                        time: 100,
                    },
                    ForecastSlotSnapshot {
                        forecast: fields(Some("unmatched"), None, Some("retained")),
                        time: 200,
                    },
                ],
                source_updated_at: Some(10),
            }]
        );
    }

    /// Keep last Map values, fence stale revisions, and retain every unmatched field.
    #[test]
    fn merge_uses_last_duplicates_and_mutates_only_matching_forecasts() {
        let mut schedules = vec![
            schedule("route-date", Some(10), "old"),
            schedule("stale", Some(20), "stale-current"),
        ];
        let snapshots: Vec<TestSnapshot> = vec![
            ForecastScheduleSnapshot {
                key: "route-date".to_owned(),
                slots: vec![ForecastSlotSnapshot {
                    forecast: fields(Some("superseded-schedule"), None, None),
                    time: 100,
                }],
                source_updated_at: Some(10),
            },
            ForecastScheduleSnapshot {
                key: "route-date".to_owned(),
                slots: vec![
                    ForecastSlotSnapshot {
                        forecast: fields(Some("superseded-time"), None, None),
                        time: 100,
                    },
                    ForecastSlotSnapshot {
                        forecast: fields(None, Some("final-tide"), None),
                        time: 100,
                    },
                ],
                source_updated_at: Some(10),
            },
            ForecastScheduleSnapshot {
                key: "stale".to_owned(),
                slots: vec![ForecastSlotSnapshot {
                    forecast: fields(Some("stale-worker"), None, None),
                    time: 100,
                }],
                source_updated_at: Some(19),
            },
        ];

        merge_forecast_snapshots(&mut schedules, &snapshots);

        assert_eq!(
            schedules[0].slots[0].forecast,
            fields(None, Some("final-tide"), None)
        );
        assert_eq!(
            schedules[0].slots[1].forecast,
            fields(Some("unmatched"), None, Some("retained"))
        );
        assert_eq!(
            schedules[1].slots[0].forecast.estimate,
            Some("stale-current")
        );
        assert_eq!(schedules[0].key, "route-date");
        assert_eq!(schedules[0].source_updated_at, Some(10));
        assert_eq!(schedules[0].forecast_source_updated_at, Some(5));
        assert_eq!(schedules[0].slots[0].time, 100);
        assert_eq!(schedules[0].slots[1].time, 200);
    }
}
