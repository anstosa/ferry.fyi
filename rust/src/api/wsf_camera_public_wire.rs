//! Serialize retained Camera publications without requiring a complete provider record.

use crate::jobs::{
    wsf_camera_model_cache::WsfCameraHandle,
    wsf_camera_refresh::{
        CameraImageRecord, CameraLocationRecord, CameraOwnerRecord, CameraPatchField,
        ConfiguredCameraRecord, WsfCameraOwnerUrl,
    },
};

use super::public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError};

/// Encode one current Camera model using Camera.serialize's exact source property order.
pub fn encode_wsf_camera_public_wire(
    camera: &WsfCameraHandle,
) -> Result<Vec<u8>, ScheduleWireError> {
    let publication = camera.publication();
    let mut writer = ScheduleJsonWriter::new();
    write_wsf_camera_publication(&mut writer, &publication)?;
    Ok(writer.finish())
}

/// Emit one retained partial Camera publication into an existing aggregate response buffer.
pub(super) fn write_wsf_camera_publication(
    writer: &mut ScheduleJsonWriter,
    publication: &ConfiguredCameraRecord,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        nullable_integer(object, "carCapacity", &publication.car_capacity)?;
        nullable_integer(object, "carsToBoat", &publication.cars_to_boat)?;
        object.string("id", &publication.id)?;
        patch_field(object, "image", &publication.image, |object, key, image| {
            object.field(key, |writer| write_image(writer, image))
        })?;
        patch_field(
            object,
            "isActive",
            &publication.is_active,
            |object, key, active| object.boolean(key, *active),
        )?;
        patch_field(
            object,
            "location",
            &publication.location,
            |object, key, location| object.field(key, |writer| write_location(writer, location)),
        )?;
        integer(
            object,
            "orderFromTerminal",
            &publication.order_from_terminal,
        )?;
        nullable_owner(object, "owner", &publication.owner)?;
        patch_field(
            object,
            "terminalId",
            &publication.terminal_id,
            |object, key, terminal_id| object.string(key, terminal_id),
        )?;
        patch_field(object, "title", &publication.title, |object, key, title| {
            object.string(key, title)
        })?;
        Ok(())
    })
}

/// Preserve the source image object's original URL, width and height key order.
fn write_image(
    writer: &mut ScheduleJsonWriter,
    image: &CameraImageRecord,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("url", &image.url)?;
        object.number("width", image.width)?;
        object.number("height", image.height)?;
        Ok(())
    })
}

/// Preserve the source coordinate object's latitude then longitude key order.
fn write_location(
    writer: &mut ScheduleJsonWriter,
    location: &CameraLocationRecord,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number("latitude", location.latitude)?;
        object.number("longitude", location.longitude)?;
        Ok(())
    })
}

/// Preserve missing, explicit null, and present owner URL properties.
fn write_owner(
    writer: &mut ScheduleJsonWriter,
    owner: &CameraOwnerRecord,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("name", &owner.name)?;
        // a missing source property becomes undefined and is omitted on the wire
        match &owner.url {
            WsfCameraOwnerUrl::Absent => {}
            WsfCameraOwnerUrl::Null => object.null("url")?,
            WsfCameraOwnerUrl::Value(url) => object.string("url", url)?,
        }
        Ok(())
    })
}

/// Omit an absent patch or delegate a present Camera property value.
fn patch_field<T>(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    field: &CameraPatchField<T>,
    write: impl FnOnce(&mut ScheduleJsonObject<'_>, &'static str, &T) -> Result<(), ScheduleWireError>,
) -> Result<(), ScheduleWireError> {
    match field {
        CameraPatchField::Absent => Ok(()),
        CameraPatchField::Value(value) => write(object, key, value),
    }
}

/// Serialize a present integer as the original JavaScript number.
fn integer(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    field: &CameraPatchField<i64>,
) -> Result<(), ScheduleWireError> {
    patch_field(object, key, field, |object, key, value| {
        object.number(key, *value as f64)
    })
}

/// Distinguish an absent capacity property from explicit null and a numeric value.
fn nullable_integer(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    field: &CameraPatchField<Option<i64>>,
) -> Result<(), ScheduleWireError> {
    patch_field(object, key, field, |object, key, value| {
        // JSON.stringify retains a present null property rather than omitting it
        if let Some(value) = value {
            object.number(key, *value as f64)
        } else {
            object.null(key)
        }
    })
}

/// Distinguish an absent owner property from explicit null and a nested owner object.
fn nullable_owner(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    field: &CameraPatchField<Option<CameraOwnerRecord>>,
) -> Result<(), ScheduleWireError> {
    patch_field(object, key, field, |object, key, value| {
        // an explicit source null remains visible on the public wire
        if let Some(owner) = value {
            object.field(key, |writer| write_owner(writer, owner))
        } else {
            object.null(key)
        }
    })
}

#[cfg(test)]
#[path = "wsf_camera_public_wire_tests.rs"]
mod tests;
