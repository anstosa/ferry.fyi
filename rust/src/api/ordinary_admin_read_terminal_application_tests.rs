use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_feature_policy::{AdminFeaturePolicyState, AdminFeaturePolicyUpdate},
        admin_operations_route::{
            AdminOperationName, AdminOperationRunResult, AdminOperationState,
        },
        admin_terminal_locations::AdminTerminalLocationSaveFailure,
        public_features::FeatureFlagName,
    },
    contract::{
        AdminTerminalLocation, AdminTerminalLocationsResponse, TerminalLocationPoints, WsfStatus,
    },
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const SUBJECT: &str = "test-owner-admin-read";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin-read terminal codec")
    }

    /// Reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin-read terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because every fixture request is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected admin-read terminal parser")
    }
}

/// Run actual bodyless parsing and ordinary policy admission without transport effects.
fn parsed(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("admin read did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("admin read parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.48").unwrap(),
                now_ms: 1_000,
                partition_digest: [4, 8, 4, 8, 4, 8],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// Poll one deliberately ready application graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every held in-memory effect settles during the first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert admin-read terminal fixture remained pending"),
    }
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// Return one already-validated synthetic owner identity through required auth.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(100.0),
            access_token: input.authorization,
        }))
    }

    /// Keep the synthetic identity above the inert revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// Obtain the opaque owner identity only through the existing required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer inert-owner-admin"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://ferry.fyi/api/admin/operations",
    };
    // accept only the existing required-auth success variant
    match settle(authorize(AuthMode::Required, input, &mut RequiredAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized owner")
        }
    }
}

struct Effects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze the owner cache clock for deterministic authorization.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the existing configured owner through the identity effect boundary.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "Bearer inert-owner-admin");
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: SUBJECT.into(),
        }))
    }

    /// Keep compatibility lookup unreachable after authoritative identity success.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("authoritative identity reached compatibility lookup"))
    }
}

impl AdminConfirmationComparison for Effects {
    /// Reject confirmation use because this terminal executes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("read terminal reached confirmation comparison")
    }
}

impl AdminFeaturePolicyEffects for Effects {
    type FeatureError = ();

    /// Return one inert current feature state after owner authorization.
    fn read_feature(
        &self,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        self.trace.lock().unwrap().push(feature.as_str());
        ready(Ok(AdminFeaturePolicyState {
            enabled: true,
            kill_switch: false,
            name: feature,
            subjects: Vec::new(),
        }))
    }

    /// Keep feature mutation unreachable from this read-only terminal.
    fn update_feature(
        &self,
        _: FeatureFlagName,
        _: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        std::future::poll_fn(|_| panic!("read terminal reached feature mutation"))
    }
}

impl AdminTerminalLocationEffects for Effects {
    type ListError = ();

    /// Return one inert empty terminal projection after owner authorization.
    fn list_locations(
        &self,
    ) -> impl Future<Output = Result<AdminTerminalLocationsResponse, Self::ListError>> + Send {
        self.trace.lock().unwrap().push("terminals");
        ready(Ok(AdminTerminalLocationsResponse {
            terminals: Vec::new(),
        }))
    }

    /// Keep terminal mutation unreachable from this read-only terminal.
    fn save_locations<'effect>(
        &'effect self,
        _: &'effect str,
        _: TerminalLocationPoints,
    ) -> impl Future<Output = Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure>>
    + Send
    + 'effect {
        std::future::poll_fn(|_| panic!("read terminal reached terminal mutation"))
    }
}

impl AdminOperationsEffects for Effects {
    type ServiceError = ();

    /// Return one inert empty operation registry after owner authorization.
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("operations");
        ready(Ok(Vec::new()))
    }

    /// Keep operation execution unreachable from this read-only terminal.
    fn run_operation(
        &self,
        _: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        std::future::poll_fn(|_| panic!("read terminal reached operation execution"))
    }
}

struct OperationsStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AdminOperationsRouteStatusPort for OperationsStatus {
    /// Retain only the operations owner's final status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("operations-status");
        status()
    }
}

#[derive(Default)]
struct Sink {
    statuses: Vec<u16>,
    set: Vec<BufferedHeaderName>,
    appended: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// Retain final status selection without physical transmission.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.statuses.push(status);
        Ok(())
    }

    /// Retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// Retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.appended.push(name);
        Ok(())
    }

    /// Accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept existing header removal without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Return one stable final WSF status for every selected owner.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Execute one terminal fixture with shared inert effects and no physical output.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    effects: &Effects,
    trace: &Arc<Mutex<Vec<&'static str>>>,
    sink: &mut Sink,
) -> Result<Option<OrdinaryParsedDispatch<'static, ()>>, OrdinaryTerminalError<()>> {
    let user = authorized_user();
    let authorizer = OwnerAuthorizer::new();
    let mut operations_status = OperationsStatus {
        trace: Arc::clone(trace),
    };
    settle(execute_ordinary_admin_read_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminReadTerminalPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: effects,
            terminal_effects: effects,
            operations_effects: effects,
            status: &mut || status(),
            operations_status: &mut operations_status,
        },
        Freshness::default(),
        sink,
    ))
}

/// Feature reads select only the existing owner-authorized feature application and writer.
#[test]
fn feature_read_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/admin/features/leaderboards"),
        &effects,
        &trace,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["owner", "leaderboards"]);
    assert_eq!(sink.statuses, [200]);
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
    assert_eq!(sink.bodies.len(), 1);
}

/// Terminal-location reads select only the existing owner-authorized list and writer.
#[test]
fn terminal_locations_read_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/admin/terminal-locations"),
        &effects,
        &trace,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["owner", "terminals"]);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Operation-status reads select only the existing owner-authorized registry and writer.
#[test]
fn operations_read_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/admin/operations"),
        &effects,
        &trace,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        *trace.lock().unwrap(),
        ["owner", "operations", "operations-status"]
    );
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Unselected owner-admin and held-preflight dispatches retain their original owners.
#[test]
fn unrelated_and_preflight_dispatches_remain_intact() {
    // exercise both a mutation owner and a parser-held preflight
    for (method, target) in [
        ("PUT", "/api/admin/features/leaderboards"),
        ("OPTIONS", "/api/admin/operations"),
    ] {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let effects = Effects {
            trace: Arc::clone(&trace),
        };
        let mut sink = Sink::default();
        let remaining = execute(parsed(method, target), &effects, &trace, &mut sink)
            .unwrap()
            .expect("unselected admin-read dispatch disappeared");

        // the original admitted or preflight parser variant remains distinguishable
        match remaining {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert_eq!(request.ingress().request().target, target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => assert_eq!(method, "OPTIONS"),
            OrdinaryParsedDispatch::Terminal { .. }
            | OrdinaryParsedDispatch::InconsistentSelection(_) => {
                panic!("unselected admin-read dispatch changed ownership")
            }
        }
        assert!(trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}
