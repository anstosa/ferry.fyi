//! Inert registration plan for the current Node startup scheduler branches.

extern crate alloc;

use alloc::vec::Vec;

use crate::api::admin_operations_route::AdminOperationName;

use super::schedule::TimeZone;

pub const STARTUP_MAINTENANCE_DELAY_MS: u64 = 60_000;
pub const FIVE_MINUTE_MARKS: [u8; 12] = [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55];

/// Select the mutually exclusive post-listen WSF registration branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerProcessRole {
    PassiveWeb,
    SchedulerOwner,
}

/// Preserve only presence and JavaScript truthiness of Google federation settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GoogleMonitoringRegistrationConfig<'a> {
    pub monitoring_project_id: Option<&'a str>,
    pub workload_identity_provider: Option<&'a str>,
    pub aws_region: Option<&'a str>,
}

impl GoogleMonitoringRegistrationConfig<'_> {
    /// Match the exact three-way truthy environment guard in `scheduleBoatMaintenance`.
    pub fn is_configured(self) -> bool {
        self.monitoring_project_id
            .is_some_and(|value| !value.is_empty())
            && self
                .workload_identity_provider
                .is_some_and(|value| !value.is_empty())
            && self.aws_region.is_some_and(|value| !value.is_empty())
    }
}

/// Name direct tasks that do not enter the owner-admin operation registry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectSchedulerTask {
    InitializeWsfSeed,
    AdExposureCleanup,
    AutomaticLeaderboardCleanup,
    SupporterReconciliationRecovery,
    SupporterActionWindowCleanup,
}

impl DirectSchedulerTask {
    /// Return one deterministic fixture literal without implying an admin operation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InitializeWsfSeed => "initialize-wsf-seed",
            Self::AdExposureCleanup => "ad-exposure-cleanup",
            Self::AutomaticLeaderboardCleanup => "automatic-leaderboard-cleanup",
            Self::SupporterReconciliationRecovery => "supporter-reconciliation-recovery",
            Self::SupporterActionWindowCleanup => "supporter-action-window-cleanup",
        }
    }
}

/// Keep direct work distinct from typed owner-admin operation dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerTask {
    Direct(DirectSchedulerTask),
    OwnerOperation(AdminOperationName),
}

/// Preserve an omitted minute field separately from exact or listed minutes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerMinute {
    Any,
    Exact(u8),
    Listed(&'static [u8]),
}

/// Preserve the exact node-schedule object fields and timezone ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarRegistration {
    pub hour: Option<u8>,
    pub minute: SchedulerMinute,
    pub second: u8,
    pub time_zone: TimeZone,
}

/// Distinguish eager startup, deferred startup, and recurring registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationTiming {
    Immediate,
    Deferred {
        delay_ms: u64,
        tracked: bool,
        unref: bool,
    },
    Scheduled(CalendarRegistration),
}

/// One source-ordered inert registration, never an executable job handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentSchedulerRegistration {
    pub name: &'static str,
    pub task: SchedulerTask,
    pub timing: RegistrationTiming,
}

/// Build every registration reached by the current startup and selected WSF branch.
pub fn current_scheduler_registrations(
    role: SchedulerProcessRole,
    google: GoogleMonitoringRegistrationConfig<'_>,
) -> Vec<CurrentSchedulerRegistration> {
    let mut registrations = Vec::with_capacity(23);
    push_common_registrations(&mut registrations, google);
    // only one WSF branch runs after the server begins listening
    match role {
        SchedulerProcessRole::PassiveWeb => push_passive_wsf_registrations(&mut registrations),
        SchedulerProcessRole::SchedulerOwner => push_owner_wsf_registrations(&mut registrations),
    }
    registrations
}

/// Append database-ready common startup work in exact `startServer` call order.
fn push_common_registrations(
    registrations: &mut Vec<CurrentSchedulerRegistration>,
    google: GoogleMonitoringRegistrationConfig<'_>,
) {
    registrations.extend([
        immediate(
            "initialize WSF seed",
            SchedulerTask::Direct(DirectSchedulerTask::InitializeWsfSeed),
        ),
        scheduled(
            "capacity observation retention",
            SchedulerTask::OwnerOperation(AdminOperationName::CapacityObservationRetention),
            Some(4),
            SchedulerMinute::Exact(35),
            0,
            TimeZone::AmericaLosAngeles,
        ),
    ]);
    // both Google schedules require all three exact environment values
    if google.is_configured() {
        registrations.extend([
            scheduled(
                "Google Routes usage export",
                SchedulerTask::OwnerOperation(AdminOperationName::GoogleRoutesUsageExport),
                None,
                SchedulerMinute::Listed(&FIVE_MINUTE_MARKS),
                15,
                TimeZone::ServerLocal,
            ),
            scheduled(
                "Google Routes billing month reset",
                SchedulerTask::OwnerOperation(AdminOperationName::GoogleRoutesUsageExport),
                Some(0),
                SchedulerMinute::Exact(0),
                0,
                TimeZone::AmericaLosAngeles,
            ),
        ]);
    }
    registrations.extend([
        scheduled(
            "expired ad exposure cleanup",
            SchedulerTask::Direct(DirectSchedulerTask::AdExposureCleanup),
            None,
            SchedulerMinute::Exact(45),
            0,
            TimeZone::ServerLocal,
        ),
        deferred(
            "automatic leaderboard cleanup",
            SchedulerTask::Direct(DirectSchedulerTask::AutomaticLeaderboardCleanup),
        ),
        scheduled(
            "automatic leaderboard cleanup",
            SchedulerTask::Direct(DirectSchedulerTask::AutomaticLeaderboardCleanup),
            Some(3),
            SchedulerMinute::Exact(30),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "supporter reconciliation recovery",
            SchedulerTask::Direct(DirectSchedulerTask::SupporterReconciliationRecovery),
            None,
            SchedulerMinute::Any,
            20,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "supporter action window cleanup",
            SchedulerTask::Direct(DirectSchedulerTask::SupporterActionWindowCleanup),
            None,
            SchedulerMinute::Exact(35),
            30,
            TimeZone::ServerLocal,
        ),
    ]);
}

/// Append the non-owner WSF cache branch in exact function-body order.
fn push_passive_wsf_registrations(registrations: &mut Vec<CurrentSchedulerRegistration>) {
    registrations.extend([
        immediate(
            "warm web caches",
            SchedulerTask::OwnerOperation(AdminOperationName::WsfRefresh),
        ),
        deferred(
            "fare catalog cache",
            SchedulerTask::OwnerOperation(AdminOperationName::FareCatalogRefresh),
        ),
        daily_fare_catalog(),
        scheduled(
            "daily WSF schedule refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::ScheduleRefresh),
            Some(4),
            SchedulerMinute::Exact(5),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "long WSF refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::WsfLongRefresh),
            None,
            SchedulerMinute::Listed(&FIVE_MINUTE_MARKS),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "short WSF cache refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::WsfShortRefresh),
            None,
            SchedulerMinute::Any,
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "daily in-memory cache purge",
            SchedulerTask::OwnerOperation(AdminOperationName::ClearWsfMemoryCache),
            Some(4),
            SchedulerMinute::Exact(0),
            0,
            TimeZone::ServerLocal,
        ),
    ]);
}

/// Append the scheduler-owner WSF branch in exact function-body order.
fn push_owner_wsf_registrations(registrations: &mut Vec<CurrentSchedulerRegistration>) {
    registrations.extend([
        immediate(
            "warm scheduler caches",
            SchedulerTask::OwnerOperation(AdminOperationName::WsfNotifyingRefresh),
        ),
        deferred(
            "fare catalog cache",
            SchedulerTask::OwnerOperation(AdminOperationName::FareCatalogRefresh),
        ),
        daily_fare_catalog(),
        deferred(
            "demand events",
            SchedulerTask::OwnerOperation(AdminOperationName::DemandEventsRefresh),
        ),
        deferred(
            "camera line detection",
            SchedulerTask::OwnerOperation(AdminOperationName::CameraLineDetectionRefresh),
        ),
        scheduled(
            "daily WSF route-vessel inference",
            SchedulerTask::OwnerOperation(AdminOperationName::WsfDailyRefresh),
            Some(4),
            SchedulerMinute::Exact(10),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "hourly fare catalog cache refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::FareCatalogRefresh),
            None,
            SchedulerMinute::Exact(15),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "daily WSF schedule refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::ScheduleRefresh),
            Some(4),
            SchedulerMinute::Exact(5),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "long WSF refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::WsfLongRefresh),
            None,
            SchedulerMinute::Listed(&FIVE_MINUTE_MARKS),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "short WSF refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::WsfShortNotifyingRefresh),
            None,
            SchedulerMinute::Any,
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "camera line detection refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::CameraLineDetectionRefresh),
            None,
            SchedulerMinute::Any,
            30,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "OpenAI camera pipeline",
            SchedulerTask::OwnerOperation(AdminOperationName::OpenaiCameraLineDetectionRefresh),
            None,
            SchedulerMinute::Listed(&FIVE_MINUTE_MARKS),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "daily in-memory cache purge",
            SchedulerTask::OwnerOperation(AdminOperationName::ClearWsfMemoryCache),
            Some(4),
            SchedulerMinute::Exact(0),
            0,
            TimeZone::ServerLocal,
        ),
        scheduled(
            "daily demand event refresh",
            SchedulerTask::OwnerOperation(AdminOperationName::DemandEventsRefresh),
            Some(4),
            SchedulerMinute::Exact(20),
            0,
            TimeZone::ServerLocal,
        ),
    ]);
}

/// Construct the shared Pacific daily fare-catalog registration.
const fn daily_fare_catalog() -> CurrentSchedulerRegistration {
    scheduled(
        "daily fare catalog warmup",
        SchedulerTask::OwnerOperation(AdminOperationName::FareCatalogRefresh),
        Some(0),
        SchedulerMinute::Exact(5),
        0,
        TimeZone::AmericaLosAngeles,
    )
}

/// Construct one eager registration without executing its task.
const fn immediate(name: &'static str, task: SchedulerTask) -> CurrentSchedulerRegistration {
    CurrentSchedulerRegistration {
        name,
        task,
        timing: RegistrationTiming::Immediate,
    }
}

/// Construct one tracked, unreferenced sixty-second startup timer.
const fn deferred(name: &'static str, task: SchedulerTask) -> CurrentSchedulerRegistration {
    CurrentSchedulerRegistration {
        name,
        task,
        timing: RegistrationTiming::Deferred {
            delay_ms: STARTUP_MAINTENANCE_DELAY_MS,
            tracked: true,
            unref: true,
        },
    }
}

/// Construct one recurring node-schedule registration without launching it.
const fn scheduled(
    name: &'static str,
    task: SchedulerTask,
    hour: Option<u8>,
    minute: SchedulerMinute,
    second: u8,
    time_zone: TimeZone,
) -> CurrentSchedulerRegistration {
    CurrentSchedulerRegistration {
        name,
        task,
        timing: RegistrationTiming::Scheduled(CalendarRegistration {
            hour,
            minute,
            second,
            time_zone,
        }),
    }
}

#[cfg(test)]
#[path = "current_scheduler_registrations_tests.rs"]
mod tests;
