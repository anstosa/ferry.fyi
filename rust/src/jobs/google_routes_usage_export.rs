//! Privacy-bounded Google Routes usage snapshot and export orchestration.

use super::schedule::{DailyCadence, TimeZone};

pub const GOOGLE_ROUTES_USAGE_METRIC: &str =
    "custom.googleapis.com/ferry_fyi/google_routes/month_to_date_estimated_requests";
pub const GOOGLE_ROUTES_USAGE_EXPORT_LEASE_MS: i64 = 15 * 60 * 1_000;
pub const GOOGLE_ROUTES_USAGE_EXPORT_RENEWAL_MS: i64 = GOOGLE_ROUTES_USAGE_EXPORT_LEASE_MS / 2;
pub const GOOGLE_ROUTES_USAGE_EXPORT_MINUTES: [u8; 12] =
    [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55];

/// Preserve the five-minute server-local scheduler registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageIntervalCadence {
    pub minutes: &'static [u8],
    pub second: u8,
    pub time_zone: TimeZone,
}

/// Preserve both configured schedules and the registry operation policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageExportJob {
    pub admin_allowed: bool,
    pub billing_month_reset: DailyCadence,
    pub description: &'static str,
    pub destructive: bool,
    pub entrypoint_selector: &'static str,
    pub interval: GoogleRoutesUsageIntervalCadence,
    pub job_id: &'static str,
    pub lease_ms: i64,
    pub lease_renewal_ms: i64,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const GOOGLE_ROUTES_USAGE_EXPORT: GoogleRoutesUsageExportJob = GoogleRoutesUsageExportJob {
    admin_allowed: true,
    billing_month_reset: DailyCadence {
        hour: 0,
        minute: 0,
        second: 0,
        time_zone: TimeZone::AmericaLosAngeles,
    },
    description: "Exports origin-free monthly Routes SKU estimates to Google Monitoring; email policies are separately verified.",
    destructive: false,
    entrypoint_selector: "production-entrypoint",
    interval: GoogleRoutesUsageIntervalCadence {
        minutes: &GOOGLE_ROUTES_USAGE_EXPORT_MINUTES,
        second: 15,
        time_zone: TimeZone::ServerLocal,
    },
    job_id: "job.google-routes-usage-export",
    lease_ms: GOOGLE_ROUTES_USAGE_EXPORT_LEASE_MS,
    lease_renewal_ms: GOOGLE_ROUTES_USAGE_EXPORT_RENEWAL_MS,
    notifications: "no app notification send",
    registry_operation: "google-routes-usage-export",
    retry: "no automatic retry",
    shutdown: "tracked only when invoked through the server background registry",
};

/// Preserve the canonical SKU declaration and zero-heartbeat order.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GoogleRoutesSku {
    AutocompleteRequests,
    ComputeRoutesEssentials,
    ComputeRoutesPro,
}

impl GoogleRoutesSku {
    pub const ORDERED: [Self; 3] = [
        Self::AutocompleteRequests,
        Self::ComputeRoutesEssentials,
        Self::ComputeRoutesPro,
    ];

    /// Return the exact persisted and monitoring label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AutocompleteRequests => "autocomplete_requests",
            Self::ComputeRoutesEssentials => "compute_routes_essentials",
            Self::ComputeRoutesPro => "compute_routes_pro",
        }
    }
}

/// Carry only origin-free aggregate fields read from one monthly row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageRow {
    pub attempt_count: i32,
    pub known_failure_count: i32,
    pub month: String,
    pub sku: GoogleRoutesSku,
    pub success_count: i32,
}

/// Preserve the privacy-safe exporter projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageSnapshot {
    pub attempt_count: i64,
    pub estimated_billable: i64,
    pub known_failure_count: i64,
    pub month: String,
    pub sku: GoogleRoutesSku,
    pub success_count: i64,
    pub unresolved_count: i64,
}

/// Project one durable aggregate row without treating known failures as nonbillable.
pub fn google_routes_usage_snapshot(row: &GoogleRoutesUsageRow) -> GoogleRoutesUsageSnapshot {
    let attempt_count = i64::from(row.attempt_count);
    let known_failure_count = i64::from(row.known_failure_count);
    let success_count = i64::from(row.success_count);
    GoogleRoutesUsageSnapshot {
        attempt_count,
        estimated_billable: attempt_count,
        known_failure_count,
        month: row.month.clone(),
        sku: row.sku,
        success_count,
        unresolved_count: (attempt_count - success_count - known_failure_count).max(0),
    }
}

/// Fill missing current-month SKUs with zero heartbeats in canonical object-key order.
pub fn current_google_routes_usage_snapshots(
    month: &str,
    existing: &[GoogleRoutesUsageSnapshot],
) -> Vec<GoogleRoutesUsageSnapshot> {
    GoogleRoutesSku::ORDERED
        .iter()
        .map(|sku| {
            // Map construction keeps the last existing value for a duplicate SKU
            existing
                .iter()
                .rev()
                .find(|snapshot| snapshot.sku == *sku)
                .cloned()
                .unwrap_or_else(|| GoogleRoutesUsageSnapshot {
                    attempt_count: 0,
                    estimated_billable: 0,
                    known_failure_count: 0,
                    month: month.to_owned(),
                    sku: *sku,
                    success_count: 0,
                    unresolved_count: 0,
                })
        })
        .collect()
}

/// Carry the three truthy values required before either production timer is registered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GoogleRoutesMonitoringConfig<'a> {
    pub aws_region: &'a str,
    pub project_id: &'a str,
    pub provider_resource: &'a str,
}

/// Apply JavaScript truthiness for the three scheduler and writer readiness values.
pub fn google_routes_monitoring_config<'a>(
    project_id: Option<&'a str>,
    provider_resource: Option<&'a str>,
    aws_region: Option<&'a str>,
) -> Option<GoogleRoutesMonitoringConfig<'a>> {
    Some(GoogleRoutesMonitoringConfig {
        aws_region: aws_region.filter(|value| !value.is_empty())?,
        project_id: project_id.filter(|value| !value.is_empty())?,
        provider_resource: provider_resource.filter(|value| !value.is_empty())?,
    })
}

/// Select an injected inert writer or the environment-configured production adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoogleRoutesWriterInput<'a> {
    Injected,
    Environment {
        aws_region: Option<&'a str>,
        project_id: Option<&'a str>,
        provider_resource: Option<&'a str>,
    },
}

/// Carry one already-resolved instant through both read and write boundaries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesExportInstant {
    pub pacific_month: String,
    pub rfc3339: String,
}

/// Keep external writer construction, aggregate reads and monitoring writes inert.
pub trait GoogleRoutesUsageExportEffects {
    type Error;

    /// Prepare the configured WIF-backed writer without exposing credentials.
    fn prepare_configured_writer(
        &mut self,
        config: GoogleRoutesMonitoringConfig<'_>,
    ) -> Result<(), Self::Error>;

    /// Read the current month including zero heartbeat snapshots.
    fn read_current_usage(
        &mut self,
        at: &GoogleRoutesExportInstant,
    ) -> Result<Vec<GoogleRoutesUsageSnapshot>, Self::Error>;

    /// Write all snapshot gauges using the same captured instant.
    fn write_usage(
        &mut self,
        snapshots: &[GoogleRoutesUsageSnapshot],
        at: &GoogleRoutesExportInstant,
    ) -> Result<(), Self::Error>;
}

/// Name the awaited external boundary whose failure rejects the export.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GoogleRoutesUsageExportPhase {
    PrepareWriter,
    ReadUsage,
    WriteUsage,
}

/// Fail closed before provider work when environment or project identity is invalid.
#[derive(Debug, Eq, PartialEq)]
pub enum GoogleRoutesUsageExportError<E> {
    NotConfigured,
    InvalidProjectId,
    Effect {
        phase: GoogleRoutesUsageExportPhase,
        source: E,
    },
}

/// Report only the same month and dynamic series count as the source operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GoogleRoutesUsageExportResult {
    pub month: String,
    pub series_count: usize,
}

/// Export one current usage snapshot after resolving the exact writer source.
pub fn export_google_routes_usage<E: GoogleRoutesUsageExportEffects>(
    effects: &mut E,
    writer: GoogleRoutesWriterInput<'_>,
    at: &GoogleRoutesExportInstant,
) -> Result<GoogleRoutesUsageExportResult, GoogleRoutesUsageExportError<E::Error>> {
    // an injected test or local writer bypasses all environment and project validation
    if let GoogleRoutesWriterInput::Environment {
        aws_region,
        project_id,
        provider_resource,
    } = writer
    {
        let config = google_routes_monitoring_config(project_id, provider_resource, aws_region)
            .ok_or(GoogleRoutesUsageExportError::NotConfigured)?;
        // the production writer rejects project IDs before using a fixed API host path
        if !valid_google_project_id(config.project_id) {
            return Err(GoogleRoutesUsageExportError::InvalidProjectId);
        }
        effects
            .prepare_configured_writer(config)
            .map_err(|source| GoogleRoutesUsageExportError::Effect {
                phase: GoogleRoutesUsageExportPhase::PrepareWriter,
                source,
            })?;
    }
    let snapshots =
        effects
            .read_current_usage(at)
            .map_err(|source| GoogleRoutesUsageExportError::Effect {
                phase: GoogleRoutesUsageExportPhase::ReadUsage,
                source,
            })?;
    effects
        .write_usage(&snapshots, at)
        .map_err(|source| GoogleRoutesUsageExportError::Effect {
            phase: GoogleRoutesUsageExportPhase::WriteUsage,
            source,
        })?;
    Ok(GoogleRoutesUsageExportResult {
        month: at.pacific_month.clone(),
        series_count: snapshots.len(),
    })
}

/// Match the production writer's lowercase Google Cloud project ID allowlist.
fn valid_google_project_id(project_id: &str) -> bool {
    let bytes = project_id.as_bytes();
    // the source regex admits six through thirty ASCII characters
    if !(6..=30).contains(&bytes.len()) {
        return false;
    }
    // the first byte must be lowercase ASCII and the last must be alphanumeric
    if !bytes[0].is_ascii_lowercase()
        || !(bytes[bytes.len() - 1].is_ascii_lowercase() || bytes[bytes.len() - 1].is_ascii_digit())
    {
        return false;
    }
    bytes[1..bytes.len() - 1]
        .iter()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const EXPORT_SOURCE: &str =
        include_str!("../../../server/lib/googleCloud/googleRoutesMonitoring.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const USAGE_SOURCE: &str = include_str!("../../../server/lib/googleRoutesUsage.ts");
    const WRITER_SOURCE: &str = include_str!("../../../server/lib/googleCloud/monitoring.ts");

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Prepare {
            aws_region: String,
            project_id: String,
            provider_resource: String,
        },
        Read(GoogleRoutesExportInstant),
        Write {
            at: GoogleRoutesExportInstant,
            series_count: usize,
        },
    }

    struct FakeEffects {
        calls: Vec<Call>,
        prepare: Result<(), &'static str>,
        read: Result<Vec<GoogleRoutesUsageSnapshot>, &'static str>,
        write: Result<(), &'static str>,
    }

    impl GoogleRoutesUsageExportEffects for FakeEffects {
        type Error = &'static str;

        /// Record configured writer preparation without WIF or token work.
        fn prepare_configured_writer(
            &mut self,
            config: GoogleRoutesMonitoringConfig<'_>,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Prepare {
                aws_region: config.aws_region.to_owned(),
                project_id: config.project_id.to_owned(),
                provider_resource: config.provider_resource.to_owned(),
            });
            self.prepare
        }

        /// Return an inert current-month usage projection.
        fn read_current_usage(
            &mut self,
            at: &GoogleRoutesExportInstant,
        ) -> Result<Vec<GoogleRoutesUsageSnapshot>, Self::Error> {
            self.calls.push(Call::Read(at.clone()));
            self.read.clone()
        }

        /// Record the privacy-safe series count without provider I/O.
        fn write_usage(
            &mut self,
            snapshots: &[GoogleRoutesUsageSnapshot],
            at: &GoogleRoutesExportInstant,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Write {
                at: at.clone(),
                series_count: snapshots.len(),
            });
            self.write
        }
    }

    /// Build one zero-value synthetic snapshot for orchestration tests.
    fn snapshot(sku: GoogleRoutesSku) -> GoogleRoutesUsageSnapshot {
        GoogleRoutesUsageSnapshot {
            attempt_count: 0,
            estimated_billable: 0,
            known_failure_count: 0,
            month: "2026-10".to_owned(),
            sku,
            success_count: 0,
            unresolved_count: 0,
        }
    }

    /// Preserve the current dual cadence, configuration gate and registry policy.
    #[test]
    fn metadata_matches_current_scheduler_and_operation_sources() {
        assert!(
            SERVER_SOURCE
                .contains("{ minute: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55], second: 15 }")
        );
        assert!(
            SERVER_SOURCE
                .contains("{ hour: 0, minute: 0, second: 0, tz: \"America/Los_Angeles\" }")
        );
        assert!(SERVER_SOURCE.contains("!process.env.GOOGLE_MONITORING_PROJECT_ID"));
        assert!(SERVER_SOURCE.contains("!process.env.GOOGLE_WORKLOAD_IDENTITY_PROVIDER"));
        assert!(SERVER_SOURCE.contains("!process.env.AWS_REGION"));
        assert!(ADMIN_SOURCE.contains("\"google-routes-usage-export\": {"));
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.google-routes-usage-export\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update"
        ));
        assert!(CANONICAL_OPERATIONS.contains("notifications: \"no app notification send\""));
        assert_eq!(GOOGLE_ROUTES_USAGE_EXPORT.interval.second, 15);
        assert_eq!(GOOGLE_ROUTES_USAGE_EXPORT.interval.minutes.len(), 12);
        assert_eq!(GOOGLE_ROUTES_USAGE_EXPORT.billing_month_reset.hour, 0);
        assert_eq!(GOOGLE_ROUTES_USAGE_EXPORT.lease_ms, 900_000);
    }

    /// Apply JavaScript empty-string truthiness without rejecting whitespace values.
    #[test]
    fn scheduler_configuration_requires_all_three_truthy_values() {
        assert_eq!(
            google_routes_monitoring_config(Some("p"), Some("w"), None),
            None
        );
        assert_eq!(
            google_routes_monitoring_config(Some(""), Some("w"), Some("r")),
            None
        );
        assert_eq!(
            google_routes_monitoring_config(Some("project"), Some(" "), Some("region")),
            Some(GoogleRoutesMonitoringConfig {
                aws_region: "region",
                project_id: "project",
                provider_resource: " ",
            })
        );
    }

    /// Project billable and unresolved counts exactly from origin-free durable values.
    #[test]
    fn durable_row_projection_matches_current_usage_source() {
        let projected = google_routes_usage_snapshot(&GoogleRoutesUsageRow {
            attempt_count: 10,
            known_failure_count: 3,
            month: "2026-11".to_owned(),
            sku: GoogleRoutesSku::ComputeRoutesPro,
            success_count: 4,
        });
        assert_eq!(projected.estimated_billable, 10);
        assert_eq!(projected.unresolved_count, 3);
        let over_settled = google_routes_usage_snapshot(&GoogleRoutesUsageRow {
            attempt_count: 2,
            known_failure_count: 2,
            month: "2026-11".to_owned(),
            sku: GoogleRoutesSku::AutocompleteRequests,
            success_count: 2,
        });
        assert_eq!(over_settled.unresolved_count, 0);
        assert!(USAGE_SOURCE.contains("estimatedBillable: row.attemptCount"));
        assert!(USAGE_SOURCE.contains("const unresolvedCount = Math.max("));
    }

    /// Keep canonical SKU order, last-value Map semantics and zero heartbeats.
    #[test]
    fn current_month_projection_fills_every_sku_in_source_order() {
        let mut earlier = snapshot(GoogleRoutesSku::ComputeRoutesEssentials);
        earlier.attempt_count = 1;
        let mut later = earlier.clone();
        later.attempt_count = 8;
        let snapshots = current_google_routes_usage_snapshots("2026-10", &[earlier, later]);
        assert_eq!(snapshots.len(), 3);
        assert_eq!(snapshots[0].sku, GoogleRoutesSku::AutocompleteRequests);
        assert_eq!(snapshots[0].attempt_count, 0);
        assert_eq!(snapshots[1].sku, GoogleRoutesSku::ComputeRoutesEssentials);
        assert_eq!(snapshots[1].attempt_count, 8);
        assert_eq!(snapshots[2].sku, GoogleRoutesSku::ComputeRoutesPro);
        assert_eq!(snapshots[2].attempt_count, 0);
        assert!(USAGE_SOURCE.contains("const bySku = new Map(existing.map"));
        assert!(USAGE_SOURCE.contains("for (const sku of Object.keys("));
    }

    /// Prepare configured writer dependencies before read, then write and report.
    #[test]
    fn configured_export_preserves_effect_order_and_dynamic_count() {
        let at = GoogleRoutesExportInstant {
            pacific_month: "2026-10".to_owned(),
            rfc3339: "2026-10-03T01:00:00.000Z".to_owned(),
        };
        let snapshots = GoogleRoutesSku::ORDERED.map(snapshot).to_vec();
        let mut effects = FakeEffects {
            calls: vec![],
            prepare: Ok(()),
            read: Ok(snapshots),
            write: Ok(()),
        };
        assert_eq!(
            export_google_routes_usage(
                &mut effects,
                GoogleRoutesWriterInput::Environment {
                    aws_region: Some("us-west-2"),
                    project_id: Some("ferry-monitoring1"),
                    provider_resource: Some("//iam.googleapis.com/pool/provider"),
                },
                &at,
            ),
            Ok(GoogleRoutesUsageExportResult {
                month: "2026-10".to_owned(),
                series_count: 3,
            })
        );
        assert!(matches!(
            effects.calls.as_slice(),
            [Call::Prepare { .. }, Call::Read(read_at), Call::Write { at: write_at, series_count: 3 }]
                if read_at == &at && write_at == &at
        ));
        assert!(EXPORT_SOURCE.contains("const snapshots = await readUsage(at);"));
        assert!(EXPORT_SOURCE.contains("await writer.writeGoogleRoutesUsage(snapshots, at);"));
    }

    /// Let an injected writer bypass absent production configuration exactly as tests do.
    #[test]
    fn injected_writer_bypasses_environment_and_project_validation() {
        let at = GoogleRoutesExportInstant {
            pacific_month: "2026-10".to_owned(),
            rfc3339: "2026-10-03T01:00:00.000Z".to_owned(),
        };
        let mut effects = FakeEffects {
            calls: vec![],
            prepare: Err("must not prepare"),
            read: Ok(vec![]),
            write: Ok(()),
        };
        assert_eq!(
            export_google_routes_usage(&mut effects, GoogleRoutesWriterInput::Injected, &at),
            Ok(GoogleRoutesUsageExportResult {
                month: "2026-10".to_owned(),
                series_count: 0,
            })
        );
        assert!(matches!(
            effects.calls.as_slice(),
            [
                Call::Read(_),
                Call::Write {
                    series_count: 0,
                    ..
                }
            ]
        ));
        assert!(EXPORT_SOURCE.contains("if (!writer) {"));
    }

    /// Fail closed on readiness, project, read and write boundaries without later effects.
    #[test]
    fn failures_stop_at_the_exact_external_boundary() {
        let at = GoogleRoutesExportInstant {
            pacific_month: "2026-10".to_owned(),
            rfc3339: "2026-10-03T01:00:00.000Z".to_owned(),
        };
        let environment = |project_id| GoogleRoutesWriterInput::Environment {
            aws_region: Some("us-west-2"),
            project_id,
            provider_resource: Some("provider"),
        };
        let mut effects = FakeEffects {
            calls: vec![],
            prepare: Ok(()),
            read: Ok(vec![]),
            write: Ok(()),
        };
        assert_eq!(
            export_google_routes_usage(&mut effects, environment(None), &at),
            Err(GoogleRoutesUsageExportError::NotConfigured)
        );
        assert!(effects.calls.is_empty());
        assert_eq!(
            export_google_routes_usage(&mut effects, environment(Some("Uppercase")), &at),
            Err(GoogleRoutesUsageExportError::InvalidProjectId)
        );
        assert!(effects.calls.is_empty());
        effects.read = Err("read failed");
        assert_eq!(
            export_google_routes_usage(&mut effects, GoogleRoutesWriterInput::Injected, &at),
            Err(GoogleRoutesUsageExportError::Effect {
                phase: GoogleRoutesUsageExportPhase::ReadUsage,
                source: "read failed",
            })
        );
        assert!(matches!(effects.calls.as_slice(), [Call::Read(_)]));
        assert!(
            WRITER_SOURCE
                .contains("if (!/^[a-z][a-z0-9-]{4,28}[a-z0-9]$/.test(dependencies.projectId))")
        );
    }
}
