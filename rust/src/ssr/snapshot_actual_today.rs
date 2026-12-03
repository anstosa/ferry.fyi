//! Bind actual retained terminal, schedule, content, and WSF values to the Today loader.

use std::{collections::BTreeMap, rc::Rc};

use crate::{
    api::{
        public_content_read::PublicContent, public_schedule_service::PublicScheduleServiceResult,
    },
    contract,
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
};

use super::{
    snapshot_actual_schedule_read::{
        ActualScheduleProjectionGap, ActualScheduleProjectionRead, ActualScheduleRequiredField,
        ActualScheduleRequiredState, with_actual_schedule_projection,
    },
    snapshot_live_terminal_projection::{
        FrozenLiveTerminalProjection, LiveTerminalProjectionGap, capture_live_terminal_projection,
    },
    snapshot_notice_reads::SnapshotNoticesRead,
    snapshot_terminal_projection::HtmlToPlainTextOptions,
    snapshot_today::TodayWsfStatus,
    snapshot_today_loader::{
        TodayGroupRead, TodayGroupView, TodayPendingReads, TodayScheduleMalformedAvailable,
        TodayScheduleMalformedField, TodayScheduleMalformedState, TodayScheduleRead,
        TodaySettlement, TodaySnapshotServices, TodaySourceUnavailable,
        TodayTerminalProjectionView, TodayTerminalRead, TodayTerminalReadFailure,
        TodayTerminalSelectionIdentity,
    },
};
use crate::contract::TerminalPoint;

/// Own the two settled passive schedule results and their actual companion values.
pub struct ActualTodayGroup {
    pub current: PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
    pub next: PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
    pub notices: PublicContent,
    pub wsf: contract::WsfStatus,
}

impl TodayGroupRead for ActualTodayGroup {
    /// Borrow every actual child only while its adapter-owned storage remains alive.
    fn with_values<T>(&self, use_values: impl FnOnce(TodayGroupView<'_>) -> T) -> T {
        with_actual_schedule_projection(&self.current, |current| {
            with_actual_schedule_projection(&self.next, |next| {
                self.notices.with_notices(|notices| {
                    use_values(TodayGroupView {
                        current: today_schedule_read(current),
                        next: today_schedule_read(next),
                        notices,
                        wsf: TodayWsfStatus {
                            core_ready: self.wsf.core_ready,
                            offline: self.wsf.offline,
                            warming: self.wsf.warming,
                        },
                    })
                })
            })
        })
    }
}

/// Translate actual passive status and exact malformed available evidence.
fn today_schedule_read(read: ActualScheduleProjectionRead<'_>) -> TodayScheduleRead<'_> {
    match read {
        ActualScheduleProjectionRead::Available(value) => {
            TodayScheduleRead::Available(value.map_err(today_schedule_gap))
        }
        ActualScheduleProjectionRead::NotFound => TodayScheduleRead::NotFound,
        ActualScheduleProjectionRead::Refreshing => TodayScheduleRead::Refreshing,
        ActualScheduleProjectionRead::Warming => TodayScheduleRead::Warming,
    }
}

/// Keep the source field and state exact at the loader boundary.
const fn today_schedule_gap(gap: ActualScheduleProjectionGap) -> TodayScheduleMalformedAvailable {
    TodayScheduleMalformedAvailable {
        field: match gap.field {
            ActualScheduleRequiredField::CrossingDriveUpCapacity => {
                TodayScheduleMalformedField::CrossingDriveUpCapacity
            }
            ActualScheduleRequiredField::CrossingHasDriveUp => {
                TodayScheduleMalformedField::CrossingHasDriveUp
            }
            ActualScheduleRequiredField::CrossingHasReservations => {
                TodayScheduleMalformedField::CrossingHasReservations
            }
            ActualScheduleRequiredField::CrossingIsCancelled => {
                TodayScheduleMalformedField::CrossingIsCancelled
            }
            ActualScheduleRequiredField::CrossingTotalCapacity => {
                TodayScheduleMalformedField::CrossingTotalCapacity
            }
            ActualScheduleRequiredField::VesselVehicleCapacity => {
                TodayScheduleMalformedField::VesselVehicleCapacity
            }
        },
        slot_index: gap.slot_index,
        state: match gap.state {
            ActualScheduleRequiredState::Missing => TodayScheduleMalformedState::Missing,
            ActualScheduleRequiredState::Null => TodayScheduleMalformedState::Null,
        },
    }
}

/// Retain only selected actual handles and narrow identity strings from one directory read.
pub struct ActualTodayTerminalRead {
    mate: Option<FrozenLiveTerminalProjection>,
    mate_id: Option<String>,
    mate_ids: Vec<String>,
    terminal: Option<FrozenLiveTerminalProjection>,
    terminal_id: Option<String>,
}

impl ActualTodayTerminalRead {
    /// Freeze terminal five and its selected top-level mate during the directory read.
    pub fn capture<A>(
        cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        docks: &BTreeMap<String, TerminalPoint>,
        mut authority: A,
    ) -> Self
    where
        A: WsfBulletinNormalizationAuthority,
    {
        let terminal = cache.get("5").map(|terminal| {
            capture_live_terminal_projection(&terminal, docks.get("5").cloned(), &mut authority)
        });
        let terminal_id = terminal
            .as_ref()
            .map(|terminal| terminal.identity().id.to_owned());
        let mate_ids = terminal
            .as_ref()
            .map(|terminal| {
                terminal.with_mate_identities(|mates| {
                    mates
                        .iter()
                        .map(|mate| mate.id.to_owned())
                        .collect::<Vec<_>>()
                })
            })
            .unwrap_or_default();
        let mate_id = mate_ids
            .iter()
            .find(|id| id.as_str() == "10" || id.as_str() == "246")
            .or_else(|| mate_ids.first())
            .cloned();
        let mate = mate_id.as_deref().and_then(|id| {
            cache.get(id).map(|mate| {
                capture_live_terminal_projection(&mate, docks.get(id).cloned(), &mut authority)
            })
        });
        Self {
            mate,
            mate_id,
            mate_ids,
            terminal,
            terminal_id,
        }
    }
}

impl TodayTerminalRead for ActualTodayTerminalRead {
    /// Borrow only selected IDs before the caller starts companion effects.
    fn with_identity<T>(
        &self,
        use_identity: impl FnOnce(TodayTerminalSelectionIdentity<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure> {
        let (Some(terminal), Some(mate), Some(mate_id), Some(terminal_id)) = (
            &self.terminal,
            &self.mate,
            self.mate_id.as_deref(),
            self.terminal_id.as_deref(),
        ) else {
            return Ok(None);
        };
        // frozen raw identities must agree with the selection captured from terminal five
        if terminal_id != "5"
            || terminal.identity().id != terminal_id
            || mate.identity().id != mate_id
        {
            return Err(TodayTerminalReadFailure::Integrity);
        }
        let mate_ids = self.mate_ids.iter().map(String::as_str).collect::<Vec<_>>();
        Ok(Some(use_identity(TodayTerminalSelectionIdentity {
            mate_id,
            mate_ids: &mate_ids,
            terminal_id,
        })))
    }

    /// Build mate then terminal after group settlement, deferring shape gaps to final integrity.
    fn with_projected<T>(
        &self,
        use_values: impl FnOnce(TodayTerminalProjectionView<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure> {
        let (Some(terminal), Some(mate)) = (&self.terminal, &self.mate) else {
            return Ok(None);
        };
        let selected = mate
            .with_projection_source(|mate| {
                terminal.with_projection_source(|terminal| {
                    use_values(TodayTerminalProjectionView {
                        mate: mate.into_terminal_projection_source(),
                        terminal: terminal.into_terminal_projection_source(),
                    })
                })
            })
            .map_err(projection_failure)?
            .map_err(projection_failure)?;
        Ok(Some(selected))
    }
}

/// Malformed current held terminal state is integrity rather than public absence.
fn projection_failure(_: LiveTerminalProjectionGap) -> TodayTerminalReadFailure {
    TodayTerminalReadFailure::Integrity
}

/// Own the string request transferred to an actual started schedule operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActualTodayScheduleRequest {
    pub arriving_id: String,
    pub date: String,
    pub departing_id: String,
}

/// Runtime effects needed to execute the exact actual Today source group.
pub trait ActualTodaySourceEffects {
    type Authority: WsfBulletinNormalizationAuthority;
    type ScheduleRead;
    type WsfRead;
    type NoticesRead;
    type FailedDrain;
    type Error;

    /// Mint one terminal projection authority when the directory read starts.
    fn terminal_authority(&self) -> Result<Self::Authority, Self::Error>;

    /// Start one passive schedule read with owned exact request values.
    fn start_schedule(&self, request: ActualTodayScheduleRequest) -> Self::ScheduleRead;

    /// Start the actual WSF status read without waiting for either schedule.
    fn start_wsf(&self) -> Self::WsfRead;

    /// Start the actual public-content read after WSF start.
    fn start_notices(&self) -> Self::NoticesRead;

    /// Join only handles already started by the loader in source order.
    fn settle(
        &self,
        pending: TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>,
    ) -> TodaySettlement<ActualTodayGroup, Self::FailedDrain>;

    /// Transfer survivor custody without waiting or claiming source cancellation.
    fn retain_failed(&self, drain: Self::FailedDrain);

    /// Return the actual source process offset for the requested epoch.
    fn schedule_source_offset_minutes(&self, epoch_millis: i64) -> Result<i32, Self::Error>;

    /// Convert one reviewed terminal HTML field with installed options.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, Self::Error>;
}

/// Bind one actual terminal cache and source effect owner to the typed Today loader.
pub struct ActualTodaySnapshotServices<'a, E> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    effects: E,
}

impl<'a, E> ActualTodaySnapshotServices<'a, E> {
    /// Retain actual owners without beginning any source effect before admission.
    pub const fn new(
        cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        docks: &'a BTreeMap<String, TerminalPoint>,
        effects: E,
    ) -> Self {
        Self {
            cache,
            docks,
            effects,
        }
    }
}

impl<E> TodaySnapshotServices for ActualTodaySnapshotServices<'_, E>
where
    E: ActualTodaySourceEffects,
{
    type Terminals = ActualTodayTerminalRead;
    type Group = ActualTodayGroup;
    type ScheduleRead = E::ScheduleRead;
    type WsfRead = E::WsfRead;
    type NoticesRead = E::NoticesRead;
    type FailedDrain = E::FailedDrain;

    /// Capture the actual terminal-five selection before starting companion sources.
    fn read_terminals(&self) -> Result<Self::Terminals, TodaySourceUnavailable> {
        let authority = self
            .effects
            .terminal_authority()
            .map_err(|_| TodaySourceUnavailable)?;
        Ok(ActualTodayTerminalRead::capture(
            self.cache, self.docks, authority,
        ))
    }

    /// Start one owned passive schedule operation immediately.
    fn start_schedule(
        &self,
        request: super::snapshot_today::TodayScheduleRequest<'_>,
    ) -> Self::ScheduleRead {
        self.effects.start_schedule(ActualTodayScheduleRequest {
            arriving_id: request.arriving_id.to_owned(),
            date: request.date.to_owned(),
            departing_id: request.departing_id.to_owned(),
        })
    }

    /// Start WSF status independently after both schedule calls.
    fn start_wsf(&self) -> Self::WsfRead {
        self.effects.start_wsf()
    }

    /// Start public content independently after WSF status.
    fn start_notices(&self) -> Self::NoticesRead {
        self.effects.start_notices()
    }

    /// Settle only the four already-started handles into actual owned values.
    fn settle_today_group(
        &self,
        pending: TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>,
    ) -> TodaySettlement<Self::Group, Self::FailedDrain> {
        self.effects.settle(pending)
    }

    /// Delegate failed survivor custody to the actual runtime effect owner.
    fn retain_failed_today_group(&self, drain: Self::FailedDrain) {
        self.effects.retain_failed(drain);
    }

    /// Preserve the source process offset lookup without exposing its diagnostics.
    fn schedule_source_offset_minutes(
        &self,
        epoch_millis: i64,
    ) -> Result<i32, TodaySourceUnavailable> {
        self.effects
            .schedule_source_offset_minutes(epoch_millis)
            .map_err(|_| TodaySourceUnavailable)
    }

    /// Preserve installed conversion failure as source unavailability.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, TodaySourceUnavailable> {
        self.effects
            .html_to_plain_text(html, options)
            .map_err(|_| TodaySourceUnavailable)
    }
}

#[cfg(test)]
#[path = "snapshot_actual_today_tests.rs"]
mod tests;
