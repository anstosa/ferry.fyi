//! Replay synthetic token-location observations from the installed Node package.

pub mod application_auth;
mod oauth_token_policy;
pub mod oauth_verification;

use application_auth::{AuthInput, AuthMode};
use oauth_token_policy::{
    SelectedToken, TokenError, TokenLocation, VerifiedConfirmation, select_token,
};
use oauth_verification::{
    ConfirmationClaim, OAuthVerificationEffects, OAuthVerificationError, VerifiedAccessToken,
    VerifyProof, validate_oauth_request,
};
use std::borrow::Cow;
use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

// retain deliberate empty values without confusing them with missing fields
fn fixture_value(input: &str) -> Option<&str> {
    match input {
        "-" => None,
        "EMPTY" => Some(""),
        _ => Some(input),
    }
}

// replay post-JWT guards using only the fixture's verified claim type
fn fixture_after_jwt(selected: SelectedToken<'_>) -> &'static str {
    use VerifiedConfirmation::{Absent, MalformedThumbprint, NoThumbprint, NonObject, Thumbprint};
    let claim = match selected.jwt {
        "T" => Absent,
        "B" => Thumbprint("fixture-thumbprint"),
        "C" => NonObject,
        "O" => NoThumbprint,
        "J" => MalformedThumbprint,
        "E" => Thumbprint(""),
        _ => panic!("unexpected synthetic token marker"),
    };
    match selected.admit_proof(claim) {
        Ok(None) => match selected.location {
            TokenLocation::Header => "ok-header",
            TokenLocation::Query => "ok-query",
            TokenLocation::Form => "ok-form",
        },
        Ok(Some(proof)) => {
            // the actual installed verifier fails the fixture's deliberately invalid proof
            assert_eq!(proof.access_token, "B");
            assert_eq!(proof.proof, "broken");
            assert_eq!(proof.confirmation_thumbprint, "fixture-thumbprint");
            "invalid-native-proof"
        }
        Err(rejection) => {
            let (status, label, detail) = match rejection.kind {
                TokenError::BoundTokenWithBearer => {
                    (401, "bound-bearer", "DPoP-bound token requires")
                }
                TokenError::InvalidRequest => (400, "request", ""),
                TokenError::ProofRequiresDpopScheme => {
                    (400, "proof-requires-dpop", "DPoP proof requires the DPoP")
                }
                TokenError::MultipleProofs => (
                    400,
                    "multiple-proofs",
                    "Multiple DPoP proofs are not allowed",
                ),
                TokenError::MissingThumbprint => {
                    (401, "missing-thumbprint", "has no jkt confirmation claim")
                }
                TokenError::InvalidConfirmation => (
                    401,
                    "invalid-confirmation",
                    "Invalid 'cnf' confirmation claim structure",
                ),
                TokenError::MalformedThumbprint => (
                    401,
                    "malformed-thumbprint",
                    "Malformed 'jkt' confirmation claim",
                ),
                TokenError::EmptyThumbprint => {
                    (401, "empty-thumbprint", "Invalid 'jkt' confirmation claim")
                }
                _ => panic!("unexpected post-JWT rejection {rejection:?}"),
            };
            assert_eq!(rejection.status(), status);
            let challenge = rejection.challenge();
            // an empty source detail never becomes rich challenge text
            if detail.is_empty() {
                assert!(!challenge.contains("error="));
            } else {
                assert!(challenge.contains(detail), "{label}");
            }
            label
        }
    }
}

// locate credentials, not their identity, before calling a verifier
#[test]
fn matches_current_oauth_location_and_challenge_vectors() {
    // all inputs and outputs are enum labels or synthetic placeholders
    for row in include_str!("oauth_token_policy_cases.tsv").lines() {
        let [
            label,
            method,
            authorization,
            query,
            body,
            form,
            proof,
            expected,
        ]: [&str; 8] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let authorization = fixture_value(authorization)
            .map(|value| value.replace("~TAB~", "\t").replace("~SP~", " "));
        let input = AuthInput {
            authorization: authorization.as_deref(),
            dpop_proof: fixture_value(proof),
            query_access_token: fixture_value(query),
            body_access_token: fixture_value(body),
            form_encoded: form == "yes",
            method: fixture_value(method).unwrap(),
            request_url: "https://fixture.invalid/api/user",
        };
        let decision = select_token(&input);
        let actual = match decision {
            Err(rejection) => {
                let challenge = rejection.challenge();
                assert!(challenge.starts_with("Bearer realm=\"api\""), "{label}");
                match rejection.kind {
                    TokenError::Missing => {
                        assert_eq!(rejection.status(), 401);
                        assert!(!challenge.contains("error="));
                        "missing"
                    }
                    TokenError::InvalidRequest => {
                        assert_eq!(rejection.status(), 400);
                        assert!(!challenge.contains("error="));
                        "request"
                    }
                    TokenError::MultipleLocations => {
                        assert_eq!(rejection.status(), 400);
                        let describes = input.authorization.as_ref().is_some_and(|header| {
                            header.starts_with("Bearer ") || header.starts_with("DPoP ")
                        });
                        assert_eq!(
                            challenge.contains("More than one method used for authentication"),
                            describes
                        );
                        "multi"
                    }
                    TokenError::InvalidMethod => {
                        assert_eq!(rejection.status(), 400);
                        assert!(challenge.contains("Invalid HTTP method received in request"));
                        "method"
                    }
                    _ => panic!("unexpected selection rejection {rejection:?}"),
                }
            }
            Ok(selected) => match selected.jwt {
                "X" | "" => {
                    // the real Node signature verifier rejects these fixed markers
                    let context = selected.challenge_context();
                    let challenge = context
                        .challenge(Some(("invalid_token", "JWT \"fixture\" was invalid")))
                        .unwrap();
                    assert!(challenge.contains("JWT 'fixture' was invalid"), "{label}");
                    assert!(challenge.contains("error=\"invalid_token\""), "{label}");
                    assert!(
                        context
                            .challenge(Some(("invalid_token", "bad\r\nvalue")))
                            .is_none()
                    );
                    "bad-token"
                }
                _ => fixture_after_jwt(selected),
            },
        };
        assert_eq!(actual, expected, "{label}");
    }
}

// proof-selection happens only after verified claims; a header can require more proof
#[test]
fn bearer_or_dpop_never_skips_required_proof() {
    let mut input = AuthInput {
        authorization: Some("DPoP T"),
        dpop_proof: Some("synthetic proof"),
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: "https://fixture.invalid/",
    };
    let selected = select_token(&input).unwrap();
    assert_eq!(selected.dpop_proof, Some("synthetic proof"));
    assert_eq!(selected.after_verified_claims(false), Ok(true));
    input.authorization = Some("Bearer T");
    let selected = select_token(&input).unwrap();
    assert_eq!(selected.after_verified_claims(false), Ok(true));
    input.authorization = None;
    input.dpop_proof = None;
    input.query_access_token = Some("T");
    let selected = select_token(&input).unwrap();
    assert_eq!(selected.after_verified_claims(true), Ok(true));
}

struct StagedVerifier {
    trace: Vec<&'static str>,
    fail: &'static str,
}

impl OAuthVerificationEffects for StagedVerifier {
    type Error = &'static str;

    // pass only the canonical proof target through the synthetic ingress adapter
    fn canonical_target<'request>(
        &mut self,
        input: &AuthInput<'request>,
    ) -> Result<Cow<'request, str>, Self::Error> {
        self.trace.push("target");
        assert_eq!(
            input.request_url,
            "https://fixture.invalid/api/user?ignored"
        );
        // refuse malformed ingress before interpreting any token
        if self.fail == "target" {
            return Err("target");
        }
        Ok(Cow::Borrowed("https://fixture.invalid/api/user"))
    }

    // supply opaque synthetic claims only after the access verification stub
    fn verify_access_token(
        &mut self,
        token: &str,
    ) -> impl Future<Output = Result<VerifiedAccessToken, Self::Error>> + Send {
        self.trace.push("access");
        assert_eq!(token, "fixture-access");
        let result = if self.fail == "access" {
            Err("access")
        } else {
            Ok(VerifiedAccessToken {
                subject: Some("fixture-owner".into()),
                issued_at_seconds: Some(10.0),
                confirmation: ConfirmationClaim::Thumbprint("fixture-thumbprint".into()),
            })
        };
        ready(result)
    }

    // observe exact request binding inputs without cryptographic or network effects
    fn verify_proof(
        &mut self,
        proof: VerifyProof<'_>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.push("proof");
        assert_eq!(proof.access_token, "fixture-access");
        assert_eq!(proof.dpop_jws, "fixture-proof");
        assert_eq!(proof.thumbprint, "fixture-thumbprint");
        assert_eq!(proof.method, "GET");
        assert_eq!(
            proof.canonical_request_url,
            "https://fixture.invalid/api/user"
        );
        ready(if self.fail == "proof" {
            Err("proof")
        } else {
            Ok(())
        })
    }
}

// simulated crypto results must never bypass the target or proof guard
#[test]
fn validation_delivers_claims_only_after_required_proof_and_preserves_optional_scope() {
    let input = AuthInput {
        authorization: Some("DPoP fixture-access"),
        dpop_proof: Some("fixture-proof"),
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://fixture.invalid/api/user?ignored",
    };
    let cases: [(_, _, &[&str]); 5] = [
        (AuthMode::Required, "target", &["target"]),
        (AuthMode::Required, "access", &["target", "access"]),
        (AuthMode::Required, "proof", &["target", "access", "proof"]),
        (AuthMode::Optional, "proof", &["target", "access", "proof"]),
        (AuthMode::Required, "-", &["target", "access", "proof"]),
    ];
    // exercise failures without widening optional behavior into required auth
    for (mode, fail, trace) in cases {
        let mut effects = StagedVerifier {
            trace: vec![],
            fail,
        };
        let result = match pin!(validate_oauth_request(mode, &input, &mut effects))
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(result) => result,
            Poll::Pending => panic!("fixture verification unexpectedly suspended"),
        };
        match (mode, fail, result) {
            (AuthMode::Required, "target", Err(OAuthVerificationError::Target("target"))) => {}
            (
                AuthMode::Required,
                "access",
                Err(OAuthVerificationError::AccessToken {
                    failure: "access", ..
                }),
            ) => {}
            (
                AuthMode::Required,
                "proof",
                Err(OAuthVerificationError::Proof {
                    failure: "proof", ..
                }),
            ) => {}
            (AuthMode::Optional, "proof", Ok(empty)) => {
                assert!(empty.subject.is_none());
                assert!(empty.issued_at_seconds.is_none());
                assert!(empty.access_token.is_none());
            }
            (AuthMode::Required, "-", Ok(claims)) => {
                assert_eq!(claims.subject.as_deref(), Some("fixture-owner"));
                assert_eq!(claims.issued_at_seconds, Some(10.0));
                assert_eq!(claims.access_token, Some("fixture-access"));
            }
            _ => panic!("unexpected staged verification result"),
        }
        assert_eq!(effects.trace, trace);
    }
}
