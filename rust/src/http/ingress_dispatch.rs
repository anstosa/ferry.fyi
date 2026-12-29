//! Pure top-level ingress selection matching the current Express mount order.

use super::{
    api_policy::{self, ApiClass},
    body_policy::BodyProfile,
    cache,
    early_policy::{self, PeerTransport},
    probes::ProbeRoute,
};

const LEGACY_REPORT_HOST: &str = "reports.santosa.family";

/// Transport-validated request fields needed for top-level selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IngressRequest<'a> {
    pub production: bool,
    pub transport: PeerTransport<'a>,
    pub method: &'a str,
    pub target: &'a str,
    pub authority: Option<&'a str>,
    pub hostname: Option<&'a str>,
}

/// Identifies the transport-policy branch taken before application mounts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransportPath {
    ProbeFirst,
    NativeSpecific,
    GlobalHttps,
    NotApplied,
}

/// Identifies the first terminal top-level mount without invoking it.
#[derive(Debug, Eq, PartialEq)]
pub enum IngressMount {
    Probe(ProbeRoute),
    HttpsRedirect { status: u16, location: String },
    InvalidRedirectInput,
    LegacyAdReport,
    AdReport,
    RevenueCatWebhook,
    NativeAutomatic,
    OrdinaryApi(ApiClass),
    WebStaticFallback,
}

/// Selects only an already-owned decoder boundary, never reads body bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IngressBody {
    None,
    Verified(BodyProfile),
    AdReportJson,
}

impl IngressBody {
    /// Project the selected parser's current representation-byte limit.
    pub const fn limit(self) -> Option<usize> {
        // preserve the independently owned nested report parser limit
        match self {
            Self::None => None,
            Self::Verified(profile) => Some(profile.limit()),
            Self::AdReportJson => Some(BodyProfile::AdReportJson.limit()),
        }
    }
}

/// Identifies whether the outer ordinary API error middleware is installed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApiErrorBoundary {
    None,
    Ordinary,
}

/// Complete pure selection before any authentication or handler effects.
#[derive(Debug, Eq, PartialEq)]
pub struct IngressSelection {
    pub cache: cache::CachePolicy,
    pub strict_transport_security: Option<&'static str>,
    pub transport_path: TransportPath,
    pub mount: IngressMount,
    pub body: IngressBody,
    pub api_error_boundary: ApiErrorBoundary,
}

/// Keep effectful dispatch attached to the immutable head that selected it.
pub struct BoundIngress<'a> {
    request: IngressRequest<'a>,
    selection: IngressSelection,
}

impl<'a> BoundIngress<'a> {
    /// Read the original transport, method, target and authority together.
    pub const fn request(&self) -> IngressRequest<'a> {
        self.request
    }

    /// Inspect the selected policy without changing or substituting it.
    pub const fn selection(&self) -> &IngressSelection {
        &self.selection
    }
}

/// Select once and seal the request before any route-local effects run.
pub fn dispatch_bound(request: IngressRequest<'_>) -> BoundIngress<'_> {
    BoundIngress {
        request,
        selection: dispatch(request),
    }
}

/// Execute probe, HTTPS and mounted-router precedence without I/O.
pub fn dispatch(request: IngressRequest<'_>) -> IngressSelection {
    let early = early_policy::decide(
        request.production,
        request.transport,
        request.method,
        request.target,
        request.authority,
    );
    let cache = early.cache;
    let strict_transport_security = early.strict_transport_security;
    // preserve terminal early branches before application mount selection
    match early.next {
        early_policy::Next::Probe(route) => IngressSelection {
            cache,
            strict_transport_security,
            transport_path: TransportPath::ProbeFirst,
            mount: IngressMount::Probe(route),
            body: IngressBody::None,
            api_error_boundary: ApiErrorBoundary::None,
        },
        early_policy::Next::RedirectHttps { status, location } => IngressSelection {
            cache,
            strict_transport_security,
            transport_path: TransportPath::GlobalHttps,
            mount: IngressMount::HttpsRedirect { status, location },
            body: IngressBody::None,
            api_error_boundary: ApiErrorBoundary::None,
        },
        early_policy::Next::InvalidRedirectInput => IngressSelection {
            cache,
            strict_transport_security,
            transport_path: TransportPath::GlobalHttps,
            mount: IngressMount::InvalidRedirectInput,
            body: IngressBody::None,
            api_error_boundary: ApiErrorBoundary::None,
        },
        early_policy::Next::NativeTransportPolicy => select_application(
            request,
            cache,
            strict_transport_security,
            TransportPath::NativeSpecific,
        ),
        early_policy::Next::Continue => select_application(
            request,
            cache,
            strict_transport_security,
            // production requests reached mounts only after the global HTTPS policy
            if request.production {
                TransportPath::GlobalHttps
            } else {
                TransportPath::NotApplied
            },
        ),
    }
}

/// Select the first terminal mount after all applicable early policy.
fn select_application(
    request: IngressRequest<'_>,
    cache: cache::CachePolicy,
    strict_transport_security: Option<&'static str>,
    transport_path: TransportPath,
) -> IngressSelection {
    let pathname = request
        .target
        .split_once('?')
        .map_or(request.target, |(path, _query)| path);
    let (mount, body, api_error_boundary) = select_mount(request, pathname);
    IngressSelection {
        cache,
        strict_transport_security,
        transport_path,
        mount,
        body,
        api_error_boundary,
    }
}

/// Reproduce terminal Express route and mount matching in installed order.
fn select_mount(
    request: IngressRequest<'_>,
    pathname: &str,
) -> (IngressMount, IngressBody, ApiErrorBoundary) {
    // the legacy host gate owns only its two GET-family routes
    if request
        .hostname
        .is_some_and(|hostname| hostname.eq_ignore_ascii_case(LEGACY_REPORT_HOST))
        && get_family(request.method)
        && ["/", "/legacy-ad-report-redirect.js"]
            .iter()
            .any(|route| route_path_eq(pathname, route))
    {
        return no_body(IngressMount::LegacyAdReport);
    }
    // the private report router terminates only its declared local routes
    if let Some(local) = mounted_path(pathname, "/ad-reports") {
        let read_route = ["/", "/report.css", "/report.js"]
            .iter()
            .any(|route| route_path_eq(local, route));
        let post_route = ["/report-data", "/report-export"]
            .iter()
            .any(|route| route_path_eq(local, route));
        // express supplies automatic options for every declared route
        if (get_family(request.method) && read_route)
            || (request.method == "POST" && post_route)
            || (request.method == "OPTIONS" && (read_route || post_route))
        {
            let body = if request.method == "POST" {
                IngressBody::AdReportJson
            } else {
                IngressBody::None
            };
            return (IngressMount::AdReport, body, ApiErrorBoundary::None);
        }
    }
    // only the two provider posts select raw bytes before global json
    if let Some(local) = mounted_path(pathname, "/api/supporter/revenuecat/webhook") {
        let provider_route = ["/production", "/sandbox"]
            .iter()
            .any(|route| route_path_eq(local, route));
        // automatic options terminate without selecting the raw parser
        if provider_route && matches!(request.method, "POST" | "OPTIONS") {
            let body = if request.method == "POST" {
                IngressBody::Verified(BodyProfile::RevenueCatRaw)
            } else {
                IngressBody::None
            };
            return (
                IngressMount::RevenueCatWebhook,
                body,
                ApiErrorBoundary::None,
            );
        }
    }
    // the isolated native namespace closes every method and descendant
    if let Some(local) = mounted_path(pathname, "/api/leaderboards/native") {
        let candidate =
            request.method == "POST" && local == "/candidates" && !request.target.contains('?');
        let body = if candidate {
            IngressBody::Verified(BodyProfile::NativeCandidate)
        } else {
            IngressBody::None
        };
        return (IngressMount::NativeAutomatic, body, ApiErrorBoundary::None);
    }
    // the narrow ad json parser precedes the common parser for its whole mount
    if mounted_path(pathname, "/api/ads").is_some() {
        return (
            IngressMount::OrdinaryApi(api_policy::classify_api_path(request.method, pathname)),
            IngressBody::Verified(BodyProfile::AdsJson),
            ApiErrorBoundary::Ordinary,
        );
    }
    // the notification mount bounds token and proof requests before decoding
    if mounted_path(pathname, "/api/notifications").is_some() {
        return (
            IngressMount::OrdinaryApi(api_policy::classify_api_path(request.method, pathname)),
            IngressBody::Verified(BodyProfile::NotificationsJson),
            ApiErrorBoundary::Ordinary,
        );
    }
    // every remaining api segment gets common json and the outer error boundary
    if mounted_path(pathname, "/api").is_some() {
        return (
            IngressMount::OrdinaryApi(api_policy::classify_api_path(request.method, pathname)),
            IngressBody::Verified(BodyProfile::CommonJson),
            ApiErrorBoundary::Ordinary,
        );
    }
    // optional web middleware and the static router share the final fallback chain
    (
        IngressMount::WebStaticFallback,
        IngressBody::Verified(BodyProfile::CommonJson),
        ApiErrorBoundary::None,
    )
}

/// Build a body-free terminal selection.
fn no_body(mount: IngressMount) -> (IngressMount, IngressBody, ApiErrorBoundary) {
    (mount, IngressBody::None, ApiErrorBoundary::None)
}

/// Match Express GET routes including implicit HEAD and automatic OPTIONS.
fn get_family(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "OPTIONS")
}

/// Strip one case-insensitive Express mount only at a segment boundary.
pub(super) fn mounted_path<'a>(pathname: &'a str, mount: &str) -> Option<&'a str> {
    let prefix = pathname.get(..mount.len())?;
    // reject similar names and preserve the router-local leading slash
    if !prefix.eq_ignore_ascii_case(mount) {
        return None;
    }
    let suffix = &pathname[mount.len()..];
    // express presents an exact mount as the router root
    match suffix {
        "" => Some("/"),
        value if value.starts_with('/') => Some(value),
        _ => None,
    }
}

/// Match one non-strict case-insensitive Express route pathname.
pub(super) fn route_path_eq(pathname: &str, route: &str) -> bool {
    let normalized = pathname
        .strip_suffix('/')
        .filter(|prefix| !prefix.is_empty())
        .unwrap_or(pathname);
    normalized.eq_ignore_ascii_case(route)
}
