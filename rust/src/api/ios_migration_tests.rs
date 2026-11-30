//! direct iOS migration tests with verified identity and inert Auth0 ports

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;

pub mod http {
    pub use crate::application_auth;
}

#[path = "../contract/generated_ios_migration.rs"]
pub mod generated_ios_migration;

pub mod contract {
    pub use crate::generated_ios_migration;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod ios_migration;

use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use contract::WsfStatus;
use ios_migration::{
    AUTH0_DATABASE_CONNECTION, IosMigrationApiEnvelope, IosMigrationEffects, IosMigrationErrorBody,
    IosMigrationLinkInput, IosMigrationLinkResponseStatus, IosMigrationProfile,
    IosMigrationProviderIdentity, IosMigrationResponseBody, IosMigrationStatus,
    IosMigrationTokenProfile, IosMigrationVerificationEmailResponseStatus,
    IosMigrationVerificationOutcome, handle_get_ios_migration_status,
    handle_post_ios_migration_link, handle_post_ios_migration_verification,
};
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

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint the primary subject only through the real required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer primary-token"));
        ready(Ok(ValidatedJwt {
            subject: Some("google-oauth2|google-user".into()),
            issued_at_seconds: Some(100.0),
            access_token: Some("Bearer primary-token"),
        }))
    }

    /// retain the fixture token as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "google-oauth2|google-user");
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable verified-user proof
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer primary-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://fixture.invalid/api/ios-migration/link",
        },
        &mut ProofEffects,
    ))
    .expect("verified fixture");
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// build the stable ferry-status fixture
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// construct one provider identity
fn identity(provider: &str, connection: &str, user_id: &str) -> IosMigrationProviderIdentity {
    IosMigrationProviderIdentity {
        provider: provider.into(),
        connection: connection.into(),
        user_id: user_id.into(),
    }
}

/// construct the primary Google profile
fn google_profile() -> IosMigrationProfile {
    IosMigrationProfile {
        email: Some(" RIDER@EXAMPLE.COM ".into()),
        email_verified: true,
        identities: vec![identity("google-oauth2", "google-oauth2", "google-user")],
        subject: "google-oauth2|google-user".into(),
    }
}

/// construct the secondary database profile
fn database_profile() -> IosMigrationProfile {
    IosMigrationProfile {
        email: Some("rider@example.com".into()),
        email_verified: true,
        identities: vec![identity(
            "auth0",
            AUTH0_DATABASE_CONNECTION,
            "database-user",
        )],
        subject: "auth0|database-user".into(),
    }
}

struct FixtureEffects {
    link_status: IosMigrationLinkResponseStatus,
    primary: IosMigrationProfile,
    secondary: IosMigrationProfile,
    token: IosMigrationTokenProfile,
    verification: IosMigrationVerificationOutcome,
    fail_at: Option<&'static str>,
    trace: Mutex<Vec<String>>,
}

impl Default for FixtureEffects {
    /// build exact successful Auth0 fixture outcomes
    fn default() -> Self {
        Self {
            link_status: IosMigrationLinkResponseStatus::Linked,
            primary: google_profile(),
            secondary: database_profile(),
            token: IosMigrationTokenProfile {
                email: Some("rider@example.com".into()),
                email_verified: true,
                subject: "auth0|database-user".into(),
            },
            verification: IosMigrationVerificationOutcome::Sent,
            fail_at: None,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl IosMigrationEffects for FixtureEffects {
    type Error = &'static str;

    /// reproduce the fixture's admitted en-US normalization result
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        let normalized = email?.trim().to_lowercase();
        (!normalized.is_empty()).then_some(normalized)
    }

    /// return only exact subject-scoped profile fixtures
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .expect("migration trace poisoned")
            .push(format!("profile:{subject}"));
        let outcome = if self.fail_at == Some("profile") {
            Err("profile")
        } else if subject == self.primary.subject {
            Ok(self.primary.clone())
        } else if subject == self.secondary.subject {
            Ok(self.secondary.clone())
        } else {
            Err("unknown subject")
        };
        ready(outcome)
    }

    /// verify that the opaque token is passed without interpretation
    fn token_profile<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "secondary-token");
        self.trace
            .lock()
            .expect("migration trace poisoned")
            .push("token-profile".into());
        ready(
            (self.fail_at != Some("token"))
                .then(|| self.token.clone())
                .ok_or("token"),
        )
    }

    /// verify the exact connection, normalized email, and provider request
    fn send_verification<'effect>(
        &'effect self,
        connection: &'static str,
        email: &'effect str,
        provider: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(connection, AUTH0_DATABASE_CONNECTION);
        assert_eq!(email, "rider@example.com");
        assert_eq!(provider, "auth0");
        self.trace
            .lock()
            .expect("migration trace poisoned")
            .push("send-verification".into());
        ready(
            (self.fail_at != Some("verification"))
                .then_some(self.verification)
                .ok_or("verification"),
        )
    }

    /// record the exact primary and secondary identity passed to linking
    fn link_identity<'effect>(
        &'effect self,
        primary_subject: &'effect str,
        secondary: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        assert_eq!(primary_subject, "google-oauth2|google-user");
        assert_eq!(secondary, &database_profile().identities[0]);
        self.trace
            .lock()
            .expect("migration trace poisoned")
            .push("link".into());
        ready(
            (self.fail_at != Some("link"))
                .then_some(self.link_status)
                .ok_or("link"),
        )
    }
}

/// extract one route body after asserting common private metadata
fn route_body(response: ios_migration::IosMigrationResponse) -> IosMigrationResponseBody {
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(
        response.metadata.content_type,
        "application/json; charset=utf-8"
    );
    let IosMigrationApiEnvelope::Route { body, wsf_status } = response.envelope else {
        panic!("expected route response");
    };
    assert_eq!(wsf_status, self::wsf_status());
    body
}

#[test]
fn status_requires_verified_google_primary_and_projects_existing_database_identity() {
    let user = verified_user();
    let effects = FixtureEffects::default();
    let response = settle(handle_get_ios_migration_status(
        &user,
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Status(IosMigrationStatus::Eligible {
            email: "rider@example.com".into(),
        })
    );

    let mut complete = FixtureEffects::default();
    complete
        .primary
        .identities
        .push(database_profile().identities[0].clone());
    assert!(matches!(
        route_body(settle(handle_get_ios_migration_status(
            &user,
            wsf_status(),
            &complete,
        ))),
        IosMigrationResponseBody::Status(IosMigrationStatus::Complete { .. })
    ));
}

#[test]
fn verification_admission_precedes_email_effect_and_maps_provider_outcomes() {
    let user = verified_user();
    let effects = FixtureEffects::default();
    let response = settle(handle_post_ios_migration_verification(
        &user,
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::VerificationEmail(
            ios_migration::IosMigrationVerificationEmailResponse {
                status: IosMigrationVerificationEmailResponseStatus::Sent,
            }
        )
    );
    assert_eq!(
        *effects.trace.lock().expect("migration trace poisoned"),
        ["profile:google-oauth2|google-user", "send-verification"]
    );

    let mut unsupported = FixtureEffects::default();
    unsupported.primary.email_verified = false;
    let response = settle(handle_post_ios_migration_verification(
        &user,
        wsf_status(),
        &unsupported,
    ));
    assert_eq!(response.metadata.status, 409);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Error(IosMigrationErrorBody::GoogleIdentityRequired)
    );
    assert_eq!(
        *unsupported.trace.lock().expect("migration trace poisoned"),
        ["profile:google-oauth2|google-user"]
    );

    let missing = FixtureEffects {
        verification: IosMigrationVerificationOutcome::UserNotFound,
        ..FixtureEffects::default()
    };
    let response = settle(handle_post_ios_migration_verification(
        &user,
        wsf_status(),
        &missing,
    ));
    assert_eq!(response.metadata.status, 409);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Error(IosMigrationErrorBody::DatabaseIdentityRequired)
    );
}

#[test]
fn link_validates_before_effects_and_preserves_success_order() {
    let user = verified_user();
    let invalid = FixtureEffects::default();
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: true,
        },
        wsf_status(),
        &invalid,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Error(IosMigrationErrorBody::InvalidRequest)
    );
    assert!(
        invalid
            .trace
            .lock()
            .expect("migration trace poisoned")
            .is_empty()
    );

    let effects = FixtureEffects::default();
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: false,
        },
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Link(ios_migration::IosMigrationLinkResponse {
            status: IosMigrationLinkResponseStatus::Linked,
        })
    );
    assert_eq!(
        *effects.trace.lock().expect("migration trace poisoned"),
        [
            "profile:google-oauth2|google-user",
            "token-profile",
            "profile:auth0|database-user",
            "link"
        ]
    );
}

#[test]
fn link_rejects_mismatch_skips_link_and_hides_provider_failure() {
    let user = verified_user();
    let mut mismatch = FixtureEffects::default();
    mismatch.token.email = Some("attacker@example.com".into());
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: false,
        },
        wsf_status(),
        &mismatch,
    ));
    assert_eq!(response.metadata.status, 409);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Error(IosMigrationErrorBody::IdentityMismatch)
    );
    assert!(
        !mismatch
            .trace
            .lock()
            .expect("migration trace poisoned")
            .iter()
            .any(|entry| entry == "link")
    );

    let failed = FixtureEffects {
        fail_at: Some("token"),
        ..FixtureEffects::default()
    };
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: false,
        },
        wsf_status(),
        &failed,
    ));
    assert_eq!(response.metadata.status, 500);
    assert!(matches!(
        response.envelope,
        IosMigrationApiEnvelope::ErrorHandler {
            body: IosMigrationResponseBody::Error(IosMigrationErrorBody::InternalError),
            ..
        }
    ));
}

#[test]
fn link_preserves_distinct_secondary_identity_refusals() {
    let user = verified_user();
    let mut wrong_provider = FixtureEffects::default();
    wrong_provider.token.subject = "google-oauth2|database-user".into();
    wrong_provider.secondary.subject = wrong_provider.token.subject.clone();
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: false,
        },
        wsf_status(),
        &wrong_provider,
    ));
    assert_eq!(response.metadata.status, 409);
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Error(IosMigrationErrorBody::DatabaseIdentityRequired)
    );

    let mut unverified = FixtureEffects::default();
    unverified.token.email_verified = false;
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: false,
        },
        wsf_status(),
        &unverified,
    ));
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Error(IosMigrationErrorBody::EmailVerificationRequired)
    );

    let mut wrong_connection = FixtureEffects::default();
    wrong_connection.secondary.identities[0].connection = "Other-Database".into();
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: false,
        },
        wsf_status(),
        &wrong_connection,
    ));
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Error(IosMigrationErrorBody::IdentityMismatch)
    );
}

#[test]
fn existing_database_identity_is_idempotent_and_token_length_uses_utf16() {
    let user = verified_user();
    let mut existing = FixtureEffects::default();
    existing
        .primary
        .identities
        .push(database_profile().identities[0].clone());
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some("secondary-token"),
            has_other_keys: false,
        },
        wsf_status(),
        &existing,
    ));
    assert_eq!(
        route_body(response),
        IosMigrationResponseBody::Link(ios_migration::IosMigrationLinkResponse {
            status: IosMigrationLinkResponseStatus::AlreadyLinked,
        })
    );
    assert_eq!(
        *existing.trace.lock().expect("migration trace poisoned"),
        ["profile:google-oauth2|google-user"]
    );

    let oversized = "😀".repeat(8_193);
    let untouched = FixtureEffects::default();
    let response = settle(handle_post_ios_migration_link(
        &user,
        IosMigrationLinkInput::Object {
            secondary_access_token: Some(&oversized),
            has_other_keys: false,
        },
        wsf_status(),
        &untouched,
    ));
    assert_eq!(response.metadata.status, 400);
    assert!(
        untouched
            .trace
            .lock()
            .expect("migration trace poisoned")
            .is_empty()
    );
}
