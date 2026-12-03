//! direct owner ticket-settings tests with phrase-free persistence effects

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

#[path = "../contract/generated_tickets.rs"]
pub mod generated_tickets;

#[path = "../contract/generated_admin.rs"]
pub mod generated_admin;

pub mod contract {
    pub use crate::generated_admin;
    pub use crate::generated_tickets;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod admin_ticket_settings;

use admin_ticket_settings::{
    AdminTicketLookupSettings, AdminTicketSettingsApiEnvelope, AdminTicketSettingsEffects,
    AdminTicketSettingsErrorBody, AdminTicketSettingsMutationFailure, AdminTicketSettingsResponse,
    AdminTicketSettingsResponseBody, TicketLookupUserAgentProfile, TicketLookupUserAgentProfileId,
    handle_get_admin_ticket_settings, handle_get_admin_ticket_settings_with_status,
    handle_put_admin_ticket_settings, handle_put_admin_ticket_settings_with_status,
};
use admin_typed_confirmation::{
    AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::WsfStatus;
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
            request_url: "https://fixture.invalid/api/admin/tickets/settings",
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

/// construct the canonical public settings fixture
fn settings(selected: TicketLookupUserAgentProfileId) -> AdminTicketLookupSettings {
    AdminTicketLookupSettings::new(
        1_800.0,
        selected,
        vec![
            TicketLookupUserAgentProfile {
                id: TicketLookupUserAgentProfileId::IdentifiedContact,
                label: "Ferry FYI with contact".into(),
                user_agent: "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)".into(),
            },
            TicketLookupUserAgentProfile {
                id: TicketLookupUserAgentProfileId::IdentifiedProduct,
                label: "Ferry FYI with product URL".into(),
                user_agent: "FerryFYI/1.0 (+https://ferry.fyi)".into(),
            },
            TicketLookupUserAgentProfile {
                id: TicketLookupUserAgentProfileId::IdentifiedMinimal,
                label: "Ferry FYI minimal".into(),
                user_agent: "FerryFYI/1.0".into(),
            },
        ],
    )
}

struct FixtureEffects {
    identity: &'static str,
    read_failure: bool,
    reset_failure: Option<AdminTicketSettingsMutationFailure>,
    save_failure: Option<AdminTicketSettingsMutationFailure>,
    saved_keys: Mutex<Vec<String>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one isolated owner and settings fixture
    fn owner() -> Self {
        Self {
            identity: "owner",
            read_failure: false,
            reset_failure: None,
            save_failure: None,
            saved_keys: Mutex::new(Vec::new()),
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
            .expect("ticket settings trace poisoned")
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
            .expect("ticket settings trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // visit every byte through one fixed iteration count
        for (provided, expected) in provided.iter().zip(expected) {
            difference |= provided ^ expected;
        }
        difference == 0
    }
}

impl AdminTicketSettingsEffects for FixtureEffects {
    type ReadError = &'static str;

    /// read only the public settings projection
    fn read_settings(
        &self,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, Self::ReadError>> + Send {
        self.trace
            .lock()
            .expect("ticket settings trace poisoned")
            .push("read");
        ready(
            (!self.read_failure)
                .then(|| settings(TicketLookupUserAgentProfileId::IdentifiedContact))
                .ok_or("read"),
        )
    }

    /// require the phrase-free ordered body and return its selected profile
    fn save_settings(
        &self,
        safe_body: Vec<(String, AdminConfirmationJsonValue)>,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, AdminTicketSettingsMutationFailure>> + Send
    {
        self.trace
            .lock()
            .expect("ticket settings trace poisoned")
            .push("save");
        let keys = safe_body
            .iter()
            .map(|(key, _)| key.clone())
            .collect::<Vec<_>>();
        assert!(!keys.iter().any(|key| key == "confirmation"));
        *self.saved_keys.lock().expect("saved keys poisoned") = keys;
        let selected = safe_body.iter().find_map(|(key, value)| {
            // inspect only the setting used by the persistence service
            if key != "selectedUserAgentProfile" {
                return None;
            }
            let AdminConfirmationJsonValue::String(value) = value else {
                return None;
            };
            match value.as_str() {
                "identified-contact" => Some(TicketLookupUserAgentProfileId::IdentifiedContact),
                "identified-product" => Some(TicketLookupUserAgentProfileId::IdentifiedProduct),
                "identified-minimal" => Some(TicketLookupUserAgentProfileId::IdentifiedMinimal),
                _ => None,
            }
        });
        ready(match &self.save_failure {
            Some(error) => Err(error.clone()),
            None => selected.map(settings).ok_or_else(|| {
                AdminTicketSettingsMutationFailure::ErrorMessage(
                    "Invalid ticket lookup settings".into(),
                )
            }),
        })
    }

    /// record the reset only after the save future succeeded
    fn reset_lookup_runtime(&self) -> Result<(), AdminTicketSettingsMutationFailure> {
        self.trace
            .lock()
            .expect("ticket settings trace poisoned")
            .push("reset");
        self.reset_failure.clone().map_or(Ok(()), Err)
    }
}

/// build the exact confirmed settings request body
fn confirmed_body(selected: AdminConfirmationJsonValue) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String("save-ticket-lookup-settings".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(
                "CONFIRM save-ticket-lookup-settings ticket-lookup:settings".into(),
            ),
        ),
        ("selectedUserAgentProfile".into(), selected),
        (
            "target".into(),
            AdminConfirmationJsonValue::String("ticket-lookup:settings".into()),
        ),
    ])
}

/// extract one successful settings response
fn response_settings(response: AdminTicketSettingsResponse) -> AdminTicketLookupSettings {
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    let AdminTicketSettingsApiEnvelope::Route {
        body: AdminTicketSettingsResponseBody::Settings(settings),
        wsf_status: actual_status,
    } = response.envelope
    else {
        panic!("expected ticket settings response");
    };
    assert_eq!(actual_status, wsf_status());
    settings
}

#[test]
fn owner_reads_current_public_settings() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let actual = response_settings(settle(handle_get_admin_ticket_settings(
        &authorizer,
        &verified_user("auth0|owner"),
        wsf_status(),
        &effects,
    )));
    assert_eq!(
        actual,
        settings(TicketLookupUserAgentProfileId::IdentifiedContact)
    );
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
    assert_eq!(
        *effects
            .trace
            .lock()
            .expect("ticket settings trace poisoned"),
        ["user-info", "read"]
    );
}

#[test]
fn confirmed_save_receives_ordered_phrase_free_body_then_resets() {
    let effects = FixtureEffects::owner();
    let actual = response_settings(settle(handle_put_admin_ticket_settings(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(AdminConfirmationJsonValue::String(
            "identified-minimal".into(),
        )),
        wsf_status(),
        &effects,
    )));
    assert_eq!(
        actual.selected_user_agent_profile,
        TicketLookupUserAgentProfileId::IdentifiedMinimal
    );
    assert_eq!(
        *effects.saved_keys.lock().expect("saved keys poisoned"),
        ["action", "selectedUserAgentProfile", "target"]
    );
    assert_eq!(
        *effects
            .trace
            .lock()
            .expect("ticket settings trace poisoned"),
        ["user-info", "timing-safe-equal", "save", "reset"]
    );
}

#[test]
fn missing_confirmation_never_reaches_save_or_reset() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_put_admin_ticket_settings(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        AdminTypedConfirmationBody::Object(vec![(
            "selectedUserAgentProfile".into(),
            AdminConfirmationJsonValue::String("identified-minimal".into()),
        )]),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    assert!(matches!(
        response.envelope,
        AdminTicketSettingsApiEnvelope::Route {
            body: AdminTicketSettingsResponseBody::Error(
                AdminTicketSettingsErrorBody::InvalidTypedConfirmation
            ),
            ..
        }
    ));
    assert_eq!(
        *effects
            .trace
            .lock()
            .expect("ticket settings trace poisoned"),
        ["user-info"]
    );
}

#[test]
fn error_message_and_non_error_save_failures_return_exact_400_without_reset() {
    for (failure, expected) in [
        (
            AdminTicketSettingsMutationFailure::ErrorMessage("specific settings failure".into()),
            "specific settings failure",
        ),
        (
            AdminTicketSettingsMutationFailure::NonError,
            "Invalid ticket lookup settings",
        ),
    ] {
        let mut effects = FixtureEffects::owner();
        effects.save_failure = Some(failure);
        let response = settle(handle_put_admin_ticket_settings(
            &OwnerAuthorizer::new(),
            &verified_user("auth0|owner"),
            confirmed_body(AdminConfirmationJsonValue::String(
                "identified-minimal".into(),
            )),
            wsf_status(),
            &effects,
        ));
        assert_eq!(response.metadata.status, 400);
        let AdminTicketSettingsApiEnvelope::Route {
            body: AdminTicketSettingsResponseBody::Error(error),
            ..
        } = response.envelope
        else {
            panic!("expected caught settings error");
        };
        assert_eq!(error.value(), expected);
        assert_eq!(
            *effects
                .trace
                .lock()
                .expect("ticket settings trace poisoned"),
            ["user-info", "timing-safe-equal", "save"]
        );
    }
}

#[test]
fn reset_failure_occurs_only_after_successful_save_and_is_caught_as_400() {
    let mut effects = FixtureEffects::owner();
    effects.reset_failure = Some(AdminTicketSettingsMutationFailure::ErrorMessage(
        "reset failed".into(),
    ));
    let response = settle(handle_put_admin_ticket_settings(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(AdminConfirmationJsonValue::String(
            "identified-product".into(),
        )),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 400);
    let AdminTicketSettingsApiEnvelope::Route {
        body: AdminTicketSettingsResponseBody::Error(error),
        ..
    } = response.envelope
    else {
        panic!("expected reset error response");
    };
    assert_eq!(error.value(), "reset failed");
    assert_eq!(
        *effects
            .trace
            .lock()
            .expect("ticket settings trace poisoned"),
        ["user-info", "timing-safe-equal", "save", "reset"]
    );
}

#[test]
fn non_owner_and_read_failure_do_not_leak_settings() {
    let mut non_owner = FixtureEffects::owner();
    non_owner.identity = "other";
    let response = settle(handle_get_admin_ticket_settings(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        wsf_status(),
        &non_owner,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        *non_owner
            .trace
            .lock()
            .expect("ticket settings trace poisoned"),
        ["user-info"]
    );

    let mut failed = FixtureEffects::owner();
    failed.read_failure = true;
    let response = settle(handle_get_admin_ticket_settings(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        wsf_status(),
        &failed,
    ));
    assert_eq!(response.metadata.status, 500);
    assert!(matches!(
        response.envelope,
        AdminTicketSettingsApiEnvelope::ErrorHandler {
            body: AdminTicketSettingsResponseBody::Error(
                AdminTicketSettingsErrorBody::InternalError
            ),
            ..
        }
    ));
}

#[test]
fn samples_status_once_after_each_settings_effect_sequence() {
    let read_effects = FixtureEffects::owner();
    let mut read_status_calls = 0;
    let response = settle(handle_get_admin_ticket_settings_with_status(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        || {
            read_status_calls += 1;
            assert_eq!(
                *read_effects
                    .trace
                    .lock()
                    .expect("ticket settings trace poisoned"),
                ["user-info", "read"]
            );
            wsf_status()
        },
        &read_effects,
    ));
    response_settings(response);
    assert_eq!(read_status_calls, 1);

    let write_effects = FixtureEffects::owner();
    let mut write_status_calls = 0;
    let response = settle(handle_put_admin_ticket_settings_with_status(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(AdminConfirmationJsonValue::String(
            "identified-minimal".into(),
        )),
        || {
            write_status_calls += 1;
            assert_eq!(
                *write_effects
                    .trace
                    .lock()
                    .expect("ticket settings trace poisoned"),
                ["user-info", "timing-safe-equal", "save", "reset"]
            );
            wsf_status()
        },
        &write_effects,
    ));
    response_settings(response);
    assert_eq!(write_status_calls, 1);
}
