//! Resolve the sealed ordinary API request to the canonical registered source operation.
//!
//! Selection performs no authentication, admission, or handler effects. Parameter
//! decoding remains a separate operation on the sealed resolution.

use std::{borrow::Cow, sync::OnceLock};

use crate::{
    contract::{
        PUBLIC_API_OPERATIONS, PublicApiOperation,
        generated_backend_operations::{
            BACKEND_HTTP_OPERATIONS, BACKEND_ROUTE_GUARDS, BackendHttpOperation, BackendRouteGuard,
            BackendRuntimeEnvironment,
        },
    },
    http::{
        ingress_dispatch::{BoundIngress, IngressMount},
        router_options::RouterOptionsMethods,
    },
};

use super::operation_match::{
    match_path_segment, request_path, route_path_matches, strip_optional_trailing_slash,
};

/// Runtime-owned environment, never inferred from an untrusted request value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryRuntimeEnvironment {
    Production,
    Development,
    Test,
    Other,
}

impl OrdinaryRuntimeEnvironment {
    /// Admit the exact source registration environment.
    fn admits(self, source: BackendRuntimeEnvironment) -> bool {
        matches!(
            (self, source),
            (_, BackendRuntimeEnvironment::All)
                | (Self::Production, BackendRuntimeEnvironment::Production)
                | (Self::Development, BackendRuntimeEnvironment::Development)
                | (Self::Test, BackendRuntimeEnvironment::Test)
        )
    }
}

/// One explicit canonical route declaration, not a handler authorization capability.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OrdinaryApiEndpoint {
    Public(&'static PublicApiOperation),
    Registered(&'static BackendHttpOperation),
}

impl OrdinaryApiEndpoint {
    /// Return the exact canonical operation identity used by the application owner.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Public(operation) => operation.operation_id,
            Self::Registered(operation) => operation.id,
        }
    }

    /// Return the canonical path template rather than the request's spelling.
    pub const fn template(self) -> &'static str {
        match self {
            Self::Public(operation) => operation.path,
            Self::Registered(operation) => operation.path,
        }
    }

    /// Match the installed method registration without inventing OPTIONS behavior.
    fn accepts(self, method: &str, environment: OrdinaryRuntimeEnvironment) -> bool {
        match self {
            Self::Public(operation) => {
                let declared = operation.method.as_str();
                declared == method || (declared == "GET" && method == "HEAD")
            }
            Self::Registered(operation) => {
                environment.admits(operation.environment) && operation.methods.contains(&method)
            }
        }
    }
}

/// One sealed routing outcome. Unmatched and preflight still require the source middleware.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OrdinaryApiResolutionKind {
    Endpoint(OrdinaryApiEndpoint),
    DevelopmentGuard(&'static BackendRouteGuard),
    Preflight,
    Unmatched,
    NotOrdinaryApi,
    EnvironmentMismatch,
}

/// Bind the selected declaration to the original sealed ingress without copying its head.
pub struct OrdinaryApiResolution<'head, 'request> {
    ingress: &'head BoundIngress<'request>,
    kind: OrdinaryApiResolutionKind,
}

impl<'head, 'request> OrdinaryApiResolution<'head, 'request> {
    /// Return the bound result for the next ordinary middleware stage.
    pub const fn kind(&self) -> OrdinaryApiResolutionKind {
        self.kind
    }

    /// Preserve the already-selected ingress cache, body and authorization classes.
    pub const fn ingress(&self) -> &'head BoundIngress<'request> {
        self.ingress
    }

    /// Borrow raw canonical parameter spans for the separate installed decoding boundary.
    pub fn raw_parameters(&self) -> impl Iterator<Item = RawRouteParameter<'request>> {
        let pattern = match self.kind {
            OrdinaryApiResolutionKind::Endpoint(endpoint) => endpoint.template(),
            _ => "",
        };
        let path = request_path(self.ingress.request().target)
            .map(strip_optional_trailing_slash)
            .unwrap_or("");
        pattern
            .split('/')
            .zip(path.split('/'))
            .filter_map(|(pattern, value)| {
                let (name, raw) = match_path_segment(pattern, value)?;
                // literals carry no handler parameter
                (!name.is_empty()).then_some(RawRouteParameter { name, raw })
            })
    }

    /// Decode the complete registered parameter list before any route-local effects.
    pub fn decode_parameters(
        &self,
    ) -> Result<Vec<DecodedRouteParameter<'request>>, RouteParameterDecodeError> {
        self.raw_parameters()
            .map(RawRouteParameter::decode)
            .collect()
    }
}

/// An original undecoded path value; this type deliberately grants no decoded ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RawRouteParameter<'a> {
    pub name: &'static str,
    pub raw: &'a str,
}

/// A canonical decoded component; ordinary unescaped values borrow the original head.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DecodedRouteParameter<'a> {
    pub name: &'static str,
    pub value: Cow<'a, str>,
}

/// Failed component decoding is resolved by the existing ordinary API error boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteParameterDecodeError {
    InvalidEscape,
    InvalidUtf8,
}

impl<'a> RawRouteParameter<'a> {
    /// Match the registered URI component decoding without form-query plus conversion.
    fn decode(self) -> Result<DecodedRouteParameter<'a>, RouteParameterDecodeError> {
        let bytes = self.raw.as_bytes();
        let Some(first) = bytes.iter().position(|byte| *byte == b'%') else {
            return Ok(DecodedRouteParameter {
                name: self.name,
                value: Cow::Borrowed(self.raw),
            });
        };
        let mut decoded = Vec::with_capacity(bytes.len());
        decoded.extend_from_slice(&bytes[..first]);
        let mut index = first;
        // consume each percent byte exactly once, preserving normal UTF-8 bytes
        while index < bytes.len() {
            match bytes[index] {
                b'%' => {
                    let high = bytes.get(index + 1).copied().and_then(hex_nibble);
                    let low = bytes.get(index + 2).copied().and_then(hex_nibble);
                    let (Some(high), Some(low)) = (high, low) else {
                        return Err(RouteParameterDecodeError::InvalidEscape);
                    };
                    decoded.push((high << 4) | low);
                    index += 3;
                }
                byte => {
                    decoded.push(byte);
                    index += 1;
                }
            }
        }
        let value =
            String::from_utf8(decoded).map_err(|_| RouteParameterDecodeError::InvalidUtf8)?;
        Ok(DecodedRouteParameter {
            name: self.name,
            value: Cow::Owned(value),
        })
    }
}

/// Decode one ASCII hexadecimal digit in a normal URI component.
fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

struct MountBucket {
    mount: &'static str,
    endpoints: Vec<OrdinaryApiEndpoint>,
}

static MOUNTS: OnceLock<Vec<MountBucket>> = OnceLock::new();

/// Build the canonical route index once; ordinary requests allocate no route lookup data.
fn mounted_endpoints() -> &'static [MountBucket] {
    MOUNTS.get_or_init(|| {
        let mut buckets = Vec::<MountBucket>::new();
        let public = PUBLIC_API_OPERATIONS
            .iter()
            .map(OrdinaryApiEndpoint::Public);
        let registered = BACKEND_HTTP_OPERATIONS
            .iter()
            .filter(|operation| {
                // isolated native/webhook and ordinary wildcard boundaries are owned elsewhere
                operation.surface.starts_with("api-")
                    && operation.surface != "api-boundary"
                    && operation.path.starts_with("/api/")
            })
            .map(OrdinaryApiEndpoint::Registered);
        // preserve canonical family ordering within every bucket
        for endpoint in public.chain(registered) {
            let mount = mount_prefix(endpoint.template()).expect("canonical API mount");
            // reuse the existing startup bucket instead of allocating per request
            if let Some(bucket) = buckets
                .iter_mut()
                .find(|bucket| bucket.mount.eq_ignore_ascii_case(mount))
            {
                bucket.endpoints.push(endpoint);
            } else {
                buckets.push(MountBucket {
                    mount,
                    endpoints: vec![endpoint],
                });
            }
        }
        buckets
    })
}

/// Distinguish a child-router miss from an invalid matched parameter or new method set.
pub(super) enum OrdinaryChildOptionsMatch {
    Matched(RouterOptionsMethods),
    Unmatched,
    InvalidParameter,
    Held,
}

/// Resolve only the automatic registrations inside a proven simple child mount.
pub(super) fn match_ordinary_child_options(
    mount: &str,
    local: &str,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryChildOptionsMatch {
    match_ordinary_child_options_filtered(mount, local, environment, |_| true)
}

/// Separate registrations belonging to a child router from routes on its parent.
pub(super) fn match_ordinary_child_options_filtered(
    mount: &str,
    local: &str,
    environment: OrdinaryRuntimeEnvironment,
    accepts_endpoint: impl Fn(OrdinaryApiEndpoint) -> bool,
) -> OrdinaryChildOptionsMatch {
    inspect_ordinary_child_options(mount, local, environment, accepts_endpoint, true)
}

/// Locate the owning router without decoding captures before its limiter admits them.
pub(super) fn probe_ordinary_child_options_filtered(
    mount: &str,
    local: &str,
    environment: OrdinaryRuntimeEnvironment,
    accepts_endpoint: impl Fn(OrdinaryApiEndpoint) -> bool,
) -> OrdinaryChildOptionsMatch {
    inspect_ordinary_child_options(mount, local, environment, accepts_endpoint, false)
}

/// Collect registered methods with capture decoding only at the admitted stage.
fn inspect_ordinary_child_options(
    mount: &str,
    local: &str,
    environment: OrdinaryRuntimeEnvironment,
    accepts_endpoint: impl Fn(OrdinaryApiEndpoint) -> bool,
    decode_parameters: bool,
) -> OrdinaryChildOptionsMatch {
    use OrdinaryChildOptionsMatch as Match;
    use RouterOptionsMethods as Methods;
    const METHODS: [&str; 5] = ["DELETE", "GET", "HEAD", "POST", "PUT"];
    // a missing inventory bucket is not a proved source router miss
    let Some(bucket) = mounted_endpoints()
        .iter()
        .find(|bucket| bucket.mount == mount)
    else {
        return Match::Held;
    };
    let mut accepted = [false; 5];
    // match local paths so a duplicate trailing slash at the child root is preserved
    for endpoint in &bucket.endpoints {
        // a parent registration is not part of the child router's automatic allow
        if !accepts_endpoint(*endpoint) {
            continue;
        }
        let template = endpoint
            .template()
            .strip_prefix(mount)
            .expect("mounted template");
        // a registration at the mount root spells its local route as slash
        let template = if template.is_empty() { "/" } else { template };
        // a nonmatching registration cannot contribute a method
        if !route_path_matches(template, local) {
            continue;
        }
        // refuse new explicit methods instead of fabricating an automatic allow list
        let supported = match endpoint {
            OrdinaryApiEndpoint::Registered(operation) => {
                // registrations inactive in this runtime do not participate in matching
                if !environment.admits(operation.environment) {
                    continue;
                }
                operation
                    .methods
                    .iter()
                    .all(|method| METHODS.contains(method))
            }
            OrdinaryApiEndpoint::Public(operation) => METHODS.contains(&operation.method.as_str()),
        };
        // preserve the downstream owner when the exact response shape is unknown
        if !supported {
            return Match::Held;
        }
        // express decodes registered parameters while matching after applicable middleware
        if decode_parameters {
            for (pattern, value) in template
                .split('/')
                .zip(strip_optional_trailing_slash(local).split('/'))
            {
                let (name, raw) =
                    match_path_segment(pattern, value).expect("matched child segment");
                // a malformed matched parameter reaches the shared API error handler
                if !name.is_empty() && (RawRouteParameter { name, raw }).decode().is_err() {
                    return Match::InvalidParameter;
                }
            }
        }
        // nested route-local post and get handlers never execute during this collection
        for (found, method) in accepted.iter_mut().zip(METHODS) {
            *found |= endpoint.accepts(method, environment);
        }
    }
    match accepted {
        [true, false, false, false, false] => Match::Matched(Methods::Delete),
        [true, true, true, false, false] => Match::Matched(Methods::DeleteGetHead),
        [true, true, true, true, false] => Match::Matched(Methods::DeleteGetHeadPost),
        [true, true, true, false, true] => Match::Matched(Methods::DeleteGetHeadPut),
        [true, false, false, false, true] => Match::Matched(Methods::DeletePut),
        [false, true, true, false, false] => Match::Matched(Methods::GetHead),
        [false, true, true, true, false] => Match::Matched(Methods::GetHeadPost),
        [false, true, true, false, true] => Match::Matched(Methods::GetHeadPut),
        [false, false, false, true, false] => Match::Matched(Methods::Post),
        [false, false, false, false, true] => Match::Matched(Methods::Put),
        [false, false, false, false, false] => Match::Unmatched,
        _ => Match::Held,
    }
}

/// Borrow the route family's mount; admin and development APIs have child routers.
fn mount_prefix(path: &str) -> Option<&str> {
    let mut parts = path.strip_prefix('/')?.split('/');
    let api = parts.next()?;
    let group = parts.next()?;
    // the ordinary index contains only concrete API mounts
    if !api.eq_ignore_ascii_case("api") || group.is_empty() {
        return None;
    }
    let mut end = 1 + api.len() + 1 + group.len();
    // debug alert is on the debug router itself while camera routes have a child
    if let Some(child) = parts.next()
        && !child.is_empty()
        && (group.eq_ignore_ascii_case("admin")
            || (group.eq_ignore_ascii_case("debug")
                && child.eq_ignore_ascii_case("camera-detection")))
    {
        end += 1 + child.len();
    }
    path.get(..end)
}

/// Determine whether a normal origin path belongs to any retained top-level child router.
/// The canonical operation inventory is checked against the installed mount roots in tests.
pub(crate) fn ordinary_top_level_has_child(
    path: &str,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<bool> {
    let mut parts = path.strip_prefix('/')?.split('/');
    // only the conventional ordinary mount is covered by this terminal proof
    if !parts.next()?.eq_ignore_ascii_case("api") {
        return None;
    }
    let Some(group) = parts.next() else {
        return Some(false);
    };
    // retain unusual empty or nonconventional group syntax with the transport/router owner
    if group.is_empty() {
        return parts.next().is_none().then_some(false);
    }
    // this top-level router is never mounted in test, production or other modes
    if group.eq_ignore_ascii_case("debug") && environment != OrdinaryRuntimeEnvironment::Development
    {
        return Some(false);
    }
    if !group
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return None;
    }
    Some(mounted_endpoints().iter().any(|bucket| {
        bucket
            .mount
            .split('/')
            .nth(2)
            .is_some_and(|child| child.eq_ignore_ascii_case(group))
    }))
}

/// Match one explicit mounted guard prefix at its normal segment boundary.
fn at_or_below(path: &str, prefix: &str) -> bool {
    path.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
        && path
            .get(prefix.len()..)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
}

/// Resolve the ordinary request without bypassing or executing any earlier middleware.
pub fn resolve_ordinary_api<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryApiResolution<'head, 'request> {
    let request = ingress.request();
    let kind = if !matches!(ingress.selection().mount, IngressMount::OrdinaryApi(_)) {
        OrdinaryApiResolutionKind::NotOrdinaryApi
    } else if request.production != (environment == OrdinaryRuntimeEnvironment::Production) {
        OrdinaryApiResolutionKind::EnvironmentMismatch
    } else {
        resolve_path(request_path(request.target), request.method, environment)
    };
    OrdinaryApiResolution { ingress, kind }
}

/// Identify the installed development guard without touching its child's parameters.
fn development_guard(
    path: &str,
    method: &str,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<&'static BackendRouteGuard> {
    BACKEND_ROUTE_GUARDS.iter().find(|guard| {
        environment.admits(guard.environment)
            && at_or_below(path, guard.path_prefix)
            && !guard.admitted_methods.contains(&method)
    })
}

/// Apply mount-level guards before automatic options or matching a handler.
fn resolve_path(
    path: Option<&str>,
    method: &str,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryApiResolutionKind {
    // preflight adoption remains downstream of the outer cors and origin owners
    if let Some(guard) = path.and_then(|path| development_guard(path, method, environment)) {
        return OrdinaryApiResolutionKind::DevelopmentGuard(guard);
    }
    // a matching mount can emit automatic methods without selecting a handler
    if method == "OPTIONS" {
        return OrdinaryApiResolutionKind::Preflight;
    }
    // unconventional targets have no canonical method declaration
    let Some(path) = path else {
        return OrdinaryApiResolutionKind::Unmatched;
    };
    let Some(mount) = mount_prefix(path) else {
        return OrdinaryApiResolutionKind::Unmatched;
    };
    let endpoint = mounted_endpoints()
        .iter()
        .find(|bucket| bucket.mount.eq_ignore_ascii_case(mount))
        .and_then(|bucket| {
            bucket.endpoints.iter().copied().find(|endpoint| {
                endpoint.accepts(method, environment)
                    && route_path_matches(endpoint.template(), path)
            })
        });
    endpoint.map_or(
        OrdinaryApiResolutionKind::Unmatched,
        OrdinaryApiResolutionKind::Endpoint,
    )
}

#[cfg(test)]
#[path = "ordinary_api_dispatch_tests.rs"]
mod tests;
