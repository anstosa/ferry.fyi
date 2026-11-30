//! Project the owner operation registry from bounded physical PostgreSQL reads.

use super::postgres::{Pool, ReadinessDatabase};
use ferry_application::{
    api::admin_operations_route::{AdminOperationName, AdminOperationState, AdminOperationStatus},
    ssr::snapshot_scalars::ecmascript_iso,
};
use std::{
    collections::HashMap,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::Row;

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
const READ_STATES: &str = r#"SELECT "endedAt","error","leaseExpiresAt","operation","result","startedAt","status" FROM "AdminOperationStatuses""#;

/// physical read-only operation status owner
pub(super) struct AdminOperationDatabase {
    reads: Pool,
}

impl AdminOperationDatabase {
    /// reserve bounded read capacity
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            reads: database.pool(4),
        }
    }

    /// project every registered operation in canonical insertion order
    pub(super) async fn operation_states(
        &self,
    ) -> Result<Vec<AdminOperationState>, AdminOperationDatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = timeout_at(deadline, self.reads.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(AdminOperationDatabaseError)?;
        let rows = lease
            .bounded(deadline, lease.client().query(READ_STATES, &[]))
            .await
            .map_err(|_| AdminOperationDatabaseError)?;
        let mut persisted = HashMap::with_capacity(rows.len());
        // retain only currently registered rows like named primary-key lookups
        for row in rows {
            // ignore historical keys outside the current static registry
            if let Some(operation) = row
                .try_get::<_, &str>(3)
                .ok()
                .and_then(AdminOperationName::parse)
            {
                persisted.insert(operation, row);
            }
        }
        let states = AdminOperationName::ALL
            .into_iter()
            .map(|operation| {
                let lease_operation = lease_operation_for(operation);
                project_state(operation, persisted.get(&lease_operation))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.reads.release(lease);
        Ok(states)
    }

    /// close every idle database session
    pub(super) async fn close(&self) {
        self.reads.close().await;
    }
}

/// opaque operation read failure
#[derive(Clone, Copy, Debug)]
pub(super) struct AdminOperationDatabaseError;

/// share one WSF lease row across every logical WSF operation
const fn lease_operation_for(operation: AdminOperationName) -> AdminOperationName {
    match operation {
        AdminOperationName::ScheduleRefresh
        | AdminOperationName::WsfDailyRefresh
        | AdminOperationName::WsfLongRefresh
        | AdminOperationName::WsfNotifyingRefresh
        | AdminOperationName::WsfRefresh
        | AdminOperationName::WsfShortNotifyingRefresh
        | AdminOperationName::WsfShortRefresh => AdminOperationName::WsfRefresh,
        other => other,
    }
}

/// project one logical registry entry over its physical lease row
fn project_state(
    operation: AdminOperationName,
    row: Option<&Row>,
) -> Result<AdminOperationState, AdminOperationDatabaseError> {
    let (description, trigger) = definition(operation);
    let status = match row.and_then(|row| row.try_get::<_, &str>(6).ok()) {
        None | Some("idle") => AdminOperationStatus::Idle,
        Some("running") => AdminOperationStatus::Running,
        Some("succeeded") => AdminOperationStatus::Succeeded,
        Some("failed") => AdminOperationStatus::Failed,
        Some(_) => return Err(AdminOperationDatabaseError),
    };
    let ended_at = timestamp(row, 0)?;
    let started_at = timestamp(row, 5)?;
    Ok(AdminOperationState {
        can_run: operation.admin_allowed(),
        description: description.into(),
        ended_at: ended_at.clone(),
        error: text(row, 1)?,
        lease_expires_at: timestamp(row, 2)?,
        last_run_at: ended_at.or_else(|| started_at.clone()),
        operation,
        result: text(row, 4)?,
        started_at,
        status,
        trigger: trigger.into(),
    })
}

/// decode one nullable bounded text column
fn text(row: Option<&Row>, index: usize) -> Result<Option<String>, AdminOperationDatabaseError> {
    row.map(|row| row.try_get::<_, Option<String>>(index))
        .transpose()
        .map_err(|_| AdminOperationDatabaseError)
        .map(Option::flatten)
}

/// decode one PostgreSQL timestamp as JavaScript ISO text
fn timestamp(
    row: Option<&Row>,
    index: usize,
) -> Result<Option<String>, AdminOperationDatabaseError> {
    let value = row
        .map(|row| row.try_get::<_, Option<SystemTime>>(index))
        .transpose()
        .map_err(|_| AdminOperationDatabaseError)?
        .flatten();
    value
        .map(|value| {
            let millis = value
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                .ok_or(AdminOperationDatabaseError)?;
            ecmascript_iso(millis).ok_or(AdminOperationDatabaseError)
        })
        .transpose()
}

/// return the fixed source registry description and trigger
const fn definition(operation: AdminOperationName) -> (&'static str, &'static str) {
    match operation {
        AdminOperationName::CapacityObservationRetention => (
            "Purges immutable capacity observations older than 400 days in bounded batches.",
            "Daily at 04:35 America/Los_Angeles, through the shared owner-operation lease.",
        ),
        AdminOperationName::GoogleRoutesUsageExport => (
            "Exports origin-free monthly Routes SKU estimates to Google Monitoring; email policies are separately verified.",
            "Every five minutes and midnight Pacific when federation configuration is present.",
        ),
        AdminOperationName::CameraLineDetectionRefresh => (
            "Refreshes camera line-detection results used by camera views.",
            "Every minute at :30 on the web process; also warmed after server startup.",
        ),
        AdminOperationName::OpenaiCameraLineDetectionRefresh => (
            "Refreshes isolated owner-only OpenAI camera evidence when dedicated configuration is enabled.",
            "Five-minute clock boundaries only; disabled until a dedicated key, model, preprocessor and enable switch are configured.",
        ),
        AdminOperationName::ClearWsfMemoryCache => (
            "Clears the rebuildable in-memory WSF schedule cache. Core route, terminal, vessel, and camera catalogs stay available.",
            "Daily at 04:00 server time.",
        ),
        AdminOperationName::DemandEventsRefresh => (
            "Refreshes major sports and school-break demand-event inputs for forecasts.",
            "Daily at 04:20 server time; also deferred after scheduler startup.",
        ),
        AdminOperationName::FareCatalogRefresh => (
            "Warms current ferry-day fare catalogs and due fare cache entries.",
            "Hourly at :15, daily at 00:05 America/Los_Angeles, and deferred after startup.",
        ),
        AdminOperationName::LeaderboardRebuild => (
            "Rebuilds leaderboard aggregates from retained check-in records.",
            "Manual only.",
        ),
        AdminOperationName::ScheduleRefresh => (
            "Refreshes WSF sailing schedules and schedule cache data.",
            "Daily at 04:05 server time.",
        ),
        AdminOperationName::SupporterEntitlementReconcile => (
            "Retries bounded pending RevenueCat webhook and Supporter entitlement reconciliation work.",
            "Every minute at :20 on the web process.",
        ),
        AdminOperationName::SupporterProviderActionWindowCleanup => (
            "Deletes expired privacy-minimal Supporter provider-action rate-limit windows.",
            "Hourly at :35:30 on the web process.",
        ),
        AdminOperationName::TideForecastRefresh => (
            "Forces a refresh of tide forecast inputs used by route forecasting.",
            "Best-effort after short WSF refreshes, subject to the environment refresh rate limit.",
        ),
        AdminOperationName::WeatherForecastRefresh => (
            "Forces a refresh of weather forecast inputs used by route forecasting.",
            "Best-effort after short WSF refreshes, subject to the environment refresh rate limit.",
        ),
        AdminOperationName::WsfDailyRefresh => (
            "Runs daily WSF route-to-vessel inference.",
            "Daily at 04:10 server time.",
        ),
        AdminOperationName::WsfLongRefresh => (
            "Refreshes WSF cameras, vessels, routes, and terminals.",
            "Every 5 minutes.",
        ),
        AdminOperationName::WsfRefresh => (
            "Runs a full WSF refresh: long data, user-facing status, and schedules without sending notifications.",
            "At non-notifying fallback startup and when run manually; shares one lease with all WSF refreshes.",
        ),
        AdminOperationName::WsfShortNotifyingRefresh => (
            "Refreshes WSF vessel status and capacity and sends eligible notifications.",
            "Every minute on the web process.",
        ),
        AdminOperationName::WsfShortRefresh => (
            "Refreshes WSF vessel status and capacity without sending notifications.",
            "Every minute in non-notifying fallback mode; shares one lease with all WSF refreshes.",
        ),
        AdminOperationName::WsfNotifyingRefresh => (
            "Runs full WSF cache warming with notification-capable short refreshes.",
            "At web server startup.",
        ),
    }
}
