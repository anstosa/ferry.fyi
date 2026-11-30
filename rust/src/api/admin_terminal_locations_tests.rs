//! direct owner terminal-location tests with inert atomic service ports

#![forbid(unsafe_code)]

#[path = "../http/admin_typed_confirmation.rs"]
pub mod admin_typed_confirmation;
#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/application_owner.rs"]
pub mod application_owner;

pub mod http {
    pub use crate::admin_typed_confirmation;
    pub use crate::application_auth;
    pub use crate::application_owner;
}

#[path = "../contract/generated_schedule.rs"]
pub mod generated_schedule;

#[path = "../contract/generated_admin.rs"]
pub mod generated_admin;

pub mod contract {
    pub use crate::generated_admin;
    pub use crate::generated_schedule::{
        AdminTerminalLocation, AdminTerminalLocationsResponse, TerminalLocationPoints,
        TerminalPoint,
    };

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod admin_terminal_locations;

use admin_terminal_locations::{
    AdminTerminalLocation, AdminTerminalLocationEffects, AdminTerminalLocationSaveFailure,
    AdminTerminalLocationsApiEnvelope, AdminTerminalLocationsResponse,
    AdminTerminalLocationsResponseBody, TerminalLocationPoints,
    handle_get_admin_terminal_locations, handle_get_admin_terminal_locations_with_status,
    handle_put_admin_terminal_locations, handle_put_admin_terminal_locations_with_status,
};
use admin_typed_confirmation::{
    AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::{TerminalPoint, WsfStatus};
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

struct ProofEffects {
    subject: String,
}

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint a subject only through the real required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            subject: Some(self.subject.clone()),
            issued_at_seconds: Some(100.0),
            access_token: Some("owner-token"),
        }))
    }

    /// retain the fixture token as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable verified-user proof
fn verified_user(subject: &str) -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "PUT",
            request_url: "https://fixture.invalid/api/admin/terminal-locations/7",
        },
        &mut ProofEffects {
            subject: subject.into(),
        },
    ))
    .expect("verified fixture");
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// build stable ferry status for response-envelope checks
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// construct one exact editable terminal record
fn location() -> AdminTerminalLocation {
    AdminTerminalLocation {
        booth: Some(TerminalPoint {
            latitude: 47.6,
            longitude: -122.33,
        }),
        dock: None,
        abbreviation: "SEA".into(),
        default_dock: Some(TerminalPoint {
            latitude: 47.601,
            longitude: -122.331,
        }),
        name: "Seattle".into(),
        terminal_id: "7".into(),
        updated_at: Some("2026-11-23T00:00:00.000Z".into()),
    }
}

struct FixtureEffects {
    identity: &'static str,
    list_failure: bool,
    save_failure: Option<AdminTerminalLocationSaveFailure>,
    saved: Mutex<Option<(String, TerminalLocationPoints)>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one isolated owner and service fixture
    fn owner() -> Self {
        Self {
            identity: "owner",
            list_failure: false,
            save_failure: None,
            saved: Mutex::new(None),
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// use one stable positive-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the selected token-bound owner identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace
            .lock()
            .expect("terminal trace poisoned")
            .push("user-info");
        ready(match self.identity {
            "owner" => Ok(OwnerIdentity {
                email: Some("ANSTOSA@gmail.com".into()),
                subject: "auth0|owner".into(),
            }),
            "other" => Ok(OwnerIdentity {
                email: Some("other@example.com".into()),
                subject: "auth0|other".into(),
            }),
            value => panic!("unknown identity fixture {value}"),
        })
    }

    /// keep fallback unreachable after an authoritative fixture identity
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err("unreachable compatibility lookup"))
    }
}

impl AdminConfirmationComparison for FixtureEffects {
    /// compare all bytes without an early content return
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace
            .lock()
            .expect("terminal trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // visit every byte through one fixed iteration count
        for (provided, expected) in provided.iter().zip(expected) {
            difference |= provided ^ expected;
        }
        difference == 0
    }
}

impl AdminTerminalLocationEffects for FixtureEffects {
    type ListError = &'static str;

    /// return the owner list without touching a database
    fn list_locations(
        &self,
    ) -> impl Future<Output = Result<AdminTerminalLocationsResponse, Self::ListError>> + Send {
        self.trace
            .lock()
            .expect("terminal trace poisoned")
            .push("list");
        ready(
            (!self.list_failure)
                .then(|| AdminTerminalLocationsResponse {
                    terminals: vec![location()],
                })
                .ok_or("private database detail"),
        )
    }

    /// retain one typed booth/dock replacement for atomic-save assertions
    fn save_locations<'effect>(
        &'effect self,
        terminal_id: &'effect str,
        points: TerminalLocationPoints,
    ) -> impl Future<Output = Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure>>
    + Send
    + 'effect {
        self.trace
            .lock()
            .expect("terminal trace poisoned")
            .push("save");
        *self.saved.lock().expect("saved terminal points poisoned") =
            Some((terminal_id.into(), points));
        ready(match &self.save_failure {
            Some(error) => Err(error.clone()),
            None => Ok(location()),
        })
    }
}

/// build one exact terminal point JSON value
fn point(latitude: f64, longitude: f64) -> AdminConfirmationJsonValue {
    AdminConfirmationJsonValue::Object(vec![
        (
            "latitude".into(),
            AdminConfirmationJsonValue::Number(latitude),
        ),
        (
            "longitude".into(),
            AdminConfirmationJsonValue::Number(longitude),
        ),
    ])
}

/// build one confirmed route body with metadata interleaved between points
fn confirmed_body(terminal_id: &str) -> AdminTypedConfirmationBody {
    let target = format!("terminal:{terminal_id}");
    let phrase = format!("CONFIRM save-terminal-locations {target}");
    AdminTypedConfirmationBody::Object(vec![
        ("booth".into(), point(47.6, -122.33)),
        (
            "action".into(),
            AdminConfirmationJsonValue::String("save-terminal-locations".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(phrase),
        ),
        ("dock".into(), AdminConfirmationJsonValue::Null),
        ("target".into(), AdminConfirmationJsonValue::String(target)),
    ])
}

#[test]
fn owner_lists_exact_terminal_records_without_caching() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let response = settle(handle_get_admin_terminal_locations(
        &authorizer,
        &verified_user("auth0|owner"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert!(matches!(
        response.envelope,
        AdminTerminalLocationsApiEnvelope::Route {
            body: AdminTerminalLocationsResponseBody::List(AdminTerminalLocationsResponse {
                terminals
            }),
            ..
        } if terminals == [location()]
    ));
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
}

#[test]
fn confirmed_save_strips_metadata_and_passes_one_complete_replacement() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_put_admin_terminal_locations(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "7",
        confirmed_body("7"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert!(matches!(
        response.envelope,
        AdminTerminalLocationsApiEnvelope::Route {
            body: AdminTerminalLocationsResponseBody::Saved(saved),
            ..
        } if saved == location()
    ));
    assert_eq!(
        *effects
            .saved
            .lock()
            .expect("saved terminal points poisoned"),
        Some((
            "7".into(),
            TerminalLocationPoints {
                booth: Some(TerminalPoint {
                    latitude: 47.6,
                    longitude: -122.33,
                }),
                dock: None,
            }
        ))
    );
    assert_eq!(
        *effects.trace.lock().expect("terminal trace poisoned"),
        ["user-info", "timing-safe-equal", "save"]
    );
}

#[test]
fn route_id_and_confirmation_must_match_before_save() {
    for terminal_id in ["", "123456789012345678901", "٧", "7x"] {
        let effects = FixtureEffects::owner();
        let response = settle(handle_put_admin_terminal_locations(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            terminal_id,
            confirmed_body("7"),
            wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, 400);
        assert!(
            effects
                .saved
                .lock()
                .expect("saved terminal points poisoned")
                .is_none()
        );
    }
    let effects = FixtureEffects::owner();
    let response = settle(handle_put_admin_terminal_locations(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "7",
        confirmed_body("3"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    assert!(
        effects
            .saved
            .lock()
            .expect("saved terminal points poisoned")
            .is_none()
    );
}

#[test]
fn malformed_or_out_of_region_points_return_bounded_validation_error() {
    for booth in [
        point(f64::NAN, -122.33),
        point(44.99, -122.33),
        AdminConfirmationJsonValue::Object(vec![
            ("latitude".into(), AdminConfirmationJsonValue::Number(47.6)),
            ("extra".into(), AdminConfirmationJsonValue::Number(1.0)),
        ]),
    ] {
        let effects = FixtureEffects::owner();
        let mut entries = match confirmed_body("7") {
            AdminTypedConfirmationBody::Object(entries) => entries,
            AdminTypedConfirmationBody::Other => unreachable!(),
        };
        entries[0].1 = booth;
        let response = settle(handle_put_admin_terminal_locations(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            "7",
            AdminTypedConfirmationBody::Object(entries),
            wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, 400);
        let AdminTerminalLocationsApiEnvelope::Route {
            body: AdminTerminalLocationsResponseBody::Error(error),
            ..
        } = response.envelope
        else {
            panic!("expected validation response");
        };
        assert_eq!(error.value(), "Invalid terminal locations");
        assert!(
            effects
                .saved
                .lock()
                .expect("saved terminal points poisoned")
                .is_none()
        );
    }
}

#[test]
fn bounded_validation_and_private_save_failures_keep_distinct_statuses() {
    for (failure, status, expected) in [
        (
            AdminTerminalLocationSaveFailure::Validation("Terminal unavailable".into()),
            400,
            "Terminal unavailable",
        ),
        (
            AdminTerminalLocationSaveFailure::Private,
            503,
            "Terminal locations could not be saved",
        ),
    ] {
        let mut effects = FixtureEffects::owner();
        effects.save_failure = Some(failure);
        let response = settle(handle_put_admin_terminal_locations(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            "7",
            confirmed_body("7"),
            wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, status);
        let AdminTerminalLocationsApiEnvelope::Route {
            body: AdminTerminalLocationsResponseBody::Error(error),
            ..
        } = response.envelope
        else {
            panic!("expected safe save failure");
        };
        assert_eq!(error.value(), expected);
    }
}

#[test]
fn non_owner_and_list_failure_do_not_leak_private_storage_details() {
    let mut non_owner = FixtureEffects::owner();
    non_owner.identity = "other";
    let response = settle(handle_get_admin_terminal_locations(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        wsf_status(),
        &non_owner,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        *non_owner.trace.lock().expect("terminal trace poisoned"),
        ["user-info"]
    );

    let mut failed = FixtureEffects::owner();
    failed.list_failure = true;
    let response = settle(handle_get_admin_terminal_locations(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        wsf_status(),
        &failed,
    ));
    assert_eq!(response.metadata.status, 503);
    let AdminTerminalLocationsApiEnvelope::Route {
        body: AdminTerminalLocationsResponseBody::Error(error),
        ..
    } = response.envelope
    else {
        panic!("expected unavailable response");
    };
    assert_eq!(error.value(), "Terminal locations unavailable");
}

#[test]
fn samples_status_once_after_each_terminal_effect_sequence() {
    let read_effects = FixtureEffects::owner();
    let mut read_status_calls = 0;
    let response = settle(handle_get_admin_terminal_locations_with_status(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        || {
            read_status_calls += 1;
            assert_eq!(
                *read_effects.trace.lock().expect("terminal trace poisoned"),
                ["user-info", "list"]
            );
            wsf_status()
        },
        &read_effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(read_status_calls, 1);

    let write_effects = FixtureEffects::owner();
    let mut write_status_calls = 0;
    let response = settle(handle_put_admin_terminal_locations_with_status(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        "7",
        confirmed_body("7"),
        || {
            write_status_calls += 1;
            assert_eq!(
                *write_effects.trace.lock().expect("terminal trace poisoned"),
                ["user-info", "timing-safe-equal", "save"]
            );
            wsf_status()
        },
        &write_effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(write_status_calls, 1);
}
