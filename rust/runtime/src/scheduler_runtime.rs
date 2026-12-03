//! Connect physical scheduler ownership and operation fencing to one real tide refresh.

use super::{
    noaa_tide_job_fixture,
    operation_lease_sql::{DisposableOperationLeaseStore, DisposableTideLeaseAcquisition},
    owner_lock::{self, OwnerLockKey},
    postgres::ReadinessDatabase,
};
use ferry_application::jobs::{
    admin_operation::{ADMIN_OPERATION_LEASE_MS, LeaseOutcome, OperationStatus},
    admin_operation_run::AdminOperationRun,
    ownership::SchedulerOwnership,
};
use rustls::RootCertStore;
use std::{net::SocketAddr, thread};
use tokio::runtime::Builder;

const BASE_TIME_MS: i64 = 1_900_000_000_000;

/// Classify the isolated end-to-end dispatch without exposing provider or database details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SchedulerRuntimeError {
    Configuration,
    Ownership,
    Lease,
    Job,
    Verification,
}

/// Record only the externally countable dispatch invariants used by the smoke test.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct SchedulerRuntimeEvidence {
    pub(super) completed_jobs: usize,
    pub(super) duplicate_suppressed: usize,
    pub(super) owner_loss_suppressed: usize,
    pub(super) lease_fence_suppressed: usize,
}

/// Run one physical owner generation through lease admission, provider I/O and durable writes.
pub(super) fn verify_disposable(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
) -> Result<SchedulerRuntimeEvidence, SchedulerRuntimeError> {
    database
        .require_fixture()
        .map_err(|_| SchedulerRuntimeError::Configuration)?;
    let key = OwnerLockKey::new(i32::from_be_bytes(*b"FFYI"), 2)
        .map_err(|_| SchedulerRuntimeError::Configuration)?;
    owner_lock::with_disposable_ownership(database, key, |scheduler| {
        run_owned_dispatch(endpoint, roots, database, scheduler)
    })
    .map_err(|_| SchedulerRuntimeError::Ownership)?
}

/// Keep the physical advisory lock observed while every operation token reaches terminal state.
fn run_owned_dispatch(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
    scheduler: &SchedulerOwnership,
) -> Result<SchedulerRuntimeEvidence, SchedulerRuntimeError> {
    let mut leases = DisposableOperationLeaseStore::start_disposable(database)
        .map_err(|_| SchedulerRuntimeError::Lease)?;
    let first = acquired(leases.acquire(
        scheduler,
        ferry_application::api::admin_operations_route::AdminOperationName::TideForecastRefresh,
        BASE_TIME_MS,
        ferry_application::jobs::admin_operation::LeaseToken([0x31; 16]),
    ))?;
    // a second dispatch in the same lease window must stop before provider selection
    if !matches!(
        leases
            .acquire(
                scheduler,
                ferry_application::api::admin_operations_route::AdminOperationName::TideForecastRefresh,
                BASE_TIME_MS + 1,
                ferry_application::jobs::admin_operation::LeaseToken([0x32; 16]),
            )
            .map_err(|_| SchedulerRuntimeError::Lease)?,
        DisposableTideLeaseAcquisition::Busy
    ) {
        return Err(SchedulerRuntimeError::Verification);
    }
    let (client, store) = noaa_tide_job_fixture::admitted_ports(endpoint, roots, database)
        .map_err(|_| SchedulerRuntimeError::Configuration)?;
    let owned_scheduler = *scheduler;
    // a scoped worker avoids nesting a Tokio runtime inside the caller's runtime thread
    let mut completed = thread::scope(|scope| {
        scope
            .spawn(move || {
                let runtime = Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| SchedulerRuntimeError::Job)?;
                runtime.block_on(async {
                    let result = noaa_tide_job_fixture::run_admitted(
                        &client,
                        &store,
                        &owned_scheduler,
                        first,
                    )
                    .await
                    .map_err(|_| SchedulerRuntimeError::Job);
                    store.close().await;
                    result
                })
            })
            .join()
            .map_err(|_| SchedulerRuntimeError::Job)?
    })?;
    let finished = leases
        .finish_admitted_tide(&mut completed, BASE_TIME_MS + 2)
        .map_err(|_| SchedulerRuntimeError::Lease)?;
    // the only provider dispatch must own the successful terminal row update
    if !finished.updated || finished.state.status != OperationStatus::Succeeded {
        return Err(SchedulerRuntimeError::Verification);
    }

    let loss_run = acquired(leases.acquire(
        scheduler,
        ferry_application::api::admin_operations_route::AdminOperationName::TideForecastRefresh,
        BASE_TIME_MS + 3,
        ferry_application::jobs::admin_operation::LeaseToken([0x33; 16]),
    ))?;
    let mut lost = *scheduler;
    let epoch = lost.epoch().ok_or(SchedulerRuntimeError::Verification)?;
    lost.lose_owner(epoch)
        .map_err(|_| SchedulerRuntimeError::Verification)?;
    let mut loss_closed = noaa_tide_job_fixture::reject_before_fetch(&lost, loss_run)
        .map_err(|_| SchedulerRuntimeError::Verification)?;
    let loss_finish = leases
        .finish_admitted_tide(&mut loss_closed, BASE_TIME_MS + 4)
        .map_err(|_| SchedulerRuntimeError::Lease)?;
    // owner loss is a failed terminalization but still belongs to its current token
    if !loss_finish.updated || loss_finish.state.status != OperationStatus::Failed {
        return Err(SchedulerRuntimeError::Verification);
    }

    let stale_time = BASE_TIME_MS + 5;
    let mut stale = acquired(leases.acquire(
        scheduler,
        ferry_application::api::admin_operations_route::AdminOperationName::TideForecastRefresh,
        stale_time,
        ferry_application::jobs::admin_operation::LeaseToken([0x34; 16]),
    ))?;
    let takeover_time = stale_time
        .checked_add(ADMIN_OPERATION_LEASE_MS)
        .ok_or(SchedulerRuntimeError::Verification)?;
    let mut replacement = acquired(leases.acquire(
        scheduler,
        ferry_application::api::admin_operations_route::AdminOperationName::TideForecastRefresh,
        takeover_time,
        ferry_application::jobs::admin_operation::LeaseToken([0x35; 16]),
    ))?;
    // renewing the replaced token must close its local effect gate
    if leases
        .renew(scheduler, &mut stale, takeover_time + 1)
        .map_err(|_| SchedulerRuntimeError::Lease)?
    {
        return Err(SchedulerRuntimeError::Verification);
    }
    let mut fence_closed = noaa_tide_job_fixture::reject_before_fetch(scheduler, stale)
        .map_err(|_| SchedulerRuntimeError::Verification)?;
    let stale_finish = leases
        .finish_admitted_tide(&mut fence_closed, takeover_time + 2)
        .map_err(|_| SchedulerRuntimeError::Lease)?;
    // a stale terminalization reads the replacement but cannot mutate it
    if stale_finish.updated || stale_finish.state.status != OperationStatus::Running {
        return Err(SchedulerRuntimeError::Verification);
    }
    replacement.stop_heartbeat();
    let replacement_finish = leases
        .finish(&mut replacement, takeover_time + 3, LeaseOutcome::Failed)
        .map_err(|_| SchedulerRuntimeError::Lease)?;
    // the current replacement token alone may conservatively close its unused lease
    if !replacement_finish.updated || replacement_finish.state.status != OperationStatus::Failed {
        return Err(SchedulerRuntimeError::Verification);
    }
    leases.close().map_err(|_| SchedulerRuntimeError::Lease)?;
    Ok(SchedulerRuntimeEvidence {
        completed_jobs: 1,
        duplicate_suppressed: 1,
        owner_loss_suppressed: 1,
        lease_fence_suppressed: 1,
    })
}

/// Require an acquired lease while preserving a busy result as verification failure.
fn acquired(
    result: Result<DisposableTideLeaseAcquisition, super::operation_lease_sql::DatabaseError>,
) -> Result<AdminOperationRun, SchedulerRuntimeError> {
    match result.map_err(|_| SchedulerRuntimeError::Lease)? {
        DisposableTideLeaseAcquisition::Acquired(run) => Ok(run),
        DisposableTideLeaseAcquisition::Busy => Err(SchedulerRuntimeError::Verification),
    }
}
