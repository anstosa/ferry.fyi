//! Prove the application guard from verified issuer and proof to real revocation storage.

use super::{
    auth0_fixture_https, dpop_fixture,
    fixture_https::{Authority, HttpsClient},
    postgres::ReadinessDatabase,
    revocation_sql::RevocationStore,
};
use ferry_application::http::{
    application_auth::{
        AuthDecision, AuthEffects, AuthFailure, AuthInput, AuthMode, ValidatedJwt, authorize,
    },
    application_revocation::{RevocationScope, token_is_revoked},
    oauth_verification::{
        OAuthVerificationEffects, VerifiedAccessToken, VerifyProof, validate_oauth_request,
    },
};
use rustls::RootCertStore;
use serde::Deserialize;
use std::{borrow::Cow, env, io, net::SocketAddr};

const NOW_MS: i64 = 1_800_000_000_000;
const TARGET: &str = "https://ferry.fyi/api/features/me";
const SUBJECT: &str = "fixture-guard-subject";
const MAX_INPUT: usize = 32 * 1024;
const CONFIG: &str = "FERRY_LOCAL_AUTH_GUARD_FIXTURE_JSON";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureInput {
    token: String,
    proof: String,
    revoked: bool,
}

#[derive(Debug)]
enum Failure {
    Target,
    Claim,
    Proof,
    Revocation,
}

struct Guard {
    issuer: HttpsClient,
    revocation: RevocationStore,
}

impl OAuthVerificationEffects for Guard {
    type Error = Failure;

    /// This isolated adapter accepts only the preselected fixture origin and path.
    fn canonical_target<'request>(
        &mut self,
        input: &AuthInput<'request>,
    ) -> Result<Cow<'request, str>, Failure> {
        (input.request_url == TARGET)
            .then_some(Cow::Borrowed(TARGET))
            .ok_or(Failure::Target)
    }

    /// Verify the compact access token against its loopback TLS discovery and JWKS.
    async fn verify_access_token(&mut self, token: &str) -> Result<VerifiedAccessToken, Failure> {
        auth0_fixture_https::verify_access_token(&self.issuer, token)
            .await
            .map_err(|_| Failure::Claim)
    }

    /// Check real ES256 proof bytes and projected confirmation against the chosen request.
    async fn verify_proof(&mut self, proof: VerifyProof<'_>) -> Result<(), Failure> {
        dpop_fixture::verify_proof(dpop_fixture::DpopProofInput {
            access_token: proof.access_token,
            proof: proof.dpop_jws,
            confirmation_thumbprint: proof.thumbprint,
            method: proof.method,
            canonical_request_url: proof.canonical_request_url,
            now_milliseconds: NOW_MS,
        })
        .map_err(|_| Failure::Proof)
    }
}

impl AuthEffects for Guard {
    type Error = Failure;

    /// Retain required and optional behavior in the application's OAuth owner.
    async fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> Result<ValidatedJwt<'request>, Failure> {
        validate_oauth_request(mode, &request, self)
            .await
            .map_err(|_| Failure::Proof)
    }

    /// Release no authorized user until the physical revocation watermark is checked.
    async fn revoked(&mut self, subject: &str, issued_at_seconds: f64) -> Result<bool, Failure> {
        token_is_revoked(
            &mut self.revocation,
            subject,
            issued_at_seconds,
            NOW_MS,
            RevocationScope::Standalone,
        )
        .await
        .map_err(|_| Failure::Revocation)
    }
}

/// Construct only bounded request inputs, without assigning trusted user fields.
fn input<'a>(header: &'a str, proof: Option<&'a str>, method: &'a str) -> AuthInput<'a> {
    AuthInput {
        authorization: Some(header),
        dpop_proof: proof,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method,
        request_url: TARGET,
    }
}

/// Confirm proof rejection and the inclusive persisted watermark through the actual guard.
async fn observe(guard: &mut Guard, fixture: FixtureInput) -> Result<(), Failure> {
    let authorization = format!("DPoP {}", fixture.token);
    let valid = authorize(
        AuthMode::Required,
        input(&authorization, Some(&fixture.proof), "GET"),
        guard,
    )
    .await;
    // the valid proof alone is insufficient once the watermark covers its issued-at time
    let matched = match valid {
        Ok(AuthDecision::User(user)) => {
            !fixture.revoked
                && user.subject() == SUBJECT
                && user.issued_at_seconds() == NOW_MS as f64 / 1_000.0
                && user.access_token() == Some(fixture.token.as_str())
        }
        Ok(AuthDecision::Unauthorized) => fixture.revoked,
        _ => false,
    };
    // only a proof for the exact request may enter the real revocation store
    let changed_method = authorize(
        AuthMode::Required,
        input(&authorization, Some(&fixture.proof), "POST"),
        guard,
    )
    .await;
    let missing_proof = authorize(
        AuthMode::Required,
        input(&authorization, None, "GET"),
        guard,
    )
    .await;
    (matched
        && matches!(changed_method, Err(AuthFailure::Validation(_)))
        && matches!(missing_proof, Err(AuthFailure::Validation(_))))
    .then_some(())
    .ok_or(Failure::Claim)
}

/// Run only against a marked disposable schema and the fixed verified fixture issuer.
pub(super) async fn verify(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
) -> io::Result<()> {
    let invalid = || io::Error::other("invalid disposable application guard fixture");
    database.require_fixture()?;
    let evidence = env::var(CONFIG).map_err(|_| invalid())?;
    // a fixture diagnostic neither logs signed values nor accepts a large document
    if evidence.is_empty() || evidence.len() > MAX_INPUT {
        return Err(invalid());
    }
    let fixture: FixtureInput = serde_json::from_str(&evidence).map_err(|_| invalid())?;
    let mut guard = Guard {
        issuer: HttpsClient::new(endpoint, roots, Authority::Auth0Fixture)
            .map_err(|_| invalid())?,
        revocation: RevocationStore::new(database, Some(b"disposable-revocation-fixture-only")),
    };
    let result = observe(&mut guard, fixture).await;
    guard.revocation.close().await;
    result.map_err(|_| io::Error::other("disposable application guard did not match"))
}
