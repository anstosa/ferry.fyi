//! Exact native router guards before authentication or candidate body admission.

use super::{
    body_policy::{
        BodyAdmission, BodyMeta, BodyProfile, BodyRefusal, admit,
        native_checkin_policy::AutomaticCheckinOutcome,
    },
    cache::{CacheHeaders, CachePolicy},
    ingress_body_handoff::{
        IngressBodyAdmission, RouteLocalBindError, RouteLocalBodyCapability, bind_native_admission,
    },
    ingress_dispatch::{BoundIngress, IngressMount},
};

const MOUNT: &str = "/api/leaderboards/native";

/// Trusted configuration already normalized by the platform URL adapter.
#[derive(Clone, Copy)]
pub struct NativeIngressPolicy<'a> {
    pub enforce_https: bool,
    pub enforce_origin: bool,
    pub normalized_origin: Option<&'a str>,
}

/// Preserve the body-related header values the ordered guards still need.
pub struct NativeIngressHead<'a> {
    pub browser_origin: Option<&'a str>,
    pub content_encoding: Option<&'a str>,
    pub body: BodyMeta<'a>,
}

/// Preserve the native wire envelope distinction without retaining request values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeGateCode {
    CandidateOutcome(AutomaticCheckinOutcome),
    NativeError(&'static str),
}

/// A detail-free failure with no authorization, parsing or rate-limit effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeGateRefusal {
    pub status: u16,
    pub code: NativeGateCode,
}

/// A candidate parser permit carries only the admitted request's body metadata.
pub struct NativeCandidatePermit<'a> {
    body: BodyMeta<'a>,
}

impl NativeCandidatePermit<'_> {
    /// Release a parser only by consuming both its selection and route-local proof.
    pub fn activate_parser(
        self,
        capability: RouteLocalBodyCapability,
    ) -> Result<IngressBodyAdmission, RouteLocalBindError> {
        bind_native_admission(capability, self)
    }

    /// Consume this route-local permit before any bytes reach a decoder.
    pub(super) fn checked_body(self) -> Result<BodyAdmission, BodyRefusal> {
        admit(BodyProfile::NativeCandidate, self.body)
    }
}

/// Select a strict endpoint without skipping its separate authentication.
pub enum NativeEndpoint<'a> {
    BodyFree(NativeBodyFreePermit),
    Candidate(NativeCandidatePermit<'a>),
}

/// The exact body-free handler selected by the guarded native router.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeBodyFreeEndpoint {
    Config,
    Status,
    Revoke,
}

/// Carry a guarded endpoint into the limiter and authentication path once.
pub struct NativeBodyFreePermit {
    endpoint: NativeBodyFreeEndpoint,
}

impl NativeBodyFreePermit {
    /// Inspect which handler is selected without granting authentication.
    pub const fn endpoint(&self) -> NativeBodyFreeEndpoint {
        self.endpoint
    }
}

/// Preserve early ingress ownership and the native terminal router contract.
pub enum NativeIngressDecision<'a> {
    NotNative,
    Refused(NativeGateRefusal),
    Endpoint(NativeEndpoint<'a>),
}

/// Security headers installed by the native router before any terminal result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeIngressHeaders {
    pub cache: CacheHeaders,
    pub content_type: &'static str,
    pub robots: &'static str,
}

impl NativeIngressDecision<'_> {
    /// Keep refusal and endpoint responses under the same private native policy.
    pub fn headers(&self) -> Option<NativeIngressHeaders> {
        match self {
            Self::NotNative => None,
            Self::Refused(_) | Self::Endpoint(_) => Some(NativeIngressHeaders {
                cache: CachePolicy::Live.headers(),
                content_type: "application/json",
                robots: "noindex, noarchive",
            }),
        }
    }
}

/// Apply the router-wide guards in source order before selecting its strict routes.
pub fn gate_native_ingress<'a>(
    ingress: &BoundIngress<'_>,
    head: NativeIngressHead<'a>,
    policy: NativeIngressPolicy<'_>,
) -> NativeIngressDecision<'a> {
    use AutomaticCheckinOutcome as Outcome;
    // global transport, probes and other mounts own their own decisions
    if ingress.selection().mount != IngressMount::NativeAutomatic {
        return NativeIngressDecision::NotNative;
    }
    let request = ingress.request();
    let target = request.target;
    let pathname = target.split_once('?').map_or(target, |(path, _)| path);
    // do not let a mismatched top-level selection mint an endpoint
    let Some(local) = mounted_native_path(pathname) else {
        return NativeIngressDecision::NotNative;
    };
    let method = request.method;
    let candidate_envelope =
        method == "POST" && (local == "/candidates" || local.starts_with("/candidates/"));
    let protocol = request.transport.effective_protocol();
    let reject = |status, native_error, candidate_outcome| {
        NativeIngressDecision::Refused(NativeGateRefusal {
            status,
            code: if candidate_envelope {
                NativeGateCode::CandidateOutcome(candidate_outcome)
            } else {
                NativeGateCode::NativeError(native_error)
            },
        })
    };
    // browser and native origin mismatches never take precedence over https
    if policy.enforce_https && protocol != "https" {
        return reject(403, "https_required", Outcome::AuthenticationFailed);
    }
    // compare the actual protocol and Host spelling without allocating a URL
    if policy.enforce_origin
        && !policy
            .normalized_origin
            .zip(request.authority)
            .is_some_and(|(trusted, host)| request_origin_matches(trusted, protocol, host))
    {
        return reject(403, "origin_not_allowed", Outcome::AuthenticationFailed);
    }
    // a nonempty browser Origin always requires the configured origin, even in development
    if head
        .browser_origin
        .filter(|origin| !origin.is_empty())
        .is_some_and(|origin| policy.normalized_origin != Some(origin))
    {
        return reject(403, "origin_not_allowed", Outcome::AuthenticationFailed);
    }
    // the router defaults absent or empty encoding to identity before route selection
    if head
        .content_encoding
        .filter(|value| !value.is_empty())
        .is_some_and(|value| {
            !value
                .trim_matches(js_space)
                .eq_ignore_ascii_case("identity")
        })
    {
        return reject(415, "unsupported_encoding", Outcome::UnsupportedEncoding);
    }
    // even an empty query marker rejects before the candidate body or any auth effect
    if target.contains('?') {
        return reject(404, "not_found", Outcome::InvalidCandidate);
    }
    let endpoint = match (method, local) {
        ("GET", "/config") => NativeEndpoint::BodyFree(NativeBodyFreePermit {
            endpoint: NativeBodyFreeEndpoint::Config,
        }),
        ("GET", "/status") => NativeEndpoint::BodyFree(NativeBodyFreePermit {
            endpoint: NativeBodyFreeEndpoint::Status,
        }),
        ("POST", "/candidates") => {
            NativeEndpoint::Candidate(NativeCandidatePermit { body: head.body })
        }
        ("DELETE", "/enrollment") => NativeEndpoint::BodyFree(NativeBodyFreePermit {
            endpoint: NativeBodyFreeEndpoint::Revoke,
        }),
        _ => return reject(404, "not_found", Outcome::InvalidCandidate),
    };
    NativeIngressDecision::Endpoint(endpoint)
}

/// Match the Express outer mount without changing nested path case or slash spelling.
fn mounted_native_path(pathname: &str) -> Option<&str> {
    let (prefix, suffix) = pathname.split_at_checked(MOUNT.len())?;
    // mount aliases do not normalize the case-sensitive router-local path
    if !prefix.eq_ignore_ascii_case(MOUNT) {
        return None;
    }
    match suffix {
        "" => Some("/"),
        path if path.starts_with('/') => Some(path),
        _ => None,
    }
}

/// Compare the known serialized origin with this request's spelling.
fn request_origin_matches(trusted: &str, protocol: &str, authority: &str) -> bool {
    trusted
        .strip_prefix(protocol)
        .and_then(|value| value.strip_prefix("://"))
        == Some(authority)
}

/// Preserve javascript trim around the content encoding value.
fn js_space(character: char) -> bool {
    (character.is_whitespace() && character != '\u{0085}') || character == '\u{feff}'
}
