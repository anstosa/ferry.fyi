//! Compose the staged OAuth policy with future approved cryptographic adapters.

use std::borrow::Cow;
use std::future::Future;

use super::application_auth::{AuthInput, AuthMode, ValidatedJwt};
use super::oauth_token_policy::{
    ChallengeContext, OAuthRejection, VerifiedConfirmation, select_token,
};

/// A verified access token's JSON confirmation member (not a proof).
pub enum ConfirmationClaim {
    Absent,
    NonObject,
    NoThumbprint,
    MalformedThumbprint,
    Thumbprint(String),
}

impl ConfirmationClaim {
    // borrow only the thumbprint needed for the proof admission gate
    fn as_confirmation(&self) -> VerifiedConfirmation<'_> {
        match self {
            Self::Absent => VerifiedConfirmation::Absent,
            Self::NonObject => VerifiedConfirmation::NonObject,
            Self::NoThumbprint => VerifiedConfirmation::NoThumbprint,
            Self::MalformedThumbprint => VerifiedConfirmation::MalformedThumbprint,
            Self::Thumbprint(value) => VerifiedConfirmation::Thumbprint(value),
        }
    }
}

/// Owned claim projection returned only after issuer/signature/audience/date validation.
pub struct VerifiedAccessToken {
    pub subject: Option<String>,
    pub issued_at_seconds: Option<f64>,
    pub confirmation: ConfirmationClaim,
}

/// Required proof inputs; no parser or adapter may expose them in diagnostics.
pub struct VerifyProof<'a> {
    pub access_token: &'a str,
    pub dpop_jws: &'a str,
    pub thumbprint: &'a str,
    pub method: &'a str,
    pub canonical_request_url: &'a str,
}

pub trait OAuthVerificationEffects {
    type Error;

    /// Check the trusted host/proxy boundary and normalize the URL for DPoP.
    fn canonical_target<'request>(
        &mut self,
        input: &AuthInput<'request>,
    ) -> Result<Cow<'request, str>, Self::Error>;

    /// Check the configured issuers, key/signature, audience and access-token claims.
    fn verify_access_token(
        &mut self,
        token: &str,
    ) -> impl Future<Output = Result<VerifiedAccessToken, Self::Error>> + Send;

    /// Verify the JWS and all DPoP freshness, method, target, token and key bindings.
    fn verify_proof(
        &mut self,
        proof: VerifyProof<'_>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

#[derive(Debug, Eq, PartialEq)]
pub enum OAuthVerificationError<E> {
    Target(E),
    Selection(OAuthRejection),
    AccessToken {
        failure: E,
        challenge: ChallengeContext,
    },
    Proof {
        failure: E,
        challenge: ChallengeContext,
    },
}

/// Return application claims only after every selected stage succeeds.
pub async fn validate_oauth_request<'request, E: OAuthVerificationEffects>(
    mode: AuthMode,
    input: &AuthInput<'request>,
    effects: &mut E,
) -> Result<ValidatedJwt<'request>, OAuthVerificationError<E::Error>> {
    let result = validate_required(input, effects).await;
    // the installed optional wrapper suppresses only its own verifier failures
    if mode == AuthMode::Optional && result.is_err() {
        return Ok(ValidatedJwt {
            subject: None,
            issued_at_seconds: None,
            access_token: None,
        });
    }
    result
}

// keep target validation first and never release claims before required proof
async fn validate_required<'request, E: OAuthVerificationEffects>(
    input: &AuthInput<'request>,
    effects: &mut E,
) -> Result<ValidatedJwt<'request>, OAuthVerificationError<E::Error>> {
    use OAuthVerificationError::{AccessToken, Proof, Selection, Target};
    let target = effects.canonical_target(input).map_err(Target)?;
    let selected = select_token(input).map_err(Selection)?;
    let challenge = selected.challenge_context();
    let verified = effects
        .verify_access_token(selected.jwt)
        .await
        .map_err(|failure| AccessToken { failure, challenge })?;
    // unbound bearer traffic avoids the proof adapter, while DPoP never bypasses it
    if let Some(proof) = selected
        .admit_proof(verified.confirmation.as_confirmation())
        .map_err(Selection)?
    {
        effects
            .verify_proof(VerifyProof {
                access_token: proof.access_token,
                dpop_jws: proof.proof,
                thumbprint: proof.confirmation_thumbprint,
                method: input.method,
                canonical_request_url: &target,
            })
            .await
            .map_err(|failure| Proof { failure, challenge })?;
    }
    Ok(ValidatedJwt {
        subject: verified.subject,
        issued_at_seconds: verified.issued_at_seconds,
        access_token: Some(selected.jwt),
    })
}
