//! Assemble the complete typed Today snapshot for the existing Node renderer.

use super::{
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::RouteDefinition,
    snapshot_home::{HomeNotices, push_notice_source},
    snapshot_json::{OwnedValidatedSnapshot, SnapshotJsonError},
    snapshot_scalars::{MAX_JAVASCRIPT_DATE_MILLIS, ecmascript_iso, push_json_string},
    snapshot_schedule_projection::{
        NullableNumber, ProjectedScheduleResponse, push_projected_schedule_response,
    },
    snapshot_terminal_projection::{ProjectedTerminal, push_projected_terminal},
    snapshot_today::{TodayLoadPlan, TodayWsfStatus, validate_today_profile},
};

/// Preserve canonical typed schedule availability without fake empty schedules.
pub enum TodayScheduleData<'a> {
    Available(ProjectedScheduleResponse<'a>),
    NotFound,
    Refreshing,
    Warming,
}

/// Every source must be available as a typed value or an existing absence class.
pub struct TodayDocumentSources<'a> {
    pub current: TodayScheduleData<'a>,
    pub mate: &'a ProjectedTerminal<'a>,
    pub next: TodayScheduleData<'a>,
    pub notices: HomeNotices<'a>,
    pub terminal: &'a ProjectedTerminal<'a>,
    pub wsf: TodayWsfStatus,
}

/// Fail closed before incomplete or invalid data can enter renderer IPC.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayDocumentError {
    InvalidIdentity,
    InvalidObservedAt,
    InvalidSchedule,
    InvalidSnapshot(SnapshotJsonError),
    InvalidTerminal,
    InvalidSourceTimezone,
    SourceTimezoneUnavailable,
    TooLarge,
}

/// Produce the exact complete source envelope from the typed Today/cache inputs.
pub fn produce_today_document(
    route: &RouteDefinition,
    plan: &TodayLoadPlan<'_>,
    sources: TodayDocumentSources<'_>,
    mut source_offset_minutes: impl FnMut(i64) -> Result<i32, TodayDocumentError>,
) -> Result<OwnedValidatedSnapshot, TodayDocumentError> {
    let profile = validate_today_profile(route, plan.profile.host_profile)
        .map_err(|_| TodayDocumentError::InvalidIdentity)?;
    // do not combine a selected route with a mismatched host or terminal pair
    if profile != plan.profile
        || sources.terminal.identity.id != plan.terminal_id
        || sources.mate.identity.id != plan.mate_id
    {
        return Err(TodayDocumentError::InvalidIdentity);
    }
    let observed =
        ecmascript_iso(plan.fixed_clock_millis).ok_or(TodayDocumentError::InvalidObservedAt)?;
    let mut output = Vec::with_capacity(4096);
    push_document_prefix(&mut output, plan, &observed);
    push_value_source(&mut output, &observed, None);
    output.extend_from_slice(br#"{"mate":"#);
    push_projected_terminal(&mut output, sources.mate)
        .map_err(|_| TodayDocumentError::InvalidTerminal)?;
    check_frame(&output)?;
    output.extend_from_slice(br#","terminal":"#);
    push_projected_terminal(&mut output, sources.terminal)
        .map_err(|_| TodayDocumentError::InvalidTerminal)?;
    check_frame(&output)?;
    output.extend_from_slice(br#"}},"schedule":"#);
    push_schedule_source(
        &mut output,
        &observed,
        sources.current,
        &mut source_offset_minutes,
    )?;
    check_frame(&output)?;
    output.extend_from_slice(br#","nextSchedule":"#);
    push_schedule_source(
        &mut output,
        &observed,
        sources.next,
        &mut source_offset_minutes,
    )?;
    check_frame(&output)?;
    output.extend_from_slice(br#","wsf":"#);
    push_wsf_source(&mut output, &observed, sources.wsf);
    output.extend_from_slice(br#","notices":{"outcome":"#);
    push_notice_source(&mut output, &observed, sources.notices);
    output.extend_from_slice(br#"},"version":6}"#);
    check_frame(&output)?;
    OwnedValidatedSnapshot::from_json(output).map_err(TodayDocumentError::InvalidSnapshot)
}

/// Keep output within the existing renderer payload limit before scanning or IPC.
fn check_frame(output: &[u8]) -> Result<(), TodayDocumentError> {
    // stop appending other sources as soon as one is already too large
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(TodayDocumentError::TooLarge);
    }
    Ok(())
}

/// Emit the exact canonical host metadata used by the current Today loader.
fn push_document_prefix(output: &mut Vec<u8>, plan: &TodayLoadPlan<'_>, observed: &str) {
    let profile = plan.profile;
    let (indexability, robots) = match profile.metadata.indexable {
        true => ("indexable", "index,follow"),
        false => ("noindex", "noindex,follow"),
    };
    output.extend_from_slice(br#"{"canonicalHost":"#);
    push_json_string(output, profile.canonical_host);
    output.extend_from_slice(br#","canonicalPath":"#);
    push_json_string(output, profile.canonical_path);
    output.extend_from_slice(br#","hostProfile":"#);
    push_json_string(output, profile.canonical_host);
    output.extend_from_slice(br#","indexability":"#);
    push_json_string(output, indexability);
    output.extend_from_slice(br#","metadata":{"canonicalPath":"#);
    push_json_string(output, profile.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(output, profile.metadata.description);
    output.extend_from_slice(br#","robots":"#);
    push_json_string(output, robots);
    output.extend_from_slice(br#","title":"#);
    push_json_string(output, profile.metadata.title);
    output.extend_from_slice(br#"},"normalizedUrl":{"path":"#);
    push_json_string(output, profile.normalized_path);
    output.extend_from_slice(br#","query":{}},"renderedAt":"#);
    push_json_string(output, observed);
    output.extend_from_slice(br#","routeId":"today","routeParams":{},"sources":{"route":"#);
}

/// Start a value outcome, leaving its one typed payload to the owning writer.
fn push_value_source(output: &mut Vec<u8>, observed: &str, updated: Option<&str>) {
    output.extend_from_slice(br#"{"outcome":"value","observedAt":"#);
    push_json_string(output, observed);
    output.extend_from_slice(br#","sourceUpdatedAt":"#);
    match updated {
        Some(date) => push_json_string(output, date),
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","value":"#);
}

/// Serialize one complete schedule or its exact existing absence envelope.
pub(super) fn push_schedule_source(
    output: &mut Vec<u8>,
    observed: &str,
    schedule: TodayScheduleData<'_>,
    source_offset_minutes: &mut impl FnMut(i64) -> Result<i32, TodayDocumentError>,
) -> Result<(), TodayDocumentError> {
    let (outcome, reason) = match schedule {
        TodayScheduleData::Available(value) => {
            let updated =
                schedule_source_update(value.schedule.source_updated_at, source_offset_minutes)?;
            push_value_source(output, observed, updated.as_deref());
            push_projected_schedule_response(output, &value)
                .map_err(|_| TodayDocumentError::InvalidSchedule)?;
            output.push(b'}');
            return Ok(());
        }
        TodayScheduleData::NotFound => ("authoritatively-unavailable", "source-unavailable"),
        TodayScheduleData::Refreshing => ("transiently-unavailable", "refreshing"),
        TodayScheduleData::Warming => ("transiently-unavailable", "warming"),
    };
    output.extend_from_slice(br#"{"outcome":"#);
    push_json_string(output, outcome);
    output.extend_from_slice(br#","observedAt":"#);
    push_json_string(output, observed);
    output.extend_from_slice(br#","reason":"#);
    push_json_string(output, reason);
    output.extend_from_slice(br#","sourceUpdatedAt":null}"#);
    Ok(())
}

/// Match Luxon fromSeconds/toUTC for numeric source timestamps, not request clocks.
pub(super) fn schedule_source_update(
    updated: Option<NullableNumber>,
    source_offset_minutes: &mut impl FnMut(i64) -> Result<i32, TodayDocumentError>,
) -> Result<Option<String>, TodayDocumentError> {
    let Some(NullableNumber::Number(seconds)) = updated else {
        return Ok(None);
    };
    let milliseconds = seconds * 1000.0;
    let limit = MAX_JAVASCRIPT_DATE_MILLIS as f64;
    // the UTC conversion needs a valid UTC civil coordinate even if the local constructor succeeds
    if milliseconds.abs() > limit || !milliseconds.is_finite() {
        return Ok(None);
    }
    const MAX_ZONE_MINUTES: i32 = 24 * 60;
    // away from TimeClip edges every supported system offset produces a valid local date
    if milliseconds.abs() > limit - f64::from(MAX_ZONE_MINUTES) * 60_000.0 {
        let minutes = source_offset_minutes(milliseconds as i64)?;
        // refuse an unreviewed offset rather than substituting UTC
        if !(-MAX_ZONE_MINUTES..=MAX_ZONE_MINUTES).contains(&minutes) {
            return Err(TodayDocumentError::InvalidSourceTimezone);
        }
        // Luxon constructs in its default zone before converting to UTC
        if (milliseconds + f64::from(minutes) * 60_000.0).abs() > limit {
            return Ok(None);
        }
    }
    Ok(ecmascript_iso(milliseconds as i64))
}

/// Preserve the current WSF status field order, including genuine missing flags.
pub(super) fn push_wsf_source(output: &mut Vec<u8>, observed: &str, wsf: TodayWsfStatus) {
    push_value_source(output, observed, None);
    output.push(b'{');
    // the canonical server constructs coreReady before offline
    if let Some(ready) = wsf.core_ready {
        output.extend_from_slice(br#""coreReady":"#);
        push_bool(output, ready);
        output.push(b',');
    }
    output.extend_from_slice(br#""offline":"#);
    push_bool(output, wsf.offline);
    // warming is independently omitted, never replaced with null
    if let Some(warming) = wsf.warming {
        output.extend_from_slice(br#","warming":"#);
        push_bool(output, warming);
    }
    output.extend_from_slice(b"}}");
}

/// Emit one JSON boolean without allocating.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    output.extend_from_slice(if value { b"true" } else { b"false" });
}
