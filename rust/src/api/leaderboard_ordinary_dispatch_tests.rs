//! exercise authenticated leaderboard registrations through the canonical ordinary resolver.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::authenticated_leaderboard_route::{
        AuthenticatedLeaderboardPreferences, AuthenticatedLeaderboardPreferencesOutcome,
        AuthenticatedTerminalCheckinOutcome, AuthenticatedTerminalPresenceOutcome,
        AuthenticatedVesselCheckinOutcome,
    },
    contract::{WsfStatus, generated_backend_operations::BACKEND_HTTP_OPERATIONS},
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

/// construct one normal ordinary API ingress head.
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

/// resolve one request through the same canonical ordinary index as the application.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

/// substitute inert opaque identities for every generated path parameter.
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

/// return one already-validated terminal location fixture.
fn terminal_location() -> AuthenticatedTerminalLocation {
    AuthenticatedTerminalLocation {
        accuracy_meters: 5.0,
        latitude: 47.1,
        longitude: -122.1,
        observed_at: "2026-11-25T01:00:00.000Z".to_owned(),
        terminal_id: "7".to_owned(),
    }
}

/// return one already-validated vessel check-in fixture.
fn vessel_checkin() -> AuthenticatedVesselCheckin {
    AuthenticatedVesselCheckin {
        accuracy_meters: 5.0,
        latitude: 47.2,
        longitude: -122.2,
        observed_at: "2026-11-25T01:00:00.000Z".to_owned(),
        sailing_id: "sailing-7".to_owned(),
        vessel_id: "12".to_owned(),
    }
}

/// supply the exact typed body expected by one supported canonical operation.
fn input_for(operation_id: &str) -> LeaderboardOrdinaryDispatchInput<'static> {
    let body = match operation_id {
        CREATE_ENROLLMENT
        | UPDATE_ENROLLMENT_HEALTH
        | ROTATE_ENROLLMENT
        | ACKNOWLEDGE_ENROLLMENT_ROTATION => {
            LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(&JsonValue::Null)
        }
        DISABLE_ENROLLMENTS => LeaderboardOrdinaryDispatchBody::DisableEnrollments(
            AuthenticatedEnrollmentDisableBody {
                field_count: 1,
                expected_subject: Some("auth0|leaderboard-dispatch"),
            },
        ),
        CREATE_VESSEL_CHECKIN => LeaderboardOrdinaryDispatchBody::VesselCheckin(vessel_checkin()),
        UPDATE_PREFERENCES => LeaderboardOrdinaryDispatchBody::Preferences(
            AuthenticatedLeaderboardPreferencesUpdate {
                display_name: Some("Ada".to_owned()),
                ..AuthenticatedLeaderboardPreferencesUpdate::default()
            },
        ),
        RECORD_TERMINAL_PRESENCE | CREATE_TERMINAL_CHECKIN => {
            LeaderboardOrdinaryDispatchBody::TerminalLocation(terminal_location())
        }
        _ => LeaderboardOrdinaryDispatchBody::None,
    };
    LeaderboardOrdinaryDispatchInput { body }
}

/// map each supported operation identity to its actual existing handler family.
fn expected_family(operation_id: &str) -> Option<LeaderboardOrdinaryRouteFamily> {
    match operation_id {
        DISABLE_ENROLLMENTS => Some(LeaderboardOrdinaryRouteFamily::EnrollmentDisable),
        LIST_ENROLLMENTS => Some(LeaderboardOrdinaryRouteFamily::EnrollmentList),
        REVOKE_ENROLLMENT => Some(LeaderboardOrdinaryRouteFamily::EnrollmentRevoke),
        DELETE_ACCOUNT => Some(LeaderboardOrdinaryRouteFamily::AccountDelete),
        TERMINAL_STATUS | VESSEL_STATUS => Some(LeaderboardOrdinaryRouteFamily::CheckinStatus),
        CREATE_VESSEL_CHECKIN => Some(LeaderboardOrdinaryRouteFamily::VesselCheckin),
        READ_PREFERENCES => Some(LeaderboardOrdinaryRouteFamily::PreferencesRead),
        UPDATE_PREFERENCES => Some(LeaderboardOrdinaryRouteFamily::PreferencesUpdate),
        RECORD_TERMINAL_PRESENCE => Some(LeaderboardOrdinaryRouteFamily::TerminalPresence),
        CREATE_TERMINAL_CHECKIN => Some(LeaderboardOrdinaryRouteFamily::TerminalCheckin),
        CREATE_ENROLLMENT => Some(LeaderboardOrdinaryRouteFamily::EnrollmentCreate),
        UPDATE_ENROLLMENT_HEALTH => Some(LeaderboardOrdinaryRouteFamily::EnrollmentHealthUpdate),
        ROTATE_ENROLLMENT => Some(LeaderboardOrdinaryRouteFamily::EnrollmentRotate),
        ACKNOWLEDGE_ENROLLMENT_ROTATION => {
            Some(LeaderboardOrdinaryRouteFamily::EnrollmentRotationAcknowledgement)
        }
        _ => panic!("unexpected leaderboard operation {operation_id}"),
    }
}

/// poll one fixture future containing no asynchronous I/O.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending leaderboard dispatch fixture"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one validated fixture identity through the actual required-auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|leaderboard-dispatch".into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: request.authorization,
        }))
    }

    /// keep the controlled fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable authenticated user from the shared required-auth boundary.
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
            request_url: "https://fixture.invalid/api/leaderboards/preferences",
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

/// return one exact preference projection for inert route execution.
fn preferences() -> AuthenticatedLeaderboardPreferences {
    AuthenticatedLeaderboardPreferences {
        automatic_checkins_enabled: false,
        display_name: "Ada".to_owned(),
        notifications_enabled: true,
        opted_out: false,
        supporter_badge_visible: true,
        use_full_name: false,
        verbose_notifications_enabled: false,
    }
}

struct LeaderboardEffectsFixture;

impl AuthenticatedLeaderboardEffects for LeaderboardEffectsFixture {
    type Error = ();

    /// admit the fixture subject through the existing feature context.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        ready(Ok(true))
    }

    /// keep account deletion inert while proving the existing owner was called.
    fn delete_account<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        ready(Ok(()))
    }

    /// return one detail-free terminal status from the existing effect port.
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        terminal_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        assert_eq!(terminal_id, "7");
        ready(Ok(true))
    }

    /// return one detail-free vessel status from the existing effect port.
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        vessel_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        assert_eq!(vessel_id, "12");
        ready(Ok(true))
    }

    /// return the existing serialized preference projection.
    fn read_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        ready(Ok(preferences()))
    }

    /// consume the exact decoded update through the existing preference owner.
    fn update_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
        update: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        assert_eq!(update.display_name.as_deref(), Some("Ada"));
        ready(Ok(AuthenticatedLeaderboardPreferencesOutcome::Updated(
            preferences(),
        )))
    }

    /// consume the exact decoded vessel input without physical effects.
    fn checkin_vessel<'effect>(
        &'effect mut self,
        subject: &'effect str,
        checkin: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        assert_eq!(checkin.vessel_id, "12");
        ready(Ok(AuthenticatedVesselCheckinOutcome::ParticipationDisabled))
    }

    /// consume the exact decoded terminal input without physical effects.
    fn checkin_terminal<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        assert_eq!(location.terminal_id, "7");
        ready(Ok(
            AuthenticatedTerminalCheckinOutcome::ParticipationDisabled,
        ))
    }

    /// consume the exact decoded presence input without physical effects.
    fn record_terminal_presence<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalPresenceOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|leaderboard-dispatch");
        assert_eq!(location.terminal_id, "7");
        ready(Ok(AuthenticatedTerminalPresenceOutcome::Recorded))
    }
}

struct StatusFixture;

impl AuthenticatedLeaderboardStatusPort for StatusFixture {
    /// return one stable final ordinary status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

// every declared api-leaderboards method has a source route owner
#[test]
fn covers_every_generated_leaderboard_method() {
    let mut supported = 0;
    // inspect every concrete method from the generated api-leaderboards inventory
    for operation in BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| operation.surface == "api-leaderboards")
    {
        let target = sample_path(operation.path);
        // preserve each exact registered method in the selected route
        for method in operation.methods {
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            match expected_family(operation.id) {
                Some(family) => {
                    supported += 1;
                    let LeaderboardOrdinaryDispatch::Route(route) =
                        dispatch_leaderboard_ordinary(&resolution, input_for(operation.id))
                    else {
                        panic!("{method} {target} did not dispatch");
                    };
                    assert_eq!(route.operation().id, operation.id);
                    assert_eq!(route.operation().path, operation.path);
                    assert_eq!(route.family(), family);
                }
                None => panic!("{method} {target} has no source route owner"),
            }
        }
    }
    assert_eq!(supported, 19);
}

// exact GET and HEAD variants remain available to the existing response planners
#[test]
fn retains_all_leaderboard_read_methods() {
    let cases = [
        (
            "/api/leaderboards/checkins/terminals/7/status",
            AuthenticatedLeaderboardMethod::Get,
            AuthenticatedLeaderboardMethod::Head,
        ),
        (
            "/api/leaderboards/checkins/vessels/12/status",
            AuthenticatedLeaderboardMethod::Get,
            AuthenticatedLeaderboardMethod::Head,
        ),
        (
            "/api/leaderboards/preferences",
            AuthenticatedLeaderboardMethod::Get,
            AuthenticatedLeaderboardMethod::Head,
        ),
    ];
    // inspect both concrete methods for every ordinary leaderboard read owner
    for (target, get, head) in cases {
        for (method, expected) in [("GET", get), ("HEAD", head)] {
            let ingress = bound(method, target);
            let resolution = resolve(&ingress);
            let LeaderboardOrdinaryDispatch::Route(route) = dispatch_leaderboard_ordinary(
                &resolution,
                LeaderboardOrdinaryDispatchInput::without_body(),
            ) else {
                panic!("{method} {target} did not dispatch");
            };
            match route {
                LeaderboardOrdinaryRoute::CheckinStatus(route) => {
                    assert_eq!(route.method(), expected);
                }
                LeaderboardOrdinaryRoute::PreferencesRead(route) => {
                    assert_eq!(route.method(), expected);
                }
                _ => panic!("wrong read route family"),
            }
        }
    }

    for method in ["GET", "HEAD"] {
        let ingress = bound(method, "/api/leaderboards/automatic/enrollments");
        let resolution = resolve(&ingress);
        let LeaderboardOrdinaryDispatch::Route(LeaderboardOrdinaryRoute::EnrollmentList(route)) =
            dispatch_leaderboard_ordinary(
                &resolution,
                LeaderboardOrdinaryDispatchInput::without_body(),
            )
        else {
            panic!("{method} enrollment list did not dispatch");
        };
        // project each concrete method to the enrollment response planner
        let expected = match method {
            "GET" => AuthenticatedEnrollmentAccountMethod::Get,
            "HEAD" => AuthenticatedEnrollmentAccountMethod::Head,
            _ => unreachable!("closed enrollment read fixture"),
        };
        assert_eq!(route.method(), expected);
    }
}

// opaque enrollment identities are decoded only through the ordinary parameter owner
#[test]
fn decodes_enrollment_identifier_before_handler_selection() {
    let ingress = bound(
        "DELETE",
        "/api/leaderboards/automatic/enrollments/device%2Fone%20west",
    );
    let resolution = resolve(&ingress);
    let LeaderboardOrdinaryDispatch::Route(LeaderboardOrdinaryRoute::EnrollmentRevoke(route)) =
        dispatch_leaderboard_ordinary(
            &resolution,
            LeaderboardOrdinaryDispatchInput::without_body(),
        )
    else {
        panic!("missing enrollment revoke dispatch");
    };
    assert_eq!(route.enrollment_id(), "device/one west");
}

// malformed path encoding remains with the installed ordinary error boundary
#[test]
fn malformed_lifecycle_parameter_is_a_decoder_handoff() {
    let ingress = bound(
        "PUT",
        "/api/leaderboards/automatic/enrollments/device%ZZ/health",
    );
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_leaderboard_ordinary(
            &resolution,
            LeaderboardOrdinaryDispatchInput::without_body(),
        ),
        LeaderboardOrdinaryDispatch::Handoff(LeaderboardOrdinaryDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

// each supported mutation returns control to its exact typed body decoder when input is absent
#[test]
fn preserves_exact_body_decoder_profiles() {
    let cases = [
        (
            "POST",
            "/api/leaderboards/automatic/enrollments",
            LeaderboardOrdinaryBodyProfile::EnrollmentLifecycle,
        ),
        (
            "PUT",
            "/api/leaderboards/automatic/enrollments/fixture/health",
            LeaderboardOrdinaryBodyProfile::EnrollmentLifecycle,
        ),
        (
            "POST",
            "/api/leaderboards/automatic/enrollments/fixture/rotate",
            LeaderboardOrdinaryBodyProfile::EnrollmentLifecycle,
        ),
        (
            "POST",
            "/api/leaderboards/automatic/enrollments/fixture/rotation/acknowledge",
            LeaderboardOrdinaryBodyProfile::EnrollmentLifecycle,
        ),
        (
            "POST",
            "/api/leaderboards/automatic/disable",
            LeaderboardOrdinaryBodyProfile::DisableEnrollments,
        ),
        (
            "POST",
            "/api/leaderboards/checkins/vessels",
            LeaderboardOrdinaryBodyProfile::VesselCheckin,
        ),
        (
            "PUT",
            "/api/leaderboards/preferences",
            LeaderboardOrdinaryBodyProfile::Preferences,
        ),
        (
            "POST",
            "/api/leaderboards/presence/terminals",
            LeaderboardOrdinaryBodyProfile::TerminalLocation,
        ),
        (
            "POST",
            "/api/leaderboards/checkins/terminals",
            LeaderboardOrdinaryBodyProfile::TerminalLocation,
        ),
    ];
    // inspect every body-consuming supported operation independently
    for (method, target, profile) in cases {
        let ingress = bound(method, target);
        let resolution = resolve(&ingress);
        assert!(matches!(
            dispatch_leaderboard_ordinary(
                &resolution,
                LeaderboardOrdinaryDispatchInput::without_body(),
            ),
            LeaderboardOrdinaryDispatch::Handoff(
                LeaderboardOrdinaryDispatchHandoff::BodyDecoder(actual)
            ) if actual == profile
        ));
    }
}

// unrelated or pre-routing outcomes never fall through to an authenticated leaderboard owner
#[test]
fn unrelated_and_unmatched_requests_are_nonterminal_handoffs() {
    let unrelated = bound("GET", "/api/features/me");
    assert!(matches!(
        dispatch_leaderboard_ordinary(
            &resolve(&unrelated),
            LeaderboardOrdinaryDispatchInput::without_body(),
        ),
        LeaderboardOrdinaryDispatch::Handoff(
            LeaderboardOrdinaryDispatchHandoff::NotLeaderboardOperation
        )
    ));

    let unmatched = bound("GET", "/api/leaderboards/not-registered");
    assert!(matches!(
        dispatch_leaderboard_ordinary(
            &resolve(&unmatched),
            LeaderboardOrdinaryDispatchInput::without_body(),
        ),
        LeaderboardOrdinaryDispatch::Handoff(
            LeaderboardOrdinaryDispatchHandoff::OrdinaryMiddleware
        )
    ));

    let public = bound("GET", "/api/terminals");
    assert!(matches!(
        dispatch_leaderboard_ordinary(
            &resolve(&public),
            LeaderboardOrdinaryDispatchInput::without_body(),
        ),
        LeaderboardOrdinaryDispatch::Handoff(
            LeaderboardOrdinaryDispatchHandoff::OrdinaryMiddleware
        )
    ));
}

// selected routes execute the actual authenticated handler with the decoded typed input
#[test]
fn selected_routes_execute_existing_authenticated_handlers() {
    let user = authorized_user();
    let mut effects = LeaderboardEffectsFixture;
    let mut status = StatusFixture;

    let ingress = bound("GET", "/api/leaderboards/checkins/terminals/7/status");
    let resolution = resolve(&ingress);
    let LeaderboardOrdinaryDispatch::Route(LeaderboardOrdinaryRoute::CheckinStatus(route)) =
        dispatch_leaderboard_ordinary(
            &resolution,
            LeaderboardOrdinaryDispatchInput::without_body(),
        )
    else {
        panic!("missing terminal status dispatch");
    };
    let response = settle(route.execute(&user, &mut effects, &mut status)).unwrap();
    assert_eq!(response.metadata().status, 200);

    let ingress = bound("PUT", "/api/leaderboards/preferences");
    let resolution = resolve(&ingress);
    let LeaderboardOrdinaryDispatch::Route(LeaderboardOrdinaryRoute::PreferencesUpdate(route)) =
        dispatch_leaderboard_ordinary(&resolution, input_for(UPDATE_PREFERENCES))
    else {
        panic!("missing preference update dispatch");
    };
    let response = settle(route.execute(&user, &mut effects, &mut status)).unwrap();
    assert_eq!(response.metadata().status, 200);
}

/// exercise every selected mutation through the decoder-preserving canonical selector.
#[test]
fn mutation_selector_covers_every_generated_mutation_family() {
    let mut selected = 0;
    // compare the exact same generated contract registrations with the original dispatcher
    for operation in BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| operation.surface == "api-leaderboards")
    {
        let target = sample_path(operation.path);
        // reads remain with their dedicated existing owners
        for method in operation.methods {
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            if matches!(*method, "GET" | "HEAD") {
                assert_eq!(
                    select_leaderboard_registered_mutation_family(&resolution),
                    None
                );
                continue;
            }
            let family =
                expected_family(operation.id).expect("generated mutation must have a family");
            let input = input_for(operation.id);
            assert_eq!(
                select_leaderboard_registered_mutation_family(&resolution),
                Some(family)
            );
            assert_eq!(
                select_leaderboard_mutation_family(&resolution, &input),
                Some(family)
            );
            let Ok(route) = select_leaderboard_mutation(&resolution, input, &[family]) else {
                panic!("canonical mutation must retain its selected owner")
            };
            assert_eq!(route.family(), family);
            assert_eq!(route.operation().id, operation.id);
            selected += 1;
        }
    }
    assert_eq!(selected, 11);
}

/// retain a normal decoded preferences value when a different mutation owner is selected.
#[test]
fn mutation_selector_retains_input_for_unselected_family() {
    let ingress = bound("PUT", "/api/leaderboards/preferences");
    let resolution = resolve(&ingress);
    let Err(input) = select_leaderboard_mutation(
        &resolution,
        input_for(UPDATE_PREFERENCES),
        &[LeaderboardOrdinaryRouteFamily::EnrollmentCreate],
    ) else {
        panic!("unselected input must stay with the original decoder")
    };
    let LeaderboardOrdinaryDispatchBody::Preferences(preferences) = input.body else {
        panic!("the original preference input must be retained")
    };
    assert_eq!(preferences.display_name.as_deref(), Some("Ada"));
}
