//! shared ordinary public-read wire fragments

use crate::contract::WsfStatus;

use super::public_schedule_json::{ScheduleJsonWriter, ScheduleWireError};

/// Preserve the installed WSF status field order and optional-field presence.
pub(super) fn write_wsf_status(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // optional contract fields remain absent rather than becoming false
        if let Some(value) = status.core_ready {
            object.boolean("coreReady", value)?;
        }
        object.boolean("offline", status.offline)?;
        // an explicitly present false warmup flag remains visible
        if let Some(value) = status.warming {
            object.boolean("warming", value)?;
        }
        Ok(())
    })
}
