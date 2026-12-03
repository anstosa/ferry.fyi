//! Project claims from a signature-verified JWT using the installed middleware defaults.

use super::jwt_signature::VerifiedPayload;
use ferry_application::http::oauth_verification::{ConfirmationClaim, VerifiedAccessToken};
use serde_json::{Map, Value};

const INSTALLED_CLOCK_TOLERANCE_SECONDS: f64 = 5.0;

/// Retain the exact issuer selected before signature verification and one configured audience.
pub(super) struct InstalledClaimPolicy<'policy> {
    issuer: &'policy str,
    audience: &'policy str,
}

impl<'policy> InstalledClaimPolicy<'policy> {
    /// Refuse configuration that the installed verifier would reject at startup.
    pub(super) fn new(issuer: &'policy str, audience: &'policy str) -> Option<Self> {
        // both values are mandatory in the installed application configuration
        (!issuer.is_empty() && !audience.is_empty()).then_some(Self { issuer, audience })
    }
}

/// Supply only the request owner's already selected wall clock.
pub(super) trait ClaimsClock {
    /// Sample JavaScript-compatible epoch milliseconds once per claim set.
    fn now_ms(&mut self) -> i64;
}

/// Preserve only stable validation categories without including token claims.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ClaimValidationError {
    PayloadMalformed,
    Issuer,
    Audience,
    Expiration,
    NotBefore,
    IssuedAt,
    Subject,
    ClientId,
    Jti,
}

/// Validate the claim set only after the signature owner releases its payload bytes.
pub(super) fn validate_verified_claims<C: ClaimsClock>(
    payload: &VerifiedPayload,
    policy: &InstalledClaimPolicy<'_>,
    clock: &mut C,
) -> Result<VerifiedAccessToken, ClaimValidationError> {
    validate_claim_bytes(payload.as_bytes(), policy, clock)
}

/// Keep raw-byte construction private for focused projection tests.
fn validate_claim_bytes<C: ClaimsClock>(
    bytes: &[u8],
    policy: &InstalledClaimPolicy<'_>,
    clock: &mut C,
) -> Result<VerifiedAccessToken, ClaimValidationError> {
    let claims: Value =
        serde_json::from_slice(bytes).map_err(|_| ClaimValidationError::PayloadMalformed)?;
    let claims = claims
        .as_object()
        .ok_or(ClaimValidationError::PayloadMalformed)?;
    // the selected issuer remains an exact string comparison
    if claims.get("iss").and_then(Value::as_str) != Some(policy.issuer) {
        return Err(ClaimValidationError::Issuer);
    }
    validate_audience(claims.get("aud"), policy.audience)?;
    let expiration = required_number(claims, "exp", ClaimValidationError::Expiration)?;
    let not_before = optional_number(claims, "nbf", ClaimValidationError::NotBefore)?;
    let issued_at = optional_number(claims, "iat", ClaimValidationError::IssuedAt)?;
    let subject = optional_string(claims, "sub", ClaimValidationError::Subject)?;
    optional_string(claims, "client_id", ClaimValidationError::ClientId)?;
    optional_string(claims, "jti", ClaimValidationError::Jti)?;

    // Math.floor(Date.now() / 1000) uses floor semantics for pre-epoch clocks too
    let now = clock.now_ms().div_euclid(1_000) as f64;
    let lower = now - INSTALLED_CLOCK_TOLERANCE_SECONDS;
    // JOSE rejects equality even though the later express validator accepts it
    if expiration <= lower {
        return Err(ClaimValidationError::Expiration);
    }
    // JOSE permits equality at the positive tolerance boundary
    if not_before.is_some_and(|value| value > now + INSTALLED_CLOCK_TOLERANCE_SECONDS) {
        return Err(ClaimValidationError::NotBefore);
    }

    Ok(VerifiedAccessToken {
        subject: subject.map(str::to_owned),
        issued_at_seconds: issued_at,
        confirmation: confirmation(claims.get("cnf")),
    })
}

/// Require the configured audience as a string or member of an all-string array.
fn validate_audience(value: Option<&Value>, expected: &str) -> Result<(), ClaimValidationError> {
    let matches = match value {
        Some(Value::String(value)) => value == expected,
        Some(Value::Array(values)) => {
            // conservatively reject mixed arrays before checking membership
            values.iter().all(Value::is_string)
                && values.iter().any(|value| value.as_str() == Some(expected))
        }
        _ => false,
    };
    matches.then_some(()).ok_or(ClaimValidationError::Audience)
}

/// Require one finite JSON number that is mandatory under the installed defaults.
fn required_number(
    claims: &Map<String, Value>,
    name: &str,
    error: ClaimValidationError,
) -> Result<f64, ClaimValidationError> {
    claims
        .get(name)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or(error)
}

/// Preserve missing optional numeric dates while rejecting every other JSON type.
fn optional_number(
    claims: &Map<String, Value>,
    name: &str,
    error: ClaimValidationError,
) -> Result<Option<f64>, ClaimValidationError> {
    let Some(value) = claims.get(name) else {
        return Ok(None);
    };
    value
        .as_f64()
        .filter(|value| value.is_finite())
        .map(Some)
        .ok_or(error)
}

/// Preserve missing optional strings while rejecting null and non-string values.
fn optional_string<'claims>(
    claims: &'claims Map<String, Value>,
    name: &str,
    error: ClaimValidationError,
) -> Result<Option<&'claims str>, ClaimValidationError> {
    let Some(value) = claims.get(name) else {
        return Ok(None);
    };
    value.as_str().map(Some).ok_or(error)
}

/// Project the installed JavaScript truthiness and `jkt` shape without verifying a proof.
fn confirmation(value: Option<&Value>) -> ConfirmationClaim {
    let Some(value) = value else {
        return ConfirmationClaim::Absent;
    };
    // falsy confirmation values reach the source's missing-claim branch
    if json_falsy(value) {
        return ConfirmationClaim::Absent;
    }
    let Value::Object(confirmation) = value else {
        return ConfirmationClaim::NonObject;
    };
    let Some(thumbprint) = confirmation.get("jkt") else {
        return ConfirmationClaim::NoThumbprint;
    };
    match thumbprint {
        Value::String(value) => ConfirmationClaim::Thumbprint(value.clone()),
        _ => ConfirmationClaim::MalformedThumbprint,
    }
}

/// Reproduce the JSON values that JavaScript treats as false in the confirmation guard.
fn json_falsy(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::Number(value) => value.as_f64() == Some(0.0),
        Value::String(value) => value.is_empty(),
        Value::Bool(true) | Value::Array(_) | Value::Object(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clock {
        now_ms: i64,
        samples: usize,
    }

    impl ClaimsClock for Clock {
        /// Count every caller-owned clock observation.
        fn now_ms(&mut self) -> i64 {
            self.samples += 1;
            self.now_ms
        }
    }

    /// Run the private byte helper against one fixed installed policy.
    fn validate(
        json: &str,
        now_ms: i64,
    ) -> (Result<VerifiedAccessToken, ClaimValidationError>, usize) {
        let policy = InstalledClaimPolicy::new("https://issuer.example/", "ferry-api")
            .expect("fixture policy");
        let mut clock = Clock { now_ms, samples: 0 };
        let result = validate_claim_bytes(json.as_bytes(), &policy, &mut clock);
        (result, clock.samples)
    }

    /// Name confirmation variants without requiring equality on the application type.
    fn confirmation_name(value: &ConfirmationClaim) -> (&'static str, Option<&str>) {
        match value {
            ConfirmationClaim::Absent => ("absent", None),
            ConfirmationClaim::NonObject => ("non-object", None),
            ConfirmationClaim::NoThumbprint => ("no-thumbprint", None),
            ConfirmationClaim::MalformedThumbprint => ("malformed", None),
            ConfirmationClaim::Thumbprint(value) => ("thumbprint", Some(value)),
        }
    }

    /// Accept exact issuer, audience and temporal boundaries and sample one clock.
    #[test]
    fn validates_installed_default_claims() {
        let (result, samples) = validate(
            r#"{"iss":"https://issuer.example/","aud":["other","ferry-api"],"exp":995.001,"nbf":1005,"iat":900,"sub":"user","client_id":"client","jti":"token","cnf":{"jkt":"thumb"}}"#,
            1_000_999,
        );
        let token = result.expect("valid claims");
        assert_eq!(samples, 1);
        assert_eq!(token.subject.as_deref(), Some("user"));
        assert_eq!(token.issued_at_seconds, Some(900.0));
        assert_eq!(
            confirmation_name(&token.confirmation),
            ("thumbprint", Some("thumb"))
        );
    }

    /// Preserve the effective JOSE comparisons at both tolerance boundaries.
    #[test]
    fn enforces_jose_time_boundaries() {
        let base = |exp: &str, nbf: &str| {
            format!(
                r#"{{"iss":"https://issuer.example/","aud":"ferry-api","exp":{exp},"nbf":{nbf}}}"#
            )
        };
        assert_eq!(
            validate(&base("995", "1005"), 1_000_999).0.err(),
            Some(ClaimValidationError::Expiration)
        );
        assert!(validate(&base("995.001", "1005"), 1_000_999).0.is_ok());
        assert_eq!(
            validate(&base("995.001", "1005.001"), 1_000_999).0.err(),
            Some(ClaimValidationError::NotBefore)
        );
    }

    /// Reject missing, mismatched and conservatively malformed identity claims.
    #[test]
    fn rejects_identity_and_type_mismatches() {
        let cases = [
            (
                r#"{"aud":"ferry-api","exp":1001}"#,
                ClaimValidationError::Issuer,
            ),
            (
                r#"{"iss":"https://other/","aud":"ferry-api","exp":1001}"#,
                ClaimValidationError::Issuer,
            ),
            (
                r#"{"iss":"https://issuer.example/","aud":["ferry-api",null],"exp":1001}"#,
                ClaimValidationError::Audience,
            ),
            (
                r#"{"iss":"https://issuer.example/","aud":"ferry-api"}"#,
                ClaimValidationError::Expiration,
            ),
            (
                r#"{"iss":"https://issuer.example/","aud":"ferry-api","exp":1001,"iat":null}"#,
                ClaimValidationError::IssuedAt,
            ),
            (
                r#"{"iss":"https://issuer.example/","aud":"ferry-api","exp":1001,"sub":1}"#,
                ClaimValidationError::Subject,
            ),
            (
                r#"{"iss":"https://issuer.example/","aud":"ferry-api","exp":1001,"client_id":false}"#,
                ClaimValidationError::ClientId,
            ),
            (
                r#"{"iss":"https://issuer.example/","aud":"ferry-api","exp":1001,"jti":[]}"#,
                ClaimValidationError::Jti,
            ),
        ];
        // classify each invalid source field without returning its value
        for (json, expected) in cases {
            assert_eq!(validate(json, 1_000_000).0.err(), Some(expected));
        }
        assert_eq!(
            validate("[]", 1_000_000).0.err(),
            Some(ClaimValidationError::PayloadMalformed)
        );
    }

    /// Preserve falsy, structural, missing, malformed and empty thumbprint distinctions.
    #[test]
    fn projects_confirmation_shape() {
        let cases = [
            ("", "absent", None),
            (r#","cnf":null"#, "absent", None),
            (r#","cnf":false"#, "absent", None),
            (r#","cnf":[]"#, "non-object", None),
            (r#","cnf":{}"#, "no-thumbprint", None),
            (r#","cnf":{"jkt":null}"#, "malformed", None),
            (r#","cnf":{"jkt":""}"#, "thumbprint", Some("")),
        ];
        // project each source shape after the same valid claim checks
        for (suffix, name, thumbprint) in cases {
            let json = format!(
                r#"{{"iss":"https://issuer.example/","aud":"ferry-api","exp":1001{suffix}}}"#
            );
            let token = validate(&json, 1_000_000).0.expect("valid claim shape");
            assert_eq!(confirmation_name(&token.confirmation), (name, thumbprint));
        }
    }
}
