//! Retain Camera model identity while publishing immutable patched snapshots.

use std::{cell::RefCell, cmp::Ordering, collections::HashMap, rc::Rc};

use super::wsf_camera_refresh::{
    CameraPatchField, CameraRefreshRecord, ConfiguredCameraRecord, WsfCameraRecord,
};

/// Supply the canonical partial camera override applied by every Camera save.
pub trait WsfCameraOverrideAuthority {
    type Error;

    /// Return the reviewed override patch for one current camera ID.
    fn camera_override(
        &mut self,
        camera_id: &str,
    ) -> Result<Option<ConfiguredCameraRecord>, Self::Error>;
}

/// Supply the installed runtime's exact title locale comparison.
pub trait WsfCameraTitleComparator {
    type Error;

    /// Compare two titles using the source runtime's String.localeCompare behavior.
    fn compare_camera_titles(&mut self, left: &str, right: &str) -> Result<Ordering, Self::Error>;
}

struct WsfCameraModelState {
    id: String,
    publication: Rc<ConfiguredCameraRecord>,
}

/// Retain one JavaScript Camera identity across immutable publication revisions.
pub struct WsfCameraHandle(Rc<RefCell<WsfCameraModelState>>);

impl Clone for WsfCameraHandle {
    /// Clone only the stable process-local model identity.
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl WsfCameraHandle {
    /// Return the immutable current field publication without cloning payload fields.
    pub fn publication(&self) -> Rc<ConfiguredCameraRecord> {
        Rc::clone(&self.0.borrow().publication)
    }

    /// Copy the stable cache identity independently of later provider patches.
    pub fn id(&self) -> String {
        self.0.borrow().id.clone()
    }

    /// Compare retained Camera identity rather than current field values.
    pub fn same_object(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Project a complete public camera only when every required field is present.
    pub fn complete_record(&self) -> Option<WsfCameraRecord> {
        complete_record(&self.publication())
    }
}

/// Return one get-or-create handle and the exact constructor branch.
pub struct WsfCameraModelCacheUpdate {
    pub camera: WsfCameraHandle,
    pub was_created: bool,
}

/// Reject identity changes, incomplete display rows, and injected authorities separately.
#[derive(Debug, PartialEq)]
pub enum WsfCameraModelCacheError<E> {
    MissingIdentity,
    IdentityMismatch {
        expected: String,
        actual: String,
    },
    MissingDisplayField {
        camera_id: String,
        field: &'static str,
    },
    Override(E),
    TitleComparison(E),
}

/// Own Camera's process-local cache and JavaScript own-key creation order.
pub struct WsfCameraModelCache {
    cameras: HashMap<String, WsfCameraHandle>,
    insertion_order: Vec<String>,
}

impl WsfCameraModelCache {
    /// Construct an empty Camera cache.
    pub fn new() -> Self {
        Self {
            cameras: HashMap::new(),
            insertion_order: Vec::new(),
        }
    }

    /// Construct one uncached Camera before CacheableModel's initial save.
    pub fn construct<E>(
        &self,
        record: CameraRefreshRecord,
    ) -> Result<WsfCameraHandle, WsfCameraModelCacheError<E>> {
        let record = into_publication(record);
        let id = record.id.clone();
        Ok(WsfCameraHandle(Rc::new(RefCell::new(
            WsfCameraModelState {
                id,
                publication: Rc::new(record),
            },
        ))))
    }

    /// Find the current same-object Camera by stable string ID.
    pub fn get(&self, camera_id: &str) -> Option<WsfCameraHandle> {
        self.cameras.get(camera_id).cloned()
    }

    /// Match CacheableModel.getOrCreate including the constructor's initial save.
    pub fn get_or_create<A>(
        &mut self,
        record: CameraRefreshRecord,
        authority: &mut A,
    ) -> Result<WsfCameraModelCacheUpdate, WsfCameraModelCacheError<A::Error>>
    where
        A: WsfCameraOverrideAuthority,
    {
        let camera_id = refresh_record_id(&record).to_owned();
        // existing getOrCreate ignores new data until the caller explicitly updates
        if let Some(camera) = self.get(&camera_id) {
            return Ok(WsfCameraModelCacheUpdate {
                camera,
                was_created: false,
            });
        }
        let camera = self.construct(record)?;
        self.save(&camera, authority)?;
        Ok(WsfCameraModelCacheUpdate {
            camera,
            was_created: true,
        })
    }

    /// Apply a complete provider replacement or presence-aware configured patch.
    pub fn update<E>(
        &self,
        camera: &WsfCameraHandle,
        record: CameraRefreshRecord,
    ) -> Result<(), WsfCameraModelCacheError<E>> {
        let expected = camera.id();
        let actual = refresh_record_id(&record).to_owned();
        // a refresh cannot alias one retained object under a second camera ID
        if actual != expected {
            return Err(WsfCameraModelCacheError::IdentityMismatch { expected, actual });
        }
        let patch = into_publication(record);
        let current = camera.publication();
        camera.0.borrow_mut().publication = Rc::new(apply_patch(&current, &patch));
        Ok(())
    }

    /// Apply canonical overrides and write the same Camera handle into the cache.
    pub fn save<A>(
        &mut self,
        camera: &WsfCameraHandle,
        authority: &mut A,
    ) -> Result<(), WsfCameraModelCacheError<A::Error>>
    where
        A: WsfCameraOverrideAuthority,
    {
        let camera_id = camera.id();
        // CacheableModel.getIndex treats the empty string as missing before override lookup
        if camera_id.is_empty() {
            return Err(WsfCameraModelCacheError::MissingIdentity);
        }
        let override_patch = authority
            .camera_override(&camera_id)
            .map_err(WsfCameraModelCacheError::Override)?;
        // Object.assign reapplies the canonical partial override on every save
        if let Some(override_patch) = override_patch {
            // shaped override adapters cannot mutate the retained Camera identity
            if override_patch.id != camera_id {
                return Err(WsfCameraModelCacheError::IdentityMismatch {
                    expected: camera_id,
                    actual: override_patch.id,
                });
            }
            let current = camera.publication();
            camera.0.borrow_mut().publication = Rc::new(apply_patch(&current, &override_patch));
        }
        let camera_id = camera.id();
        // a newly cached non-index key joins creation order only on its first save
        if !self.cameras.contains_key(&camera_id) {
            self.insertion_order.push(camera_id.clone());
        }
        self.cameras.insert(camera_id, camera.clone());
        Ok(())
    }

    /// Clone current handles in JavaScript Object.values own-key order.
    pub fn ordered_handles(&self) -> Vec<WsfCameraHandle> {
        let mut indexed = self
            .cameras
            .iter()
            .filter_map(|(key, camera)| js_array_index(key).map(|index| (index, camera.clone())))
            .collect::<Vec<_>>();
        indexed.sort_by_key(|(index, _)| *index);
        let mut ordered = indexed
            .into_iter()
            .map(|(_, camera)| camera)
            .collect::<Vec<_>>();
        // non-index own keys retain their first-insertion order after numeric keys
        for key in &self.insertion_order {
            // numeric keys were already emitted in ascending index order
            if js_array_index(key).is_none()
                && let Some(camera) = self.cameras.get(key)
            {
                ordered.push(camera.clone());
            }
        }
        ordered
    }

    /// Return source-ordered Cameras whose present terminal ID exactly matches.
    pub fn get_by_terminal_id(&self, terminal_id: &str) -> Vec<WsfCameraHandle> {
        self.ordered_handles()
            .into_iter()
            .filter(|camera| {
                matches!(
                    &camera.publication().terminal_id,
                    CameraPatchField::Value(value) if value == terminal_id
                )
            })
            .collect()
    }

    /// Stable-sort Cameras by display order and then injected source title collation.
    pub fn sort_by_terminal_display_order<C>(
        &self,
        cameras: &mut [WsfCameraHandle],
        comparator: &mut C,
    ) -> Result<(), WsfCameraModelCacheError<C::Error>>
    where
        C: WsfCameraTitleComparator,
    {
        // insertion sort preserves source stability while allowing fallible collation
        for index in 1..cameras.len() {
            let mut position = index;
            // move only strictly greater predecessors so equal rows retain source order
            while position > 0 {
                let ordering =
                    compare_cameras(&cameras[position - 1], &cameras[position], comparator)?;
                // equal and lesser rows already satisfy the stable source ordering
                if ordering != Ordering::Greater {
                    break;
                }
                cameras.swap(position - 1, position);
                position -= 1;
            }
        }
        Ok(())
    }

    /// Resolve and display-sort all Cameras for one terminal.
    pub fn sorted_by_terminal_id<C>(
        &self,
        terminal_id: &str,
        comparator: &mut C,
    ) -> Result<Vec<WsfCameraHandle>, WsfCameraModelCacheError<C::Error>>
    where
        C: WsfCameraTitleComparator,
    {
        let mut cameras = self.get_by_terminal_id(terminal_id);
        self.sort_by_terminal_display_order(&mut cameras, comparator)?;
        Ok(cameras)
    }

    /// Return the number of currently cached Camera identities.
    pub fn len(&self) -> usize {
        self.cameras.len()
    }

    /// Report whether no Camera identities are cached.
    pub fn is_empty(&self) -> bool {
        self.cameras.is_empty()
    }

    /// Purge the complete model cache while retained reader handles stay valid.
    pub fn purge_all(&mut self) {
        self.cameras.clear();
        self.insertion_order.clear();
    }
}

impl Default for WsfCameraModelCache {
    /// Construct the source's initially empty Camera cache.
    fn default() -> Self {
        Self::new()
    }
}

/// Return the stable source ID from either accepted refresh record variant.
fn refresh_record_id(record: &CameraRefreshRecord) -> &str {
    match record {
        CameraRefreshRecord::Wsf(record) => &record.id,
        CameraRefreshRecord::Configured(record) => &record.id,
    }
}

/// Convert a complete provider record or partial configured record into one publication.
fn into_publication(record: CameraRefreshRecord) -> ConfiguredCameraRecord {
    match record {
        CameraRefreshRecord::Configured(record) => record,
        CameraRefreshRecord::Wsf(record) => ConfiguredCameraRecord {
            car_capacity: CameraPatchField::Value(record.car_capacity),
            cars_to_boat: CameraPatchField::Value(record.cars_to_boat),
            id: record.id,
            image: CameraPatchField::Value(record.image),
            is_active: CameraPatchField::Value(record.is_active),
            location: CameraPatchField::Value(record.location),
            order_from_terminal: CameraPatchField::Value(record.order_from_terminal),
            owner: CameraPatchField::Value(record.owner),
            terminal_id: CameraPatchField::Value(record.terminal_id),
            title: CameraPatchField::Value(record.title),
        },
    }
}

/// Apply only present Object.assign fields while retaining explicit null values.
fn apply_patch(
    current: &ConfiguredCameraRecord,
    patch: &ConfiguredCameraRecord,
) -> ConfiguredCameraRecord {
    ConfiguredCameraRecord {
        car_capacity: patched(&current.car_capacity, &patch.car_capacity),
        cars_to_boat: patched(&current.cars_to_boat, &patch.cars_to_boat),
        id: current.id.clone(),
        image: patched(&current.image, &patch.image),
        is_active: patched(&current.is_active, &patch.is_active),
        location: patched(&current.location, &patch.location),
        order_from_terminal: patched(&current.order_from_terminal, &patch.order_from_terminal),
        owner: patched(&current.owner, &patch.owner),
        terminal_id: patched(&current.terminal_id, &patch.terminal_id),
        title: patched(&current.title, &patch.title),
    }
}

/// Select a present patch value or retain the current presence state.
fn patched<T: Clone>(
    current: &CameraPatchField<T>,
    patch: &CameraPatchField<T>,
) -> CameraPatchField<T> {
    match patch {
        CameraPatchField::Absent => current.clone(),
        CameraPatchField::Value(value) => CameraPatchField::Value(value.clone()),
    }
}

/// Compare two complete display projections without guessing absent fields.
fn compare_cameras<C>(
    left: &WsfCameraHandle,
    right: &WsfCameraHandle,
    comparator: &mut C,
) -> Result<Ordering, WsfCameraModelCacheError<C::Error>>
where
    C: WsfCameraTitleComparator,
{
    let left_record = left.publication();
    let right_record = right.publication();
    let left_order = display_order(&left_record)?;
    let right_order = display_order(&right_record)?;
    // explicit numeric display order precedes source title collation
    if left_order != right_order {
        return Ok(left_order.cmp(&right_order));
    }
    let left_title = display_title(&left_record)?;
    let right_title = display_title(&right_record)?;
    comparator
        .compare_camera_titles(left_title, right_title)
        .map_err(WsfCameraModelCacheError::TitleComparison)
}

/// Read one present display order or reject the nonrepresentable partial row.
fn display_order<E>(record: &ConfiguredCameraRecord) -> Result<i64, WsfCameraModelCacheError<E>> {
    match record.order_from_terminal {
        CameraPatchField::Value(value) => Ok(value),
        CameraPatchField::Absent => Err(WsfCameraModelCacheError::MissingDisplayField {
            camera_id: record.id.clone(),
            field: "orderFromTerminal",
        }),
    }
}

/// Borrow one present title or reject the nonrepresentable partial row.
fn display_title<E>(record: &ConfiguredCameraRecord) -> Result<&str, WsfCameraModelCacheError<E>> {
    match &record.title {
        CameraPatchField::Value(value) => Ok(value),
        CameraPatchField::Absent => Err(WsfCameraModelCacheError::MissingDisplayField {
            camera_id: record.id.clone(),
            field: "title",
        }),
    }
}

/// Project one complete publication for terminal and public-cache integration.
fn complete_record(record: &ConfiguredCameraRecord) -> Option<WsfCameraRecord> {
    Some(WsfCameraRecord {
        car_capacity: *present(&record.car_capacity)?,
        cars_to_boat: *present(&record.cars_to_boat)?,
        id: record.id.clone(),
        image: present(&record.image)?.clone(),
        is_active: *present(&record.is_active)?,
        location: *present(&record.location)?,
        order_from_terminal: *present(&record.order_from_terminal)?,
        owner: present(&record.owner)?.clone(),
        terminal_id: present(&record.terminal_id)?.clone(),
        title: present(&record.title)?.clone(),
    })
}

/// Borrow a present patch field without conflating nested explicit null.
fn present<T>(field: &CameraPatchField<T>) -> Option<&T> {
    match field {
        CameraPatchField::Absent => None,
        CameraPatchField::Value(value) => Some(value),
    }
}

/// Parse one canonical ECMAScript array-index property key.
fn js_array_index(key: &str) -> Option<u32> {
    // only zero itself may use a leading zero in canonical integer spelling
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let index = key.parse::<u32>().ok()?;
    // 2^32-1 is excluded from ECMAScript array-index property ordering
    if index == u32::MAX || index.to_string() != key {
        return None;
    }
    Some(index)
}

#[cfg(test)]
#[path = "wsf_camera_model_cache_tests.rs"]
mod tests;
