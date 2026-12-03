//! Direct Rust checks for sealed iOS migration response variants.

#![forbid(unsafe_code)]

#[path = "generated_ios_migration.rs"]
pub mod ios_migration;

use ios_migration::{
    AUTH0_DATABASE_CONNECTION, AUTH0_GOOGLE_CONNECTION, IosMigrationLinkRequest,
    IosMigrationLinkResponseStatus, IosMigrationState, IosMigrationStatus,
    IosMigrationVerificationEmailResponseStatus,
};

/// Match exactly the state-specific payload shape exported by TypeScript.
#[test]
fn status_states_and_email_payloads_stay_coupled() {
    let states = [
        (IosMigrationStatus::Unsupported, "unsupported", None),
        (
            IosMigrationStatus::Complete {
                email: "done@example.invalid".into(),
            },
            "complete",
            Some("done@example.invalid"),
        ),
        (
            IosMigrationStatus::Eligible {
                email: "eligible@example.invalid".into(),
            },
            "eligible",
            Some("eligible@example.invalid"),
        ),
    ];
    // check wire parsing and exhaustive payload access
    for (status, wire, email) in states {
        assert_eq!(status.state().as_str(), wire);
        assert_eq!(IosMigrationState::parse(wire), Some(status.state()));
        let actual = match &status {
            IosMigrationStatus::Complete { email } | IosMigrationStatus::Eligible { email } => {
                Some(email.as_str())
            }
            IosMigrationStatus::Unsupported => None,
        };
        assert_eq!(actual, email);
    }
    assert_eq!(IosMigrationState::parse("Complete"), None);
}

/// Preserve link and verification literals and public connection identifiers.
#[test]
fn operation_literals_are_exact() {
    let request = IosMigrationLinkRequest {
        secondary_access_token: "inert-fixture".into(),
    };
    assert_eq!(request.secondary_access_token, "inert-fixture");
    assert_eq!(
        IosMigrationLinkResponseStatus::parse("already-linked"),
        Some(IosMigrationLinkResponseStatus::AlreadyLinked)
    );
    assert_eq!(IosMigrationLinkResponseStatus::Linked.as_str(), "linked");
    assert_eq!(
        IosMigrationVerificationEmailResponseStatus::AlreadyVerified.as_str(),
        "already-verified"
    );
    assert_eq!(
        IosMigrationVerificationEmailResponseStatus::parse("sent"),
        Some(IosMigrationVerificationEmailResponseStatus::Sent)
    );
    assert_eq!(
        AUTH0_DATABASE_CONNECTION,
        "Username-Password-Authentication"
    );
    assert_eq!(AUTH0_GOOGLE_CONNECTION, "google-oauth2");
}
