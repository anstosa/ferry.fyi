//! Exercise account-facing operations through the canonical ordinary resolver.

use std::{
    cmp::Ordering,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        ios_migration::{
            IosMigrationLinkResponseStatus, IosMigrationProfile, IosMigrationProviderIdentity,
            IosMigrationTokenProfile, IosMigrationVerificationOutcome,
        },
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
        supporter_preferences::{SupporterPreferencesEffectOutcome, SupporterPreferencesEffects},
        supporter_status_route::SupporterStatusEffectOutcome,
        user_delete::{UserDeleteAcknowledgement, UserDeleteConfirmation, UserDeleteEffectOutcome},
        user_read::{
            SupporterSummary, UserReadNormalizedMetadata, UserSettingsProjection,
            UserSettingsReadRequest,
        },
    },
    contract::{PUBLIC_API_OPERATIONS, generated_backend_operations::BACKEND_HTTP_OPERATIONS},
    http::{
        application_auth::{AuthDecision, AuthMode, ValidatedJwt, authorize},
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Construct one normal ordinary API ingress head.
fn bound<'request>(method: &'request str, target: &'request str) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Resolve one request through the same canonical ordinary index as the application.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

/// Substitute inert opaque identities for every generated path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // replace each canonical parameter without changing surrounding literals
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Map each operation identity to the actual route owner selected by the dispatcher.
fn expected_family(operation_id: &str) -> AccountOrdinaryRouteFamily {
    match operation_id {
        GET_CURRENT_USER => AccountOrdinaryRouteFamily::UserRead,
        UPDATE_CURRENT_USER => AccountOrdinaryRouteFamily::UserUpdate,
        DELETE_CURRENT_USER => AccountOrdinaryRouteFamily::UserDelete,
        GET_TICKET => AccountOrdinaryRouteFamily::TicketRead,
        DELETE_TICKET => AccountOrdinaryRouteFamily::TicketDelete,
        FEATURE_ME => AccountOrdinaryRouteFamily::FeatureMe,
        SUPPORTER_STATUS => AccountOrdinaryRouteFamily::SupporterStatus,
        SUPPORTER_RECONCILE => AccountOrdinaryRouteFamily::SupporterReconcile,
        SUPPORTER_PREFERENCES => AccountOrdinaryRouteFamily::SupporterPreferences,
        SUPPORTER_MANAGEMENT => AccountOrdinaryRouteFamily::SupporterManagement,
        IOS_STATUS => AccountOrdinaryRouteFamily::IosMigrationStatus,
        IOS_VERIFICATION => AccountOrdinaryRouteFamily::IosMigrationVerification,
        IOS_LINK => AccountOrdinaryRouteFamily::IosMigrationLink,
        _ => panic!("unexpected account operation {operation_id}"),
    }
}

/// Poll one fixture future that contains no asynchronous I/O.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending account fixture"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// Return one validated fixture identity through the actual auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|account-dispatch".into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: request.authorization,
        }))
    }

    /// Keep the controlled fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|account-dispatch");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        ready(Ok(false))
    }
}

/// Obtain an unforgeable authenticated user from the shared required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/user",
        },
        &mut AuthFixture,
    ))
    .expect("fixture authorization must succeed");
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture authorization did not admit a user")
        }
    }
}

#[derive(Default)]
struct StatusFixture;

impl UserRouteStatusPort for StatusFixture {
    /// Return one stable final ordinary status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        READY
    }
}

impl SupporterStatusRouteStatusPort for StatusFixture {
    /// Return one stable final ordinary status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        READY
    }
}

struct FailedUserReadEffects;

impl UserReadEffects for FailedUserReadEffects {
    type Error = ();

    /// Fail the first account-scoped read without any physical persistence.
    fn read_settings<'effect>(
        &'effect self,
        _request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = Result<UserSettingsProjection, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// Preserve a deterministic comparison for the unreachable success branch.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// Keep the unreachable normalization write inert.
    fn update_app_metadata<'effect>(
        &'effect self,
        _subject: &'effect str,
        _app_metadata: &'effect UserReadNormalizedMetadata,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// Keep the unreachable supporter read inert.
    fn supporter_summary<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

struct InertDeleteEffects;

impl UserDeleteEffects for InertDeleteEffects {
    /// Reject any unexpected destructive effect in this source-only fixture.
    fn delete_account<'effect>(
        &'effect self,
        _subject: &'effect str,
        _continuing_billing_acknowledged: bool,
    ) -> impl Future<Output = UserDeleteEffectOutcome> + Send + 'effect {
        ready(UserDeleteEffectOutcome::Failed)
    }
}

struct FailedFeatureEffects;

impl FeatureMeEffects for FailedFeatureEffects {
    type Error = ();

    /// Fail each inert feature row read before any subject decision.
    fn read_flag(
        &self,
        _request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send {
        ready(Err(()))
    }

    /// Keep the unreachable allowlist read inert.
    fn subject_allowlisted<'effect>(
        &'effect self,
        _name: FeatureFlagName,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

struct FailedSupporterEffects;

impl SupporterStatusEffects for FailedSupporterEffects {
    /// Return the existing fixed failure outcome without persistence.
    fn get_status<'effect>(
        &'effect self,
        _subject: &'effect str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        ready(SupporterStatusEffectOutcome::Failed)
    }

    /// Return the existing fixed reconciliation failure without provider I/O.
    fn reconcile<'effect>(
        &'effect self,
        _subject: &'effect str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        ready(SupporterStatusEffectOutcome::Failed)
    }
}

struct EmptyJson;

impl Json for EmptyJson {
    type Node = ();

    /// Describe the sole fixture node as an object.
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        Kind::Object
    }

    /// Expose no fields from the empty object.
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        None
    }

    /// Expose no array length from the object fixture.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// Expose no array item from the object fixture.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

impl SupporterPreferencesEffects for FailedSupporterEffects {
    /// Keep the invalid-request preference fixture effect-free.
    fn set_ads_enabled<'effect>(
        &'effect self,
        _subject: &'effect str,
        _issued_at_seconds: f64,
        _ads_enabled: bool,
    ) -> impl Future<Output = SupporterPreferencesEffectOutcome> + Send + 'effect {
        ready(SupporterPreferencesEffectOutcome::Failed)
    }
}

struct FailedIosEffects;

impl IosMigrationEffects for FailedIosEffects {
    type Error = ();

    /// Preserve a simple inert email normalization boundary.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        email.map(str::to_lowercase)
    }

    /// Fail the first migration profile read without provider I/O.
    fn profile<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// Keep the unreachable secondary token lookup inert.
    fn token_profile<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// Keep the unreachable verification provider inert.
    fn send_verification<'effect>(
        &'effect self,
        _connection: &'static str,
        _email: &'effect str,
        _provider: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep the unreachable identity-link provider inert.
    fn link_identity<'effect>(
        &'effect self,
        _primary_subject: &'effect str,
        _secondary: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }
}

// every declared concrete method reaches exactly one existing account handler family
#[test]
fn covers_every_generated_account_method() {
    let mut methods = 0;
    // exercise every public operation and its implicit HEAD registration
    for operation in PUBLIC_API_OPERATIONS
        .iter()
        .filter(|operation| is_account_operation(OrdinaryApiEndpoint::Public(operation)))
    {
        let target = sample_path(operation.path);
        let declared = operation.method.as_str();
        // include the implicit HEAD branch installed for each public GET
        let concrete = if declared == "GET" {
            &["GET", "HEAD"][..]
        } else {
            &[declared][..]
        };
        // preserve each exact public method in the selected typed route
        for method in concrete {
            methods += 1;
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            let AccountOrdinaryDispatch::Route(route) = dispatch_account_ordinary(&resolution)
            else {
                panic!("{method} {target} did not dispatch");
            };
            assert_eq!(route.operation().id(), operation.operation_id);
            assert_eq!(route.family(), expected_family(operation.operation_id));
        }
    }
    // exercise every registered account method from the generated backend inventory
    for operation in BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| is_account_operation(OrdinaryApiEndpoint::Registered(operation)))
    {
        let target = sample_path(operation.path);
        // preserve every exact registered method in the selected typed route
        for method in operation.methods {
            methods += 1;
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            let AccountOrdinaryDispatch::Route(route) = dispatch_account_ordinary(&resolution)
            else {
                panic!("{method} {target} did not dispatch");
            };
            assert_eq!(route.operation().id(), operation.id);
            assert_eq!(route.family(), expected_family(operation.id));
        }
    }
    assert_eq!(methods, 18);
}

// opaque ticket identifiers are decoded only through the ordinary parameter owner
#[test]
fn decodes_ticket_identifier_before_handler_selection() {
    let ingress = bound("GET", "/api/tickets/fixture%2Fticket%20one");
    let resolution = resolve(&ingress);
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::TicketRead(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        panic!("missing ticket read dispatch");
    };
    assert_eq!(route.ticket_id(), "fixture/ticket one");
    assert_eq!(route.method(), TicketReadMethod::Get);
}

// malformed path encoding stays with the installed ordinary error boundary
#[test]
fn malformed_ticket_identifier_is_a_nonterminal_handoff() {
    let ingress = bound("DELETE", "/api/tickets/fixture%ZZ");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_account_ordinary(&resolution),
        AccountOrdinaryDispatch::Handoff(AccountOrdinaryDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

// unrelated canonical operations do not fall through to an account handler
#[test]
fn unrelated_operation_is_a_nonterminal_handoff() {
    let ingress = bound("GET", "/api/terminals");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_account_ordinary(&resolution),
        AccountOrdinaryDispatch::Handoff(AccountOrdinaryDispatchHandoff::NotAccountOperation)
    ));
}

// each implicit HEAD registration retains its exact response planning method
#[test]
fn retains_every_account_head_method() {
    let cases = [
        ("/api/user", AccountOrdinaryRouteFamily::UserRead),
        (
            "/api/tickets/fixture",
            AccountOrdinaryRouteFamily::TicketRead,
        ),
        ("/api/features/me", AccountOrdinaryRouteFamily::FeatureMe),
        (
            "/api/supporter",
            AccountOrdinaryRouteFamily::SupporterStatus,
        ),
        (
            "/api/ios-migration/status",
            AccountOrdinaryRouteFamily::IosMigrationStatus,
        ),
    ];
    // inspect every implicit HEAD route rather than inferring it from GET coverage
    for (target, family) in cases {
        let ingress = bound("HEAD", target);
        let resolution = resolve(&ingress);
        let AccountOrdinaryDispatch::Route(route) = dispatch_account_ordinary(&resolution) else {
            panic!("HEAD {target} did not dispatch");
        };
        assert_eq!(route.family(), family);
        match route {
            AccountOrdinaryRoute::UserRead(route) => {
                assert_eq!(route.method(), UserReadMethod::Head);
            }
            AccountOrdinaryRoute::TicketRead(route) => {
                assert_eq!(route.method(), TicketReadMethod::Head);
            }
            AccountOrdinaryRoute::FeatureMe(route) => {
                assert_eq!(route.method(), HttpMethod::Head);
            }
            AccountOrdinaryRoute::SupporterStatus(route) => {
                assert_eq!(route.method(), SupporterStatusReadMethod::Head);
            }
            AccountOrdinaryRoute::IosMigrationStatus(route) => {
                assert_eq!(route.method(), IosMigrationReadMethod::Head);
            }
            _ => panic!("wrong HEAD route family"),
        }
    }
}

// selected authenticated routes execute their existing real handler functions
#[test]
fn selected_routes_execute_existing_authenticated_handlers() {
    let user = authorized_user();

    let ingress = bound("GET", "/api/user");
    let resolution = resolve(&ingress);
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::UserRead(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        panic!("missing current-user read dispatch");
    };
    let user_response =
        settle(route.execute(&user, &FailedUserReadEffects, &mut StatusFixture)).unwrap();
    assert_eq!(user_response.metadata.status, 500);

    let ingress = bound("DELETE", "/api/user");
    let resolution = resolve(&ingress);
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::UserDelete(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        panic!("missing current-user delete dispatch");
    };
    let delete_response = settle(route.execute(
        &user,
        UserDeleteInput {
            confirmation: UserDeleteConfirmation::Missing,
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Missing,
        },
        &InertDeleteEffects,
        &mut StatusFixture,
    ))
    .unwrap();
    assert_eq!(delete_response.metadata.status, 400);

    let ingress = bound("GET", "/api/features/me");
    let resolution = resolve(&ingress);
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::FeatureMe(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        panic!("missing feature-me dispatch");
    };
    let feature_response = settle(route.execute(&user, || READY, &FailedFeatureEffects));
    assert_eq!(feature_response.metadata.status, 500);

    let ingress = bound("POST", "/api/supporter/reconcile");
    let resolution = resolve(&ingress);
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::SupporterReconcile(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        panic!("missing supporter reconcile dispatch");
    };
    let supporter_response =
        settle(route.execute(&user, &FailedSupporterEffects, &mut StatusFixture)).unwrap();
    assert_eq!(supporter_response.metadata.status, 503);

    let ingress = bound("PUT", "/api/supporter/preferences");
    let resolution = resolve(&ingress);
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::SupporterPreferences(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        panic!("missing supporter preferences dispatch");
    };
    let preference_response =
        settle(route.execute(&user, &EmptyJson, None, || READY, &FailedSupporterEffects)).unwrap();
    assert_eq!(preference_response.metadata.status, 400);

    let ingress = bound("GET", "/api/ios-migration/status");
    let resolution = resolve(&ingress);
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::IosMigrationStatus(route)) =
        dispatch_account_ordinary(&resolution)
    else {
        panic!("missing iOS migration status dispatch");
    };
    let ios_response = settle(route.execute(
        &IosMigrationRoute::default(),
        &user,
        || READY,
        &FailedIosEffects,
    ))
    .unwrap();
    assert_eq!(ios_response.status, 500);
}
