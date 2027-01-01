//! Ordinary API route classification and public terminal error decisions.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApiClass {
    AdMeasurement,
    AnonymousRead,
    AutomaticNative,
    Authenticated,
    Ota,
    PaidProvider,
    SensitiveLookup,
    UpstreamRefresh,
}

/// Removes one mount prefix with a segment boundary.
fn strip_api_mount(path: &str) -> &str {
    // lift the same optional prefix from both mounted and unmounted input
    let path = match (path.get(..4), path.as_bytes().get(4)) {
        (Some(prefix), None | Some(b'/')) if prefix.eq_ignore_ascii_case("/api") => &path[4..],
        _ => path,
    };
    // the root stays absolute after stripping the exact mount
    if path.is_empty() { "/" } else { path }
}

/// Lowercases and strips one mount prefix like the existing API helper.
fn normalize_api_path(path: &str) -> Cow<'_, str> {
    let path = strip_api_mount(path);
    // do not allocate for canonical ascii request paths
    if path
        .bytes()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
    {
        Cow::Borrowed(path)
    } else {
        Cow::Owned(path.to_lowercase())
    }
}

/// Matches exactly one group prefix and its descendants, not similar names.
fn at_or_below(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('/'))
}

/// Classifies a query-free pathname given directly to the policy.
pub fn classify_api_path(method: &str, pathname: &str) -> ApiClass {
    let path = normalize_api_path(pathname);
    classify_normalized(method, &path)
}

/// Applies policy only after the caller's mount and case normalization.
fn classify_normalized(method: &str, path: &str) -> ApiClass {
    // keep origin-sensitive providers distinct from other authenticated routes
    if at_or_below(path, "/sailing-recommendations") {
        return ApiClass::PaidProvider;
    }
    // keep native isolation and the ota exception before broad groups
    if at_or_below(path, "/leaderboards/native") {
        return ApiClass::AutomaticNative;
    }
    // ota traffic has its own error-envelope contract
    if at_or_below(path, "/ota") {
        return ApiClass::Ota;
    }
    let is_post = method.eq_ignore_ascii_case("POST");
    // only the two exact post paths use the refresh class
    if is_post && matches!(path, "/vessels/refresh" | "/terminals/bulletins/refresh") {
        return ApiClass::UpstreamRefresh;
    }
    // sensitive routes override the wider authenticated and read groups
    if ["/tickets", "/ios-migration", "/ad-reports", "/notifications"]
        .iter()
        .any(|prefix| at_or_below(path, prefix))
        || (path == "/user" && method.eq_ignore_ascii_case("DELETE"))
        || (path == "/user/email-verification" && is_post)
    {
        return ApiClass::SensitiveLookup;
    }
    let is_read = method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD");
    // non-read ad methods use the measurement policy
    if at_or_below(path, "/ads") {
        return if is_read {
            ApiClass::AnonymousRead
        } else {
            ApiClass::AdMeasurement
        };
    }
    // mirror the special prefixes exactly before applying the public allowlist
    if at_or_below(path, "/user")
        || at_or_below(path, "/admin")
        || matches!(path, "/features/me" | "/leaderboards/account")
        || path.starts_with("/leaderboards/checkins/")
        || path.starts_with("/leaderboards/preferences")
    {
        return ApiClass::Authenticated;
    }
    // reads and preflights are public only within the current explicit groups
    if (is_read || is_post || method.eq_ignore_ascii_case("OPTIONS"))
        && [
            "/cameras",
            "/fares",
            "/features",
            "/leaderboards",
            "/schedule",
            "/terminals",
            "/vessels",
            "/weather-advisories",
        ]
        .iter()
        .any(|prefix| at_or_below(path, prefix))
    {
        return ApiClass::AnonymousRead;
    }
    ApiClass::Authenticated
}

/// Classifies middleware input using the existing original URL and fallback rules.
pub fn classify_api_request(method: &str, original_url: &str, path: &str) -> ApiClass {
    // the request helper first strips query and normalizes the path once
    let source = if original_url.is_empty() {
        path
    } else {
        original_url
    };
    let (pathname, _) = source.split_once('?').unwrap_or((source, ""));
    let path = normalize_api_path(pathname);
    // the classifier removes a second optional prefix without recasing the path
    classify_normalized(method, strip_api_mount(&path))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChallengeHint<'a> {
    Nullish,
    NonString,
    Text(&'a str),
}

#[derive(Clone, Copy, Debug)]
pub struct ErrorHints<'a> {
    pub status: Option<f64>,
    pub status_code: Option<f64>,
    pub canonical_challenge: ChallengeHint<'a>,
    pub lowercase_challenge: ChallengeHint<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApiErrorCode {
    InvalidRequest,
    Unauthorized,
    PayloadTooLarge,
    UnsupportedMediaType,
    ApiNotFound,
    InternalError,
    OriginNotAllowed,
}

impl ApiErrorCode {
    /// Only the canonical public code crosses the error boundary.
    pub const fn wire(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::Unauthorized => "unauthorized",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::ApiNotFound => "api_not_found",
            Self::InternalError => "internal_error",
            Self::OriginNotAllowed => "origin_not_allowed",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorEnvelope {
    Bare,
    WithWsfStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResponseStage {
    BeforeApiWrapper,
    AfterApiWrapper,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ApiError<'a> {
    pub status: u16,
    pub code: ApiErrorCode,
    pub envelope: ErrorEnvelope,
    pub www_authenticate: Option<&'a str>,
}

impl ApiError<'_> {
    /// These overrides are local to the ordinary API terminal error.
    pub const HEADERS: [(&'static str, &'static str); 3] = [
        ("Cache-Control", "no-store"),
        ("X-Robots-Tag", "noindex, noarchive"),
        ("Content-Type", "application/json"),
    ];
}

/// Chooses the status and fixed public error without retaining the error object.
pub fn api_error<'a>(route: ApiClass, stage: ResponseStage, hints: ErrorHints<'a>) -> ApiError<'a> {
    let (status, code) = match hints.status.or(hints.status_code) {
        Some(400.0) => (400, ApiErrorCode::InvalidRequest),
        Some(401.0) => (401, ApiErrorCode::Unauthorized),
        Some(413.0) => (413, ApiErrorCode::PayloadTooLarge),
        Some(415.0) => (415, ApiErrorCode::UnsupportedMediaType),
        _ => (500, ApiErrorCode::InternalError),
    };
    // a nonstring canonical header shadows a lowercase string just as in node
    let www_authenticate = match (status, hints.canonical_challenge, hints.lowercase_challenge) {
        (401, ChallengeHint::Text(text), _)
        | (401, ChallengeHint::Nullish, ChallengeHint::Text(text)) => Some(text),
        _ => None,
    };
    ApiError {
        status,
        code,
        envelope: envelope(route, stage),
        www_authenticate,
    }
}

/// Routes mounted on the ordinary API use the distinct not-found outcome.
pub fn api_not_found(route: ApiClass, stage: ResponseStage) -> ApiError<'static> {
    ApiError {
        status: 404,
        code: ApiErrorCode::ApiNotFound,
        envelope: envelope(route, stage),
        www_authenticate: None,
    }
}

/// Preserves the ota exception without acquiring live WSF state here.
fn envelope(route: ApiClass, stage: ResponseStage) -> ErrorEnvelope {
    // once installed, the response wrapper still wraps a bare ota error
    if route == ApiClass::Ota && stage == ResponseStage::BeforeApiWrapper {
        ErrorEnvelope::Bare
    } else {
        ErrorEnvelope::WithWsfStatus
    }
}

/// Express's credentials-disabled public CORS method declaration.
pub const CORS_METHODS: &str = "DELETE,GET,HEAD,OPTIONS,POST,PUT";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CorsOrigin<'a> {
    Any,
    Echo(&'a str),
    Disabled,
}

impl<'a> CorsOrigin<'a> {
    /// Supplies the exact access-control origin header when enabled.
    pub const fn header(self) -> Option<&'a str> {
        match self {
            Self::Any => Some("*"),
            Self::Echo(origin) => Some(origin),
            Self::Disabled => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CorsPreflight<'a> {
    pub status: u16,
    pub content_length: usize,
    pub methods: &'static str,
    pub allow_headers: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CorsResponse<'a> {
    pub origin: Option<&'a str>,
    /// Header tokens to append to any existing Vary value.
    pub vary: Option<&'static str>,
    pub terminal_preflight: Option<CorsPreflight<'a>>,
}

/// Models the installed CORS adapter's headers and early preflight response.
pub fn cors_response<'a>(
    method: &str,
    origin: CorsOrigin<'a>,
    requested_headers: Option<&'a str>,
) -> CorsResponse<'a> {
    // the adapter answers enabled options itself; later guards are not invoked
    let preflight = origin != CorsOrigin::Disabled && method.eq_ignore_ascii_case("OPTIONS");
    let vary = match (origin, preflight) {
        (CorsOrigin::Echo(_), true) => Some("Origin, Access-Control-Request-Headers"),
        (CorsOrigin::Echo(_), false) => Some("Origin"),
        (_, true) => Some("Access-Control-Request-Headers"),
        (_, false) => None,
    };
    CorsResponse {
        origin: origin.header(),
        vary,
        terminal_preflight: preflight.then(|| CorsPreflight {
            status: 204,
            content_length: 0,
            methods: CORS_METHODS,
            allow_headers: requested_headers.filter(|value| !value.is_empty()),
        }),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RequestOrigin<'a> {
    pub origin_header: Option<&'a str>,
    pub trusted_protocol: &'a str,
    pub host_header: Option<&'a str>,
    /// These are already normalized URL origins from authorized configuration.
    pub trusted_origins: &'a [&'a str],
}

impl RequestOrigin<'_> {
    /// Checks only an exact same-origin or configured-origin match.
    fn is_trusted(self, origin: &str) -> bool {
        origin
            .strip_prefix(self.trusted_protocol)
            .and_then(|rest| rest.strip_prefix("://"))
            // the node origin helper interpolates a missing host as undefined
            .is_some_and(|host| host == self.host_header.unwrap_or("undefined"))
            || self.trusted_origins.contains(&origin)
    }

    /// Denies a nonempty Origin header only when it fails both trust checks.
    fn is_cross_origin(self) -> bool {
        self.origin_header
            .is_some_and(|origin| !origin.is_empty() && !self.is_trusted(origin))
    }
}

/// Applies the ordinary API's CORS choice without emitting credential headers.
pub fn cors_origin(route: ApiClass, input: RequestOrigin<'_>) -> CorsOrigin<'_> {
    // anonymous reads and ota traffic deliberately ignore origin configuration
    if matches!(route, ApiClass::AnonymousRead | ApiClass::Ota) {
        return CorsOrigin::Any;
    }
    match input.origin_header {
        Some(origin) if !origin.is_empty() && input.is_trusted(origin) => CorsOrigin::Echo(origin),
        _ => CorsOrigin::Disabled,
    }
}

/// Checks the later sensitive preflight guard after CORS has delegated.
pub fn deny_sensitive_preflight(
    method: &str,
    requested_method: Option<&str>,
    original_url: &str,
    path: &str,
    input: RequestOrigin<'_>,
) -> Option<ApiError<'static>> {
    // only an exact options token with a real untrusted origin enters the deny branch
    if method != "OPTIONS" || !input.is_cross_origin() {
        return None;
    }
    let route = classify_api_request(requested_method.unwrap_or(method), original_url, path);
    // the requested method, if present even when empty, selects the route class
    if matches!(route, ApiClass::AnonymousRead | ApiClass::Ota) {
        return None;
    }
    Some(origin_denial())
}

/// Applies the paid-provider guard to both browser writes and reads as mounted today.
pub fn deny_paid_provider_origin(
    route: ApiClass,
    input: RequestOrigin<'_>,
) -> Option<ApiError<'static>> {
    (route == ApiClass::PaidProvider && input.is_cross_origin()).then(origin_denial)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OriginGuardOutcome {
    CorsPreflightEnded,
    SensitivePreflightDenied(ApiError<'static>),
    PaidOriginDenied(ApiError<'static>),
    Continue,
}

#[derive(Clone, Copy, Debug)]
pub struct ApiOriginRequest<'a> {
    pub method: &'a str,
    pub original_url: &'a str,
    pub path: &'a str,
    pub requested_method: Option<&'a str>,
    pub requested_headers: Option<&'a str>,
    pub origin: RequestOrigin<'a>,
}

/// Composes the CORS stage and downstream guards for ordinary API dispatch.
pub fn apply_api_origin_policy(
    input: ApiOriginRequest<'_>,
) -> (CorsResponse<'_>, OriginGuardOutcome) {
    let route = classify_api_request(input.method, input.original_url, input.path);
    let cors = cors_response(
        input.method,
        cors_origin(route, input.origin),
        input.requested_headers,
    );
    // the cors adapter can answer options before either downstream guard
    let outcome = if cors.terminal_preflight.is_some() {
        OriginGuardOutcome::CorsPreflightEnded
    } else if let Some(error) = deny_sensitive_preflight(
        input.method,
        input.requested_method,
        input.original_url,
        input.path,
        input.origin,
    ) {
        OriginGuardOutcome::SensitivePreflightDenied(error)
    } else if at_or_below(&normalize_api_path(input.original_url.split('?').next().unwrap_or_default()), "/notifications")
        && input.origin.is_cross_origin()
    {
        // reject untrusted actual requests carrying an installation capability
        OriginGuardOutcome::PaidOriginDenied(origin_denial())
    } else if let Some(error) = deny_paid_provider_origin(route, input.origin) {
        OriginGuardOutcome::PaidOriginDenied(error)
    } else {
        OriginGuardOutcome::Continue
    };
    (cors, outcome)
}

/// Returns the explicit denial, distinct from normalization of an arbitrary 403 error.
fn origin_denial() -> ApiError<'static> {
    ApiError {
        status: 403,
        code: ApiErrorCode::OriginNotAllowed,
        envelope: ErrorEnvelope::WithWsfStatus,
        www_authenticate: None,
    }
}
