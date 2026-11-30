//! allocation-free canonical HTTP route lookup shared by the source graphs

use crate::contract::{
    HEALTH_OPERATIONS, HealthOperation, HttpMethod, PUBLIC_API_OPERATIONS, PublicApiOperation,
};

/// one canonical route match
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MatchedOperation {
    Health(&'static HealthOperation),
    Public(&'static PublicApiOperation),
}

/// match a canonical health operation
pub fn match_health_operation(method: &str, target: &str) -> Option<&'static HealthOperation> {
    let method = HttpMethod::parse(method)?;
    let path = request_path(target)?;
    // preserve generated health inventory order
    HEALTH_OPERATIONS.iter().find(|operation| {
        literal_route_path_matches(operation.path, path) && operation.methods.contains(&method)
    })
}

/// match a canonical public operation
pub fn match_public_operation(method: &str, target: &str) -> Option<&'static PublicApiOperation> {
    let method = HttpMethod::parse(method)?;
    let path = request_path(target)?;
    // preserve canonical public route order
    PUBLIC_API_OPERATIONS.iter().find(|operation| {
        public_method_matches(operation.method, method) && route_path_matches(operation.path, path)
    })
}

/// match health before the disjoint public api surface
pub fn match_operation(method: &str, target: &str) -> Option<MatchedOperation> {
    // preserve the explicit health boundary
    if let Some(operation) = match_health_operation(method, target) {
        return Some(MatchedOperation::Health(operation));
    }
    match_public_operation(method, target).map(MatchedOperation::Public)
}

/// isolate the path from an origin-form request target
pub(crate) fn request_path(target: &str) -> Option<&str> {
    let path = target.split_once('?').map_or(target, |(path, _query)| path);
    // reject non-origin and empty targets
    if !path.starts_with('/') || path.is_empty() {
        return None;
    }
    Some(path)
}

/// compare a literal route with current express routing aliases
fn literal_route_path_matches(pattern: &str, path: &str) -> bool {
    let candidate = strip_optional_trailing_slash(path);
    pattern.eq_ignore_ascii_case(candidate)
}

/// apply current express implicit head behavior to canonical get routes
fn public_method_matches(declared: HttpMethod, requested: HttpMethod) -> bool {
    declared == requested || matches!((declared, requested), (HttpMethod::Get, HttpMethod::Head))
}

/// remove the one optional trailing slash accepted by current routing
pub(crate) fn strip_optional_trailing_slash(path: &str) -> &str {
    // preserve the root route
    if path.len() <= 1 {
        return path;
    }
    path.strip_suffix('/').unwrap_or(path)
}

/// compare a canonical template with one request path
pub(crate) fn route_path_matches(pattern: &str, path: &str) -> bool {
    let path = strip_optional_trailing_slash(path);
    let mut pattern_segments = pattern.split('/');
    let mut path_segments = path.split('/');
    // compare every segment without allocation
    loop {
        match (pattern_segments.next(), path_segments.next()) {
            (None, None) => return true,
            (Some(pattern_segment), Some(path_segment)) => {
                // compare each segment, including a canonical parameter with a literal suffix
                if match_path_segment(pattern_segment, path_segment).is_none() {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// Match the exact generated ordinary segment templates without copying parameter bytes.
/// A literal has an empty parameter name; a parameter returns its untouched value span.
pub(crate) fn match_path_segment<'pattern, 'value>(
    pattern: &'pattern str,
    value: &'value str,
) -> Option<(&'pattern str, &'value str)> {
    let Some((prefix, rest)) = pattern.split_once('{') else {
        return pattern.eq_ignore_ascii_case(value).then_some(("", value));
    };
    let (name, suffix) = rest.split_once('}')?;
    // only ordinary single-segment parameters belong to this matcher
    if name.is_empty() || name.starts_with('*') || suffix.contains('{') {
        return None;
    }
    let end = value.len().checked_sub(suffix.len())?;
    // compare fixed route spelling without altering the bound identifier
    if !value.get(..prefix.len())?.eq_ignore_ascii_case(prefix)
        || !value.get(end..)?.eq_ignore_ascii_case(suffix)
    {
        return None;
    }
    let raw = value.get(prefix.len()..end)?;
    (!raw.is_empty()).then_some((name, raw))
}
