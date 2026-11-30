//! Borrow one settled actual directional schedule group without escaping adapter storage.

use std::rc::Rc;

use crate::{
    api::{
        public_content_read::PublicContent, public_schedule_service::PublicScheduleServiceResult,
    },
    contract,
    jobs::wsf_public_schedule_record::WsfPublicScheduleRecord,
};

use super::{
    snapshot_actual_schedule_read::{
        ActualScheduleProjectionGap, ActualScheduleProjectionRead, with_actual_schedule_projection,
    },
    snapshot_directional_schedule_loader::{
        DirectionalScheduleGroupRead, DirectionalScheduleGroupView,
        DirectionalScheduleMalformedAvailable, DirectionalScheduleMalformedField,
        DirectionalScheduleMalformedState, DirectionalScheduleRead,
    },
    snapshot_notice_reads::SnapshotNoticesRead,
    snapshot_today::TodayWsfStatus,
};

/// Own both passive schedule publications and the actual settled companion sources.
pub struct ActualDirectionalScheduleGroup {
    pub current: PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
    pub next: PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
    pub notices: PublicContent,
    pub wsf: contract::WsfStatus,
}

impl DirectionalScheduleGroupRead for ActualDirectionalScheduleGroup {
    /// Borrow narrow schedule projections and notices only while their adapter vectors live.
    fn with_values<T>(&self, use_values: impl FnOnce(DirectionalScheduleGroupView<'_>) -> T) -> T {
        with_actual_schedule_projection(&self.current, |current| {
            with_actual_schedule_projection(&self.next, |next| {
                self.notices.with_notices(|notices| {
                    use_values(DirectionalScheduleGroupView {
                        current: directional_read(current),
                        next: directional_read(next),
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

/// Translate the actual adapter status without collapsing an available projection gap.
fn directional_read(read: ActualScheduleProjectionRead<'_>) -> DirectionalScheduleRead<'_> {
    match read {
        ActualScheduleProjectionRead::Available(value) => {
            DirectionalScheduleRead::Available(value.map_err(directional_malformed_available))
        }
        ActualScheduleProjectionRead::NotFound => DirectionalScheduleRead::NotFound,
        ActualScheduleProjectionRead::Refreshing => DirectionalScheduleRead::Refreshing,
        ActualScheduleProjectionRead::Warming => DirectionalScheduleRead::Warming,
    }
}

/// Translate the exact actual gap into the loader-facing typed integrity marker.
const fn directional_malformed_available(
    gap: ActualScheduleProjectionGap,
) -> DirectionalScheduleMalformedAvailable {
    DirectionalScheduleMalformedAvailable {
        field: match gap.field {
            super::snapshot_actual_schedule_read::ActualScheduleRequiredField::CrossingDriveUpCapacity => {
                DirectionalScheduleMalformedField::CrossingDriveUpCapacity
            }
            super::snapshot_actual_schedule_read::ActualScheduleRequiredField::CrossingHasDriveUp => {
                DirectionalScheduleMalformedField::CrossingHasDriveUp
            }
            super::snapshot_actual_schedule_read::ActualScheduleRequiredField::CrossingHasReservations => {
                DirectionalScheduleMalformedField::CrossingHasReservations
            }
            super::snapshot_actual_schedule_read::ActualScheduleRequiredField::CrossingIsCancelled => {
                DirectionalScheduleMalformedField::CrossingIsCancelled
            }
            super::snapshot_actual_schedule_read::ActualScheduleRequiredField::CrossingTotalCapacity => {
                DirectionalScheduleMalformedField::CrossingTotalCapacity
            }
            super::snapshot_actual_schedule_read::ActualScheduleRequiredField::VesselVehicleCapacity => {
                DirectionalScheduleMalformedField::VesselVehicleCapacity
            }
        },
        slot_index: gap.slot_index,
        state: match gap.state {
            super::snapshot_actual_schedule_read::ActualScheduleRequiredState::Missing => {
                DirectionalScheduleMalformedState::Missing
            }
            super::snapshot_actual_schedule_read::ActualScheduleRequiredState::Null => {
                DirectionalScheduleMalformedState::Null
            }
        },
    }
}

#[cfg(test)]
#[path = "snapshot_actual_directional_schedule_group_tests.rs"]
mod tests;
