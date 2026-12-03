//! Public SSR route matching and pure canonical classification.

use super::document_cache::HostProfile;
use super::query_policy::{NormalizedPublicQuery, PublicQueryName, normalize_public_query};
use super::snapshot_identity::{RouteKind, RouteMatchIdentity, RouteParams, RouteParamsJson};

// retain the existing runtime names without maintaining a second source domain
pub use crate::contract::generated_ssr_routing::{
    PublicSsrIndexabilityPolicy as IndexabilityPolicy, PublicSsrRouteParams as OwnedRouteParams,
    PublicSsrSourceKey, PublicSsrView as RouteView,
};

/// Source-generated metadata used only when snapshot creation is data-independent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FixedMetadata {
    pub canonical_path: &'static str,
    pub description: &'static str,
    pub indexable: bool,
    pub title: &'static str,
}

/// Generated projection of one canonical TypeScript route definition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteDefinition {
    pub allowed_query: &'static [PublicQueryName],
    pub ferry_metadata: Option<FixedMetadata>,
    pub id: &'static str,
    pub indexability_policy: IndexabilityPolicy,
    pub kind: RouteKind,
    pub path: &'static str,
    pub redirect_to: Option<&'static str>,
    pub required_sources: &'static [PublicSsrSourceKey],
    pub status_metadata: Option<FixedMetadata>,
    pub view: Option<RouteView>,
}

/// Generated output of the canonical static terminal resolver for one input key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalAlias {
    pub input: &'static str,
    pub slug: &'static str,
    pub mate_slugs: &'static [&'static str],
}

include!("route_projection.rs");

/// URL fields already normalized by the platform's WHATWG URL parser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParsedPublicUrl<'a> {
    pub hostname: &'a str,
    pub pathname: &'a str,
    pub raw_search: &'a str,
}

impl OwnedRouteParams {
    /// Borrows the exact four fields compared by the loader identity adapter.
    fn as_identity(&self) -> RouteParams<'_> {
        RouteParams {
            terminal_slug: self.terminal_slug.as_deref(),
            mate_slug: self.mate_slug.as_deref(),
            terminal_id: self.terminal_id.as_deref(),
            vessel_id: self.vessel_id.as_deref(),
        }
    }

    /// Returns whether this match carries a terminal-shaped route parameter.
    fn has_terminal_slug(&self) -> bool {
        self.terminal_slug.is_some()
    }
}

/// Complete canonical match produced before service-backed resolution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicRouteMatch {
    pub canonical_path: String,
    pub route_path: String,
    pub params: OwnedRouteParams,
    pub params_json: String,
    pub query: NormalizedPublicQuery,
    pub route: &'static RouteDefinition,
}

impl PublicRouteMatch {
    /// Borrows this match in the exact structural identity representation.
    pub fn identity(&self) -> RouteMatchIdentity<'_> {
        RouteMatchIdentity {
            canonical_path: &self.canonical_path,
            route_path: &self.route_path,
            route_id: self.route.id,
            route_kind: self.route.kind,
            route_pattern: self.route.path,
            query_key: self.query.query_key(),
            params: self.params.as_identity(),
            params_json: RouteParamsJson(&self.params_json),
        }
    }
}

/// Pure canonical outcomes available without terminal service state.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CanonicalResolution {
    Eligible(PublicRouteMatch),
    Private(PublicRouteMatch),
    Redirect {
        matched: PublicRouteMatch,
        redirect_to: String,
    },
    Unknown,
}

/// Canonical static catalog resolver projected from the TypeScript owner.
#[derive(Clone, Copy, Debug, Default)]
pub struct StaticTerminalResolver;

impl StaticTerminalResolver {
    /// Resolves one normalized id, slug, or legacy alias through generated source data.
    fn resolve(self, input: &str) -> Option<&'static TerminalAlias> {
        TERMINAL_ALIASES
            .binary_search_by(|candidate| candidate.input.cmp(input))
            .ok()
            .map(|index| &TERMINAL_ALIASES[index])
    }
}

#[derive(Clone, Debug)]
struct Candidate {
    route: &'static RouteDefinition,
    params: OwnedRouteParams,
}

/// Maps an already parsed hostname to the two supported public host profiles.
pub fn get_public_ssr_host_profile(hostname: Option<&str>) -> Option<HostProfile> {
    let lowercase = hostname?.trim().to_ascii_lowercase();
    let without_port = lowercase.split(':').next()?;
    let normalized = without_port.strip_suffix('.').unwrap_or(without_port);
    match normalized {
        "localhost" | "dev.ferry.fyi" | "ferry.fyi" => Some(HostProfile::FerryFyi),
        "howmanyboats.today" => Some(HostProfile::HowManyBoatsToday),
        _ => None,
    }
}

/// Matches one URL-parser projection against the generated canonical route manifest.
pub fn match_public_ssr_route(
    input: ParsedPublicUrl<'_>,
    resolver: Option<StaticTerminalResolver>,
) -> Option<PublicRouteMatch> {
    let status_root = get_public_ssr_host_profile(Some(input.hostname))
        == Some(HostProfile::HowManyBoatsToday)
        && input.pathname == "/";
    let pathname = if status_root {
        "/today"
    } else {
        input.pathname
    };
    let mut candidates: Vec<_> = ROUTES
        .iter()
        .filter_map(|route| {
            match_pattern(route, pathname).map(|params| Candidate { route, params })
        })
        .collect();
    // stable sorting preserves manifest order for equal static weights
    candidates.sort_by(|left, right| {
        static_weight(right.route.path).cmp(&static_weight(left.route.path))
    });
    let concrete = candidates
        .iter()
        .find(|candidate| candidate.route.kind != RouteKind::NotFound);
    // without a terminal resolver, a terminal-shaped concrete match is indeterminate
    if resolver.is_none() && concrete.is_some_and(|candidate| candidate.params.has_terminal_slug())
    {
        return None;
    }
    let mut selected = None;
    // select the first manifest candidate whose terminal identities resolve coherently
    for mut candidate in candidates {
        let Some(terminal_input) = candidate.params.terminal_slug.as_deref() else {
            selected = Some(candidate);
            break;
        };
        let Some(resolver) = resolver else {
            continue;
        };
        let Some(terminal) = resolver.resolve(terminal_input) else {
            continue;
        };
        candidate.params.terminal_slug = Some(terminal.slug.to_owned());
        // a terminal-only route is coherent after its first slug resolves
        let Some(mate_input) = candidate.params.mate_slug.as_deref() else {
            selected = Some(candidate);
            break;
        };
        let Some(mate) = resolver.resolve(mate_input) else {
            continue;
        };
        // reject a valid terminal slug that is not a mate of the selected terminal
        if !terminal.mate_slugs.contains(&mate.slug) {
            continue;
        }
        candidate.params.mate_slug = Some(mate.slug.to_owned());
        selected = Some(candidate);
        break;
    }
    let candidate = selected?;
    // request-neutral not-found matches discard the requested path and query
    if candidate.route.kind == RouteKind::NotFound {
        return Some(PublicRouteMatch {
            canonical_path: "/404".to_owned(),
            route_path: "/404".to_owned(),
            params: OwnedRouteParams::default(),
            params_json: "{}".to_owned(),
            query: normalize_public_query(&[], ""),
            route: candidate.route,
        });
    }
    let route_path = resolved_route_path(candidate.route.path, &candidate.params)?;
    let canonical_path = if status_root {
        "/".to_owned()
    } else {
        route_path.clone()
    };
    let params_json = route_params_json(candidate.route.path, &candidate.params)?;
    Some(PublicRouteMatch {
        canonical_path,
        route_path,
        params: candidate.params,
        params_json,
        query: normalize_public_query(candidate.route.allowed_query, input.raw_search),
        route: candidate.route,
    })
}

/// Runs the canonical resolver's complete `pureOnly` classification path.
pub fn classify_public_route_pure(
    input: ParsedPublicUrl<'_>,
    resolver: Option<StaticTerminalResolver>,
) -> CanonicalResolution {
    let Some(matched) = match_public_ssr_route(input, resolver) else {
        return CanonicalResolution::Unknown;
    };
    // private routes never pass through canonical redirect handling
    if matched.route.kind == RouteKind::Private {
        return CanonicalResolution::Private(matched);
    }
    // unknown public paths become eligible request-neutral 404 documents
    if matched.route.kind == RouteKind::NotFound {
        return CanonicalResolution::Eligible(matched);
    }
    let query_key = matched.query.query_key().0.to_owned();
    let redirect = |pathname: String, matched: PublicRouteMatch| {
        let redirect_to = append_query(pathname, &query_key);
        CanonicalResolution::Redirect {
            matched,
            redirect_to,
        }
    };
    // the status host exposes only its root and redirects every other public route
    if get_public_ssr_host_profile(Some(input.hostname)) == Some(HostProfile::HowManyBoatsToday)
        && input.pathname != "/"
    {
        let target = if matched.route.id == "today" {
            "/".to_owned()
        } else {
            format!("https://ferry.fyi{}", matched.canonical_path)
        };
        return redirect(target, matched);
    }
    // manifest redirects remain distinct from unknown routes
    if matched.route.kind == RouteKind::Redirect {
        let Some(target) = matched.route.redirect_to else {
            return CanonicalResolution::Unknown;
        };
        return redirect(target.to_owned(), matched);
    }
    // aliases and normalized terminal identifiers redirect to the public path
    if input.pathname != matched.canonical_path {
        return redirect(matched.canonical_path.clone(), matched);
    }
    // static and non-terminal dynamic routes are fully classified without services
    if matched.route.kind != RouteKind::Dynamic || matched.params.terminal_slug.is_none() {
        return CanonicalResolution::Eligible(matched);
    }
    // terminal-owned details elide any explicit mate segment before pure-only return
    if matched.route.view == Some(RouteView::Terminal) && matched.params.mate_slug.is_some() {
        let terminal = matched
            .params
            .terminal_slug
            .as_deref()
            .expect("terminal route checked above");
        return redirect(format!("/{terminal}/terminal"), matched);
    }
    CanonicalResolution::Eligible(matched)
}

/// Matches one manifest path pattern without resolving terminal aliases.
fn match_pattern(route: &RouteDefinition, pathname: &str) -> Option<OwnedRouteParams> {
    // non-wildcard public paths reject a trailing slash outside the root
    if route.path != "*" && pathname != "/" && pathname.ends_with('/') {
        return None;
    }
    let wanted: Vec<_> = route
        .path
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let actual: Vec<_> = pathname
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    // the manifest root matches only an empty normalized path
    if route.path == "/" {
        return actual.is_empty().then(OwnedRouteParams::default);
    }
    // wildcard policies compare only their fixed prefix
    if wanted.last() == Some(&"*") {
        let prefix = &wanted[..wanted.len() - 1];
        if actual.len() < prefix.len() {
            return None;
        }
        return prefix
            .iter()
            .zip(&actual)
            .all(|(expected, observed)| expected == observed)
            .then(OwnedRouteParams::default);
    }
    // concrete routes require exactly one actual segment per pattern segment
    if wanted.len() != actual.len() {
        return None;
    }
    let mut params = OwnedRouteParams::default();
    // compare static segments and decode each named parameter in pattern order
    for (pattern, value) in wanted.into_iter().zip(actual) {
        // named parameters accept only canonical decodeSegment inputs
        if let Some(name) = pattern.strip_prefix(':') {
            let decoded = decode_segment(value)?;
            set_param(&mut params, name, decoded)?;
        } else if pattern != value {
            return None;
        }
    }
    Some(params)
}

/// Implements decodeURIComponent equality plus the ASCII public-segment allowlist.
fn decode_segment(value: &str) -> Option<String> {
    // any percent triplet either changes the decoded text or is malformed
    if value.contains('%')
        || value.is_empty()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

/// Assigns one generated manifest parameter into the fixed public field set.
fn set_param(params: &mut OwnedRouteParams, name: &str, value: String) -> Option<()> {
    match name {
        "terminalSlug" => params.terminal_slug = Some(value),
        "mateSlug" => params.mate_slug = Some(value),
        "terminalId" => params.terminal_id = Some(value),
        "vesselId" => params.vessel_id = Some(value),
        _ => return None,
    }
    Some(())
}

/// Counts static path segments using the canonical route candidate weight.
fn static_weight(path: &str) -> usize {
    path.split('/')
        .filter(|part| !part.is_empty())
        .filter(|part| !part.starts_with(':') && *part != "*")
        .count()
}

/// Rebuilds the loader-facing route path from canonical resolved parameters.
fn resolved_route_path(path: &str, params: &OwnedRouteParams) -> Option<String> {
    let segments: Vec<_> = path.split('/').filter(|part| !part.is_empty()).collect();
    // the sole root route has no path segments
    if segments.is_empty() {
        return Some("/".to_owned());
    }
    let mut result = String::new();
    // append one resolved static or parameter segment in manifest order
    for segment in segments {
        result.push('/');
        // substitute only known canonical parameter names
        if let Some(name) = segment.strip_prefix(':') {
            result.push_str(param_value(params, name)?);
        } else {
            result.push_str(segment);
        }
    }
    Some(result)
}

/// Serializes route params in the same insertion order as matchPattern.
fn route_params_json(path: &str, params: &OwnedRouteParams) -> Option<String> {
    let mut result = String::from("{");
    let mut wrote = false;
    // emit only parameter segments in their manifest pattern order
    for segment in path.split('/').filter(|part| !part.is_empty()) {
        let Some(name) = segment.strip_prefix(':') else {
            continue;
        };
        let value = param_value(params, name)?;
        // separate every property after the first with one comma
        if wrote {
            result.push(',');
        }
        result.push('"');
        result.push_str(name);
        result.push_str("\":\"");
        result.push_str(value);
        result.push('"');
        wrote = true;
    }
    result.push('}');
    Some(result)
}

/// Borrows one fixed route-param value by its manifest property name.
fn param_value<'a>(params: &'a OwnedRouteParams, name: &str) -> Option<&'a str> {
    match name {
        "terminalSlug" => params.terminal_slug.as_deref(),
        "mateSlug" => params.mate_slug.as_deref(),
        "terminalId" => params.terminal_id.as_deref(),
        "vesselId" => params.vessel_id.as_deref(),
        _ => None,
    }
}

/// Appends one canonical query key to a redirect target when nonempty.
fn append_query(mut pathname: String, query_key: &str) -> String {
    // preserve query-free redirects without a trailing question mark
    if !query_key.is_empty() {
        pathname.push('?');
        pathname.push_str(query_key);
    }
    pathname
}
