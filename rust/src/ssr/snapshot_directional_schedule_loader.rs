//! Load one admitted directional schedule through exact typed held-source ports.

use super::{
    canonical_resolver::{catalog_id_for_slug, catalog_slug_for_id, is_exact_terminal_ad_binding},
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    pacific_projection::{REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_at_utc},
    query_policy::PublicQueryName,
    render_request::RenderOrigin,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, RouteView, StaticTerminalResolver,
        classify_public_route_pure,
    },
    snapshot_directional_schedule_document::produce_directional_schedule_document,
    snapshot_directional_schedule_sources::DirectionalScheduleSourcesInput,
    snapshot_home::{HomeNotices, HomeSelectedAd},
    snapshot_json::AdCampaignCreative,
    snapshot_schedule_projection::{ScheduleResponseProjectionInput, project_schedule_response},
    snapshot_terminal_projection::{
        HtmlToPlainTextOptions, ProjectedTerminal, TerminalProjectionError,
        TerminalProjectionOutcome, TerminalProjectionSource, project_terminal_source,
    },
    snapshot_today::TodayWsfStatus,
    snapshot_today_document::{TodayDocumentError, TodayScheduleData},
};

const MILLIS_PER_SECOND: i64 = 1_000;
const SECONDS_PER_DAY: i64 = 86_400;

/// Select one exact directional terminal pair from the canonical directory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalScheduleSelectionRequest<'a> {
    pub mate_slug: Option<&'a str>,
    pub terminal_slug: &'a str,
}

/// Borrow the two raw terminals retained by the directory adapter.
#[derive(Clone, Copy, Debug)]
pub struct DirectionalScheduleSelectionView<'a> {
    pub mate: TerminalProjectionSource<'a>,
    pub terminal: TerminalProjectionSource<'a>,
}

/// Preserve unavailable terminal effects separately from malformed held structure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectionalScheduleTerminalReadFailure {
    SourceUnavailable,
    Integrity,
}

/// Keep directory storage private while one selected pair remains borrowed.
pub trait DirectionalScheduleTerminalRead {
    /// Resolve normalized slugs and borrow the exact terminal pair once.
    fn with_selected<T>(
        &self,
        request: DirectionalScheduleSelectionRequest<'_>,
        use_values: impl FnOnce(DirectionalScheduleSelectionView<'_>) -> T,
    ) -> Result<Option<T>, DirectionalScheduleTerminalReadFailure>;
}

/// One canonical public schedule status returned by the source adapter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DirectionalScheduleRead<'a> {
    Available(Result<ScheduleResponseProjectionInput<'a>, DirectionalScheduleMalformedAvailable>),
    NotFound,
    Refreshing,
    Warming,
}

/// Identify one required available field that the typed public input cannot represent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectionalScheduleMalformedField {
    CrossingDriveUpCapacity,
    CrossingHasDriveUp,
    CrossingHasReservations,
    CrossingIsCancelled,
    CrossingTotalCapacity,
    VesselVehicleCapacity,
}

/// Preserve whether malformed available data was absent or explicitly null.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectionalScheduleMalformedState {
    Missing,
    Null,
}

/// Retain exact malformed available evidence separately from source unavailability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalScheduleMalformedAvailable {
    pub field: DirectionalScheduleMalformedField,
    pub slot_index: usize,
    pub state: DirectionalScheduleMalformedState,
}

/// Borrow all four independently started source results after their shared join.
#[derive(Clone, Copy, Debug)]
pub struct DirectionalScheduleGroupView<'a> {
    pub current: DirectionalScheduleRead<'a>,
    pub next: DirectionalScheduleRead<'a>,
    pub notices: HomeNotices<'a>,
    pub wsf: TodayWsfStatus,
}

/// Keep settled handler storage private while projection borrows one complete group.
pub trait DirectionalScheduleGroupRead {
    /// Borrow every result only after the adapter has settled the complete group.
    fn with_values<T>(&self, use_values: impl FnOnce(DirectionalScheduleGroupView<'_>) -> T) -> T;
}

/// One exact schedule request derived before source operations start.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalScheduleRequest<'a> {
    pub arriving_id: &'a str,
    pub date: &'a str,
    pub departing_id: &'a str,
}

/// Retain every started operation until the adapter settles their handlers.
pub struct DirectionalSchedulePendingReads<S, W, N> {
    pub current: S,
    pub next: S,
    pub wsf: W,
    pub notices: N,
}

/// Separate successful group values from a failed group's surviving handlers.
pub enum DirectionalScheduleSettlement<G, D> {
    Complete(G),
    Failed(D),
}

/// Hide source and converter diagnostics from the public loader boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirectionalScheduleSourceUnavailable;

/// Typed ports preserve source start order and explicit shared-handler custody.
pub trait DirectionalScheduleSnapshotServices {
    type Terminals: DirectionalScheduleTerminalRead;
    type Group: DirectionalScheduleGroupRead;
    type ScheduleRead;
    type WsfRead;
    type NoticesRead;
    type FailedDrain;

    /// Read the canonical terminal directory before selecting a pair.
    fn read_terminals(&self) -> Result<Self::Terminals, DirectionalScheduleSourceUnavailable>;

    /// Start one cached read without provider work and retain startup failure.
    fn start_schedule(&self, request: DirectionalScheduleRequest<'_>) -> Self::ScheduleRead;

    /// Start the public WSF operation without waiting for schedule handlers.
    fn start_wsf(&self) -> Self::WsfRead;

    /// Start the public notice operation without waiting for other handlers.
    fn start_notices(&self) -> Self::NoticesRead;

    /// Settle all already-started handlers while preserving first-failure semantics.
    fn publish_schedule_group(
        &self,
        pending: DirectionalSchedulePendingReads<
            Self::ScheduleRead,
            Self::WsfRead,
            Self::NoticesRead,
        >,
    ) -> DirectionalScheduleSettlement<Self::Group, Self::FailedDrain>;

    /// Retain surviving handler custody after the first group failure is published.
    fn retain_failed_schedule_group(&self, drain: Self::FailedDrain);

    /// Return the source process's default-zone offset near a Date clip edge.
    fn schedule_source_offset_minutes(
        &self,
        epoch_millis: i64,
    ) -> Result<i32, DirectionalScheduleSourceUnavailable>;

    /// Convert only reviewed public terminal HTML with the original options.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, DirectionalScheduleSourceUnavailable>;
}

/// Exact route, request and projection dates owned by one loader attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DirectionalScheduleDates {
    pub current: String,
    pub next: String,
    pub route: String,
}

/// Fail closed on clocks or normalized dates outside the reviewed calendar shape.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DirectionalScheduleCalendarError {
    InvalidDate,
    OutsideReviewedClock,
}

/// Load one exact schedule snapshot without rereading ads or invoking a renderer.
pub fn load_directional_schedule_snapshot<S: DirectionalScheduleSnapshotServices>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let admitted = admit_directional_schedule(request, selected_ad)?;
    let matched = &admitted.plan.matched;
    let terminal_slug = matched
        .params
        .terminal_slug
        .as_deref()
        .ok_or(SnapshotLoadFailure::Integrity)?;
    let selection_request = DirectionalScheduleSelectionRequest {
        mate_slug: matched.params.mate_slug.as_deref(),
        terminal_slug,
    };
    let terminals = services.read_terminals().map_err(source_unavailable)?;
    terminals
        .with_selected(selection_request, |selected| {
            load_selected_direction(&admitted, selection_request, selected, services)
        })
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Own the only two schedule observations an admitted directional snapshot may issue.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectionalScheduleReadPlan {
    pub arriving_id: String,
    pub departing_id: String,
    pub current_date: String,
    pub next_date: String,
}

/// Plan physical passive source reads without opening a provider or database.
pub fn plan_directional_schedule_read<T, E>(
    request: SnapshotLoad<'_>,
    ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    terminals: &T,
    convert: impl Fn(&str, HtmlToPlainTextOptions) -> Result<String, E>,
) -> Result<DirectionalScheduleReadPlan, SnapshotLoadFailure>
where
    T: DirectionalScheduleTerminalRead,
{
    let admitted = admit_directional_schedule(request, ad)?;
    let selection = DirectionalScheduleSelectionRequest {
        mate_slug: admitted.plan.matched.params.mate_slug.as_deref(),
        terminal_slug: admitted
            .plan
            .matched
            .params
            .terminal_slug
            .as_deref()
            .ok_or(SnapshotLoadFailure::Integrity)?,
    };
    terminals
        .with_selected(selection, |selected| {
            validate_raw_selected_direction(&admitted, selection, selected)?;
            // verify every raw terminal conversion before initiating companion effects
            let _mate = project_terminal_source(selected.mate, &admitted.dates.route, &convert)
                .map_err(|_| SnapshotLoadFailure::Unavailable)?;
            let _terminal =
                project_terminal_source(selected.terminal, &admitted.dates.route, &convert)
                    .map_err(|_| SnapshotLoadFailure::Unavailable)?;
            let mate = selected.mate.identity();
            let terminal = selected.terminal.identity();
            validate_projected_direction(&admitted, selection, selected, terminal.id, mate.id)?;
            Ok(DirectionalScheduleReadPlan {
                arriving_id: mate.id.to_owned(),
                departing_id: terminal.id.to_owned(),
                current_date: admitted.dates.current.clone(),
                next_date: admitted.dates.next.clone(),
            })
        })
        .map_err(terminal_read_failure)?
        .ok_or(SnapshotLoadFailure::Unavailable)?
}

/// Retain normalized admission and the already-selected creative before effects.
struct AdmittedDirectionalSchedule<'creative> {
    creative: Option<&'creative AdCampaignCreative>,
    dates: DirectionalScheduleDates,
    fixed_clock_millis: i64,
    plan: PublicDocumentPlan,
}

/// Replay the canonical load URL and trusted ad state before reading terminals.
fn admit_directional_schedule<'creative>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'creative, AdCampaignCreative>>,
) -> Result<AdmittedDirectionalSchedule<'creative>, SnapshotLoadFailure> {
    // adjacent loaders never receive schedule effects or terminal reads
    let DocumentLoad::Public(selected) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &selected.matched;
    // schedule routes are public only on the canonical Ferry FYI host
    if selected.host != HostProfile::FerryFyi || matched.route.view != Some(RouteView::Schedule) {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    let query_key = matched.query.query_key().0;
    // normalized query presence selects the only lawful canonical URL suffix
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
    // every schedule load owns one canonical terminal-direction ad binding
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
    .map_err(|_| SnapshotLoadFailure::Integrity)?;
    Ok(AdmittedDirectionalSchedule {
        creative: selected_ad.creative,
        dates,
        fixed_clock_millis,
        plan: PublicDocumentPlan {
            ad_placement_binding: Some(canonical_ad.clone()),
            host: selected.host,
            matched: normalized_match,
        },
    })
}

/// Project the selected route seed, start all sources, and compose one snapshot.
fn load_selected_direction<S: DirectionalScheduleSnapshotServices>(
    admitted: &AdmittedDirectionalSchedule<'_>,
    selection_request: DirectionalScheduleSelectionRequest<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    validate_raw_selected_direction(admitted, selection_request, selected)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let mate = project_terminal_source(selected.mate, &admitted.dates.route, convert)
        .map_err(terminal_failure)?;
    let convert = |html: &str, options| services.html_to_plain_text(html, options);
    let terminal = project_terminal_source(selected.terminal, &admitted.dates.route, convert)
        .map_err(terminal_failure)?;
    let mate_identity = selected.mate.identity();
    let terminal_identity = selected.terminal.identity();
    validate_projected_direction(
        admitted,
        selection_request,
        selected,
        terminal_identity.id,
        mate_identity.id,
    )?;
    let current_request = DirectionalScheduleRequest {
        arriving_id: mate_identity.id,
        date: &admitted.dates.current,
        departing_id: terminal_identity.id,
    };
    let next_request = DirectionalScheduleRequest {
        arriving_id: mate_identity.id,
        date: &admitted.dates.next,
        departing_id: terminal_identity.id,
    };
    // start all four operations in source invocation order before settling any
    let current = services.start_schedule(current_request);
    let next = services.start_schedule(next_request);
    let wsf = services.start_wsf();
    let notices = services.start_notices();
    let group = match services.publish_schedule_group(DirectionalSchedulePendingReads {
        current,
        next,
        wsf,
        notices,
    }) {
        DirectionalScheduleSettlement::Complete(group) => group,
        DirectionalScheduleSettlement::Failed(drain) => {
            // transfer survivor custody without waiting or claiming cancellation
            services.retain_failed_schedule_group(drain);
            return Err(SnapshotLoadFailure::Unavailable);
        }
    };
    group.with_values(|group| {
        let current = project_schedule(group.current, current_request);
        let next = project_schedule(group.next, next_request);
        // preserve the source loader's final SEO precedence over malformed available payloads
        validate_final_seo_mate(mate_identity.id)?;
        let current = current?;
        let next = next?;
        let mate = require_complete_terminal(mate)?;
        let terminal = require_complete_terminal(terminal)?;
        let binding = admitted
            .plan
            .ad_placement_binding
            .as_ref()
            .ok_or(SnapshotLoadFailure::Integrity)?;
        produce_directional_schedule_document(
            DirectionalScheduleSourcesInput {
                ad: HomeSelectedAd {
                    creative: admitted.creative,
                    placement_key: &binding.placement_key,
                },
                current,
                mate: &mate,
                next,
                notices: group.notices,
                observed_at_millis: admitted.fixed_clock_millis,
                plan: &admitted.plan,
                terminal: &terminal,
                wsf: group.wsf,
            },
            |millis| {
                services
                    .schedule_source_offset_minutes(millis)
                    .map_err(|_| TodayDocumentError::SourceTimezoneUnavailable)
            },
        )
        .map(|document| document.into_loaded_snapshot())
        .map_err(|error| match error {
            super::snapshot_directional_schedule_document::DirectionalScheduleDocumentError::Sources(
                super::snapshot_directional_schedule_sources::DirectionalScheduleSourcesError::InvalidSchedule(
                    TodayDocumentError::SourceTimezoneUnavailable,
                ),
            ) => SnapshotLoadFailure::Unavailable,
            _ => SnapshotLoadFailure::Integrity,
        })
    })
}

/// Require final catalog SEO identity only after every schedule effect settles.
fn validate_final_seo_mate(mate_id: &str) -> Result<(), SnapshotLoadFailure> {
    catalog_slug_for_id(mate_id)
        .map(|_| ())
        .ok_or(SnapshotLoadFailure::Unavailable)
}

/// Materialize only a complete terminal after all earlier actual-source precedence settles.
fn require_complete_terminal(
    outcome: TerminalProjectionOutcome<'_>,
) -> Result<ProjectedTerminal<'_>, SnapshotLoadFailure> {
    outcome
        .into_projected()
        .ok_or(SnapshotLoadFailure::Integrity)
}

/// Reject raw keyed identities that cannot be the loader store's selected seed.
fn validate_raw_selected_direction(
    admitted: &AdmittedDirectionalSchedule<'_>,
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
        "terminal-schedule" => {
            selection.mate_slug.is_none()
                && mates
                    .first()
                    .is_some_and(|identity| identity.id == mate_identity.id)
        }
        "mate-schedule" => selection.mate_slug.is_some_and(|slug| {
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
    admitted: &AdmittedDirectionalSchedule<'_>,
    selection: DirectionalScheduleSelectionRequest<'_>,
    selected: DirectionalScheduleSelectionView<'_>,
    terminal_id: &str,
    mate_id: &str,
) -> Result<(), SnapshotLoadFailure> {
    let matched = &admitted.plan.matched;
    let mates = selected.terminal.mates().unwrap_or(&[]);
    let cardinality_matches = match matched.route.id {
        "terminal-schedule" => mates.len() == 1 && selection.mate_slug.is_none(),
        "mate-schedule" => mates.len() > 1 && selection.mate_slug.is_some(),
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

/// Preserve exact status classes and validate every available response echo.
fn project_schedule<'a>(
    read: DirectionalScheduleRead<'a>,
    request: DirectionalScheduleRequest<'_>,
) -> Result<TodayScheduleData<'a>, SnapshotLoadFailure> {
    // available payload identity must echo the issued pair and exact date
    Ok(match read {
        DirectionalScheduleRead::Available(Ok(input))
            if input.schedule.terminal_id == request.departing_id
                && input.schedule.mate_id == request.arriving_id
                && input.schedule.date == request.date =>
        {
            project_schedule_response(input)
                .map(TodayScheduleData::Available)
                .map_err(|_| SnapshotLoadFailure::Integrity)?
        }
        DirectionalScheduleRead::Available(Ok(_)) | DirectionalScheduleRead::Available(Err(_)) => {
            return Err(SnapshotLoadFailure::Integrity);
        }
        DirectionalScheduleRead::NotFound => TodayScheduleData::NotFound,
        DirectionalScheduleRead::Refreshing => TodayScheduleData::Refreshing,
        DirectionalScheduleRead::Warming => TodayScheduleData::Warming,
    })
}

/// Derive the current Pacific route date and exact current/next request dates.
pub(crate) fn plan_directional_schedule_dates(
    fixed_clock_millis: i64,
    explicit_date: Option<&str>,
) -> Result<DirectionalScheduleDates, DirectionalScheduleCalendarError> {
    // the installed Pacific transition table is authoritative only in this range
    if !(REVIEWED_START_MILLIS..REVIEWED_END_MILLIS).contains(&fixed_clock_millis) {
        return Err(DirectionalScheduleCalendarError::OutsideReviewedClock);
    }
    let utc_seconds = fixed_clock_millis.div_euclid(MILLIS_PER_SECOND);
    let local_seconds = utc_seconds + i64::from(offset_at_utc(utc_seconds));
    let local_day = local_seconds.div_euclid(SECONDS_PER_DAY);
    let local_hour = local_seconds.rem_euclid(SECONDS_PER_DAY) / 3_600;
    // the route seed always uses the current Pacific service day at 03:00
    let route_day = if local_hour < 3 {
        local_day - 1
    } else {
        local_day
    };
    let route = format_day(route_day);
    let current = explicit_date.unwrap_or(&route).to_owned();
    let next = next_iso_date(&current).ok_or(DirectionalScheduleCalendarError::InvalidDate)?;
    Ok(DirectionalScheduleDates {
        current,
        next,
        route,
    })
}

/// Increment one exact normalized four-digit Gregorian date without reparsing URLs.
fn next_iso_date(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    // normalized schedule dates have one exact ASCII YYYY-MM-DD representation
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return None;
    }
    let mut year = parse_decimal(&bytes[..4])?;
    let mut month = parse_decimal(&bytes[5..7])?;
    let mut day = parse_decimal(&bytes[8..])?;
    let month_days = days_in_month(year, month)?;
    // move within the month or advance the exact civil boundary once
    if day == 0 || day > month_days {
        return None;
    } else if day < month_days {
        day += 1;
    } else if month < 12 {
        month += 1;
        day = 1;
    } else {
        year = year.checked_add(1)?;
        month = 1;
        day = 1;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

/// Parse one short all-digit normalized date component.
fn parse_decimal(value: &[u8]) -> Option<u32> {
    let mut result = 0_u32;
    // callers supply only bounded ASCII digit slices
    for byte in value {
        result = result
            .checked_mul(10)?
            .checked_add(u32::from(*byte - b'0'))?;
    }
    Some(result)
}

/// Return the exact proleptic Gregorian month length for one normalized year.
const fn days_in_month(year: u32, month: u32) -> Option<u32> {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 if leap => Some(29),
        2 => Some(28),
        _ => None,
    }
}

/// Format one reviewed Unix day as an ISO civil date.
fn format_day(day: i64) -> String {
    let (year, month, date) = civil_from_days(day);
    format!("{year:04}-{month:02}-{date:02}")
}

/// Convert Unix-epoch days to one proleptic Gregorian civil date.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let date = day_of_year - (153 * month_prime + 2) / 5 + 1;
    // convert the March-based month coordinate back to the civil month number
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, date)
}

/// Hide source loss without manufacturing a successful document.
fn source_unavailable(_: DirectionalScheduleSourceUnavailable) -> SnapshotLoadFailure {
    SnapshotLoadFailure::Unavailable
}

/// Retain the terminal adapter's unavailable versus integrity classification.
fn terminal_read_failure(failure: DirectionalScheduleTerminalReadFailure) -> SnapshotLoadFailure {
    match failure {
        DirectionalScheduleTerminalReadFailure::SourceUnavailable => {
            SnapshotLoadFailure::Unavailable
        }
        DirectionalScheduleTerminalReadFailure::Integrity => SnapshotLoadFailure::Integrity,
    }
}

/// Distinguish converter loss from malformed terminal records.
fn terminal_failure(
    error: TerminalProjectionError<DirectionalScheduleSourceUnavailable>,
) -> SnapshotLoadFailure {
    match error {
        TerminalProjectionError::HtmlToPlainText(_) => SnapshotLoadFailure::Unavailable,
        _ => SnapshotLoadFailure::Integrity,
    }
}
