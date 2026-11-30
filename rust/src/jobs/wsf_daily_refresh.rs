//! Daily 04:10 WSF route-vessel inference under the shared WSF registry lease.

use super::admin_operation::{
    ADMIN_OPERATION_LEASE_MS, ADMIN_OPERATION_LEASE_RENEWAL_MS, AcquireDecision,
    AdminOperationLease, BusyLease, FinishError, LeaseGuard, LeaseOutcome, LeaseToken,
};
use super::ownership::{AdmissionError, AdmissionTicket, OwnerEpoch, SchedulerOwnership};
use super::schedule::{DailyCadence, TimeZone};
use super::wsf_normal_route_vessels::{
    NormalRouteVesselEffects, NormalRouteVesselError, NormalRouteVesselResult,
    refresh_normal_route_vessels,
};

pub const WSF_DAILY_REFRESH_LEASE_OPERATION: &str = "wsf-refresh";

/// Preserve the one daily invocation and its shared WSF owner-operation policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfDailyRefreshJob {
    pub admin_allowed: bool,
    pub cadence: DailyCadence,
    pub description: &'static str,
    pub destructive: bool,
    pub entrypoint_selector: &'static str,
    pub job_id: &'static str,
    pub lease_ms: i64,
    pub lease_operation: &'static str,
    pub lease_renewal_ms: i64,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const WSF_DAILY_REFRESH: WsfDailyRefreshJob = WsfDailyRefreshJob {
    admin_allowed: true,
    cadence: DailyCadence {
        hour: 4,
        minute: 10,
        second: 0,
        time_zone: TimeZone::ServerLocal,
    },
    description: "Runs daily WSF route-to-vessel inference.",
    destructive: false,
    entrypoint_selector: "scheduler-active web process or authenticated owner operation",
    job_id: "job.wsf-daily-refresh",
    lease_ms: ADMIN_OPERATION_LEASE_MS,
    lease_operation: WSF_DAILY_REFRESH_LEASE_OPERATION,
    lease_renewal_ms: ADMIN_OPERATION_LEASE_RENEWAL_MS,
    notifications: "none",
    registry_operation: "wsf-daily-refresh",
    retry: "no automatic retry",
    shutdown: "tracked only when invoked through the server background registry",
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WsfDailyRefreshInvocation {
    Scheduled(AdmissionTicket),
    ManualOwner(OwnerEpoch),
}

/// Retain scheduler or explicit manual process identity until shared-lease acquisition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedWsfDailyRefresh {
    invocation: WsfDailyRefreshInvocation,
}

impl WsfDailyRefreshJob {
    /// Admit only the existing scheduler-active daily callback.
    pub fn prepare_scheduled(
        self,
        scheduler: &SchedulerOwnership,
    ) -> Result<PreparedWsfDailyRefresh, AdmissionError> {
        Ok(PreparedWsfDailyRefresh {
            invocation: WsfDailyRefreshInvocation::Scheduled(scheduler.admit()?),
        })
    }

    /// Represent an authenticated owner request using its process-local lease epoch.
    pub const fn prepare_manual_owner(self, owner_epoch: OwnerEpoch) -> PreparedWsfDailyRefresh {
        PreparedWsfDailyRefresh {
            invocation: WsfDailyRefreshInvocation::ManualOwner(owner_epoch),
        }
    }
}

/// Return exact effect custody or the incumbent shared WSF lease.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started daily refresh must execute or intentionally leave its shared lease"]
pub enum WsfDailyRefreshStart {
    Started(RunningWsfDailyRefresh),
    Busy(BusyLease),
}

/// Keep lifecycle denial separate from shared lease arithmetic failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfDailyRefreshStartError {
    Admission(AdmissionError),
    Lease(FinishError),
}

impl PreparedWsfDailyRefresh {
    /// Revalidate scheduled work and acquire the existing `wsf-refresh` row.
    pub fn start(
        self,
        scheduler: &SchedulerOwnership,
        lease: &mut AdminOperationLease,
        now_ms: i64,
        token: LeaseToken,
    ) -> Result<WsfDailyRefreshStart, WsfDailyRefreshStartError> {
        let owner_epoch = match self.invocation {
            WsfDailyRefreshInvocation::Scheduled(ticket) => {
                scheduler
                    .validate(ticket)
                    .map_err(WsfDailyRefreshStartError::Admission)?;
                ticket.epoch()
            }
            WsfDailyRefreshInvocation::ManualOwner(owner_epoch) => owner_epoch,
        };
        match lease
            .acquire(now_ms, token, owner_epoch)
            .map_err(WsfDailyRefreshStartError::Lease)?
        {
            AcquireDecision::Started(guard) => {
                Ok(WsfDailyRefreshStart::Started(RunningWsfDailyRefresh {
                    guard,
                }))
            }
            AcquireDecision::Busy(busy) => Ok(WsfDailyRefreshStart::Busy(busy)),
        }
    }
}

/// Own the shared WSF lease until the existing inference loop completes once.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a running daily refresh must execute or leave the shared WSF lease to expire"]
pub struct RunningWsfDailyRefresh {
    guard: LeaseGuard,
}

impl RunningWsfDailyRefresh {
    /// Expose the shared row token without creating a daily-only lock.
    pub const fn token(&self) -> LeaseToken {
        self.guard.token()
    }

    /// Renew only the still-owned shared WSF row through the ordinary heartbeat.
    pub fn renew(&self, lease: &mut AdminOperationLease, now_ms: i64) -> Result<i64, FinishError> {
        lease.renew(self.guard, now_ms)
    }

    /// Execute the existing 28-day route-vessel algorithm exactly once.
    pub fn execute<E: NormalRouteVesselEffects>(
        self,
        effects: &mut E,
    ) -> CompletedWsfDailyRefresh<E::Error> {
        CompletedWsfDailyRefresh {
            guard: self.guard,
            outcome: refresh_normal_route_vessels(effects),
        }
    }
}

/// Preserve the complete inner result or error until the token-fenced terminal write.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a completed daily refresh must receive a shared-lease terminal decision"]
pub struct CompletedWsfDailyRefresh<E> {
    guard: LeaseGuard,
    outcome: Result<NormalRouteVesselResult, NormalRouteVesselError<E>>,
}

impl<E> CompletedWsfDailyRefresh<E> {
    /// Finish succeeded or failed without retrying the inner provider or store work.
    pub fn finish(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> (
        Result<NormalRouteVesselResult, NormalRouteVesselError<E>>,
        Result<(), FinishError>,
    ) {
        let lease_outcome = if self.outcome.is_ok() {
            LeaseOutcome::Succeeded
        } else {
            LeaseOutcome::Failed
        };
        let fenced = lease.finish(self.guard, lease_outcome, now_ms);
        (self.outcome, fenced)
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::super::admin_operation::OperationStatus;
    use super::super::ownership::SchedulerState;
    use super::super::wsf_normal_route_vessels::{
        NORMAL_ROUTE_REQUEST_CONCURRENCY, NORMAL_ROUTE_SAMPLE_DAYS, NormalRouteCapacity,
        NormalRoutePair, NormalRouteVesselAssignment, NormalRouteVesselObservation,
        NormalRouteVesselPhase,
    };
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const WSF_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");
    const FIRST_TOKEN: LeaseToken = LeaseToken([41; 16]);
    const OTHER_WSF_TOKEN: LeaseToken = LeaseToken([42; 16]);

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Date(usize),
        Clock,
        Discover(String, usize),
        KnownRoutes,
    }

    struct FakeEffects {
        calls: Vec<Call>,
        discovery: Result<Vec<NormalRoutePair>, &'static str>,
    }

    impl FakeEffects {
        /// Construct a minimal empty-route successful daily inference.
        fn empty() -> Self {
            Self {
                calls: vec![],
                discovery: Ok(vec![]),
            }
        }
    }

    impl NormalRouteVesselEffects for FakeEffects {
        type Assignment = ();
        type Error = &'static str;
        type Route = ();

        /// Return deterministic source-order sample dates.
        fn sample_date(&mut self, offset_days: usize) -> String {
            self.calls.push(Call::Date(offset_days));
            format!("day-{offset_days:02}")
        }

        /// Return one fixed calculation timestamp after date generation.
        fn calculated_at_seconds(&mut self) -> i64 {
            self.calls.push(Call::Clock);
            1_000
        }

        /// Return the configured first-date route discovery result.
        fn discover_route_pairs(
            &mut self,
            date: &str,
            concurrency: usize,
        ) -> Result<Vec<NormalRoutePair>, Self::Error> {
            self.calls
                .push(Call::Discover(date.to_owned(), concurrency));
            self.discovery.clone()
        }

        /// Return an empty cache after successful discovery.
        fn known_route_ids(&mut self) -> Vec<String> {
            self.calls.push(Call::KnownRoutes);
            vec![]
        }

        /// Reject unexpected observation work in the empty fixture.
        fn collect_route_observations(
            &mut self,
            _route_pair: &NormalRoutePair,
            _sample_dates: &[String],
            _concurrency: usize,
        ) -> Result<Vec<NormalRouteVesselObservation>, Self::Error> {
            panic!("empty discovery performs no route observation work")
        }

        /// Preserve ordinary string ordering if a route fixture is later added.
        fn compare_vessel_names(&self, left: &str, right: &str) -> Ordering {
            left.cmp(right)
        }

        /// Return no cached capacity in the empty fixture.
        fn vessel_capacity(&mut self, _vessel_id: &str) -> Option<f64> {
            None
        }

        /// Reject unexpected route lookup in the empty fixture.
        fn find_route(&mut self, _route_id: &str) -> Result<Option<Self::Route>, Self::Error> {
            panic!("empty discovery performs no route lookup")
        }

        /// Reject unexpected capacity mutation in the empty fixture.
        fn update_route_capacity(
            &mut self,
            _route: &mut Self::Route,
            _capacity: NormalRouteCapacity,
        ) -> Result<(), Self::Error> {
            panic!("empty discovery performs no route mutation")
        }

        /// Reject unexpected route save in the empty fixture.
        fn save_route(&mut self, _route: &mut Self::Route) -> Result<(), Self::Error> {
            panic!("empty discovery performs no route save")
        }

        /// Reject unexpected stale-assignment deletion in the empty fixture.
        fn delete_stale_assignments(
            &mut self,
            _route_id: &str,
            _retained_vessel_ids: &[String],
        ) -> Result<(), Self::Error> {
            panic!("empty discovery performs no assignment deletion")
        }

        /// Reject unexpected assignment lookup in the empty fixture.
        fn find_assignment(
            &mut self,
            _route_id: &str,
            _vessel_id: &str,
        ) -> Result<Option<Self::Assignment>, Self::Error> {
            panic!("empty discovery performs no assignment lookup")
        }

        /// Reject unexpected assignment update in the empty fixture.
        fn update_assignment(
            &mut self,
            _existing: &mut Self::Assignment,
            _assignment: &NormalRouteVesselAssignment,
        ) -> Result<(), Self::Error> {
            panic!("empty discovery performs no assignment update")
        }

        /// Reject unexpected assignment save in the empty fixture.
        fn save_assignment(&mut self, _existing: &mut Self::Assignment) -> Result<(), Self::Error> {
            panic!("empty discovery performs no assignment save")
        }

        /// Reject unexpected assignment creation in the empty fixture.
        fn create_assignment(
            &mut self,
            _assignment: &NormalRouteVesselAssignment,
        ) -> Result<(), Self::Error> {
            panic!("empty discovery performs no assignment creation")
        }
    }

    /// Construct an active scheduler owner.
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }

    /// Extract one acquired shared-lease handle.
    fn running(start: WsfDailyRefreshStart) -> RunningWsfDailyRefresh {
        let WsfDailyRefreshStart::Started(running) = start else {
            panic!("daily fixture must acquire the shared WSF row");
        };
        running
    }

    /// Bind daily cadence, shared lease mapping, and no-notification policy to sources.
    #[test]
    fn metadata_matches_scheduler_registry_and_wsf_wrapper() {
        assert_eq!(
            WSF_DAILY_REFRESH.cadence,
            DailyCadence {
                hour: 4,
                minute: 10,
                second: 0,
                time_zone: TimeZone::ServerLocal,
            }
        );
        assert_eq!(WSF_DAILY_REFRESH.lease_operation, "wsf-refresh");
        assert_eq!(WSF_DAILY_REFRESH.notifications, "none");
        assert_eq!(WSF_DAILY_REFRESH.retry, "no automatic retry");
        assert!(SERVER_SOURCE.contains("{ hour: 4, minute: 10, second: 0 }"));
        assert!(SERVER_SOURCE.contains("runOperationInBackground(\"wsf-daily-refresh\")"));
        assert!(ADMIN_SOURCE.contains("WSF_LEASE_OPERATIONS.has(operation) ? \"wsf-refresh\""));
        assert!(ADMIN_SOURCE.contains("\"wsf-daily-refresh\","));
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.wsf-daily-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains("lease: \"shared WSF registry lease\""));
        assert!(WSF_SOURCE.contains("export const updateDaily = async"));
        assert!(WSF_SOURCE.contains("await updateNormalRouteVessels();"));
    }

    /// Reject stale scheduled ownership before acquiring the shared row.
    #[test]
    fn scheduled_admission_is_revalidated_before_shared_lease() {
        let mut scheduler = active_scheduler(2);
        let prepared = WSF_DAILY_REFRESH.prepare_scheduled(&scheduler).unwrap();
        scheduler.lose_owner(OwnerEpoch::new(2)).unwrap();
        let mut lease = AdminOperationLease::idle();
        assert_eq!(
            prepared.start(&scheduler, &mut lease, 0, FIRST_TOKEN),
            Err(WsfDailyRefreshStartError::Admission(
                AdmissionError::Closed(SchedulerState::SchedulerLost)
            ))
        );
        assert_eq!(lease, AdminOperationLease::idle());
    }

    /// Contend with another WSF operation instead of acquiring a daily-only lock.
    #[test]
    fn live_shared_wsf_incumbent_exposes_no_effect_handle() {
        let scheduler = active_scheduler(3);
        let mut lease = AdminOperationLease::idle();
        lease
            .acquire(0, OTHER_WSF_TOKEN, OwnerEpoch::new(99))
            .unwrap();
        assert_eq!(
            WSF_DAILY_REFRESH
                .prepare_manual_owner(OwnerEpoch::new(3))
                .start(&scheduler, &mut lease, 1, FIRST_TOKEN,),
            Ok(WsfDailyRefreshStart::Busy(BusyLease {
                expires_at_ms: ADMIN_OPERATION_LEASE_MS,
                started_at_ms: Some(0),
            }))
        );
        assert_eq!(lease.token(), Some(OTHER_WSF_TOKEN));
    }

    /// Delegate the exact 28-day and route discovery flow to the existing executable.
    #[test]
    fn successful_wrapper_runs_existing_daily_algorithm_once() {
        let scheduler = active_scheduler(4);
        let mut lease = AdminOperationLease::idle();
        let running = running(
            WSF_DAILY_REFRESH
                .prepare_manual_owner(OwnerEpoch::new(4))
                .start(&scheduler, &mut lease, 0, FIRST_TOKEN)
                .unwrap(),
        );
        assert_eq!(
            running
                .renew(&mut lease, ADMIN_OPERATION_LEASE_RENEWAL_MS)
                .unwrap(),
            ADMIN_OPERATION_LEASE_RENEWAL_MS + ADMIN_OPERATION_LEASE_MS
        );
        let mut effects = FakeEffects::empty();
        let (outcome, terminal) = running.execute(&mut effects).finish(&mut lease, 10);
        assert_eq!(
            outcome,
            Ok(NormalRouteVesselResult {
                normal_assignments: 0,
                processed_routes: 0,
                route_ids: vec![],
                routes_discovered: 0,
                skipped_routes: 0,
            })
        );
        assert_eq!(terminal, Ok(()));
        assert_eq!(effects.calls.len(), NORMAL_ROUTE_SAMPLE_DAYS + 3);
        assert_eq!(effects.calls[0], Call::Date(0));
        assert_eq!(effects.calls[27], Call::Date(27));
        assert_eq!(effects.calls[28], Call::Clock);
        assert_eq!(
            effects.calls[29],
            Call::Discover("day-00".to_owned(), NORMAL_ROUTE_REQUEST_CONCURRENCY)
        );
        assert_eq!(effects.calls[30], Call::KnownRoutes);
        assert_eq!(lease.status, OperationStatus::Succeeded);
    }

    /// Preserve the exact inner error and stop without an automatic retry.
    #[test]
    fn inner_failure_finishes_failed_without_retrying_discovery() {
        let scheduler = active_scheduler(5);
        let mut lease = AdminOperationLease::idle();
        let running = running(
            WSF_DAILY_REFRESH
                .prepare_manual_owner(OwnerEpoch::new(5))
                .start(&scheduler, &mut lease, 0, FIRST_TOKEN)
                .unwrap(),
        );
        let mut effects = FakeEffects::empty();
        effects.discovery = Err("provider unavailable");
        let (outcome, terminal) = running.execute(&mut effects).finish(&mut lease, 20);
        assert_eq!(
            outcome,
            Err(NormalRouteVesselError {
                normal_assignments: 0,
                phase: NormalRouteVesselPhase::DiscoverRoutePairs,
                processed_routes: 0,
                skipped_routes: 0,
                source: "provider unavailable",
            })
        );
        assert_eq!(terminal, Ok(()));
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| matches!(call, Call::Discover(_, _)))
                .count(),
            1
        );
        assert_eq!(lease.status, OperationStatus::Failed);
    }
}
