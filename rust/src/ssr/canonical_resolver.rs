//! Stateful public SSR canonical resolution after pure route matching.

use super::route_match::{
    CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, PublicSsrSourceKey, RouteView,
    StaticTerminalResolver, classify_public_route_pure,
};
use std::future::Future;

#[path = "canonical_resolver_catalog.rs"]
mod catalog;

/// select whether terminal state may be read
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CanonicalResolverOptions {
    pub pure_only: bool,
}

/// retain the record key and public fields read by canonical resolution
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalTerminalRow {
    pub key: String,
    pub id: String,
    pub mate_ids: Vec<String>,
}

/// isolate the one stateful terminal collection effect
pub trait CanonicalTerminalStore {
    type Error;

    /// load the current keyed terminal collection outside the response waiter
    fn load_terminals(
        &mut self,
    ) -> impl Future<Output = Result<Vec<CanonicalTerminalRow>, Self::Error>> + Send;
}

/// preserve the route identity attached to an admitted ad placement
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalAdRouteIdentity {
    pub arrival_terminal_id: Option<String>,
    pub canonical_path: String,
    pub departure_terminal_id: Option<String>,
    pub route_id: &'static str,
}

/// retain the exact placement key and canonical direction
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CanonicalAdPlacementBinding {
    pub placement_key: String,
    pub route_identity: CanonicalAdRouteIdentity,
}

/// classify one request after all required terminal state settles
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StatefulCanonicalResolution {
    Eligible {
        ad_placement_binding: Option<CanonicalAdPlacementBinding>,
        matched: PublicRouteMatch,
    },
    Private(PublicRouteMatch),
    Redirect {
        matched: PublicRouteMatch,
        redirect_to: String,
    },
    Unknown,
}

/// distinguish effect failures from canonical transient route state
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CanonicalResolverError<E> {
    Store(E),
    TransientRoute,
    InvalidAdPlacementDirection,
}

/// resolve one request while retaining pure-only zero-read behavior
pub async fn resolve_public_ssr_canonical<S: CanonicalTerminalStore>(
    input: ParsedPublicUrl<'_>,
    options: CanonicalResolverOptions,
    store: &mut S,
) -> Result<StatefulCanonicalResolution, CanonicalResolverError<S::Error>> {
    let pure = classify_public_route_pure(input, Some(StaticTerminalResolver));
    let matched = match pure {
        CanonicalResolution::Unknown => return Ok(StatefulCanonicalResolution::Unknown),
        CanonicalResolution::Private(matched) => {
            return Ok(StatefulCanonicalResolution::Private(matched));
        }
        CanonicalResolution::Redirect {
            matched,
            redirect_to,
        } => {
            return Ok(StatefulCanonicalResolution::Redirect {
                matched,
                redirect_to,
            });
        }
        CanonicalResolution::Eligible(matched) => matched,
    };
    // non-terminal routes settle without terminal state
    let Some(terminal_slug) = matched.params.terminal_slug.as_deref() else {
        let ad_placement_binding = site_wide_ad_binding(&matched);
        return Ok(StatefulCanonicalResolution::Eligible {
            ad_placement_binding,
            matched,
        });
    };
    // disabled resolution returns before the sole stateful effect
    if options.pure_only {
        return Ok(StatefulCanonicalResolution::Eligible {
            ad_placement_binding: None,
            matched,
        });
    }
    let terminal_key = catalog_id_for_slug(terminal_slug);
    let terminals = store
        .load_terminals()
        .await
        .map_err(CanonicalResolverError::Store)?;
    let terminal = terminal_key
        .and_then(|key| terminals.iter().find(|terminal| terminal.key == key))
        .ok_or(CanonicalResolverError::TransientRoute)?;
    let view = matched.route.view;
    let suffix = route_suffix(view);
    // multi-mate routes add the first current mate before loading content
    if view != Some(RouteView::Terminal)
        && matched.params.mate_slug.is_none()
        && terminal.mate_ids.len() > 1
    {
        let mate_slug = terminal
            .mate_ids
            .first()
            .and_then(|id| catalog_slug_for_id(id))
            .ok_or(CanonicalResolverError::TransientRoute)?;
        let pathname = format!("/{terminal_slug}/{mate_slug}{suffix}");
        return Ok(redirect(matched, pathname));
    }
    // one-mate routes remove every explicit mate segment
    if view != Some(RouteView::Terminal)
        && matched.params.mate_slug.is_some()
        && terminal.mate_ids.len() == 1
    {
        let pathname = format!("/{terminal_slug}{suffix}");
        return Ok(redirect(matched, pathname));
    }
    // select the live mate for the canonical route direction
    let selected_mate = if let Some(requested) = matched.params.mate_slug.as_deref() {
        // explicit mates are selected through the catalog slug projection
        terminal
            .mate_ids
            .iter()
            .find(|id| catalog_slug_for_id(id).is_some_and(|slug| slug == requested))
            .map(String::as_str)
    } else {
        terminal.mate_ids.first().map(String::as_str)
    };
    // bind only route families whose manifest requires an ad
    let ad_placement_binding = if matched
        .route
        .required_sources
        .contains(&PublicSsrSourceKey::Ad)
    {
        let mate_id = selected_mate.ok_or(CanonicalResolverError::TransientRoute)?;
        Some(terminal_ad_binding(&matched, &terminal.id, mate_id)?)
    } else {
        None
    };
    Ok(StatefulCanonicalResolution::Eligible {
        ad_placement_binding,
        matched,
    })
}

/// append the already normalized query to one redirect target
fn redirect(matched: PublicRouteMatch, mut pathname: String) -> StatefulCanonicalResolution {
    let query = matched.query.query_key().0;
    // omit a trailing question mark for an empty normalized query
    if !query.is_empty() {
        pathname.push('?');
        pathname.push_str(query);
    }
    StatefulCanonicalResolution::Redirect {
        matched,
        redirect_to: pathname,
    }
}

/// bind only the canonical site-wide home placement
fn site_wide_ad_binding(matched: &PublicRouteMatch) -> Option<CanonicalAdPlacementBinding> {
    // every other request-neutral route has no public placement
    if matched.route.id != "home" {
        return None;
    }
    Some(CanonicalAdPlacementBinding {
        placement_key: "home".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: None,
            canonical_path: matched.canonical_path.clone(),
            departure_terminal_id: None,
            route_id: matched.route.id,
        },
    })
}

/// bind one admitted terminal route direction
fn terminal_ad_binding<E>(
    matched: &PublicRouteMatch,
    departure_terminal_id: &str,
    arrival_terminal_id: &str,
) -> Result<CanonicalAdPlacementBinding, CanonicalResolverError<E>> {
    let slot = match matched.route.view {
        Some(RouteView::Schedule) => "schedule",
        Some(RouteView::Cameras) => "cameras",
        Some(RouteView::Terminal) => "terminal",
        Some(RouteView::Fare) => "fare",
        _ => return Err(CanonicalResolverError::InvalidAdPlacementDirection),
    };
    // reject identifiers outside the canonical placement-key grammar
    if !safe_terminal_id(departure_terminal_id) || !safe_terminal_id(arrival_terminal_id) {
        return Err(CanonicalResolverError::InvalidAdPlacementDirection);
    }
    Ok(CanonicalAdPlacementBinding {
        placement_key: format!("{slot}--{departure_terminal_id}--{arrival_terminal_id}"),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: Some(arrival_terminal_id.to_owned()),
            canonical_path: matched.canonical_path.clone(),
            departure_terminal_id: Some(departure_terminal_id.to_owned()),
            route_id: matched.route.id,
        },
    })
}

/// Check one held binding with the canonical terminal placement constructor.
pub(crate) fn is_exact_terminal_ad_binding(
    matched: &PublicRouteMatch,
    binding: &CanonicalAdPlacementBinding,
) -> bool {
    let route = &binding.route_identity;
    // terminal placements require both exact directional identifiers
    let (Some(departure), Some(arrival)) = (
        route.departure_terminal_id.as_deref(),
        route.arrival_terminal_id.as_deref(),
    ) else {
        return false;
    };
    terminal_ad_binding::<()>(matched, departure, arrival)
        .is_ok_and(|expected| &expected == binding)
}

/// validate the placement-key terminal identifier grammar
fn safe_terminal_id(value: &str) -> bool {
    // require the same nonempty leading character as the owner regex
    let Some(first) = value.as_bytes().first() else {
        return false;
    };
    (first.is_ascii_alphanumeric() || *first == b'_')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        && !value.contains("--")
}

/// select the canonical suffix for a terminal route view
fn route_suffix(view: Option<RouteView>) -> &'static str {
    match view {
        Some(RouteView::Schedule) => "",
        Some(RouteView::Cameras) => "/cameras",
        Some(RouteView::Terminal) => "/terminal",
        Some(RouteView::Fare) => "/fare",
        Some(RouteView::Map) => "/map",
        Some(RouteView::Alerts) => "/alerts",
        Some(RouteView::Subscribe) => "/subscribe",
        Some(RouteView::Navigation) => "/navigation",
        None => "",
    }
}

/// resolve one canonical catalog id from a slug
pub(crate) fn catalog_id_for_slug(slug: &str) -> Option<&'static str> {
    catalog::CATALOG_BY_SLUG
        .binary_search_by_key(&slug, |(candidate, _)| *candidate)
        .ok()
        .map(|index| catalog::CATALOG_BY_SLUG[index].1)
}

/// resolve one canonical catalog slug from an id
pub(super) fn catalog_slug_for_id(id: &str) -> Option<&'static str> {
    catalog::CATALOG_BY_ID
        .binary_search_by_key(&id, |(candidate, _)| *candidate)
        .ok()
        .map(|index| catalog::CATALOG_BY_ID[index].1)
}
