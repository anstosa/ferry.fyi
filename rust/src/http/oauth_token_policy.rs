//! Credential selection for the currently installed OAuth middleware policy.
//! Input Host/URL validation and cryptographic verification are separate prerequisites.

use super::application_auth::AuthInput;
use std::borrow::Cow;
use std::fmt::Write as _;

const DPOP_ALGORITHMS: &str = "RS256 RS384 RS512 PS256 PS384 PS512 ES256 ES256K ES384 ES512 EdDSA";
const BASIC_CHALLENGE: &str = concat!(
    "Bearer realm=\"api\", DPoP algs=\"",
    "RS256 RS384 RS512 PS256 PS384 PS512 ES256 ES256K ES384 ES512 EdDSA",
    "\""
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scheme {
    None,
    Bearer,
    Dpop,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenLocation {
    Header,
    Query,
    Form,
}

/// Pre-verifier selection; this type never grants application authentication.
pub struct SelectedToken<'request> {
    pub jwt: &'request str,
    pub location: TokenLocation,
    pub dpop_proof: Option<&'request str>,
    context: ChallengeContext,
}

/// Distinguish the verified confirmation shape before admitting a proof.
#[derive(Clone, Copy)]
pub enum VerifiedConfirmation<'claim> {
    /// Missing or falsey confirmation, as in the source's first guard.
    Absent,
    NonObject,
    NoThumbprint,
    MalformedThumbprint,
    Thumbprint(&'claim str),
}

/// Bound proof material for a native verifier, not an authenticated identity.
pub struct RequiredProof<'request, 'claim> {
    pub access_token: &'request str,
    pub proof: &'request str,
    pub confirmation_thumbprint: &'claim str,
}

impl<'request> SelectedToken<'request> {
    /// Decide whether a verified token must also pass the DPoP proof verifier.
    pub fn after_verified_claims(&self, has_cnf_jkt_member: bool) -> Result<bool, OAuthRejection> {
        // bearer cannot carry a DPoP-bound token even if a proof header exists
        if self.context.scheme == Scheme::Bearer && has_cnf_jkt_member {
            return Err(OAuthRejection {
                kind: TokenError::BoundTokenWithBearer,
                context: self.context,
            });
        }
        Ok(self.context.scheme == Scheme::Dpop || has_cnf_jkt_member || self.dpop_proof.is_some())
    }

    /// Forward challenge metadata on a native verifier failure without recording a token.
    pub const fn challenge_context(&self) -> ChallengeContext {
        self.context
    }

    /// Require the correct scheme and verified confirmation before proof cryptography.
    pub fn admit_proof<'claim>(
        &self,
        confirmation: VerifiedConfirmation<'claim>,
    ) -> Result<Option<RequiredProof<'request, 'claim>>, OAuthRejection> {
        use VerifiedConfirmation::{
            Absent, MalformedThumbprint, NoThumbprint, NonObject, Thumbprint,
        };
        let reject = |kind| OAuthRejection {
            kind,
            context: self.context,
        };
        let has_jkt = matches!(confirmation, MalformedThumbprint | Thumbprint(_));
        // ordinary unbound credentials do not use a proof verifier
        if !self.after_verified_claims(has_jkt)? {
            return Ok(None);
        }
        // the DPoP assertion requires a DPoP scheme, not merely a proof header
        if self.context.scheme != Scheme::Dpop {
            return Err(reject(if self.dpop_proof.is_some() {
                TokenError::ProofRequiresDpopScheme
            } else {
                TokenError::InvalidRequest
            }));
        }
        let proof = self
            .dpop_proof
            .filter(|value| !value.is_empty())
            .ok_or_else(|| reject(TokenError::InvalidRequest))?;
        // a combined header cannot be treated as one proof
        if proof.contains(',') {
            return Err(reject(TokenError::MultipleProofs));
        }
        // classify the exact source-specific malformed confirmation reason
        let confirmation_thumbprint = match confirmation {
            Thumbprint(value) if !value.is_empty() => value,
            Absent | NoThumbprint => return Err(reject(TokenError::MissingThumbprint)),
            NonObject => return Err(reject(TokenError::InvalidConfirmation)),
            MalformedThumbprint => return Err(reject(TokenError::MalformedThumbprint)),
            Thumbprint(_) => return Err(reject(TokenError::EmptyThumbprint)),
        };
        Ok(Some(RequiredProof {
            access_token: self.jwt,
            proof,
            confirmation_thumbprint,
        }))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TokenError {
    Missing,
    InvalidRequest,
    MultipleLocations,
    InvalidMethod,
    BoundTokenWithBearer,
    ProofRequiresDpopScheme,
    MultipleProofs,
    MissingThumbprint,
    InvalidConfirmation,
    MalformedThumbprint,
    EmptyThumbprint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OAuthRejection {
    pub kind: TokenError,
    context: ChallengeContext,
}

impl OAuthRejection {
    /// Supply the unnormalized middleware status to the shared API error handler.
    pub const fn status(self) -> u16 {
        match self.kind {
            TokenError::Missing
            | TokenError::BoundTokenWithBearer
            | TokenError::MissingThumbprint
            | TokenError::InvalidConfirmation
            | TokenError::MalformedThumbprint
            | TokenError::EmptyThumbprint => 401,
            TokenError::InvalidRequest
            | TokenError::MultipleLocations
            | TokenError::InvalidMethod
            | TokenError::ProofRequiresDpopScheme
            | TokenError::MultipleProofs => 400,
        }
    }

    /// Build the exact retained generic middleware challenge without user-provided bytes.
    pub fn challenge(self) -> Cow<'static, str> {
        let detail = match self.kind {
            TokenError::MultipleLocations => Some((
                "invalid_request",
                "More than one method used for authentication",
            )),
            TokenError::InvalidMethod => {
                Some(("invalid_request", "Invalid HTTP method received in request"))
            }
            TokenError::BoundTokenWithBearer => Some((
                "invalid_token",
                "DPoP-bound token requires the DPoP authentication scheme, not Bearer.",
            )),
            TokenError::ProofRequiresDpopScheme => Some((
                "invalid_request",
                "DPoP proof requires the DPoP authentication scheme, not Bearer",
            )),
            TokenError::MultipleProofs => {
                Some(("invalid_dpop_proof", "Multiple DPoP proofs are not allowed"))
            }
            TokenError::MissingThumbprint => Some((
                "invalid_token",
                "JWT Access Token has no jkt confirmation claim",
            )),
            TokenError::InvalidConfirmation => Some((
                "invalid_token",
                "Invalid \"cnf\" confirmation claim structure",
            )),
            TokenError::MalformedThumbprint => {
                Some(("invalid_token", "Malformed \"jkt\" confirmation claim"))
            }
            TokenError::EmptyThumbprint => {
                Some(("invalid_token", "Invalid \"jkt\" confirmation claim"))
            }
            TokenError::Missing | TokenError::InvalidRequest => None,
        };
        // fixed policy-generated details always satisfy the header validator
        self.context
            .challenge(detail)
            .expect("static challenge detail")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChallengeContext {
    scheme: Scheme,
    non_header_token: bool,
}

impl ChallengeContext {
    /// Match the installed DPoP/Bearer challenge order and per-location disclosure.
    /// The provided detail is a native verifier description, never a token or proof.
    pub fn challenge(self, detail: Option<(&str, &str)>) -> Option<Cow<'static, str>> {
        let Some((code, text)) = detail.filter(|(code, _)| !code.is_empty()) else {
            return Some(Cow::Borrowed(BASIC_CHALLENGE));
        };
        let mode = (
            self.scheme == Scheme::Bearer || (self.scheme != Scheme::Dpop && self.non_header_token),
            self.scheme == Scheme::Dpop,
        );
        // do not process details that the current challenge would not disclose
        if mode == (false, false) {
            return Some(Cow::Borrowed(BASIC_CHALLENGE));
        }
        // node allows tab, printable ascii and obs-text in a header value
        if !code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
            || text
                .chars()
                .any(|value| !matches!(value, '\t' | '\u{20}'..='\u{7e}' | '\u{80}'..='\u{ff}'))
        {
            return None;
        }
        // only one challenge can carry verification detail
        let mut result = match mode {
            (true, false) => String::from("Bearer realm=\"api\", error=\""),
            (false, true) => String::from("Bearer realm=\"api\", DPoP error=\""),
            _ => return Some(Cow::Borrowed(BASIC_CHALLENGE)),
        };
        result.push_str(code);
        result.push_str("\", error_description=\"");
        // node replaces double quotes rather than introducing header escapes
        for value in text.chars() {
            result.push(if value == '"' { '\'' } else { value });
        }
        // retain the default algorithms advertisement for both error modes
        if mode.0 {
            write!(&mut result, "\", DPoP algs=\"{DPOP_ALGORITHMS}\"").ok()?;
        } else {
            write!(&mut result, "\", algs=\"{DPOP_ALGORITHMS}\"").ok()?;
        }
        Some(Cow::Owned(result))
    }
}

/// Select an unverified credential with the current default (DPoP enabled but not required).
/// Caller validates the assembled request URL before entering this stage.
pub fn select_token<'request>(
    input: &AuthInput<'request>,
) -> Result<SelectedToken<'request>, OAuthRejection> {
    let header = input.authorization.and_then(split_header);
    let scheme = header.map_or(Scheme::None, |(scheme, _)| classify_scheme(scheme));
    let mut context = ChallengeContext {
        scheme,
        non_header_token: false,
    };
    // method validation precedes token-location parsing
    if input.method.is_empty() {
        return Err(OAuthRejection {
            kind: TokenError::InvalidMethod,
            context,
        });
    }
    // a proof without an authorization header must not use a query/form token
    if input.dpop_proof.is_some() && input.authorization.is_none() {
        return Err(OAuthRejection {
            kind: TokenError::InvalidRequest,
            context,
        });
    }
    // the installed middleware rejects all string headers without exactly one space
    if input.authorization.is_some() && header.is_none() {
        return Err(OAuthRejection {
            kind: TokenError::InvalidRequest,
            context,
        });
    }
    let header_token = header.and_then(|(_, token)| {
        matches!(scheme, Scheme::Bearer | Scheme::Dpop)
            .then_some(token)
            // match .+ without JavaScript line terminators
            .filter(|token| {
                !token.is_empty() && !token.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
            })
    });
    let form_token = input
        .form_encoded
        .then_some(input.body_access_token)
        .flatten();
    let (jwt, location) = match (header_token, input.query_access_token, form_token) {
        (Some(jwt), None, None) => (jwt, TokenLocation::Header),
        (None, Some(jwt), None) => (jwt, TokenLocation::Query),
        (None, None, Some(jwt)) => (jwt, TokenLocation::Form),
        (None, None, None) => {
            let kind = if input.authorization.is_some()
                || input.body_access_token.is_some()
                || input.dpop_proof.is_some()
            {
                TokenError::InvalidRequest
            } else {
                TokenError::Missing
            };
            return Err(OAuthRejection { kind, context });
        }
        _ => {
            return Err(OAuthRejection {
                kind: TokenError::MultipleLocations,
                context,
            });
        }
    };
    context.non_header_token = location != TokenLocation::Header;
    // preserve source ordering after sole token selection and before its verifier
    if scheme == Scheme::Dpop && input.dpop_proof.is_none() {
        return Err(OAuthRejection {
            kind: TokenError::InvalidRequest,
            context,
        });
    }
    if scheme == Scheme::Other {
        return Err(OAuthRejection {
            kind: TokenError::Missing,
            context,
        });
    }
    Ok(SelectedToken {
        jwt,
        location,
        dpop_proof: input.dpop_proof,
        context,
    })
}

// retain exactly the two space-delimited header parts, including empty parts
fn split_header(value: &str) -> Option<(&str, &str)> {
    let (scheme, token) = value.split_once(' ')?;
    (!token.contains(' ')).then_some((scheme, token))
}

// the installed recognizers require ascii scheme spellings case-insensitively
fn classify_scheme(value: &str) -> Scheme {
    // an empty scheme is falsey after split in the source
    if value.is_empty() {
        Scheme::None
    } else if value.eq_ignore_ascii_case("bearer") {
        Scheme::Bearer
    } else if value.eq_ignore_ascii_case("dpop") {
        Scheme::Dpop
    } else {
        Scheme::Other
    }
}
