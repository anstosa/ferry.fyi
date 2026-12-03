//! Canonical Today/status snapshot orchestration before route payload serialization.

use super::{
    document_cache::HostProfile,
    pacific_projection::offset_at_utc,
    route_match::{FixedMetadata, PublicSsrSourceKey, ROUTES, RouteDefinition},
};
use std::collections::HashSet;

const SECONDS_PER_DAY: i64 = 86_400;

pub use super::pacific_projection::{
    REVIEWED_END_MILLIS as REVIEWED_PACIFIC_END_MILLIS,
    REVIEWED_START_MILLIS as REVIEWED_PACIFIC_START_MILLIS,
};

pub const TODAY_SOURCE_ORDER: [PublicSsrSourceKey; 5] = [
    PublicSsrSourceKey::Route,
    PublicSsrSourceKey::Schedule,
    PublicSsrSourceKey::NextSchedule,
    PublicSsrSourceKey::Wsf,
    PublicSsrSourceKey::Notices,
];

pub const TODAY_GROUP_EFFECT_ORDER: [TodayGroupEffect; 4] = [
    TodayGroupEffect::CurrentSchedule,
    TodayGroupEffect::NextSchedule,
    TodayGroupEffect::Wsf,
    TodayGroupEffect::Notices,
];

/// retain only terminal identities required before public route projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodayTerminalIdentity<'a> {
    pub id: &'a str,
    pub mate_ids: &'a [&'a str],
}

/// exact host-owned metadata and normalized route path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodayDocumentProfile {
    pub canonical_host: &'static str,
    pub canonical_path: &'static str,
    pub host_profile: HostProfile,
    pub metadata: FixedMetadata,
    pub normalized_path: &'static str,
}

/// one canonical schedule service request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodayScheduleRequest<'a> {
    pub arriving_id: &'a str,
    pub date: &'a str,
    pub departing_id: &'a str,
}

/// immutable terminal, mate, clock, and request arguments selected before effects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TodayLoadPlan<'a> {
    pub fixed_clock_millis: i64,
    pub mate_id: &'a str,
    pub next_service_day: String,
    pub profile: TodayDocumentProfile,
    pub service_day: String,
    pub terminal_id: &'a str,
}

impl<'a> TodayLoadPlan<'a> {
    /// borrow the current service-day request.
    pub fn current_schedule_request(&self) -> TodayScheduleRequest<'_> {
        TodayScheduleRequest {
            arriving_id: self.mate_id,
            date: &self.service_day,
            departing_id: self.terminal_id,
        }
    }

    /// borrow the following service-day request.
    pub fn next_schedule_request(&self) -> TodayScheduleRequest<'_> {
        TodayScheduleRequest {
            arriving_id: self.mate_id,
            date: &self.next_service_day,
            departing_id: self.terminal_id,
        }
    }
}

/// identify each effect started together after terminal selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayGroupEffect {
    CurrentSchedule,
    NextSchedule,
    Wsf,
    Notices,
}

/// statuses exposed by the canonical public schedule service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayScheduleStatus {
    Available,
    NotFound,
    Refreshing,
    Warming,
}

/// exact transient reasons admitted to Today schedule outcomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodayTransientReason {
    Refreshing,
    Warming,
}

/// source outcome class selected after all grouped effects settle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodaySourceOutcome {
    AuthoritativelyUnavailable,
    Empty,
    TransientlyUnavailable(TodayTransientReason),
    Value,
}

/// retain the public WSF status fields without inventing defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodayWsfStatus {
    pub core_ready: Option<bool>,
    pub offline: bool,
    pub warming: Option<bool>,
}

/// retain only the fields that determine the canonical notices outcome.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodayNoticesState {
    pub announcement_count: usize,
    pub maintenance_enabled: bool,
    pub maintenance_message_empty: bool,
}

/// require every concurrently loaded Today source before outcome composition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodaySettledGroup {
    pub current_schedule: TodayScheduleStatus,
    pub next_schedule: TodayScheduleStatus,
    pub notices: TodayNoticesState,
    pub wsf: TodayWsfStatus,
}

/// retain exact source outcome order plus the settled public WSF value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TodaySourcePlan {
    pub next_schedule: TodaySourceOutcome,
    pub notices: TodaySourceOutcome,
    pub route: TodaySourceOutcome,
    pub schedule: TodaySourceOutcome,
    pub wsf: TodayWsfStatus,
}

impl TodaySourcePlan {
    /// expose the source outcomes in canonical insertion order.
    pub fn ordered_outcomes(
        &self,
    ) -> [(PublicSsrSourceKey, TodaySourceOutcome); TODAY_SOURCE_ORDER.len()] {
        [
            (PublicSsrSourceKey::Route, self.route),
            (PublicSsrSourceKey::Schedule, self.schedule),
            (PublicSsrSourceKey::NextSchedule, self.next_schedule),
            (PublicSsrSourceKey::Wsf, TodaySourceOutcome::Value),
            (PublicSsrSourceKey::Notices, self.notices),
        ]
    }
}

/// fail closed when canonical Today lookup or Pacific time evidence is absent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TodaySnapshotPlanError {
    DuplicateTerminalId,
    InvalidRoutePolicy,
    MissingMate,
    MissingMateIdentity,
    MissingTerminal,
    OutsideReviewedPacificRange,
}

/// select canonical Today identities and fixed Pacific service dates.
pub fn plan_today_load<'a>(
    route: &RouteDefinition,
    host: HostProfile,
    fixed_clock_millis: i64,
    terminals: &'a [TodayTerminalIdentity<'a>],
) -> Result<TodayLoadPlan<'a>, TodaySnapshotPlanError> {
    let profile = validate_today_profile(route, host)?;
    let mut ids = HashSet::with_capacity(terminals.len());
    // a record-shaped terminal store cannot contain duplicate properties
    for terminal in terminals {
        // reject an ambiguous typed store instead of choosing one duplicate
        if !ids.insert(terminal.id) {
            return Err(TodaySnapshotPlanError::DuplicateTerminalId);
        }
    }
    let terminal = terminals
        .iter()
        .find(|terminal| terminal.id == "5")
        .ok_or(TodaySnapshotPlanError::MissingTerminal)?;
    let mate_id = terminal
        .mate_ids
        .iter()
        .copied()
        .find(|id| *id == "10" || *id == "246")
        .or_else(|| terminal.mate_ids.first().copied())
        .ok_or(TodaySnapshotPlanError::MissingMateIdentity)?;
    let mate = terminals
        .iter()
        .find(|terminal| terminal.id == mate_id)
        .ok_or(TodaySnapshotPlanError::MissingMate)?;
    let (service_day, next_service_day) = pacific_service_days(fixed_clock_millis)?;
    Ok(TodayLoadPlan {
        fixed_clock_millis,
        mate_id: mate.id,
        next_service_day,
        profile,
        service_day,
        terminal_id: terminal.id,
    })
}

/// map the all-settled effect group to exact public source outcome classes.
pub fn compose_today_sources(group: TodaySettledGroup) -> TodaySourcePlan {
    // empty notices require all three canonical absence conditions
    let notices = if group.notices.announcement_count == 0
        && !group.notices.maintenance_enabled
        && group.notices.maintenance_message_empty
    {
        TodaySourceOutcome::Empty
    } else {
        TodaySourceOutcome::Value
    };
    TodaySourcePlan {
        next_schedule: schedule_outcome(group.next_schedule),
        notices,
        route: TodaySourceOutcome::Value,
        schedule: schedule_outcome(group.current_schedule),
        wsf: group.wsf,
    }
}

/// validate the exact generated route and select its host metadata.
pub(super) fn validate_today_profile(
    route: &RouteDefinition,
    host: HostProfile,
) -> Result<TodayDocumentProfile, TodaySnapshotPlanError> {
    let canonical = ROUTES
        .iter()
        .find(|candidate| candidate.id == "today")
        .ok_or(TodaySnapshotPlanError::InvalidRoutePolicy)?;
    // all route fields and source order are identity-bearing
    if route != canonical || route.required_sources != TODAY_SOURCE_ORDER {
        return Err(TodaySnapshotPlanError::InvalidRoutePolicy);
    }
    let (canonical_host, metadata) = match host {
        HostProfile::FerryFyi => (
            "ferry.fyi",
            canonical
                .ferry_metadata
                .ok_or(TodaySnapshotPlanError::InvalidRoutePolicy)?,
        ),
        HostProfile::HowManyBoatsToday => (
            "howmanyboats.today",
            canonical
                .status_metadata
                .ok_or(TodaySnapshotPlanError::InvalidRoutePolicy)?,
        ),
    };
    Ok(TodayDocumentProfile {
        canonical_host,
        canonical_path: metadata.canonical_path,
        host_profile: host,
        metadata,
        normalized_path: metadata.canonical_path,
    })
}

/// map one public schedule status without collapsing transient reasons.
const fn schedule_outcome(status: TodayScheduleStatus) -> TodaySourceOutcome {
    match status {
        TodayScheduleStatus::Available => TodaySourceOutcome::Value,
        TodayScheduleStatus::NotFound => TodaySourceOutcome::AuthoritativelyUnavailable,
        TodayScheduleStatus::Refreshing => {
            TodaySourceOutcome::TransientlyUnavailable(TodayTransientReason::Refreshing)
        }
        TodayScheduleStatus::Warming => {
            TodaySourceOutcome::TransientlyUnavailable(TodayTransientReason::Warming)
        }
    }
}

/// resolve current and following service-day IDs through pinned Pacific transitions.
fn pacific_service_days(epoch_millis: i64) -> Result<(String, String), TodaySnapshotPlanError> {
    // reject instants outside the reviewed TZif projection
    if !(REVIEWED_PACIFIC_START_MILLIS..REVIEWED_PACIFIC_END_MILLIS).contains(&epoch_millis) {
        return Err(TodaySnapshotPlanError::OutsideReviewedPacificRange);
    }
    let utc_seconds = epoch_millis.div_euclid(1_000);
    let local_seconds = utc_seconds + i64::from(offset_at_utc(utc_seconds));
    let local_day = local_seconds.div_euclid(SECONDS_PER_DAY);
    let local_hour = local_seconds.rem_euclid(SECONDS_PER_DAY) / 3_600;
    // the WSF service day changes at 03:00 local Pacific time
    let service_day = if local_hour < 3 {
        local_day - 1
    } else {
        local_day
    };
    Ok((format_day(service_day), format_day(service_day + 1)))
}

/// format one reviewed Unix day as an ISO civil date.
fn format_day(day: i64) -> String {
    let (year, month, date) = civil_from_days(day);
    format!("{year:04}-{month:02}-{date:02}")
}

/// convert Unix-epoch days to a proleptic Gregorian civil date.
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
    // map the March-based month index back to the civil calendar
    let month = month_prime
        + match month_prime < 10 {
            true => 3,
            false => -9,
        };
    year += i64::from(month <= 2);
    (year, month, date)
}
