//! Structural SSR loader and snapshot identity checks before rendering.

use super::document_cache::HostProfile;

// reuse the TypeScript-derived route kind in the identity path
pub use crate::contract::generated_ssr_routing::PublicSsrRouteKind as RouteKind;

/// Canonical query key already produced by `publicQueryCacheKey`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NormalizedQueryKey<'a>(pub &'a str);

/// JSON text already produced by `JSON.stringify` for route params.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteParamsJson<'a>(pub &'a str);

/// The four route-param fields compared by `sameRouteMatch`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RouteParams<'a> {
    pub terminal_slug: Option<&'a str>,
    pub mate_slug: Option<&'a str>,
    pub terminal_id: Option<&'a str>,
    pub vessel_id: Option<&'a str>,
}

/// Exact route-match fields retained across the loader call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteMatchIdentity<'a> {
    pub canonical_path: &'a str,
    pub route_path: &'a str,
    pub route_id: &'a str,
    pub route_kind: RouteKind,
    pub route_pattern: &'a str,
    pub query_key: NormalizedQueryKey<'a>,
    pub params: RouteParams<'a>,
    pub params_json: RouteParamsJson<'a>,
}

/// Schema-validated snapshot fields used only by the normal identity adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SnapshotIdentity<'a> {
    pub canonical_host: HostProfile,
    pub host_profile: HostProfile,
    pub canonical_path: &'a str,
    pub route_id: &'a str,
    pub query_key: NormalizedQueryKey<'a>,
    pub route_params_json: RouteParamsJson<'a>,
}

/// Schema-validated fields used by the request-neutral `/404` adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotFoundSnapshotIdentity<'a> {
    pub canonical_host: HostProfile,
    pub host_profile: HostProfile,
    pub canonical_path: &'a str,
    pub route_id: &'a str,
    pub query_key: NormalizedQueryKey<'a>,
    pub route_param_key_count: usize,
}

/// Safe structural failure classes used before the renderer receives a snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotIdentityError {
    AdServingBinding,
    LoaderRoute,
    SnapshotIdentity,
    NotFoundSnapshotIdentity,
}

/// Compares only the fields used by the TypeScript `sameRouteMatch` adapter.
pub fn validate_loader_route_identity(
    expected: &RouteMatchIdentity<'_>,
    actual: &RouteMatchIdentity<'_>,
) -> Result<(), SnapshotIdentityError> {
    // reject any route adapter field that changed while the loader ran
    if expected.canonical_path != actual.canonical_path
        || expected.route_path != actual.route_path
        || expected.route_id != actual.route_id
        || expected.route_kind != actual.route_kind
        || expected.route_pattern != actual.route_pattern
        || expected.query_key != actual.query_key
        || expected.params != actual.params
    {
        return Err(SnapshotIdentityError::LoaderRoute);
    }
    Ok(())
}

/// Resolves the sole status-host canonical-path alias used by snapshot validation.
pub fn expected_snapshot_canonical_path<'a>(
    host: HostProfile,
    route: &RouteMatchIdentity<'a>,
) -> &'a str {
    // howmanyboats.today exposes the Today route at its public root
    if host == HostProfile::HowManyBoatsToday && route.route_id == "today" {
        return "/";
    }
    route.canonical_path
}

/// Validates normal snapshot identity after whole-schema validation succeeds.
pub fn validate_snapshot_identity(
    host: HostProfile,
    expected: &RouteMatchIdentity<'_>,
    snapshot: &SnapshotIdentity<'_>,
) -> Result<(), SnapshotIdentityError> {
    // compare the exact six adapter projections before rendering
    if snapshot.canonical_host != host
        || snapshot.host_profile != host
        || snapshot.canonical_path != expected_snapshot_canonical_path(host, expected)
        || snapshot.route_id != expected.route_id
        || snapshot.query_key != expected.query_key
        || snapshot.route_params_json != expected.params_json
    {
        return Err(SnapshotIdentityError::SnapshotIdentity);
    }
    Ok(())
}

/// Validates the separate request-neutral `/404` snapshot identity.
pub fn validate_not_found_snapshot_identity(
    host: HostProfile,
    snapshot: &NotFoundSnapshotIdentity<'_>,
) -> Result<(), SnapshotIdentityError> {
    // the 404 branch requires an empty normalized query and no route-param keys
    if snapshot.canonical_host != host
        || snapshot.host_profile != host
        || snapshot.canonical_path != "/404"
        || snapshot.route_id != "unknown-public-path"
        || snapshot.query_key != NormalizedQueryKey("")
        || snapshot.route_param_key_count != 0
    {
        return Err(SnapshotIdentityError::NotFoundSnapshotIdentity);
    }
    Ok(())
}
