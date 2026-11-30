//! Project the reviewed TypeScript camera catalog into the held Rust Camera cache actors.

use std::convert::Infallible;

use super::{
    wsf_camera_model_cache::WsfCameraOverrideAuthority,
    wsf_camera_refresh::{
        CameraImageRecord, CameraLocationRecord, CameraOwnerRecord, CameraPatchField,
        ConfiguredCameraRecord, WsfCameraOwnerUrl,
    },
    wsf_camera_refresh_async::WsfConfiguredCameraSource,
};

#[derive(Clone, Copy)]
enum WsfCameraStaticField<T> {
    Absent,
    Value(T),
}

#[derive(Clone, Copy)]
struct WsfCameraStaticImage {
    height: f64,
    url: &'static str,
    width: f64,
}

#[derive(Clone, Copy)]
struct WsfCameraStaticLocation {
    latitude: f64,
    longitude: f64,
}

#[derive(Clone, Copy)]
struct WsfCameraStaticOwner {
    name: &'static str,
    url: Option<&'static str>,
}

#[derive(Clone, Copy)]
struct WsfCameraStaticEntry {
    key: &'static str,
    car_capacity: WsfCameraStaticField<Option<i64>>,
    cars_to_boat: WsfCameraStaticField<Option<i64>>,
    image: WsfCameraStaticField<WsfCameraStaticImage>,
    is_active: WsfCameraStaticField<bool>,
    location: WsfCameraStaticField<WsfCameraStaticLocation>,
    order_from_terminal: WsfCameraStaticField<i64>,
    owner: WsfCameraStaticField<Option<WsfCameraStaticOwner>>,
    terminal_id: WsfCameraStaticField<&'static str>,
    title: WsfCameraStaticField<&'static str>,
}

include!("wsf_camera_static_catalog.generated.rs");

impl WsfCameraStaticEntry {
    /// Allocate one owned presence-aware patch at the existing actor boundary.
    fn to_record(self) -> ConfiguredCameraRecord {
        ConfiguredCameraRecord {
            car_capacity: optional_i64_field(self.car_capacity),
            cars_to_boat: optional_i64_field(self.cars_to_boat),
            id: self.key.to_owned(),
            image: image_field(self.image),
            is_active: copied_field(self.is_active),
            location: location_field(self.location),
            order_from_terminal: copied_field(self.order_from_terminal),
            owner: owner_field(self.owner),
            terminal_id: string_field(self.terminal_id),
            title: string_field(self.title),
        }
    }
}

/// Serve the generated static catalog without owning mutable process state.
#[derive(Default)]
pub struct WsfCameraStaticAuthority;

impl WsfCameraStaticAuthority {
    /// Construct the zero-state reviewed Camera catalog authority.
    pub const fn new() -> Self {
        Self
    }

    /// Return every catalog key in JavaScript Object.values own-key order.
    pub fn ordered_camera_ids(&self) -> impl ExactSizeIterator<Item = &'static str> {
        WSF_CAMERA_STATIC_ENTRIES.iter().map(|entry| entry.key)
    }

    /// Return the number of exact source entries represented by the generated catalog.
    pub const fn len(&self) -> usize {
        WSF_CAMERA_STATIC_ENTRIES.len()
    }

    /// Report whether the generated source catalog is empty.
    pub const fn is_empty(&self) -> bool {
        WSF_CAMERA_STATIC_ENTRIES.is_empty()
    }
}

impl WsfConfiguredCameraSource for WsfCameraStaticAuthority {
    /// Return only source rows whose explicit ID begins with the installed `fyi` prefix.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord> {
        WSF_CAMERA_CONFIGURED_INDEXES
            .iter()
            .map(|index| WSF_CAMERA_STATIC_ENTRIES[*index].to_record())
            .collect()
    }
}

impl WsfCameraOverrideAuthority for WsfCameraStaticAuthority {
    type Error = Infallible;

    /// Resolve the current Camera.save override through the generated lexical lookup index.
    fn camera_override(
        &mut self,
        camera_id: &str,
    ) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        let Ok(position) = WSF_CAMERA_STATIC_LOOKUP.binary_search_by_key(&camera_id, |row| row.0)
        else {
            return Ok(None);
        };
        let entry = WSF_CAMERA_STATIC_ENTRIES[WSF_CAMERA_STATIC_LOOKUP[position].1];
        Ok(Some(entry.to_record()))
    }
}

/// Copy a present scalar field or preserve its absence.
fn copied_field<T: Copy>(field: WsfCameraStaticField<T>) -> CameraPatchField<T> {
    match field {
        WsfCameraStaticField::Absent => CameraPatchField::Absent,
        WsfCameraStaticField::Value(value) => CameraPatchField::Value(value),
    }
}

/// Copy nullable integer presence without collapsing explicit null into absence.
fn optional_i64_field(field: WsfCameraStaticField<Option<i64>>) -> CameraPatchField<Option<i64>> {
    copied_field(field)
}

/// Allocate one present source string or preserve its absence.
fn string_field(field: WsfCameraStaticField<&'static str>) -> CameraPatchField<String> {
    match field {
        WsfCameraStaticField::Absent => CameraPatchField::Absent,
        WsfCameraStaticField::Value(value) => CameraPatchField::Value(value.to_owned()),
    }
}

/// Project one present static image without inventing missing nested fields.
fn image_field(
    field: WsfCameraStaticField<WsfCameraStaticImage>,
) -> CameraPatchField<CameraImageRecord> {
    match field {
        WsfCameraStaticField::Absent => CameraPatchField::Absent,
        WsfCameraStaticField::Value(value) => CameraPatchField::Value(CameraImageRecord {
            height: value.height,
            url: value.url.to_owned(),
            width: value.width,
        }),
    }
}

/// Project one present static coordinate pair without defaulting either component.
fn location_field(
    field: WsfCameraStaticField<WsfCameraStaticLocation>,
) -> CameraPatchField<CameraLocationRecord> {
    match field {
        WsfCameraStaticField::Absent => CameraPatchField::Absent,
        WsfCameraStaticField::Value(value) => CameraPatchField::Value(CameraLocationRecord {
            latitude: value.latitude,
            longitude: value.longitude,
        }),
    }
}

/// Preserve absent, explicit null, and present static owner records separately.
fn owner_field(
    field: WsfCameraStaticField<Option<WsfCameraStaticOwner>>,
) -> CameraPatchField<Option<CameraOwnerRecord>> {
    match field {
        WsfCameraStaticField::Absent => CameraPatchField::Absent,
        WsfCameraStaticField::Value(None) => CameraPatchField::Value(None),
        WsfCameraStaticField::Value(Some(value)) => {
            CameraPatchField::Value(Some(CameraOwnerRecord {
                name: value.name.to_owned(),
                url: WsfCameraOwnerUrl::from_nullable(value.url),
            }))
        }
    }
}

#[cfg(test)]
#[path = "wsf_camera_static_authority_tests.rs"]
mod tests;
