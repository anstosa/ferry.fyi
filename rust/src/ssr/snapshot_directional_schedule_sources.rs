//! Assemble held source bytes for canonical directional schedule routes.

use super::{
    canonical_resolver::is_exact_terminal_ad_binding,
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, PublicSsrSourceKey, RouteView,
        StaticTerminalResolver, classify_public_route_pure,
    },
    snapshot_camera_route_sources::{CameraRouteSourcesError, push_ad_source, push_route_source},
    snapshot_home::{HomeNotices, HomeSelectedAd, push_notice_source},
    snapshot_scalars::{ecmascript_iso, push_json_string},
    snapshot_terminal_projection::{ProjectedTerminal, TerminalProjectionError, push_bulletins},
    snapshot_today::TodayWsfStatus,
    snapshot_today_document::{
        TodayDocumentError, TodayScheduleData, push_schedule_source, push_wsf_source,
    },
};
use std::convert::Infallible;

const SCHEDULE_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Ad,
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::Schedule,
    PublicSsrSourceKey::NextSchedule,
    PublicSsrSourceKey::Wsf,
    PublicSsrSourceKey::Bulletins,
    PublicSsrSourceKey::Notices,
];

/// Complete settled inputs from one admitted directional schedule load.
pub struct DirectionalScheduleSourcesInput<'a> {
    pub ad: HomeSelectedAd<'a>,
    pub current: TodayScheduleData<'a>,
    pub mate: &'a ProjectedTerminal<'a>,
    pub next: TodayScheduleData<'a>,
    pub notices: HomeNotices<'a>,
    pub observed_at_millis: i64,
    pub plan: &'a PublicDocumentPlan,
    pub terminal: &'a ProjectedTerminal<'a>,
    pub wsf: TodayWsfStatus,
}

/// Retain only the complete exact source object bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectionalScheduleSources {
    json: Vec<u8>,
}

impl DirectionalScheduleSources {
    /// Borrow the complete source object for later snapshot assembly.
    pub fn json(&self) -> &[u8] {
        &self.json
    }

    /// Release the source object after a higher producer takes custody.
    pub fn into_json(self) -> Vec<u8> {
        self.json
    }
}

/// Fail closed on direction, ad, scalar, schedule or bulletin drift.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectionalScheduleSourcesError {
    InvalidAdBinding,
    InvalidIdentity,
    InvalidObservedAt,
    InvalidRoute(CameraRouteSourcesError),
    InvalidSchedule(TodayDocumentError),
    InvalidTerminal(TerminalProjectionError<Infallible>),
    TooLarge,
}

impl From<CameraRouteSourcesError> for DirectionalScheduleSourcesError {
    /// Preserve the accepted route writer's typed rejection.
    fn from(value: CameraRouteSourcesError) -> Self {
        Self::InvalidRoute(value)
    }
}

impl From<TodayDocumentError> for DirectionalScheduleSourcesError {
    /// Preserve the accepted schedule writer's typed rejection.
    fn from(value: TodayDocumentError) -> Self {
        Self::InvalidSchedule(value)
    }
}

impl From<TerminalProjectionError<Infallible>> for DirectionalScheduleSourcesError {
    /// Preserve the accepted bulletin writer's typed rejection.
    fn from(value: TerminalProjectionError<Infallible>) -> Self {
        Self::InvalidTerminal(value)
    }
}

/// Build route through notices in the live schedule loader's insertion order.
///
/// This pure projection binds available rows to the selected direction. A later
/// typed loader must bind their dates to its two retained Pacific-day requests.
pub fn project_directional_schedule_sources(
    input: DirectionalScheduleSourcesInput<'_>,
    mut source_offset_minutes: impl FnMut(i64) -> Result<i32, TodayDocumentError>,
) -> Result<DirectionalScheduleSources, DirectionalScheduleSourcesError> {
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(DirectionalScheduleSourcesError::InvalidObservedAt)?;
    validate_identity(&input)?;
    let mut json = Vec::with_capacity(16_384);
    push_route_source(&mut json, &observed_at, input.mate, input.terminal)?;
    push_ad_source(&mut json, &observed_at, input.ad);
    check_frame(&json)?;
    json.extend_from_slice(br#","schedule":"#);
    push_schedule_source(
        &mut json,
        &observed_at,
        input.current,
        &mut source_offset_minutes,
    )?;
    check_frame(&json)?;
    json.extend_from_slice(br#","nextSchedule":"#);
    push_schedule_source(
        &mut json,
        &observed_at,
        input.next,
        &mut source_offset_minutes,
    )?;
    check_frame(&json)?;
    json.extend_from_slice(br#","wsf":"#);
    push_wsf_source(&mut json, &observed_at, input.wsf);
    json.extend_from_slice(br#","bulletins":"#);
    push_bulletin_source(&mut json, &observed_at, input.terminal)?;
    json.extend_from_slice(br#","notices":{"outcome":"#);
    push_notice_source(&mut json, &observed_at, input.notices);
    json.push(b'}');
    check_frame(&json)?;
    Ok(DirectionalScheduleSources { json })
}

/// Validate canonical route, selected direction and effective ad before writing.
fn validate_identity(
    input: &DirectionalScheduleSourcesInput<'_>,
) -> Result<(), DirectionalScheduleSourcesError> {
    let matched = &input.plan.matched;
    // reject adjacent route families before replaying their canonical matcher
    if !matches!(matched.route.id, "terminal-schedule" | "mate-schedule") {
        return Err(DirectionalScheduleSourcesError::InvalidIdentity);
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
    // exact eligible replay binds generated route, params, query and canonical path
    let exact = matches!(replay, CanonicalResolution::Eligible(expected) if &expected == matched);
    let cardinality_matches = match matched.route.id {
        "terminal-schedule" => {
            input.terminal.mates.len() == 1 && matched.params.mate_slug.is_none()
        }
        "mate-schedule" => input.terminal.mates.len() > 1 && matched.params.mate_slug.is_some(),
        _ => false,
    };
    // one admitted schedule source set owns one exact selected terminal direction
    if input.plan.host != HostProfile::FerryFyi
        || !exact
        || !cardinality_matches
        || matched.route.view != Some(RouteView::Schedule)
        || matched.route.required_sources != SCHEDULE_SOURCES
        || input.terminal.identity.id == input.mate.identity.id
        || !input
            .terminal
            .mates
            .iter()
            .any(|identity| identity.id == input.mate.identity.id)
        || !schedule_direction_matches(
            &input.current,
            input.terminal.identity.id,
            input.mate.identity.id,
        )
        || !schedule_direction_matches(
            &input.next,
            input.terminal.identity.id,
            input.mate.identity.id,
        )
    {
        return Err(DirectionalScheduleSourcesError::InvalidIdentity);
    }
    let Some(binding) = input.plan.ad_placement_binding.as_ref() else {
        return Err(DirectionalScheduleSourcesError::InvalidAdBinding);
    };
    let route = &binding.route_identity;
    // canonical placement grammar and held direction must remain identical
    if !is_exact_terminal_ad_binding(matched, binding)
        || route.departure_terminal_id.as_deref() != Some(input.terminal.identity.id)
        || route.arrival_terminal_id.as_deref() != Some(input.mate.identity.id)
        || input.ad.placement_key != binding.placement_key
        || input
            .ad
            .creative
            .is_some_and(|creative| creative.placement_key != binding.placement_key)
    {
        return Err(DirectionalScheduleSourcesError::InvalidAdBinding);
    }
    Ok(())
}

/// Available schedules must describe the exact selected route direction.
fn schedule_direction_matches(
    schedule: &TodayScheduleData<'_>,
    terminal_id: &str,
    mate_id: &str,
) -> bool {
    // absence outcomes carry no fabricated directional payload
    match schedule {
        TodayScheduleData::Available(value) => {
            value.schedule.terminal_id == terminal_id && value.schedule.mate_id == mate_id
        }
        TodayScheduleData::NotFound
        | TodayScheduleData::Refreshing
        | TodayScheduleData::Warming => true,
    }
}

/// Append the selected departure terminal bulletin source in original order.
fn push_bulletin_source(
    output: &mut Vec<u8>,
    observed_at: &str,
    terminal: &ProjectedTerminal<'_>,
) -> Result<(), TerminalProjectionError<Infallible>> {
    let outcome = if terminal.bulletins.is_empty() {
        "empty"
    } else {
        "value"
    };
    output.extend_from_slice(br#"{"outcome":"#);
    push_json_string(output, outcome);
    output.extend_from_slice(br#","observedAt":"#);
    push_json_string(output, observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":"#);
    push_bulletins(output, terminal.bulletins)?;
    output.push(b'}');
    Ok(())
}

/// Stop composition as soon as the existing renderer frame limit is exceeded.
fn check_frame(output: &[u8]) -> Result<(), DirectionalScheduleSourcesError> {
    // later sources cannot make an oversized prefix safe again
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(DirectionalScheduleSourcesError::TooLarge);
    }
    Ok(())
}
