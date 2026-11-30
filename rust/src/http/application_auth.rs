//! Application JWT handoff and the shared revocation guard for authenticated API routes.

use std::future::Future;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthMode {
    Required,
    Optional,
}

/// Input from the bounded transport and request parsers, not trusted claims.
pub struct AuthInput<'request> {
    pub authorization: Option<&'request str>,
    pub dpop_proof: Option<&'request str>,
    pub query_access_token: Option<&'request str>,
    pub body_access_token: Option<&'request str>,
    pub form_encoded: bool,
    pub method: &'request str,
    pub request_url: &'request str,
}

/// Cryptographically validated claims (or the optional verifier's empty result).
pub struct ValidatedJwt<'request> {
    pub subject: Option<String>,
    pub issued_at_seconds: Option<f64>,
    pub access_token: Option<&'request str>,
}

/// Response-local application identity plus the validated token for owner verification.
pub struct AuthorizedUser<'request> {
    subject: String,
    issued_at_seconds: f64,
    access_token: Option<&'request str>,
}

impl<'request> AuthorizedUser<'request> {
    /// Expose the verified subject without letting a downstream caller mint one.
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// The same numeric clock checked against the watermark.
    pub const fn issued_at_seconds(&self) -> f64 {
        self.issued_at_seconds
    }

    /// Used only when the owner boundary needs the authenticated access token.
    pub const fn access_token(&self) -> Option<&'request str> {
        self.access_token
    }

    /// Keep the subject only when entering a subject-scoped service.
    pub fn into_subject(self) -> String {
        self.subject
    }
}

pub enum AuthDecision<'request> {
    Anonymous,
    Unauthorized,
    User(AuthorizedUser<'request>),
}

#[derive(Debug, Eq, PartialEq)]
pub enum AuthFailure<E> {
    /// Preserve the validator's status and challenge at the shared API error boundary.
    Validation(E),
    /// A failed watermark read cannot turn a token into an authorized identity.
    Revocation(E),
}

pub trait AuthEffects {
    type Error;

    /// Apply the exact mode-specific verifier, including token location, issuer,
    /// and proof-of-possession checks, before returning any claims. Optional
    /// verifier refusals observed as "no auth" in the current wrapper must stay
    /// anonymous; errors actually delivered to the application still propagate.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send;

    /// Check the subject's application-token watermark, independent of owner caching.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;
}

/// Preserve the actual API middleware's anonymous, invalid, and authenticated paths.
pub async fn authorize<'request, E: AuthEffects>(
    mode: AuthMode,
    input: AuthInput<'request>,
    effects: &mut E,
) -> Result<AuthDecision<'request>, AuthFailure<E::Error>> {
    // optional routes never initiate validation for a query-only or body-only token
    if mode == AuthMode::Optional && input.authorization.is_none_or(str::is_empty) {
        return Ok(AuthDecision::Anonymous);
    }
    let claims = effects
        .validate(mode, input)
        .await
        .map_err(AuthFailure::Validation)?;
    // only a string subject enters the watermark lookup, as in the current handlers
    let Some(subject) = claims.subject else {
        return Ok(match mode {
            AuthMode::Required => AuthDecision::Unauthorized,
            AuthMode::Optional => AuthDecision::Anonymous,
        });
    };
    // an absent or nonnumeric iat reaches the revocation service as pre-watermark
    let issued_at_seconds = claims.issued_at_seconds.unwrap_or(0.0);
    if effects
        .revoked(&subject, issued_at_seconds)
        .await
        .map_err(AuthFailure::Revocation)?
    {
        return Ok(AuthDecision::Unauthorized);
    }
    Ok(AuthDecision::User(AuthorizedUser {
        subject,
        issued_at_seconds,
        access_token: claims.access_token,
    }))
}
