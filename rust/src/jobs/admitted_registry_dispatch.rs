//! Select accepted post-acquisition actors without executing or reacquiring their work.

use super::{
    admin_operation_run::AdminOperationRun,
    admitted_camera_line_detection_refresh::{
        AdmittedCameraLineDetectionManualSelection, AdmittedCameraLineDetectionRefresh,
        AdmittedCameraLineDetectionSchedulerSelection,
    },
    admitted_capacity_observation_retention::{
        AdmittedCapacityObservationRetentionBody, AdmittedCapacityObservationRetentionSelection,
        AdmittedManualCapacityObservationRetentionSelection,
        select_admitted_capacity_observation_retention,
        select_admitted_manual_capacity_observation_retention,
    },
    admitted_clear_wsf_memory_cache::{
        AdmittedClearWsfMemoryCacheBody, AdmittedClearWsfMemoryCacheSelection,
        AdmittedManualClearWsfMemoryCacheSelection,
    },
    admitted_demand_event_refresh::{
        AdmittedDemandEventManualSelection, AdmittedDemandEventRefresh,
        AdmittedDemandEventSchedulerSelection,
    },
    admitted_fare_catalog_refresh::{
        AdmittedFareCatalogRefreshBody, AdmittedFareCatalogRefreshSelection,
        AdmittedManualFareCatalogRefreshSelection, select_admitted_fare_catalog_refresh,
        select_admitted_manual_fare_catalog_refresh,
    },
    admitted_google_routes_usage_export::{
        AdmittedGoogleRoutesUsageExportBody, AdmittedGoogleRoutesUsageExportSelection,
        AdmittedManualGoogleRoutesUsageExportSelection,
    },
    admitted_leaderboard_rebuild::{
        AdmittedLeaderboardRebuildBody, AdmittedLeaderboardRebuildSelection,
        select_admitted_leaderboard_rebuild,
    },
    admitted_openai_camera_refresh::{
        AdmittedManualOpenaiCameraRefreshSelection, AdmittedOpenaiCameraRefreshBody,
        AdmittedOpenaiCameraRefreshSelection,
    },
    admitted_supporter_action_window_cleanup::{
        AdmittedSupporterActionWindowCleanupBody, AdmittedSupporterActionWindowCleanupSelection,
        select_admitted_supporter_action_window_cleanup,
    },
    admitted_supporter_reconcile_actual::{
        AdmittedSupporterReconcileBody, AdmittedSupporterReconcileSelection,
        select_admitted_supporter_reconcile,
    },
    admitted_tide_forecast_refresh::{
        AdmittedManualTideForecastRefreshSelection, AdmittedTideForecastRefreshBody,
        select_admitted_manual_tide_forecast_refresh,
    },
    admitted_weather_forecast_refresh::{
        AdmittedWeatherForecastRefresh, AdmittedWeatherForecastSelection,
    },
    current_scheduler_job_sink::CurrentSchedulerAdmittedOwnerOperation,
    wsf_admitted_registry_dispatch::{
        WsfAdmittedManualRegistryDispatch, WsfAdmittedSchedulerRegistryDispatch,
        dispatch_admitted_scheduler_wsf_operation, dispatch_authorized_manual_wsf_run,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

/// Preserve one selected scheduler actor or return the unsupported sealed handoff intact.
#[must_use = "scheduler dispatch retains the original committed operation custody"]
pub enum AdmittedSchedulerRegistryDispatch {
    Wsf(WsfAdmittedSchedulerRegistryDispatch),
    CapacityObservationRetention(AdmittedCapacityObservationRetentionBody),
    CameraLineDetectionRefresh(
        Box<AdmittedCameraLineDetectionRefresh<crate::contract::CameraLineDetectionStatus>>,
    ),
    ClearWsfMemoryCache(AdmittedClearWsfMemoryCacheBody),
    DemandEventsRefresh(AdmittedDemandEventRefresh),
    FareCatalogRefresh(Box<AdmittedFareCatalogRefreshBody>),
    GoogleRoutesUsageExport(AdmittedGoogleRoutesUsageExportBody),
    OpenaiCameraLineDetectionRefresh(AdmittedOpenaiCameraRefreshBody),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Preserve one selected manual actor or return the unsupported committed run intact.
#[must_use = "manual dispatch retains the original committed operation custody"]
pub enum AdmittedManualRegistryDispatch {
    Wsf(WsfAdmittedManualRegistryDispatch),
    CapacityObservationRetention(AdmittedCapacityObservationRetentionBody),
    CameraLineDetectionRefresh(
        Box<AdmittedCameraLineDetectionRefresh<crate::contract::CameraLineDetectionStatus>>,
    ),
    ClearWsfMemoryCache(AdmittedClearWsfMemoryCacheBody),
    DemandEventsRefresh(AdmittedDemandEventRefresh),
    FareCatalogRefresh(Box<AdmittedFareCatalogRefreshBody>),
    GoogleRoutesUsageExport(AdmittedGoogleRoutesUsageExportBody),
    LeaderboardRebuild(AdmittedLeaderboardRebuildBody),
    OpenaiCameraLineDetectionRefresh(AdmittedOpenaiCameraRefreshBody),
    SupporterEntitlementReconcile(AdmittedSupporterReconcileBody),
    SupporterProviderActionWindowCleanup(AdmittedSupporterActionWindowCleanupBody),
    TideForecastRefresh(Box<AdmittedTideForecastRefreshBody>),
    WeatherForecastRefresh(AdmittedWeatherForecastRefresh),
    Rejected(AdminOperationRun),
}

/// Select one sealed scheduler operation only after its original worker acquired the lease.
pub fn dispatch_admitted_scheduler_operation(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
) -> AdmittedSchedulerRegistryDispatch {
    // the logical key chooses one existing leaf, which revalidates physical and source identity
    match admitted.run().requested_operation() {
        AdminOperationName::WsfRefresh
        | AdminOperationName::ScheduleRefresh
        | AdminOperationName::WsfShortRefresh
        | AdminOperationName::WsfLongRefresh
        | AdminOperationName::WsfDailyRefresh
        | AdminOperationName::WsfShortNotifyingRefresh
        | AdminOperationName::WsfNotifyingRefresh => {
            match dispatch_admitted_scheduler_wsf_operation(admitted) {
                WsfAdmittedSchedulerRegistryDispatch::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
                selected => AdmittedSchedulerRegistryDispatch::Wsf(selected),
            }
        }
        AdminOperationName::CapacityObservationRetention => {
            match select_admitted_capacity_observation_retention(admitted) {
                AdmittedCapacityObservationRetentionSelection::Accepted(body) => {
                    AdmittedSchedulerRegistryDispatch::CapacityObservationRetention(body)
                }
                AdmittedCapacityObservationRetentionSelection::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        AdminOperationName::CameraLineDetectionRefresh => {
            match AdmittedCameraLineDetectionRefresh::<
                crate::contract::CameraLineDetectionStatus,
            >::select_scheduler(admitted)
            {
                AdmittedCameraLineDetectionSchedulerSelection::Accepted(body) => {
                    AdmittedSchedulerRegistryDispatch::CameraLineDetectionRefresh(Box::new(body))
                }
                AdmittedCameraLineDetectionSchedulerSelection::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        AdminOperationName::ClearWsfMemoryCache => {
            match AdmittedClearWsfMemoryCacheBody::select_scheduled(admitted) {
                AdmittedClearWsfMemoryCacheSelection::Accepted(body) => {
                    AdmittedSchedulerRegistryDispatch::ClearWsfMemoryCache(body)
                }
                AdmittedClearWsfMemoryCacheSelection::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        AdminOperationName::DemandEventsRefresh => {
            match AdmittedDemandEventRefresh::select_scheduler(admitted) {
                AdmittedDemandEventSchedulerSelection::Accepted(body) => {
                    AdmittedSchedulerRegistryDispatch::DemandEventsRefresh(body)
                }
                AdmittedDemandEventSchedulerSelection::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        AdminOperationName::FareCatalogRefresh => {
            match select_admitted_fare_catalog_refresh(admitted) {
                AdmittedFareCatalogRefreshSelection::Accepted(body) => {
                    AdmittedSchedulerRegistryDispatch::FareCatalogRefresh(body)
                }
                AdmittedFareCatalogRefreshSelection::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(*admitted)
                }
            }
        }
        AdminOperationName::GoogleRoutesUsageExport => {
            match AdmittedGoogleRoutesUsageExportBody::select_scheduled(admitted) {
                AdmittedGoogleRoutesUsageExportSelection::Accepted(body) => {
                    AdmittedSchedulerRegistryDispatch::GoogleRoutesUsageExport(body)
                }
                AdmittedGoogleRoutesUsageExportSelection::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        AdminOperationName::OpenaiCameraLineDetectionRefresh => {
            match AdmittedOpenaiCameraRefreshBody::select_scheduled(admitted) {
                AdmittedOpenaiCameraRefreshSelection::Accepted(body) => {
                    AdmittedSchedulerRegistryDispatch::OpenaiCameraLineDetectionRefresh(body)
                }
                AdmittedOpenaiCameraRefreshSelection::Rejected(admitted) => {
                    AdmittedSchedulerRegistryDispatch::Rejected(admitted)
                }
            }
        }
        AdminOperationName::LeaderboardRebuild
        | AdminOperationName::SupporterEntitlementReconcile
        | AdminOperationName::SupporterProviderActionWindowCleanup
        | AdminOperationName::TideForecastRefresh
        | AdminOperationName::WeatherForecastRefresh => {
            // these accepted actors are manual-only and never gain scheduler provenance here
            AdmittedSchedulerRegistryDispatch::Rejected(admitted)
        }
    }
}

/// Select one already-authorized manual run without granting authorization or scheduler metadata.
///
/// Authentication, owner authorization and confirmation remain the responsibility of the caller
/// that supplied this committed run; this post-acquisition boundary grants none of them.
pub fn dispatch_authorized_manual_operation(
    run: AdminOperationRun,
) -> AdmittedManualRegistryDispatch {
    // the logical key chooses one existing leaf, which revalidates the physical lease identity
    match run.requested_operation() {
        AdminOperationName::WsfRefresh
        | AdminOperationName::ScheduleRefresh
        | AdminOperationName::WsfShortRefresh
        | AdminOperationName::WsfLongRefresh
        | AdminOperationName::WsfDailyRefresh
        | AdminOperationName::WsfShortNotifyingRefresh
        | AdminOperationName::WsfNotifyingRefresh => {
            match dispatch_authorized_manual_wsf_run(run) {
                WsfAdmittedManualRegistryDispatch::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
                selected => AdmittedManualRegistryDispatch::Wsf(selected),
            }
        }
        AdminOperationName::CapacityObservationRetention => {
            match select_admitted_manual_capacity_observation_retention(run) {
                AdmittedManualCapacityObservationRetentionSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::CapacityObservationRetention(body)
                }
                AdmittedManualCapacityObservationRetentionSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        AdminOperationName::CameraLineDetectionRefresh => {
            match AdmittedCameraLineDetectionRefresh::<
                crate::contract::CameraLineDetectionStatus,
            >::select_manual(run)
            {
                AdmittedCameraLineDetectionManualSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::CameraLineDetectionRefresh(body)
                }
                AdmittedCameraLineDetectionManualSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        AdminOperationName::ClearWsfMemoryCache => {
            match AdmittedClearWsfMemoryCacheBody::select_authorized_manual(run) {
                AdmittedManualClearWsfMemoryCacheSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::ClearWsfMemoryCache(body)
                }
                AdmittedManualClearWsfMemoryCacheSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        AdminOperationName::DemandEventsRefresh => {
            match AdmittedDemandEventRefresh::select_manual(run) {
                AdmittedDemandEventManualSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::DemandEventsRefresh(body)
                }
                AdmittedDemandEventManualSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        AdminOperationName::FareCatalogRefresh => {
            match select_admitted_manual_fare_catalog_refresh(run) {
                AdmittedManualFareCatalogRefreshSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::FareCatalogRefresh(body)
                }
                AdmittedManualFareCatalogRefreshSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(*run)
                }
            }
        }
        AdminOperationName::GoogleRoutesUsageExport => {
            match AdmittedGoogleRoutesUsageExportBody::select_authorized_manual(run) {
                AdmittedManualGoogleRoutesUsageExportSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::GoogleRoutesUsageExport(body)
                }
                AdmittedManualGoogleRoutesUsageExportSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        AdminOperationName::LeaderboardRebuild => match select_admitted_leaderboard_rebuild(run) {
            AdmittedLeaderboardRebuildSelection::Accepted(body) => {
                AdmittedManualRegistryDispatch::LeaderboardRebuild(body)
            }
            AdmittedLeaderboardRebuildSelection::Rejected(run) => {
                AdmittedManualRegistryDispatch::Rejected(run)
            }
        },
        AdminOperationName::OpenaiCameraLineDetectionRefresh => {
            match AdmittedOpenaiCameraRefreshBody::select_authorized_manual(run) {
                AdmittedManualOpenaiCameraRefreshSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::OpenaiCameraLineDetectionRefresh(body)
                }
                AdmittedManualOpenaiCameraRefreshSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        // the manual registry key owns the actual async recovery; recurring recovery is direct
        AdminOperationName::SupporterEntitlementReconcile => {
            match select_admitted_supporter_reconcile(run) {
                AdmittedSupporterReconcileSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::SupporterEntitlementReconcile(body)
                }
                AdmittedSupporterReconcileSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        // the recurring cleanup remains direct and never borrows registry scheduler provenance
        AdminOperationName::SupporterProviderActionWindowCleanup => {
            match select_admitted_supporter_action_window_cleanup(run) {
                AdmittedSupporterActionWindowCleanupSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::SupporterProviderActionWindowCleanup(body)
                }
                AdmittedSupporterActionWindowCleanupSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
        AdminOperationName::TideForecastRefresh => {
            match select_admitted_manual_tide_forecast_refresh(run) {
                AdmittedManualTideForecastRefreshSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::TideForecastRefresh(body)
                }
                AdmittedManualTideForecastRefreshSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(*run)
                }
            }
        }
        AdminOperationName::WeatherForecastRefresh => {
            match AdmittedWeatherForecastRefresh::select_authorized_manual(run) {
                AdmittedWeatherForecastSelection::Accepted(body) => {
                    AdmittedManualRegistryDispatch::WeatherForecastRefresh(body)
                }
                AdmittedWeatherForecastSelection::Rejected(run) => {
                    AdmittedManualRegistryDispatch::Rejected(run)
                }
            }
        }
    }
}
