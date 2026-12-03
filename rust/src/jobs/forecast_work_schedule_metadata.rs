//! Bind detached forecast work schedules to their zero-copy read metadata view.

use super::{
    forecast_schedule_read_prepare::ForecastScheduleMetadata,
    forecast_worker_input::ForecastWorkSchedule,
};

impl ForecastScheduleMetadata for ForecastWorkSchedule {
    /// Borrow the detached work schedule key.
    fn key(&self) -> &str {
        &self.key
    }

    /// Borrow the detached departure terminal ID.
    fn terminal_id(&self) -> &str {
        &self.terminal_id
    }

    /// Borrow the detached arrival terminal ID.
    fn mate_id(&self) -> &str {
        &self.mate_id
    }

    /// Preserve detached source freshness.
    fn source_updated_at(&self) -> Option<Option<f64>> {
        self.source_updated_at
    }

    /// Return the detached slot count.
    fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// Return exact detached boundary slot times when present.
    fn boundary_slot_times(&self) -> Option<(f64, f64)> {
        self.slots
            .first()
            .zip(self.slots.last())
            .map(|(first, last)| (first.time, last.time))
    }

    /// Iterate exact detached slot times.
    fn slot_times(&self) -> impl ExactSizeIterator<Item = f64> + '_ {
        self.slots.iter().map(|slot| slot.time)
    }

    /// Iterate exact detached mate IDs.
    fn slot_mate_ids(&self) -> impl ExactSizeIterator<Item = &str> + '_ {
        self.slots.iter().map(|slot| slot.mate_id.as_str())
    }
}
