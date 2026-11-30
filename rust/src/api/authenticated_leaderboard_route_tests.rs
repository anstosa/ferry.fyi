use super::*;
use crate::http::{
    application_auth::{AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize},
    buffered_response::ContentLengthPlan,
};
use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// poll only inert fixture futures that intentionally settle immediately
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending leaderboard fixture"),
    }
}

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint one subject only through the actual required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|fixture".to_owned()),
            issued_at_seconds: Some(100.0),
            access_token: Some("fixture-token"),
        }))
    }

    /// retain the inert proof as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable authenticated-user proof
fn verified_user() -> AuthorizedUser<'static> {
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
        &mut ProofEffects,
    ))
    .expect("verified fixture");
    match decision {
        AuthDecision::User(user) => user,
        _ => panic!("fixture did not produce an authenticated user"),
    }
}

/// return one exact preference projection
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

/// return one validated terminal fixture
fn terminal_location() -> AuthenticatedTerminalLocation {
    AuthenticatedTerminalLocation {
        accuracy_meters: 5.0,
        latitude: 47.1,
        longitude: -122.1,
        observed_at: "2026-11-25T01:00:00.000Z".to_owned(),
        terminal_id: "7".to_owned(),
    }
}

/// return one validated vessel fixture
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

struct FixtureEffects {
    enabled: bool,
    fail_feature: bool,
    fail_route: bool,
    preferences_outcome: AuthenticatedLeaderboardPreferencesOutcome,
    presence_outcome: AuthenticatedTerminalPresenceOutcome,
    terminal_outcome: AuthenticatedTerminalCheckinOutcome,
    trace: Arc<Mutex<Vec<&'static str>>>,
    vessel_outcome: AuthenticatedVesselCheckinOutcome,
}

impl FixtureEffects {
    /// construct one ordinary successful service-owner fixture
    fn ordinary(trace: Arc<Mutex<Vec<&'static str>>>) -> Self {
        Self {
            enabled: true,
            fail_feature: false,
            fail_route: false,
            preferences_outcome: AuthenticatedLeaderboardPreferencesOutcome::Updated(preferences()),
            presence_outcome: AuthenticatedTerminalPresenceOutcome::Recorded,
            terminal_outcome: AuthenticatedTerminalCheckinOutcome::Credited {
                notification_terminal_id: Some("7".to_owned()),
            },
            trace,
            vessel_outcome: AuthenticatedVesselCheckinOutcome::Credited {
                sailing_id: "sailing-7".to_owned(),
            },
        }
    }

    /// record one service effect and return its configured result
    fn route_result<T>(&self, name: &'static str, value: T) -> Result<T, &'static str> {
        self.trace.lock().expect("trace poisoned").push(name);
        // expose only one private fixture failure
        if self.fail_route {
            Err("private fixture failure")
        } else {
            Ok(value)
        }
    }
}

impl AuthenticatedLeaderboardEffects for FixtureEffects {
    type Error = &'static str;

    /// admit the fixed subject through the subject-scoped feature owner
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|fixture");
        self.trace.lock().expect("trace poisoned").push("feature");
        // preserve a separate feature-read failure
        if self.fail_feature {
            ready(Err("private feature failure"))
        } else {
            ready(Ok(self.enabled))
        }
    }

    /// record only the inert account transaction request
    fn delete_account<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|fixture");
        ready(self.route_result("delete", ()))
    }

    /// return one detail-free terminal status
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        terminal_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(terminal_id, "7");
        ready(self.route_result("terminal-status", true))
    }

    /// return one detail-free vessel status
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        vessel_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(vessel_id, "12");
        ready(self.route_result("vessel-status", true))
    }

    /// return one existing serialized preference projection
    fn read_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|fixture");
        ready(self.route_result("preferences-read", preferences()))
    }

    /// record the normalized update without any live account mutation
    fn update_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
        update: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(update.display_name.as_deref(), Some("Ada"));
        ready(self.route_result("preferences-update", self.preferences_outcome.clone()))
    }

    /// record the validated vessel input without creating a check-in
    fn checkin_vessel<'effect>(
        &'effect mut self,
        subject: &'effect str,
        checkin: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(checkin.vessel_id, "12");
        ready(self.route_result("vessel-checkin", self.vessel_outcome.clone()))
    }

    /// record the validated terminal input without creating a check-in
    fn checkin_terminal<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(location.terminal_id, "7");
        ready(self.route_result("terminal-checkin", self.terminal_outcome.clone()))
    }

    /// record the validated terminal exit without changing presence state
    fn record_terminal_presence<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalPresenceOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(location.terminal_id, "7");
        ready(self.route_result("terminal-presence", self.presence_outcome))
    }
}

struct FixtureStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AuthenticatedLeaderboardStatusPort for FixtureStatus {
    /// record the exact final status sampling point
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().expect("trace poisoned").push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// decode one retained body as UTF-8
fn wire(response: &AuthenticatedLeaderboardWireResponse) -> &str {
    std::str::from_utf8(response.representation().expect("body representation"))
        .expect("UTF-8 leaderboard response")
}

/// clear the shared trace between independent route requests
fn clear(trace: &Arc<Mutex<Vec<&'static str>>>) {
    trace.lock().expect("trace poisoned").clear();
}

/// preserve exact status and preference bytes with final status sampling
#[test]
fn read_routes_match_source_bytes_and_effect_order() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut effects = FixtureEffects::ordinary(Arc::clone(&trace));
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let user = verified_user();

    let terminal = settle(read_terminal_checkin_status(
        &user,
        "7",
        &mut effects,
        &mut status,
    ))
    .expect("terminal status wire");
    assert_eq!(
        wire(&terminal),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"checkedIn":true}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "terminal-status", "status"]
    );

    clear(&trace);
    let vessel = settle(read_vessel_checkin_status(
        &user,
        "12",
        &mut effects,
        &mut status,
    ))
    .expect("vessel status wire");
    assert_eq!(
        wire(&vessel),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"checkedIn":true}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "vessel-status", "status"]
    );

    clear(&trace);
    let preferences = settle(read_leaderboard_preferences(
        &user,
        &mut effects,
        &mut status,
    ))
    .expect("preference read wire");
    assert_eq!(
        wire(&preferences),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"automaticCheckinsEnabled":false,"displayName":"Ada","notificationsEnabled":true,"optedOut":false,"supporterBadgeVisible":true,"useFullName":false,"verboseNotificationsEnabled":false}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "preferences-read", "status"]
    );
}

/// preserve successful normal mutation bytes and account 204 semantics
#[test]
fn mutation_routes_match_source_bytes_and_effect_order() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut effects = FixtureEffects::ordinary(Arc::clone(&trace));
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let user = verified_user();

    let preferences = settle(update_leaderboard_preferences(
        &user,
        AuthenticatedLeaderboardPreferencesUpdate {
            display_name: Some("Ada".to_owned()),
            ..AuthenticatedLeaderboardPreferencesUpdate::default()
        },
        &mut effects,
        &mut status,
    ))
    .expect("preference update wire");
    assert_eq!(preferences.metadata().status, 200);
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "preferences-update", "status"]
    );

    clear(&trace);
    let vessel = settle(create_vessel_checkin(
        &user,
        vessel_checkin(),
        &mut effects,
        &mut status,
    ))
    .expect("vessel check-in wire");
    assert_eq!(vessel.metadata().status, 201);
    assert_eq!(
        wire(&vessel),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"credited":true,"sailingId":"sailing-7"}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "vessel-checkin", "status"]
    );

    clear(&trace);
    let terminal = settle(create_terminal_checkin(
        &user,
        terminal_location(),
        &mut effects,
        &mut status,
    ))
    .expect("terminal check-in wire");
    assert_eq!(terminal.metadata().status, 201);
    assert_eq!(
        wire(&terminal),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"credited":true,"notification":{"action":"replace","kind":"checkin","terminalId":"7"}}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "terminal-checkin", "status"]
    );

    clear(&trace);
    let presence = settle(record_terminal_presence(
        &user,
        terminal_location(),
        &mut effects,
        &mut status,
    ))
    .expect("terminal presence wire");
    assert_eq!(
        wire(&presence),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"recorded":true}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "terminal-presence", "status"]
    );

    clear(&trace);
    let deleted = settle(delete_leaderboard_account(&user, &mut effects, &mut status))
        .expect("account delete wire");
    assert_eq!(deleted.metadata().status, 204);
    assert_eq!(deleted.representation(), None);
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "delete"]
    );
}

/// preserve branch-specific result order and ordinary error wrappers
#[test]
fn result_variants_keep_branch_property_order() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut effects = FixtureEffects::ordinary(Arc::clone(&trace));
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let user = verified_user();

    effects.vessel_outcome = AuthenticatedVesselCheckinOutcome::AlreadyCredited {
        sailing_id: "sailing-7".to_owned(),
    };
    let vessel = settle(create_vessel_checkin(
        &user,
        vessel_checkin(),
        &mut effects,
        &mut status,
    ))
    .expect("existing vessel wire");
    assert_eq!(
        wire(&vessel),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"credited":false,"reason":"SAILING_ALREADY_CREDITED","sailingId":"sailing-7"}}"#
    );

    clear(&trace);
    effects.terminal_outcome = AuthenticatedTerminalCheckinOutcome::Denied {
        cooldown_ends_at: Some("2026-11-25T02:00:00.000Z".to_owned()),
        reason: AuthenticatedTerminalCheckinReason::Cooldown,
    };
    let terminal = settle(create_terminal_checkin(
        &user,
        terminal_location(),
        &mut effects,
        &mut status,
    ))
    .expect("cooldown wire");
    assert_eq!(terminal.metadata().status, 200);
    assert_eq!(
        wire(&terminal),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"cooldownEndsAt":"2026-11-25T02:00:00.000Z","credited":false,"reason":"COOLDOWN"}}"#
    );

    clear(&trace);
    effects.presence_outcome = AuthenticatedTerminalPresenceOutcome::Ignored(None);
    let presence = settle(record_terminal_presence(
        &user,
        terminal_location(),
        &mut effects,
        &mut status,
    ))
    .expect("ignored presence wire");
    assert_eq!(
        wire(&presence),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"recorded":false}}"#
    );
}

/// apply GET HEAD POST PUT and DELETE sender behavior to one retained buffer
#[test]
fn shared_sender_preserves_method_semantics() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut effects = FixtureEffects::ordinary(Arc::clone(&trace));
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let user = verified_user();
    let response = settle(read_leaderboard_preferences(
        &user,
        &mut effects,
        &mut status,
    ))
    .expect("preference wire");
    let get = response.plan(AuthenticatedLeaderboardMethod::Get, Freshness::default());
    assert_eq!(get.body, response.representation());
    assert_eq!(
        get.content_length,
        ContentLengthPlan::Set(response.representation().expect("body").len())
    );
    let head = response.plan(AuthenticatedLeaderboardMethod::Head, Freshness::default());
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);

    let tag = get.etag.as_deref().expect("generated entity tag");
    // non-read methods ignore conditional freshness
    for method in [
        AuthenticatedLeaderboardMethod::Post,
        AuthenticatedLeaderboardMethod::Put,
    ] {
        let plan = response.plan(
            method,
            Freshness {
                if_none_match: Some(tag),
                ..Freshness::default()
            },
        );
        assert_eq!(plan.status, 200);
        assert_eq!(plan.body, response.representation());
    }

    clear(&trace);
    let deleted = settle(delete_leaderboard_account(&user, &mut effects, &mut status))
        .expect("account delete wire");
    let plan = deleted.plan(AuthenticatedLeaderboardMethod::Delete, Freshness::default());
    assert_eq!(plan.status, 204);
    assert_eq!(plan.body, None);
    assert_eq!(plan.content_length, ContentLengthPlan::Remove);
}

/// preserve disabled and private-failure wrappers with final status timing
#[test]
fn admission_and_failure_paths_do_not_start_route_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut effects = FixtureEffects::ordinary(Arc::clone(&trace));
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let user = verified_user();

    effects.enabled = false;
    let disabled = settle(read_leaderboard_preferences(
        &user,
        &mut effects,
        &mut status,
    ))
    .expect("disabled wire");
    assert_eq!(disabled.metadata().status, 404);
    assert_eq!(
        wire(&disabled),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"resource_not_found"}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "status"]
    );

    clear(&trace);
    effects.enabled = true;
    effects.fail_route = true;
    let failed = settle(read_leaderboard_preferences(
        &user,
        &mut effects,
        &mut status,
    ))
    .expect("failure wire");
    assert_eq!(failed.metadata().status, 500);
    assert_eq!(
        wire(&failed),
        r#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
    assert_eq!(
        *trace.lock().expect("trace poisoned"),
        ["feature", "preferences-read", "status"]
    );
}
