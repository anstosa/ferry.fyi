//! Admit typed SSR document work before a cache fill or renderer request.

use super::{
    canonical_resolver::{
        CanonicalAdPlacementBinding, CanonicalResolverOptions, CanonicalTerminalStore,
        StatefulCanonicalResolution, resolve_public_ssr_canonical,
    },
    document_cache::HostProfile,
    route_match::{ParsedPublicUrl, PublicRouteMatch, get_public_ssr_host_profile},
    snapshot_identity::RouteKind,
};

/// The request-neutral 404 load never uses the attempted path or its query.
#[derive(Debug, Eq, PartialEq)]
pub struct NotFoundDocumentPlan {
    pub host: HostProfile,
    pub matched: PublicRouteMatch,
}

impl NotFoundDocumentPlan {
    pub const LOAD_PATH: &str = "/404";
}

/// The only branch that admits an ordinary public document cache load.
#[derive(Debug, Eq, PartialEq)]
pub struct PublicDocumentPlan {
    pub ad_placement_binding: Option<CanonicalAdPlacementBinding>,
    pub host: HostProfile,
    pub matched: PublicRouteMatch,
}

/// Separate terminal outcomes from the two ways a renderer can be reached.
#[derive(Debug, Eq, PartialEq)]
pub enum BrowserDocumentAdmission {
    Unknown,
    LoaderUnavailable,
    Callback(PublicRouteMatch),
    Private(PublicRouteMatch),
    Redirect {
        matched: PublicRouteMatch,
        target: String,
    },
    NotFound(NotFoundDocumentPlan),
    Disabled(PublicRouteMatch),
    Public(PublicDocumentPlan),
}

/// Check the allowlisted host before calling the stateful canonical resolver.
pub async fn admit_browser_document<S: CanonicalTerminalStore>(
    input: ParsedPublicUrl<'_>,
    enabled: bool,
    terminals: &mut S,
) -> BrowserDocumentAdmission {
    let Some(host) = get_public_ssr_host_profile(Some(input.hostname)) else {
        return BrowserDocumentAdmission::Unknown;
    };
    let resolved = resolve_public_ssr_canonical(
        input,
        CanonicalResolverOptions {
            pure_only: !enabled,
        },
        terminals,
    )
    .await;
    match resolved {
        Ok(resolved) => admit_resolved_document(host, enabled, resolved),
        // private store failures never supply an HTTP response body
        Err(_) => BrowserDocumentAdmission::LoaderUnavailable,
    }
}

/// Honor the runtime's callback/private/redirect/404/disabled/public priority.
fn admit_resolved_document(
    host: HostProfile,
    enabled: bool,
    resolved: StatefulCanonicalResolution,
) -> BrowserDocumentAdmission {
    let (matched, ad_placement_binding, private, redirect) = match resolved {
        StatefulCanonicalResolution::Unknown => return BrowserDocumentAdmission::Unknown,
        StatefulCanonicalResolution::Eligible {
            matched,
            ad_placement_binding,
        } => (matched, ad_placement_binding, false, None),
        StatefulCanonicalResolution::Private(matched) => (matched, None, true, None),
        StatefulCanonicalResolution::Redirect {
            matched,
            redirect_to,
        } => (matched, None, false, Some(redirect_to)),
    };
    // callback must survive even when the resolver classifies the route as private
    if matched.route.id == "callback" {
        return BrowserDocumentAdmission::Callback(matched);
    }
    if private || matched.route.kind == RouteKind::Private {
        return BrowserDocumentAdmission::Private(matched);
    }
    if let Some(target) = redirect {
        return BrowserDocumentAdmission::Redirect { matched, target };
    }
    // not-found documents render dedicated neutral content even in disabled mode
    if matched.route.kind == RouteKind::NotFound {
        return BrowserDocumentAdmission::NotFound(NotFoundDocumentPlan { host, matched });
    }
    if !enabled {
        return BrowserDocumentAdmission::Disabled(matched);
    }
    // an inconsistent resolver kind must not trigger arbitrary renderer work
    if !matches!(matched.route.kind, RouteKind::Static | RouteKind::Dynamic) {
        return BrowserDocumentAdmission::LoaderUnavailable;
    }
    BrowserDocumentAdmission::Public(PublicDocumentPlan {
        ad_placement_binding,
        host,
        matched,
    })
}
