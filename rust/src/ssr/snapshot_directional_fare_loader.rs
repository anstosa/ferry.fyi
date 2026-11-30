//! Load one admitted directional fare snapshot through exact typed service ports.

use super::{
    canonical_resolver::{catalog_id_for_slug, catalog_slug_for_id, is_exact_terminal_ad_binding},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    query_policy::PublicQueryName,
    render_request::RenderOrigin,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, RouteView, StaticTerminalResolver,
        classify_public_route_pure,
    },
    snapshot_directional_fare_document::{
        DirectionalFareDocumentError, DirectionalFareDocumentInput,
        produce_directional_fare_document,
    },
    snapshot_directional_fare_source::{
        DirectionalFareSourceError, DirectionalFareUnavailableReason, HeldDirectionalFare,
    },
    snapshot_directional_schedule_loader::{
        DirectionalScheduleCalendarError, DirectionalScheduleSelectionRequest,
        DirectionalScheduleSelectionView, DirectionalScheduleTerminalRead,
        DirectionalScheduleTerminalReadFailure, plan_directional_schedule_dates,
    },
    snapshot_home::HomeSelectedAd,
    snapshot_json::AdCampaignCreative,
    snapshot_notice_reads::SnapshotNoticesRead,
    snapshot_schedule_projection::NullableNumber,
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, ProjectedTerminal, TerminalProjectionError,
        TerminalProjectionOutcome, project_terminal_source,
    },
    snapshot_today_document::{TodayDocumentError, schedule_source_update},
};
use crate::contract::{FareCatalog, FareDefaultRates, FareNoFare, FareTripRequest};

/// One complete typed public fare service result after enrichment settles.
#[derive(Clone, Copy, Debug)]
pub enum DirectionalFareRead<'a> {
    Catalog {
        catalog: &'a FareCatalog,
        default_rates: Option<&'a FareDefaultRates>,
    },
    NoFare {
        default_rates: Option<&'a FareDefaultRates>,
        no_fare: &'a FareNoFare,
    },
    Unavailable(DirectionalFareUnavailableReason),
}

/// Borrow a settled fare value from its detached owned read handle.
pub trait DirectionalFareResultRead {
    /// Expose the complete result only after the service operation returns.
    fn value(&self) -> DirectionalFareRead<'_>;
}

/// One exact one-way public fare request retained through response validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalFareRequest<'a> {
    pub arriving_terminal_id: &'a str,
    pub departing_terminal_id: &'a str,
    pub round_trip: bool,
    pub trip_date: &'a str,
}

/// Hide service and converter diagnostics from the public loader boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalFareSourceUnavailable;

/// Typed ports keep terminal and fare results detached across sequential reads.
pub trait DirectionalFareSnapshotServices {
    type Terminals: DirectionalScheduleTerminalRead;
    type Fare: DirectionalFareResultRead;
    type Notices: SnapshotNoticesRead;

    /// Read the canonical terminal directory into one detached handle.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalFareSourceUnavailable>;

    /// Execute one public fare catalog service operation, including its enrichment policy.
    fn get_public_fare_catalog(
        &self,
        request: DirectionalFareRequest<'_>,
    ) -> Result<Self::Fare, DirectionalFareSourceUnavailable>;

    /// Read public notices only after the fare result is accepted for publication.
    fn read_notices(&self) -> Result<Self::Notices, DirectionalFareSourceUnavailable>;

    /// Return the source process's default-zone offset near a Date clip edge.
    fn fare_source_offset_minutes(
        &self,
        epoch_millis: i64,
    ) -> Result<i32, DirectionalFareSourceUnavailable>;

    /// Convert only reviewed public terminal HTML with the original options.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalFareSourceUnavailable>;
}

/// Normalized authority and calendar values retained before source reads.
struct AdmittedDirectionalFare<'creative> {
    creative: Option<&'creative AdCampaignCreative>,
    fare_date: String,
    fixed_clock_millis: i64,
    plan: PublicDocumentPlan,
    route_date: String,
}

/// Load one exact directional fare snapshot without rereading ads or rendering.
pub fn load_directional_fare_snapshot<S: DirectionalFareSnapshotServices>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let admitted = admit_directional_fare(request, selected_ad)?;
    let matched = &admitted.plan.matched;
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let selection = DirectionalScheduleSelectionRequest {
        mate_slug: matched.params.mate_slug.as_deref(),
        terminal_slug,
    };
    let terminals = services.read_terminals().map_err(source_unavailable)?;
    terminals
        .with_selected(selection, |selected| {
            load_selected_direction(&admitted, selection, selected, services)
        })
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Replay the canonical fare URL and trusted ad state before reading terminals.
fn admit_directional_fare<'creative>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'creative, AdCampaignCreative>>,
) -> Result<AdmittedDirectionalFare<'creative>, SnapshotLoadFailure> {
    // adjacent loaders never receive fare effects or terminal reads
    let DocumentLoad::Public(selected) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &selected.matched;
    // fare routes are public only on the canonical Ferry FYI host
    if selected.host != HostProfile::FerryFyi || matched.route.view != Some(RouteView::Fare) {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    let query_key = matched.query.query_key().0;
    let suffix = if query_key.is_empty() {
        matched.canonical_path.clone()
    } else {
        format!("{}?{query_key}", matched.canonical_path)
    };
    let origin = request
        .canonical_url
        .strip_suffix(&suffix)
        .and_then(|value| RenderOrigin::from_normalized(value).ok());
    // replay only the normalized canonical URL while preserving its lawful origin
    if origin.map(RenderOrigin::host_profile) != Some(selected.host) {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let replay = classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: &matched.canonical_path,
            raw_search: query_key,
        },
        Some(StaticTerminalResolver),
    );
    let normalized_match = match replay {
        CanonicalResolution::Eligible(expected) if expected.identity() == matched.identity() => {
            expected
        }
        CanonicalResolution::Eligible(_)
        | CanonicalResolution::Private(_)
        | CanonicalResolution::Redirect { .. }
        | CanonicalResolution::Unknown => return Err(SnapshotLoadFailure::Integrity),
    };
    // every fare load owns one exact canonical terminal-direction ad binding
    let Some(canonical_ad) = selected.ad_placement_binding.as_ref() else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    if !is_exact_terminal_ad_binding(&normalized_match, canonical_ad) {
        return Err(SnapshotLoadFailure::Integrity);
    }
    // trusted serving state is held by the outer owner and is never looked up here
    let Some(selected_ad) = selected_ad else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    if selected_ad.canonical != canonical_ad
        || selected_ad
            .creative
            .is_some_and(|creative| creative.placement_key != canonical_ad.placement_key)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let fixed_clock_millis =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    let dates = plan_directional_schedule_dates(
        fixed_clock_millis,
        normalized_match.query.value(PublicQueryName::Date),
    )
    .map_err(calendar_failure)?;
    Ok(AdmittedDirectionalFare {
        creative: selected_ad.creative,
        fare_date: dates.current,
        fixed_clock_millis,
        plan: PublicDocumentPlan {
            ad_placement_binding: Some(canonical_ad.clone()),
            host: selected.host,
            matched: normalized_match,
        },
        route_date: dates.route,
    })
}

/// Project one selected pair, read one fare result, then conditionally read notices.
fn load_selected_direction<S: DirectionalFareSnapshotServices>(
    admitted: &AdmittedDirectionalFare<'_>,
    selection: DirectionalScheduleSelectionRequest<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    validate_raw_selected_direction(admitted, selection, selected)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let mate = project_terminal_source(selected.mate, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let terminal = project_terminal_source(selected.terminal, &admitted.route_date, convert)
        .map_err(terminal_failure)?;
    let mate_identity = selected.mate.identity();
    let terminal_identity = selected.terminal.identity();
    validate_projected_direction(
        admitted,
        selection,
        selected,
        terminal_identity.id,
        mate_identity.id,
    )?;
    let fare_request = DirectionalFareRequest {
        arriving_terminal_id: mate_identity.id,
        departing_terminal_id: terminal_identity.id,
        round_trip: false,
        trip_date: &admitted.fare_date,
    };
    let fare = services
        .get_public_fare_catalog(fare_request)
        .map_err(source_unavailable)?;
    let held = validate_fare_result(fare.value(), fare_request)?;
    let held_offset = preflight_source_timestamp(held, services)?;
    let notices = services.read_notices().map_err(source_unavailable)?;
    validate_final_seo_mate(mate_identity.id)?;
    let mate = require_complete_terminal(mate)?;
    let terminal = require_complete_terminal(terminal)?;
    let binding = admitted
        .plan
        .ad_placement_binding
        .as_ref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    notices.with_notices(|notices| {
        produce_directional_fare_document(
            DirectionalFareDocumentInput {
                ad: HomeSelectedAd {
                    creative: admitted.creative,
                    placement_key: &binding.placement_key,
                },
                fare: held,
                mate: &mate,
                notices,
                observed_at_millis: admitted.fixed_clock_millis,
                plan: &admitted.plan,
                terminal: &terminal,
            },
            |millis| {
                // reuse the edge offset settled before the notice read
                if let Some((expected_millis, offset)) = held_offset
                    && expected_millis == millis
                {
                    return Ok(offset);
                }
                Err(TodayDocumentError::InvalidSourceTimezone)
            },
        )
        .map(|document| document.into_loaded_snapshot())
        .map_err(document_failure)
    })
}

/// Require final catalog SEO identity only after fare and notice effects settle.
fn validate_final_seo_mate(mate_id: &str) -> Result<(), SnapshotLoadFailure> {
    catalog_slug_for_id(mate_id)
        .map(|_| ())
        .ok_or(SnapshotLoadFailure::Unavailable)
}

/// Materialize only a complete terminal after fare, notices, and final SEO settle.
fn require_complete_terminal(
    outcome: TerminalProjectionOutcome<'_>,
) -> Result<ProjectedTerminal<'_>, SnapshotLoadFailure> {
    outcome
        .into_projected()
        .ok_or(SnapshotLoadFailure::Integrity)
}

/// Settle only the source timestamp view before crossing the notice barrier.
fn preflight_source_timestamp<S: DirectionalFareSnapshotServices>(
    held: HeldDirectionalFare<'_>,
    services: &S,
) -> Result<Option<(i64, i32)>, SnapshotLoadFailure> {
    let fetched_at = match held {
        HeldDirectionalFare::Catalog { catalog, .. } => catalog.freshness.fetched_at,
        HeldDirectionalFare::NoFare { no_fare, .. } => no_fare.freshness.fetched_at,
        // unavailable outcomes publish no source timestamp view
        HeldDirectionalFare::Unavailable(_) => return Ok(None),
    };
    let mut held_offset = None;
    schedule_source_update(Some(NullableNumber::Number(fetched_at)), &mut |millis| {
        let offset = services
            .fare_source_offset_minutes(millis)
            .map_err(|_| TodayDocumentError::SourceTimezoneUnavailable)?;
        held_offset = Some((millis, offset));
        Ok(offset)
    })
    .map_err(|error| match error {
        TodayDocumentError::SourceTimezoneUnavailable => SnapshotLoadFailure::Unavailable,
        _ => SnapshotLoadFailure::Integrity,
    })?;
    Ok(held_offset)
}

/// Reject raw keyed identities that cannot be the loader store's selected seed.
fn validate_raw_selected_direction(
    admitted: &AdmittedDirectionalFare<'_>,
    selection: DirectionalScheduleSelectionRequest<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
) -> Result<(), SnapshotLoadFailure> {
    let matched = &admitted.plan.matched;
    let terminal_identity = selected.terminal.identity();
    let mate_identity = selected.mate.identity();
    let mates = selected.terminal.mates().unwrap_or(&[]);
    let terminal_matches = catalog_id_for_slug(selection.terminal_slug)
        == Some(terminal_identity.id)
        && catalog_slug_for_id(terminal_identity.id) == Some(selection.terminal_slug);
    let mate_matches = match matched.route.id {
        "terminal-fares" => {
            selection.mate_slug.is_none()
                && mates
                    .first()
                    .is_some_and(|identity| identity.id == mate_identity.id)
        }
        "mate-fares" => selection.mate_slug.is_some_and(|slug| {
            catalog_id_for_slug(slug) == Some(mate_identity.id)
                && catalog_slug_for_id(mate_identity.id) == Some(slug)
        }),
        _ => false,
    };
    // typed keyed identity and provider route storage exclude detached or self seeds
    if !terminal_matches
        || !mate_matches
        || terminal_identity.id == mate_identity.id
        || !mates.iter().any(|identity| identity.id == mate_identity.id)
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(())
}

/// Check late redirect cardinality and stale held-ad identity after both projections.
fn validate_projected_direction(
    admitted: &AdmittedDirectionalFare<'_>,
    selection: DirectionalScheduleSelectionRequest<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
    terminal_id: &str,
    mate_id: &str,
) -> Result<(), SnapshotLoadFailure> {
    let matched = &admitted.plan.matched;
    let mates = selected.terminal.mates().unwrap_or(&[]);
    let cardinality_matches = match matched.route.id {
        "terminal-fares" => mates.len() == 1 && selection.mate_slug.is_none(),
        "mate-fares" => mates.len() > 1 && selection.mate_slug.is_some(),
        _ => false,
    };
    let binding = admitted
        .plan
        .ad_placement_binding
        .as_ref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let route = &binding.route_identity;
    // the loader store may race only until this post-projection comparison
    if !cardinality_matches
        || route.departure_terminal_id.as_deref() != Some(terminal_id)
        || route.arrival_terminal_id.as_deref() != Some(mate_id)
        || route.route_id != matched.route.id
        || route.canonical_path != matched.canonical_path
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(())
}

/// Validate the primary response echo and preserve reviewed policy absence only.
fn validate_fare_result<'a>(
    read: DirectionalFareRead<'a>,
    request: DirectionalFareRequest<'_>,
) -> Result<HeldDirectionalFare<'a>, SnapshotLoadFailure> {
    Ok(match read {
        DirectionalFareRead::Catalog {
            catalog,
            default_rates,
        } if primary_request_matches(&catalog.request, request) => HeldDirectionalFare::Catalog {
            catalog,
            default_rates,
        },
        DirectionalFareRead::NoFare {
            default_rates,
            no_fare,
        } if primary_request_matches(&no_fare.request, request) => HeldDirectionalFare::NoFare {
            default_rates,
            no_fare,
        },
        DirectionalFareRead::Catalog { .. } | DirectionalFareRead::NoFare { .. } => {
            return Err(SnapshotLoadFailure::Integrity);
        }
        DirectionalFareRead::Unavailable(DirectionalFareUnavailableReason::Policy) => {
            HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy)
        }
        DirectionalFareRead::Unavailable(_) => {
            return Err(SnapshotLoadFailure::Unavailable);
        }
    })
}

/// Require the exact issued pair and date while allowing collection-policy round trips.
fn primary_request_matches(
    response: &FareTripRequest,
    request: DirectionalFareRequest<'_>,
) -> bool {
    response.arriving_terminal_id == request.arriving_terminal_id
        && response.departing_terminal_id == request.departing_terminal_id
        && response.trip_date == request.trip_date
}

/// Map calendar admission failures to immutable request integrity.
fn calendar_failure(_: DirectionalScheduleCalendarError) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Integrity
}

/// Hide service adapter diagnostics from the public failure boundary.
fn source_unavailable(_: DirectionalFareSourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}

/// Preserve shared terminal source failure separately from retained shape integrity.
fn terminal_read_failure(failure: DirectionalScheduleTerminalReadFailure) -> SnapshotLoadFailure {
    match failure {
        DirectionalScheduleTerminalReadFailure::SourceUnavailable => {
            SnapshotLoadFailure::Unavailable
        }
        DirectionalScheduleTerminalReadFailure::Integrity => SnapshotLoadFailure::Integrity,
    }
}

/// Distinguish converter loss from malformed terminal projection.
fn terminal_failure(
    error: TerminalProjectionError<DirectionalFareSourceUnavailable>,
) -> SnapshotLoadFailure {
    match error {
        TerminalProjectionError::HtmlToPlainText(_) => SnapshotLoadFailure::Unavailable,
        TerminalProjectionError::DuplicateInfoKey
        | TerminalProjectionError::DuplicateRouteKey
        | TerminalProjectionError::NumberFormatting => SnapshotLoadFailure::Integrity,
    }
}

/// Preserve retryable operational and timezone failures without hiding malformed data.
fn document_failure(error: DirectionalFareDocumentError) -> SnapshotLoadFailure {
    match error {
        DirectionalFareDocumentError::Fare(
            DirectionalFareSourceError::OperationalUnavailable
            | DirectionalFareSourceError::SourceTimestamp(
                TodayDocumentError::SourceTimezoneUnavailable,
            ),
        ) => SnapshotLoadFailure::Unavailable,
        DirectionalFareDocumentError::Admission(_)
        | DirectionalFareDocumentError::Fare(_)
        | DirectionalFareDocumentError::InvalidAdBinding
        | DirectionalFareDocumentError::InvalidIdentity
        | DirectionalFareDocumentError::InvalidObservedAt
        | DirectionalFareDocumentError::InvalidRoute(_)
        | DirectionalFareDocumentError::InvalidSnapshot(_)
        | DirectionalFareDocumentError::TooLarge => SnapshotLoadFailure::Integrity,
    }
}
