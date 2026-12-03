use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        admin_feature_policy::{
            AdminFeaturePolicyEffects, AdminFeaturePolicyState, AdminFeaturePolicyUpdate,
        },
        admin_terminal_locations::{
            AdminTerminalLocationEffects, AdminTerminalLocationSaveFailure,
        },
        public_features::FeatureFlagName,
    },
    contract::{
        AdminTerminalLocation, AdminTerminalLocationsResponse, TerminalLocationPoints,
        TerminalPoint, WsfStatus,
    },
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
        },
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        early_policy::PeerTransport,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

use super::*;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// Reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because every composed owner-admin request is a read.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

/// Complete actual ordinary ingress and admission for one bodyless request.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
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
        panic!("owner-admin read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless read decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.61").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 1, 6, 1, 6, 1],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("owner-admin read did not reach the application")
    };
    request
}

/// Poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("owner-admin read fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// Keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/features/leaderboards",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// Build one isolated owner or nonowner service fixture.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the selected token-bound identity before any service read.
    fn user_info<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner".into());
        // select only the fixture identity returned through the existing owner boundary
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Keep compatibility lookup unreachable after an authoritative identity response.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// Reject confirmation use because this application exposes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("unexpected confirmation comparison")
    }
}

impl AdminFeaturePolicyEffects for Effects {
    type FeatureError = ();

    /// Return the exact selected feature state without storage or provider access.
    fn read_feature(
        &self,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        self.trace
            .lock()
            .unwrap()
            .push(format!("feature:{}", feature.as_str()));
        ready(Ok(AdminFeaturePolicyState {
            enabled: true,
            kill_switch: false,
            name: feature,
            subjects: vec!["auth0|pilot".into()],
        }))
    }

    /// Keep feature mutation unreachable from this read-only composition.
    fn update_feature(
        &self,
        _: FeatureFlagName,
        _: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        ready(Err(()))
    }
}

impl AdminTerminalLocationEffects for Effects {
    type ListError = ();

    /// Return one typed terminal list without a database.
    fn list_locations(
        &self,
    ) -> impl Future<Output = Result<AdminTerminalLocationsResponse, Self::ListError>> + Send {
        self.trace.lock().unwrap().push("terminals".into());
        ready(Ok(AdminTerminalLocationsResponse {
            terminals: vec![AdminTerminalLocation {
                abbreviation: "SEA".into(),
                booth: Some(TerminalPoint {
                    latitude: 47.6,
                    longitude: -122.33,
                }),
                default_dock: None,
                dock: None,
                name: "Seattle".into(),
                terminal_id: "7".into(),
                updated_at: Some("2026-11-23T00:00:00.000Z".into()),
            }],
        }))
    }

    /// Keep terminal mutation unreachable from this read-only composition.
    fn save_locations<'effect>(
        &'effect self,
        _: &'effect str,
        _: TerminalLocationPoints,
    ) -> impl Future<Output = Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure>>
    + Send
    + 'effect {
        ready(Err(AdminTerminalLocationSaveFailure::Private))
    }
}

/// Execute one admitted selected read through both actual dispatcher and route owner.
fn execute(
    method: &'static str,
    target: &'static str,
    effects: &Effects,
) -> OrdinaryAdminReadResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminReadPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: effects,
            terminal_effects: effects,
            status: &mut status,
        },
    ))
    .expect("ordinary admin read wire");
    let OrdinaryAdminReadApplication::Response(response) = result else {
        panic!("owner-admin read was not selected")
    };
    response
}

/// Feature GET preserves the exact owner-first typed read and outer response fields.
#[test]
fn feature_get_executes_existing_owner() {
    let effects = Effects::new(true);
    let response = execute("GET", "/api/admin/features/leaderboards", &effects);
    assert_eq!(response.kind, OrdinaryAdminReadKind::Feature);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(response.rate.is_none());
    assert!(response.strict_transport_security.is_some());
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_some());
    assert!(String::from_utf8_lossy(response.representation()).contains("leaderboards"));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "feature:leaderboards"]
    );
}

/// Feature HEAD retains its complete representation while suppressing transmission.
#[test]
fn feature_head_preserves_selected_method() {
    let effects = Effects::new(true);
    let response = execute(
        "HEAD",
        "/api/admin/features/automaticLeaderboardCheckins",
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert!(plan.buffered.body.is_none());
    assert!(!response.representation().is_empty());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "feature:automaticLeaderboardCheckins"]
    );
}

/// Terminal GET executes the existing typed list and retains its serialized representation.
#[test]
fn terminal_locations_get_executes_existing_owner() {
    let effects = Effects::new(true);
    let response = execute("GET", "/api/admin/terminal-locations", &effects);
    assert_eq!(response.kind, OrdinaryAdminReadKind::TerminalLocations);
    assert!(String::from_utf8_lossy(response.representation()).contains("Seattle"));
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "terminals"]
    );
}

/// Terminal HEAD uses the route owner's implicit suppression policy unchanged.
#[test]
fn terminal_locations_head_preserves_selected_method() {
    let effects = Effects::new(true);
    let response = execute("HEAD", "/api/admin/terminal-locations", &effects);
    let plan = response.plan(Freshness::default());
    assert!(plan.buffered.body.is_none());
    assert!(!response.representation().is_empty());
}

/// A nonowner is rejected before the feature service effect can run.
#[test]
fn owner_denial_remains_inside_existing_route() {
    let effects = Effects::new(false);
    let response = execute("GET", "/api/admin/features/leaderboards", &effects);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
}

/// An unrelated owner-admin read returns unchanged without authorization or service effects.
#[test]
fn unrelated_read_returns_to_original_owner() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_read(
        admitted("GET", "/api/admin/operations"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminReadPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: &effects,
            terminal_effects: &effects,
            status: &mut status,
        },
    ))
    .expect("unrelated ordinary admin read");
    assert!(matches!(result, OrdinaryAdminReadApplication::Other(_)));
    assert!(effects.trace.lock().unwrap().is_empty());
}
