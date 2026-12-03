//! Serialize the already-ordered alert metadata JSON without constructing a second tree.

use crate::jobs::alert_metadata_normalization::AlertMetadataJsonValue;

use super::public_schedule_json::{ScheduleJsonWriter, ScheduleWireError};

/// Write the exact owned JSON projection using the shared scalar and object writer.
pub(super) fn write_alert_metadata_json(
    writer: &mut ScheduleJsonWriter,
    value: &AlertMetadataJsonValue,
) -> Result<(), ScheduleWireError> {
    match value {
        AlertMetadataJsonValue::Null => writer.null(),
        AlertMetadataJsonValue::Bool(value) => writer.boolean(*value),
        AlertMetadataJsonValue::Number(value) => writer.number(*value),
        AlertMetadataJsonValue::String(value) => writer.string(value),
        AlertMetadataJsonValue::Array(values) => writer.array(values, write_alert_metadata_json),
        AlertMetadataJsonValue::Object(value) => writer.object(|object| {
            // the source object already owns ECMAScript own-key order
            for (key, value) in value.entries() {
                object.field(key, |writer| write_alert_metadata_json(writer, value))?;
            }
            Ok(())
        }),
    }
}
