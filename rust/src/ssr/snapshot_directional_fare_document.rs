//! Produce complete validated directional fare snapshots from already-held values.

use super::{
    admission::{AdmissionError, validate_snapshot_for_match},
    canonical_resolver::{catalog_id_for_slug, catalog_slug_for_id, is_exact_terminal_ad_binding},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::LoadedPublicSnapshot,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    query_policy::PublicQueryName,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, PublicSsrSourceKey, RouteView,
        StaticTerminalResolver, classify_public_route_pure,
    },
    snapshot_camera_route_sources::{CameraRouteSourcesError, push_ad_source, push_route_source},
    snapshot_directional_fare_source::{
        DirectionalFareSourceError, HeldDirectionalFare, project_directional_fare_source,
    },
    snapshot_home::{HomeNotices, HomeSelectedAd, push_notice_source},
    snapshot_json::{OwnedValidatedSnapshot, PUBLIC_SSR_SNAPSHOT_VERSION, SnapshotJsonError},
    snapshot_scalars::{ecmascript_iso, push_json_string},
    snapshot_terminal_projection::ProjectedTerminal,
    snapshot_today_document::TodayDocumentError,
};

const FARE_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Ad,
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::Fares,
    PublicSsrSourceKey::Notices,
];

/// Complete settled inputs from one admitted directional fare load.
pub struct DirectionalFareDocumentInput<'a> {
    pub ad: HomeSelectedAd<'a>,
    pub fare: HeldDirectionalFare<'a>,
    pub mate: &'a ProjectedTerminal<'a>,
    pub notices: HomeNotices<'a>,
    pub observed_at_millis: i64,
    pub plan: &'a PublicDocumentPlan,
    pub terminal: &'a ProjectedTerminal<'a>,
}

/// Keep validated bytes attached to the exact admitted fare match.
#[derive(Debug, PartialEq)]
pub struct DirectionalFareDocument {
    matched: PublicRouteMatch,
    snapshot: OwnedValidatedSnapshot,
}

impl DirectionalFareDocument {
    /// Borrow the exact validated snapshot bytes.
    pub fn json(&self) -> &[u8] {
        self.snapshot.json()
    }

    /// Transfer the validated allocation into the unmounted loader seam.
    pub fn into_loaded_snapshot(self) -> LoadedPublicSnapshot {
        LoadedPublicSnapshot::from_validated(self.matched, self.snapshot)
    }
}

/// Fail closed on held identity, source, scalar, size, or snapshot drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectionalFareDocumentError {
    Admission(AdmissionError),
    Fare(DirectionalFareSourceError),
    InvalidAdBinding,
    InvalidIdentity,
    InvalidObservedAt,
    InvalidRoute(CameraRouteSourcesError),
    InvalidSnapshot(SnapshotJsonError),
    TooLarge,
}

impl From<DirectionalFareSourceError> for DirectionalFareDocumentError {
    /// Preserve the exact held fare rejection.
    fn from(value: DirectionalFareSourceError) -> Self {
        Self::Fare(value)
    }
}

impl From<CameraRouteSourcesError> for DirectionalFareDocumentError {
    /// Preserve the accepted terminal-pair writer's typed rejection.
    fn from(value: CameraRouteSourcesError) -> Self {
        Self::InvalidRoute(value)
    }
}

/// Build and structurally validate one complete directional fare snapshot without I/O.
///
/// The caller supplies a normalized canonical plan and settled values. This
/// boundary binds the pair and any explicit date; a later loader binds the
/// retained default day and exact issued request.
pub fn produce_directional_fare_document(
    input: DirectionalFareDocumentInput<'_>,
    source_offset_minutes: impl FnMut(i64) -> Result<i32, TodayDocumentError>,
) -> Result<DirectionalFareDocument, DirectionalFareDocumentError> {
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(DirectionalFareDocumentError::InvalidObservedAt)?;
    let metadata = validate_identity(&input)?;
    let matched = input.plan.matched.clone();
    let fare = project_directional_fare_source(
        input.fare,
        input.observed_at_millis,
        source_offset_minutes,
    )?;
    let date = matched.query.value(PublicQueryName::Date);
    let indexable = date.is_none();
    let mut output = Vec::with_capacity(12_288);
    output.extend_from_slice(br#"{"canonicalHost":"ferry.fyi","canonicalPath":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","hostProfile":"ferry.fyi","indexability":"#);
    // explicit fare dates are temporary estimates and remain noindex
    push_json_string(&mut output, if indexable { "indexable" } else { "noindex" });
    output.extend_from_slice(br#","metadata":{"canonicalPath":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(&mut output, &metadata.description);
    output.extend_from_slice(br#","robots":"#);
    // metadata robots must agree with the top-level route policy
    push_json_string(
        &mut output,
        if indexable {
            "index,follow"
        } else {
            "noindex,follow"
        },
    );
    output.extend_from_slice(br#","title":"#);
    push_json_string(&mut output, &metadata.title);
    output.extend_from_slice(br#"},"normalizedUrl":{"path":"#);
    push_json_string(&mut output, &metadata.canonical_path);
    output.extend_from_slice(br#","query":{"#);
    // date is the only normalized public query retained by fare documents
    if let Some(value) = date {
        output.extend_from_slice(br#""date":"#);
        push_json_string(&mut output, value);
    }
    output.extend_from_slice(br#"}},"renderedAt":"#);
    push_json_string(&mut output, &observed_at);
    output.extend_from_slice(br#","routeId":"#);
    push_json_string(&mut output, matched.route.id);
    output.extend_from_slice(br#","routeParams":{"terminalSlug":"#);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(DirectionalFareDocumentError::InvalidIdentity)?;
    push_json_string(&mut output, terminal_slug);
    // multi-mate routes retain their explicit canonical mate parameter
    if let Some(mate_slug) = matched.params.mate_slug.as_deref() {
        output.extend_from_slice(br#","mateSlug":"#);
        push_json_string(&mut output, mate_slug);
    }
    output.extend_from_slice(br#"},"sources":"#);
    // the live loader inserts route before its selected ad despite manifest order
    push_route_source(&mut output, &observed_at, input.mate, input.terminal)?;
    push_ad_source(&mut output, &observed_at, input.ad);
    output.extend_from_slice(br#","fares":"#);
    output.extend_from_slice(fare.json());
    output.extend_from_slice(br#","notices":{"outcome":"#);
    push_notice_source(&mut output, &observed_at, input.notices);
    output.extend_from_slice(br#"},"version":"#);
    output.extend_from_slice(PUBLIC_SSR_SNAPSHOT_VERSION.to_string().as_bytes());
    output.push(b'}');
    // later fields cannot make an oversized complete document safe
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(DirectionalFareDocumentError::TooLarge);
    }
    let snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(DirectionalFareDocumentError::InvalidSnapshot)?;
    validate_snapshot_for_match(HostProfile::FerryFyi, &matched, snapshot.identity())
        .map_err(DirectionalFareDocumentError::Admission)?;
    Ok(DirectionalFareDocument { matched, snapshot })
}

/// Exact dynamic fare metadata derived from the selected terminal pair.
struct DirectionalFareMetadata {
    canonical_path: String,
    description: String,
    title: String,
}

/// Validate normalized admission, pair identity, and effective ad binding.
fn validate_identity(
    input: &DirectionalFareDocumentInput<'_>,
) -> Result<DirectionalFareMetadata, DirectionalFareDocumentError> {
    let matched = &input.plan.matched;
    // only the two dynamic fare route families can own these sources
    if !matches!(matched.route.id, "terminal-fares" | "mate-fares") {
        return Err(DirectionalFareDocumentError::InvalidIdentity);
    }
    let query = matched.query.query_key().0;
    let replay = classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: &matched.route_path,
            raw_search: query,
        },
        Some(StaticTerminalResolver),
    );
    // exact eligible replay binds generated route, params, query, and canonical path
    let exact = matches!(replay, CanonicalResolution::Eligible(expected) if &expected == matched);
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(DirectionalFareDocumentError::InvalidIdentity)?;
    let mate_segment = match matched.route.id {
        "terminal-fares"
            if input.terminal.mates.len() == 1
                && matched.params.mate_slug.is_none()
                && input
                    .terminal
                    .mates
                    .first()
                    .is_some_and(|identity| identity.id == input.mate.identity.id)
                && catalog_slug_for_id(input.mate.identity.id).is_some() =>
        {
            String::new()
        }
        "mate-fares" if input.terminal.mates.len() > 1 => {
            let Some(mate_slug) = matched.params.mate_slug.as_deref() else {
                return Err(DirectionalFareDocumentError::InvalidIdentity);
            };
            // the explicit slug selects one exact catalog mate
            if catalog_id_for_slug(mate_slug) != Some(input.mate.identity.id)
                || catalog_slug_for_id(input.mate.identity.id) != Some(mate_slug)
            {
                return Err(DirectionalFareDocumentError::InvalidIdentity);
            }
            format!("/{mate_slug}")
        }
        _ => return Err(DirectionalFareDocumentError::InvalidIdentity),
    };
    let canonical_path = format!("/{terminal_slug}{mate_segment}/fare");
    // bind the normalized match and exact selected terminal direction
    if input.plan.host != HostProfile::FerryFyi
        || !exact
        || matched.route.view != Some(RouteView::Fare)
        || matched.route.required_sources != FARE_SOURCES
        || !matched.query.rejected.is_empty()
        || matched.params.terminal_id.is_some()
        || matched.params.vessel_id.is_some()
        || catalog_id_for_slug(terminal_slug) != Some(input.terminal.identity.id)
        || catalog_slug_for_id(input.terminal.identity.id) != Some(terminal_slug)
        || canonical_path != matched.canonical_path
        || canonical_path != matched.route_path
        || input.terminal.identity.id == input.mate.identity.id
        || !input
            .terminal
            .mates
            .iter()
            .any(|identity| identity.id == input.mate.identity.id)
        || !primary_request_matches(input)
    {
        return Err(DirectionalFareDocumentError::InvalidIdentity);
    }
    let Some(binding) = input.plan.ad_placement_binding.as_ref() else {
        return Err(DirectionalFareDocumentError::InvalidAdBinding);
    };
    let route = &binding.route_identity;
    // the trusted selected ad must remain attached to this canonical pair
    if !is_exact_terminal_ad_binding(matched, binding)
        || route.departure_terminal_id.as_deref() != Some(input.terminal.identity.id)
        || route.arrival_terminal_id.as_deref() != Some(input.mate.identity.id)
        || input.ad.placement_key != binding.placement_key
        || input
            .ad
            .creative
            .is_some_and(|creative| creative.placement_key != binding.placement_key)
    {
        return Err(DirectionalFareDocumentError::InvalidAdBinding);
    }
    let route_name = format!(
        "{} to {}",
        input.terminal.identity.name, input.mate.identity.name
    );
    Ok(DirectionalFareMetadata {
        canonical_path,
        description: format!(
            "Browse official Washington State Ferries fare options and build a trip estimate for the {route_name} route, travel date, and rider mix."
        ),
        title: format!("{route_name} Ferry Fares - Ferry FYI"),
    })
}

/// Bind a primary catalog or no-fare echo without treating default rates as requests.
fn primary_request_matches(input: &DirectionalFareDocumentInput<'_>) -> bool {
    let request = match input.fare {
        HeldDirectionalFare::Catalog { catalog, .. } => &catalog.request,
        HeldDirectionalFare::NoFare { no_fare, .. } => &no_fare.request,
        // stable and retryable unavailable outcomes carry no fabricated request
        HeldDirectionalFare::Unavailable(_) => return true,
    };
    let explicit_date = input.plan.matched.query.value(PublicQueryName::Date);
    request.departing_terminal_id == input.terminal.identity.id
        && request.arriving_terminal_id == input.mate.identity.id
        && explicit_date.is_none_or(|date| request.trip_date == date)
}
