//! Exercise the admitted actual long-refresh composition without live effects.

use super::*;
use crate::{
    api::admin_operations_route::AdminOperationName,
    jobs::{
        admin_operation::{LeaseToken, OperationStatus},
        admin_operation_acquisition::{
            AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
            AdminOperationAcquisitionInputs, AdminOperationLeaseRow, MarkAdminOperationRunning,
            acquire_admin_operation_lease,
        },
        ownership::OwnerEpoch,
        wsf_bulletin_terminal_adapter::tests::terminal_bulletin_integration_fixture,
        wsf_camera_refresh::ConfiguredCameraRecord,
        wsf_job_json_async_provider::{WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncHeaderDelivery},
        wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonProvider},
        wsf_json_provider::WsfJsonRequest,
        wsf_terminal_model_cache::WsfTerminalOverrideProjection,
        wsf_terminal_refresh::TerminalCacheRecord,
    },
    persistence::admin_operation_sql::AdminOperationStatement,
};
use js_json_text::{Json, Kind};
use std::{
    cell::Cell,
    cmp::Ordering,
    future::{Future, Ready, ready},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

/// Supply deterministic acquisition clocks and a synthetic lease token.
struct LeaseFixture;
impl AdminOperationAcquisitionInputs for LeaseFixture {
    type Error = &'static str;
    /// Sample an isolated valid acquisition time.
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(100_000)
    }
    /// Sample the model timestamp separately.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(100_001)
    }
    /// Produce a deterministic, nonsecret fixture token.
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        Ok(LeaseToken([7; 16]))
    }
}
impl AdminOperationAcquisitionDatabase for LeaseFixture {
    type Error = &'static str;
    /// Start the synthetic acquisition transaction.
    fn begin(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }
    /// Reject an unexpected begin failure path.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected discard")
    }
    /// Supply an existing idle physical lease row.
    fn lock_row(
        &mut self,
        _: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(vec![AdminOperationLeaseRow {
            created_at_ms: 10,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: None,
            lease_token: None,
            operation: operation.to_owned(),
            result: None,
            started_at_ms: None,
            status: OperationStatus::Idle,
            updated_at_ms: 10,
        }])
    }
    /// Existing rows never require first-use insertion.
    fn ensure_row(
        &mut self,
        _: AdminOperationStatement,
        _: &'static str,
        _: i64,
    ) -> Result<u64, Self::Error> {
        panic!("unexpected insert")
    }
    /// Return the exact physical running-state projection.
    fn mark_running(
        &mut self,
        _: AdminOperationStatement,
        m: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(vec![AdminOperationLeaseRow {
            created_at_ms: 10,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: Some(m.lease_expires_at_ms),
            lease_token: Some(m.lease_token.to_owned()),
            operation: m.operation.to_owned(),
            result: None,
            started_at_ms: Some(m.started_at_ms),
            status: OperationStatus::Running,
            updated_at_ms: m.updated_at_ms,
        }])
    }
    /// Confirm the synthetic transaction before obtaining a real run permit.
    fn commit(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }
    /// Reject unexpected ambiguous commit custody.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected discard")
    }
    /// Reject unexpected rollback.
    fn rollback(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        panic!("unexpected rollback")
    }
    /// Reject unexpected failed rollback.
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected discard")
    }
}

/// Acquire the actual sealed run through the existing transaction owner.
fn run_fixture(scheduler: &SchedulerOwnership, operation: AdminOperationName) -> AdminOperationRun {
    let AdminOperationAcquisition::Acquired(committed) =
        acquire_admin_operation_lease(scheduler, operation, &mut LeaseFixture, &mut LeaseFixture)
            .unwrap()
    else {
        panic!("expected committed fixture lease")
    };
    committed
        .start(scheduler, AdminOperationRun::from_permit)
        .unwrap()
}

type Body = Ready<WsfJobJsonAsyncBodyDelivery<&'static str>>;
struct Header {
    gate: Rc<Cell<bool>>,
    delivery: Option<WsfJobJsonAsyncHeaderDelivery<&'static str, Body>>,
}
impl Future for Header {
    type Output = WsfJobJsonAsyncHeaderDelivery<&'static str, Body>;
    /// Retain the physical header result until the test releases its gate.
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        // a pending request must survive the outer logical failure
        if !this.gate.get() {
            return Poll::Pending;
        }
        Poll::Ready(this.delivery.take().expect("one header settlement"))
    }
}

struct Transport {
    starts: Rc<RefCell<Vec<&'static str>>>,
    vessel_gate: Rc<Cell<bool>>,
    invalid_camera: bool,
}
impl WsfJobJsonAsyncTransport for Transport {
    type Error = &'static str;
    type BodyFuture = Body;
    type RequestFuture = Header;
    /// Capture stage labels from the actual endpoint selected by each actor.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Header, Self::Error> {
        let url = request.url();
        let stage = if url.contains("Cameras.ashx") {
            "camera"
        } else if url.contains("/vessels/") {
            "vessel"
        } else if url.contains("/terminalsandmates/") {
            "route"
        } else if url.contains("/terminals/") {
            "terminal"
        } else {
            panic!("unexpected fixture endpoint")
        };
        self.starts.borrow_mut().push(stage);
        let gate = if stage == "vessel" {
            Rc::clone(&self.vessel_gate)
        } else {
            Rc::new(Cell::new(true))
        };
        // a malformed decoded camera value exercises actor rejection, not source fallback
        let delivery = if stage == "camera" && self.invalid_camera {
            WsfJobJsonAsyncHeaderDelivery::Response {
                status: 200,
                body: ready(WsfJobJsonAsyncBodyDelivery::Bytes(vec![1])),
            }
        } else {
            WsfJobJsonAsyncHeaderDelivery::Timeout
        };
        Ok(Header {
            gate,
            delivery: Some(delivery),
        })
    }
}
struct Parser;
struct BoolDocument;
impl Json for BoolDocument {
    type Node = ();
    /// Return a noncamera scalar that the actual mapper rejects.
    fn kind(&self, _: ()) -> Kind<'_> {
        Kind::Bool(true)
    }
    /// The scalar has no object fields.
    fn field(&self, _: (), _: &str) -> Option<()> {
        None
    }
    /// The scalar has no array length.
    fn array_len(&self, _: ()) -> Option<usize> {
        None
    }
    /// The scalar has no array entries.
    fn array_item(&self, _: (), _: usize) -> Option<()> {
        None
    }
}
impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = ();
    type View<'body> = BoolDocument;
    /// Decode only the intentional malformed-camera fixture.
    fn decode(&mut self, bytes: &[u8]) -> Result<WsfJobJsonDocument<BoolDocument>, Self::Error> {
        assert_eq!(bytes, [1]);
        Ok(WsfJobJsonDocument::new(BoolDocument, ()))
    }
}

struct Metadata;
impl WsfConfiguredCameraSource for Metadata {
    /// Timeout fixtures never ask for configured camera cache rows.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord> {
        panic!("unexpected camera cache")
    }
}
impl WsfCameraOverrideAuthority for Metadata {
    type Error = &'static str;
    /// Reject any unexpected camera update effect.
    fn camera_override(&mut self, _: &str) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        panic!("unexpected camera override")
    }
}
impl WsfRouteStaticDataAuthority for Metadata {
    type StaticData = ();
    /// No route mates are available in these fixtures.
    fn static_route_data(&mut self, _: &str) {
        panic!("unexpected route details")
    }

    /// The scalar fixture is a complete value rather than a partial model object.
    fn merge_existing_static_data(
        &self,
        _previous: &Self::StaticData,
        incoming: Self::StaticData,
    ) -> Self::StaticData {
        incoming
    }
}
impl WsfRouteDateAuthority for Metadata {
    /// No per-route detail requests should occur.
    fn current_route_date(&mut self) -> String {
        panic!("unexpected detail date")
    }
}
impl WsfTerminalRefreshMetadata for Metadata {
    /// No terminal rows are published for unavailable feeds.
    fn now_ms(&mut self) -> i64 {
        panic!("unexpected terminal clock")
    }
    /// No terminal override lookup is expected.
    fn public_terminal_slug(&mut self, _: &str) -> Option<String> {
        panic!("unexpected slug")
    }
    /// Provide an inert fixture origin.
    fn base_url(&self) -> &str {
        "https://fixture.test"
    }
    /// No terminal comparison is expected.
    fn compare_terminal_names(&mut self, _: &str, _: &str) -> Ordering {
        panic!("unexpected sort")
    }
}
impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for Metadata {
    type Error = &'static str;
    /// Reject an unexpected terminal cache write.
    fn terminal_override(
        &mut self,
        _: &str,
        _: Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        panic!("unexpected terminal override")
    }
}
impl WsfCameraTitleComparator for Metadata {
    type Error = &'static str;
    /// Reject an unexpected camera comparison.
    fn compare_camera_titles(&mut self, _: &str, _: &str) -> Result<Ordering, Self::Error> {
        panic!("unexpected camera sort")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Observation {
    Failed(WsfLongRefreshPhase),
    Authority(WsfLongRefreshPhase),
    Fallback,
}
struct Observer(Rc<RefCell<Vec<Observation>>>);
impl<C, V, T, F> WsfLongRefreshAsyncObserver<C, V, T, F> for Observer {
    /// Capture authority loss without initiating an effect.
    fn authority_failed(
        &mut self,
        phase: WsfLongRefreshPhase,
        _: &AdminOperationEffectAdmissionError,
    ) {
        self.0.borrow_mut().push(Observation::Authority(phase));
    }
    /// Observe logical camera rejection before drain completes.
    fn camera_failed(&mut self, _: &C) {
        self.0
            .borrow_mut()
            .push(Observation::Failed(WsfLongRefreshPhase::Cameras));
    }
    /// Observe logical vessel rejection.
    fn vessel_failed(&mut self, _: &V) {
        self.0
            .borrow_mut()
            .push(Observation::Failed(WsfLongRefreshPhase::Vessels));
    }
    /// Observe logical route rejection.
    fn routes_failed(&mut self, _: &WsfRouteRefreshAsyncError) {
        self.0
            .borrow_mut()
            .push(Observation::Failed(WsfLongRefreshPhase::Routes));
    }
    /// Observe terminal rejection.
    fn terminals_failed(&mut self, _: &T) {
        self.0
            .borrow_mut()
            .push(Observation::Failed(WsfLongRefreshPhase::Terminals));
    }
    /// Count typed fallback evidence from each actual request.
    fn provider_fallback(&mut self, _: WsfLongRefreshFallbackEndpoint<'_>, _: &F) {
        self.0.borrow_mut().push(Observation::Fallback);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Success,
    CameraFailure,
    OwnerLoss,
    WrongOperation,
    Overlap,
}

/// Drive the actual orchestration and observe its live physical/logical guards.
fn exercise(case: Case) {
    let scheduler = RefCell::new(SchedulerOwnership::booting());
    scheduler.borrow_mut().mark_web_ready().unwrap();
    scheduler
        .borrow_mut()
        .activate(OwnerEpoch::new(17))
        .unwrap();
    let operation = if case == Case::WrongOperation {
        AdminOperationName::WsfShortRefresh
    } else {
        AdminOperationName::WsfLongRefresh
    };
    let run = RefCell::new(run_fixture(&scheduler.borrow(), operation));
    let authority = WsfLongOperationAuthority::new(&run, &scheduler);
    let mut provider = WsfJobJsonProvider::new();
    let starts = Rc::new(RefCell::new(Vec::new()));
    let vessel_gate = Rc::new(Cell::new(!matches!(
        case,
        Case::CameraFailure | Case::OwnerLoss
    )));
    let mut transport = Transport {
        starts: Rc::clone(&starts),
        vessel_gate: Rc::clone(&vessel_gate),
        invalid_camera: case == Case::CameraFailure,
    };
    let mut parser = Parser;
    let bound = authority.bind_client(&mut provider, &mut transport, &mut parser);
    let client = bound.shared_client();
    let state = RefCell::new(WsfLongRefreshState::idle());
    // reserve an existing physical generation for overlap without starting another request
    if case == Case::Overlap {
        let started = WSF_LONG_REFRESH
            .start(
                &scheduler.borrow(),
                &mut state.borrow_mut(),
                WsfLongRefreshInvocation::Manual,
            )
            .unwrap();
        assert!(matches!(started, WsfLongRefreshStart::Started(_)));
    }
    let mut camera_cache = WsfCameraModelCache::new();
    let mut vessel_cache = WsfVesselModelCache::new();
    let mut vessel_state = WsfVesselMetadataState::new();
    let mut route_cache = WsfRouteModelCache::new();
    let (mut bulletins, mut sql, _) = terminal_bulletin_integration_fixture();
    let mut terminal_cache = WsfRefreshTerminalCache::new();
    let mut terminal_state = WsfTerminalRefreshState::new();
    let observations = Rc::new(RefCell::new(Vec::new()));
    let mut observer = Observer(Rc::clone(&observations));
    let mut configured = Metadata;
    let mut overrides = Metadata;
    let mut route_static = Metadata;
    let mut route_dates = Metadata;
    let mut terminal_metadata = Metadata;
    let mut future = Box::pin(run_wsf_long_refresh_async(
        WsfLongRefreshAsyncInputs {
            client: &bound,
            state: &state,
            invocation: WsfLongRefreshInvocation::Manual,
            access_code: "fixture",
            timeout: WsfJsonTimeout::from_number(10_000.0),
            configured_cameras: &mut configured,
            camera_cache: &mut camera_cache,
            camera_overrides: &mut overrides,
            vessel_state: &mut vessel_state,
            vessel_cache: &mut vessel_cache,
            route_cache: &mut route_cache,
            route_static: &mut route_static,
            route_dates: &mut route_dates,
            route_date: "2026-11-25",
            bulletin_adapter: &mut bulletins,
            terminal_cache: &mut terminal_cache,
            terminal_metadata: &mut terminal_metadata,
            terminal_sql: &mut sql,
            terminal_state: &mut terminal_state,
            force_bulletins: false,
        },
        &mut observer,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    let first = future.as_mut().poll(&mut cx);
    let result = match case {
        Case::CameraFailure | Case::OwnerLoss => {
            assert!(first.is_pending());
            assert_eq!(*starts.borrow(), ["camera", "vessel"]);
            assert!(state.borrow().is_in_flight());
            assert_eq!(client.pending_requests(), 1);
            // camera failure becomes visible while the vessel's physical request stays owned
            if case == Case::CameraFailure {
                assert!(!client.status().warming());
                assert_eq!(
                    *observations.borrow(),
                    [Observation::Failed(WsfLongRefreshPhase::Cameras)]
                );
            } else {
                assert!(client.status().warming());
                scheduler
                    .borrow_mut()
                    .lose_owner(OwnerEpoch::new(17))
                    .unwrap();
            }
            vessel_gate.set(true);
            let Poll::Ready(result) = future.as_mut().poll(&mut cx) else {
                panic!("fixture must drain")
            };
            result
        }
        _ => {
            let Poll::Ready(result) = first else {
                panic!("fixture must settle")
            };
            result
        }
    };
    drop(future);
    match case {
        Case::Success => {
            assert!(matches!(
                result,
                Ok(WsfLongRefreshAsyncCompletion::Completed { .. })
            ));
            let status = client.status();
            assert!(status.core_ready());
            assert!(!status.warming());
            assert_eq!(client.pending_requests(), 0);
            assert_eq!(observations.borrow().len(), 6);
            // derive stage order from physical starts, not a separate declared trace
            let mut stages = starts.borrow().clone();
            stages.dedup();
            assert_eq!(stages, ["camera", "vessel", "route", "terminal"]);
            println!(
                "TRACE [\"long-refresh-composition\",[{:?},{},{}]]",
                stages,
                status.core_ready(),
                status.warming()
            );
        }
        Case::CameraFailure => {
            assert!(matches!(
                result,
                Ok(WsfLongRefreshAsyncCompletion::Failed {
                    phase: WsfLongRefreshPhase::Cameras,
                    drain: WsfLongRefreshPhysicalDrain::MetadataSibling { failed: false },
                    ..
                })
            ));
            assert!(!client.status().core_ready());
            assert!(!client.status().warming());
            assert_eq!(client.pending_requests(), 0);
            assert!(
                starts
                    .borrow()
                    .iter()
                    .all(|stage| matches!(*stage, "camera" | "vessel"))
            );
        }
        Case::OwnerLoss => {
            assert!(matches!(
                result,
                Ok(WsfLongRefreshAsyncCompletion::Failed {
                    phase: WsfLongRefreshPhase::Vessels | WsfLongRefreshPhase::Routes,
                    ..
                })
            ));
            assert_eq!(*starts.borrow(), ["camera", "vessel"]);
            assert!(!client.status().core_ready());
            assert!(!client.status().warming());
            assert_eq!(client.pending_requests(), 0);
        }
        Case::WrongOperation => {
            assert_eq!(result, Err(WsfLongRefreshAsyncStartError::InvalidOperation))
        }
        Case::Overlap => assert_eq!(result, Ok(WsfLongRefreshAsyncCompletion::Overlapping)),
    }
    // refused and overlapping calls cannot initiate transport work or alter provider readiness
    if matches!(case, Case::WrongOperation | Case::Overlap) {
        assert!(starts.borrow().is_empty());
        assert_eq!(client.status(), WsfJsonStatus::new());
    }
    assert_eq!(state.borrow().is_in_flight(), case == Case::Overlap);
}

/// Successful source fallbacks preserve the full stage order and final readiness.
#[test]
fn actual_long_pipeline_emits_source_order() {
    exercise(Case::Success);
}
/// First rejection clears logical warming while the sibling remains owned.
#[test]
fn actual_long_camera_failure_drains_sibling() {
    exercise(Case::CameraFailure);
}
/// A lost owner cannot start verbose or downstream work after accepted requests settle.
#[test]
fn actual_long_owner_loss_blocks_later_requests() {
    exercise(Case::OwnerLoss);
}
/// The typed client rejects wrong lease operations and overlapping generations.
#[test]
fn actual_long_refuses_unproven_or_overlapping_invocations() {
    exercise(Case::WrongOperation);
    exercise(Case::Overlap);
}
