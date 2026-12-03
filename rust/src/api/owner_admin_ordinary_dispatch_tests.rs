//! Exercise ordinary owner-admin registrations through their actual route owners.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_feature_policy::{AdminFeaturePolicyState, AdminFeaturePolicyUpdate},
        admin_openai_camera::{AdminOpenaiCameraStatusInputs, OpenaiCameraPipelineState},
        admin_operations_route::{
            AdminOperationName, AdminOperationRunResult, AdminOperationState,
        },
        admin_user_support::AdminUserSupportQueryValue,
        admin_users_list::{AdminUserList, AdminUsersListRequest, AdminUsersQueryValue},
    },
    contract::generated_backend_operations::BACKEND_HTTP_OPERATIONS,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::OwnerIdentity,
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Construct one ordinary API ingress head without starting a listener.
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

/// Resolve through the same canonical ordinary index as the source application.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Test,
    )
}

/// Substitute encoded opaque values for each generated path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // retain template literals while replacing every canonical parameter
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("decoded%20value");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Supply the exact typed decoder output expected by one operation.
fn input(operation_id: &str) -> OwnerAdminDispatchInput {
    match operation_id {
        USER_DIRECTORY => OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
            page: AdminUsersQueryValue::Missing,
            query: AdminUsersQueryValue::Missing,
        }),
        USER_SUPPORT => OwnerAdminDispatchInput::UserSupport(AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::Missing,
            subject: AdminUserSupportQueryValue::Missing,
        }),
        LEGACY_FEATURE_UPDATE => {
            OwnerAdminDispatchInput::LegacyFeature(OwnerAdminLegacyFeatureInput::Enabled(true))
        }
        USER_DATA_DELETE
        | USER_FORCE_SIGN_OUT
        | LEADERBOARDS_UPDATE
        | AUTOMATIC_CHECKINS_UPDATE
        | LEADERBOARDS_KILL_SWITCH
        | AUTOMATIC_CHECKINS_KILL_SWITCH
        | OPERATION_RUN
        | TICKET_SETTINGS_UPDATE
        | TERMINAL_LOCATION_UPDATE
        | TEST_SAFE_ACTION => {
            OwnerAdminDispatchInput::AdminConfirmation(AdminTypedConfirmationBody::Other)
        }
        _ => OwnerAdminDispatchInput::None,
    }
}

/// Map one generated operation identity to its actual current Rust handler family.
fn expected_family(operation_id: &str) -> OwnerAdminRouteFamily {
    match operation_id {
        USER_DIRECTORY => OwnerAdminRouteFamily::UserDirectory,
        USER_SUPPORT => OwnerAdminRouteFamily::UserSupport,
        USER_DATA_DELETE => OwnerAdminRouteFamily::UserDataDelete,
        USER_FORCE_SIGN_OUT => OwnerAdminRouteFamily::UserForceSignOut,
        LEGACY_FEATURE_READ => OwnerAdminRouteFamily::LegacyFeatureRead,
        LEGACY_FEATURE_UPDATE => OwnerAdminRouteFamily::LegacyFeatureUpdate,
        LEADERBOARDS_READ | AUTOMATIC_CHECKINS_READ => OwnerAdminRouteFamily::FeatureRead,
        LEADERBOARDS_UPDATE | AUTOMATIC_CHECKINS_UPDATE => OwnerAdminRouteFamily::FeatureUpdate,
        LEADERBOARDS_KILL_SWITCH | AUTOMATIC_CHECKINS_KILL_SWITCH => {
            OwnerAdminRouteFamily::FeatureKillSwitch
        }
        OPERATIONS_READ => OwnerAdminRouteFamily::OperationsRead,
        OPERATION_RUN => OwnerAdminRouteFamily::OperationRun,
        TICKET_SETTINGS_READ => OwnerAdminRouteFamily::TicketSettingsRead,
        TICKET_SETTINGS_UPDATE => OwnerAdminRouteFamily::TicketSettingsUpdate,
        TERMINAL_LOCATIONS_READ => OwnerAdminRouteFamily::TerminalLocationsRead,
        TERMINAL_LOCATION_UPDATE => OwnerAdminRouteFamily::TerminalLocationUpdate,
        OPENAI_CAMERAS => OwnerAdminRouteFamily::OpenaiCameras,
        TEST_SAFE_ACTION => OwnerAdminRouteFamily::TestSafeConfirmation,
        _ => panic!("unexpected owner-admin operation {operation_id}"),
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
        Poll::Pending => panic!("unexpected pending owner-admin fixture"),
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
            subject: Some("auth0|owner-admin-dispatch".into()),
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
        assert_eq!(subject, "auth0|owner-admin-dispatch");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        ready(Ok(false))
    }
}

/// Obtain an unforgeable user from the shared required-auth boundary.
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
            request_url: "https://fixture.invalid/api/admin/features",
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

struct DeniedEffects;

impl OwnerIdentityEffects for DeniedEffects {
    type Error = ();

    /// Return one stable clock for the owner cache.
    fn now_ms(&self) -> u64 {
        1_777_777_777_000
    }

    /// Resolve a definite non-owner identity without external I/O.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        ready(Ok(OwnerIdentity {
            email: Some("not-owner@example.invalid".into()),
            subject: "auth0|owner-admin-dispatch".into(),
        }))
    }

    /// Keep the compatibility lookup inert if the primary identity is conclusive.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Ok(Some("not-owner@example.invalid".into())))
    }
}

impl AdminConfirmationComparison for DeniedEffects {
    /// Reject any unexpected comparison after owner authorization should stop.
    fn timing_safe_equal(&self, _provided: &[u8], _expected: &[u8]) -> bool {
        panic!("confirmation comparison ran for a non-owner")
    }
}

impl AdminUsersListEffects for DeniedEffects {
    type ListError = ();

    /// Reject any directory read after owner authorization should stop.
    async fn list_ferry_users<'effect>(
        &'effect self,
        _request: AdminUsersListRequest<'effect>,
    ) -> Result<AdminUserList, Self::ListError> {
        panic!("directory effect ran for a non-owner")
    }
}

impl AdminFeaturePolicyEffects for DeniedEffects {
    type FeatureError = ();

    /// Reject any feature read after owner authorization should stop.
    async fn read_feature(
        &self,
        _feature: FeatureFlagName,
    ) -> Result<AdminFeaturePolicyState, Self::FeatureError> {
        panic!("feature read ran for a non-owner")
    }

    /// Reject any feature write after owner authorization should stop.
    async fn update_feature(
        &self,
        _feature: FeatureFlagName,
        _update: AdminFeaturePolicyUpdate,
    ) -> Result<AdminFeaturePolicyState, Self::FeatureError> {
        panic!("feature write ran for a non-owner")
    }
}

impl AdminOperationsEffects for DeniedEffects {
    type ServiceError = ();

    /// Reject any registry read after owner authorization should stop.
    async fn operation_states(&self) -> Result<Vec<AdminOperationState>, Self::ServiceError> {
        panic!("operation registry ran for a non-owner")
    }

    /// Reject any operation run after owner authorization should stop.
    async fn run_operation(
        &self,
        _operation: AdminOperationName,
    ) -> Result<AdminOperationRunResult, Self::ServiceError> {
        panic!("operation effect ran for a non-owner")
    }
}

impl AdminOpenaiCameraEffects for DeniedEffects {
    type CacheError = ();

    /// Reject configuration projection after owner authorization should stop.
    fn status_inputs(&self) -> AdminOpenaiCameraStatusInputs {
        panic!("OpenAI status inputs ran for a non-owner")
    }

    /// Reject cached-state reads after owner authorization should stop.
    async fn read_cached_state(&self) -> Result<OpenaiCameraPipelineState, Self::CacheError> {
        panic!("OpenAI cache read ran for a non-owner")
    }
}

#[derive(Default)]
struct StatusFixture;

impl AdminOperationsRouteStatusPort for StatusFixture {
    /// Return one stable final ordinary status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        READY
    }
}

#[derive(Clone, Copy)]
enum LegacyInputNode {
    Root,
    Leaderboards,
    Automatic,
}

struct LegacyInput {
    leaderboards: Kind<'static>,
    automatic: Option<Kind<'static>>,
}

impl Json for LegacyInput {
    type Node = LegacyInputNode;

    /// Return the fixed decoded kind for one fixture node.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            LegacyInputNode::Root => Kind::Object,
            LegacyInputNode::Leaderboards => self.leaderboards,
            LegacyInputNode::Automatic => self.automatic.unwrap_or(Kind::Null),
        }
    }

    /// Expose only the two legacy fields observed by the route.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match (node, name) {
            (LegacyInputNode::Root, "leaderboardsEnabled") => Some(LegacyInputNode::Leaderboards),
            (LegacyInputNode::Root, "automaticLeaderboardCheckinsEnabled")
                if self.automatic.is_some() =>
            {
                Some(LegacyInputNode::Automatic)
            }
            _ => None,
        }
    }

    /// The legacy fixture has no array values.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// The legacy fixture has no array values.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

/// Cover every assigned generated registration and both implicit HEAD branches.
#[test]
fn dispatches_every_existing_owner_admin_registration() {
    let surfaces = [
        "api-admin",
        "api-admin-users",
        "api-admin-features",
        "api-admin-operations",
        "api-admin-tickets",
        "api-admin-terminal-locations",
        "api-admin-openai-cameras",
    ];
    let mut covered = 0;
    // exercise every method named by each generated registration
    for operation in BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| surfaces.contains(&operation.surface))
    {
        for method in operation.methods {
            let path = sample_path(operation.path);
            let ingress = bound(method, &path);
            let resolution = resolve(&ingress);
            let OwnerAdminDispatch::Route(route) =
                dispatch_owner_admin_ordinary(&resolution, input(operation.id))
            else {
                panic!(
                    "owner-admin operation did not dispatch: {} {method}",
                    operation.id
                );
            };
            assert_eq!(route.operation().id, operation.id);
            assert_eq!(route.family(), expected_family(operation.id));
            covered += 1;
        }
    }
    assert_eq!(covered, 29);
}

/// Prove decoded path values and decoder handoffs remain route-local.
#[test]
fn retains_decoded_inputs_and_nonterminal_handoffs() {
    let ingress = bound("POST", "/api/admin/operations/schedule%2Drefresh/run");
    let resolution = resolve(&ingress);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::OperationRun(route)) =
        dispatch_owner_admin_ordinary(
            &resolution,
            OwnerAdminDispatchInput::AdminConfirmation(AdminTypedConfirmationBody::Other),
        )
    else {
        panic!("operation run did not dispatch");
    };
    assert_eq!(route.operation_name(), "schedule-refresh");

    let ingress = bound("PUT", "/api/admin/terminal-locations/1%36");
    let resolution = resolve(&ingress);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::TerminalLocationUpdate(route)) =
        dispatch_owner_admin_ordinary(
            &resolution,
            OwnerAdminDispatchInput::AdminConfirmation(AdminTypedConfirmationBody::Other),
        )
    else {
        panic!("terminal update did not dispatch");
    };
    assert_eq!(route.terminal_id(), "16");

    let ingress = bound("PUT", "/api/admin/tickets/settings");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None),
        OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::InputDecoder(
            OwnerAdminInputProfile::AdminConfirmation
        ))
    ));

    let ingress = bound("POST", "/api/admin/__test/confirmed-safe-action");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_owner_admin_ordinary(
            &resolution,
            OwnerAdminDispatchInput::AdminConfirmation(AdminTypedConfirmationBody::Other)
        ),
        OwnerAdminDispatch::Route(OwnerAdminRoute::TestSafeConfirmation(_))
    ));
    let outside_test = super::super::ordinary_api_dispatch::resolve_ordinary_api(
        &ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Other,
    );
    assert!(matches!(
        dispatch_owner_admin_ordinary(&outside_test, OwnerAdminDispatchInput::None),
        OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::OrdinaryMiddleware),
    ));
}

/// Preserve the complete legacy object validation before semantic dispatch.
#[test]
fn decodes_legacy_feature_input_without_widening() {
    let valid = LegacyInput {
        leaderboards: Kind::Bool(true),
        automatic: Some(Kind::Bool(false)),
    };
    assert_eq!(
        OwnerAdminLegacyFeatureInput::decode(&valid, Some(LegacyInputNode::Root)),
        OwnerAdminLegacyFeatureInput::Enabled(true)
    );

    let automatic_enabled = LegacyInput {
        leaderboards: Kind::Bool(true),
        automatic: Some(Kind::Bool(true)),
    };
    assert_eq!(
        OwnerAdminLegacyFeatureInput::decode(&automatic_enabled, Some(LegacyInputNode::Root)),
        OwnerAdminLegacyFeatureInput::Invalid
    );

    let invalid_parent = LegacyInput {
        leaderboards: Kind::String("true"),
        automatic: None,
    };
    assert_eq!(
        OwnerAdminLegacyFeatureInput::decode(&invalid_parent, Some(LegacyInputNode::Root)),
        OwnerAdminLegacyFeatureInput::Invalid
    );
}

/// Execute representative route families and prove owner denial precedes their effects.
#[test]
fn executes_actual_handlers_with_owner_first_ordering() {
    let user = authorized_user();

    let ingress = bound("GET", "/api/admin/users");
    let resolution = resolve(&ingress);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::UserDirectory(route)) =
        dispatch_owner_admin_ordinary(
            &resolution,
            OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
                page: AdminUsersQueryValue::Missing,
                query: AdminUsersQueryValue::Missing,
            }),
        )
    else {
        panic!("user directory did not dispatch");
    };
    let response = settle(route.execute(&OwnerAuthorizer::new(), &user, || READY, &DeniedEffects))
        .expect("owner denial must serialize");
    assert_eq!(response.status, 403);

    let ingress = bound("GET", "/api/admin/features/leaderboards");
    let resolution = resolve(&ingress);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::FeatureRead(route)) =
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None)
    else {
        panic!("feature read did not dispatch");
    };
    let response = settle(route.execute(&OwnerAuthorizer::new(), &user, || READY, &DeniedEffects))
        .expect("owner denial must serialize");
    assert_eq!(response.metadata.status, 403);

    let ingress = bound("PUT", "/api/admin/features/leaderboards");
    let resolution = resolve(&ingress);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::FeatureUpdate(route)) =
        dispatch_owner_admin_ordinary(
            &resolution,
            OwnerAdminDispatchInput::AdminConfirmation(AdminTypedConfirmationBody::Other),
        )
    else {
        panic!("feature update did not dispatch");
    };
    let response =
        settle(route.execute_update(&OwnerAuthorizer::new(), &user, || READY, &DeniedEffects))
            .expect("owner denial must serialize");
    assert_eq!(response.metadata.status, 403);

    let ingress = bound("GET", "/api/admin/operations");
    let resolution = resolve(&ingress);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::OperationsRead(route)) =
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None)
    else {
        panic!("operations read did not dispatch");
    };
    let response = settle(route.execute(
        &OwnerAuthorizer::new(),
        &user,
        &DeniedEffects,
        &mut StatusFixture,
    ))
    .expect("owner denial must serialize");
    assert_eq!(response.metadata().status, 403);

    let ingress = bound("GET", "/api/admin/openai-cameras");
    let resolution = resolve(&ingress);
    let OwnerAdminDispatch::Route(OwnerAdminRoute::OpenaiCameras(route)) =
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None)
    else {
        panic!("OpenAI camera read did not dispatch");
    };
    let response = settle(route.execute(&OwnerAuthorizer::new(), &user, || READY, &DeniedEffects))
        .expect("owner denial must serialize");
    assert_eq!(response.metadata.status, 403);
}

/// Reject unrelated ordinary registrations without decoding their local values.
#[test]
fn leaves_unrelated_operations_to_their_owner() {
    let ingress = bound("GET", "/api/features");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None),
        OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::NotOwnerAdminOperation)
            | OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::OrdinaryMiddleware)
    ));
}

struct TestOwner;

impl OwnerIdentityEffects for TestOwner {
    type Error = ();

    /// Keep the fixture owner cache clock stable.
    fn now_ms(&self) -> u64 {
        1_777_777_777_000
    }

    /// Resolve one ordinary inert owner identity.
    fn user_info<'effect>(
        &'effect self,
        _token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        ready(Ok(OwnerIdentity {
            email: Some("anstosa@gmail.com".into()),
            subject: "auth0|owner-admin-dispatch".into(),
        }))
    }

    /// The fixture's conclusive owner identity does not need a secondary read.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for TestOwner {
    /// Compare only the inert fixture phrase through the existing shared port.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        provided == expected
    }
}

/// Construct the genuine test-only canonical confirmation body.
fn fixture_confirmation() -> AdminTypedConfirmationBody {
    use crate::http::admin_typed_confirmation::AdminConfirmationJsonValue;
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String("test-safe-mutation".into()),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String("fixture:confirmation".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(
                "CONFIRM test-safe-mutation fixture:confirmation".into(),
            ),
        ),
    ])
}

// Execute the actual no-effect fixture through the existing owner and confirmation middleware.
#[test]
fn confirmed_safe_fixture_is_test_only_and_phrase_free() {
    let ingress = bound("POST", "/api/admin/__test/confirmed-safe-action");
    let resolution = resolve(&ingress);
    let select = |body| {
        let OwnerAdminDispatch::Route(OwnerAdminRoute::TestSafeConfirmation(route)) =
            dispatch_owner_admin_ordinary(
                &resolution,
                OwnerAdminDispatchInput::AdminConfirmation(body),
            )
        else {
            panic!("missing test-only safe action");
        };
        route
    };
    let user = authorized_user();
    let response = settle(select(fixture_confirmation()).execute(
        &OwnerAuthorizer::new(),
        &user,
        || READY,
        &TestOwner,
    ))
    .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(response.representation(), b"{\"wsfStatus\":{\"coreReady\":true,\"offline\":false,\"warming\":false},\"body\":{\"confirmationRemoved\":true,\"confirmed\":true}}");
    assert!(
        response
            .plan_post(crate::http::freshness::Freshness::default())
            .etag
            .is_some()
    );
    let denied = settle(select(fixture_confirmation()).execute(
        &OwnerAuthorizer::new(),
        &user,
        || READY,
        &DeniedEffects,
    ))
    .unwrap();
    assert_eq!(denied.status, 403);
    let missing = settle(select(AdminTypedConfirmationBody::Other).execute(
        &OwnerAuthorizer::new(),
        &user,
        || READY,
        &TestOwner,
    ))
    .unwrap();
    assert_eq!(missing.status, 400);
}
