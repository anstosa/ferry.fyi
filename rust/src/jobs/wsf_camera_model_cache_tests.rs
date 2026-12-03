use std::{cmp::Ordering, collections::HashMap};

use super::*;
use crate::jobs::wsf_camera_refresh::{
    CameraImageRecord, CameraLocationRecord, CameraOwnerRecord, WsfCameraOwnerUrl,
};

#[derive(Default)]
struct OverrideAuthority {
    calls: Vec<String>,
    patches: HashMap<String, ConfiguredCameraRecord>,
}

impl WsfCameraOverrideAuthority for OverrideAuthority {
    type Error = &'static str;

    /// Return a cloned canonical patch so every save observes the same override.
    fn camera_override(
        &mut self,
        camera_id: &str,
    ) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        self.calls.push(camera_id.to_owned());
        Ok(self.patches.get(camera_id).cloned())
    }
}

#[derive(Default)]
struct TitleComparator {
    calls: Vec<(String, String)>,
}

impl WsfCameraTitleComparator for TitleComparator {
    type Error = &'static str;

    /// Use deterministic fixture collation while recording title-only comparisons.
    fn compare_camera_titles(&mut self, left: &str, right: &str) -> Result<Ordering, Self::Error> {
        self.calls.push((left.to_owned(), right.to_owned()));
        Ok(left.cmp(right))
    }
}

/// Build one complete provider record with distinct nested values.
fn wsf_record(id: &str, terminal_id: &str, title: &str, order: i64) -> CameraRefreshRecord {
    CameraRefreshRecord::Wsf(WsfCameraRecord {
        car_capacity: None,
        cars_to_boat: Some(4),
        id: id.to_owned(),
        image: CameraImageRecord {
            height: 480.0,
            url: format!("https://images.test/{id}.jpg"),
            width: 640.0,
        },
        is_active: true,
        location: CameraLocationRecord {
            latitude: 47.6,
            longitude: -122.3,
        },
        order_from_terminal: order,
        owner: Some(CameraOwnerRecord {
            name: "fixture owner".to_owned(),
            url: WsfCameraOwnerUrl::Null,
        }),
        terminal_id: terminal_id.to_owned(),
        title: title.to_owned(),
    })
}

/// Build one all-absent partial patch for focused field changes.
fn empty_patch(id: &str) -> ConfiguredCameraRecord {
    ConfiguredCameraRecord {
        car_capacity: CameraPatchField::Absent,
        cars_to_boat: CameraPatchField::Absent,
        id: id.to_owned(),
        image: CameraPatchField::Absent,
        is_active: CameraPatchField::Absent,
        location: CameraPatchField::Absent,
        order_from_terminal: CameraPatchField::Absent,
        owner: CameraPatchField::Absent,
        terminal_id: CameraPatchField::Absent,
        title: CameraPatchField::Absent,
    }
}

/// Read one present fixture title.
fn title(camera: &WsfCameraHandle) -> String {
    match &camera.publication().title {
        CameraPatchField::Value(value) => value.clone(),
        CameraPatchField::Absent => panic!("fixture camera title must be present"),
    }
}

/// Preserve stable identity and reapply reviewed overrides after every provider save.
#[test]
fn stable_handle_and_per_save_override_publication() {
    let mut override_patch = empty_patch("9035");
    override_patch.car_capacity = CameraPatchField::Value(Some(650));
    override_patch.cars_to_boat = CameraPatchField::Value(None);
    override_patch.order_from_terminal = CameraPatchField::Value(1);
    override_patch.title = CameraPatchField::Value("Holding".to_owned());
    let mut authority = OverrideAuthority {
        calls: Vec::new(),
        patches: HashMap::from([("9035".to_owned(), override_patch)]),
    };
    let mut cache = WsfCameraModelCache::new();
    let created = cache
        .get_or_create(
            wsf_record("9035", "7", "upstream holding camera", 99),
            &mut authority,
        )
        .expect("create overridden camera");
    assert!(created.was_created);
    let initial_publication = created.camera.publication();
    assert_eq!(title(&created.camera), "Holding");
    assert_eq!(
        initial_publication.car_capacity,
        CameraPatchField::Value(Some(650))
    );

    let existing = cache
        .get_or_create(
            wsf_record("9035", "7", "ignored getOrCreate data", 88),
            &mut authority,
        )
        .expect("find same cached camera");
    assert!(!existing.was_created);
    assert!(created.camera.same_object(&existing.camera));
    assert_eq!(title(&existing.camera), "Holding");

    cache
        .update::<&'static str>(
            &created.camera,
            wsf_record("9035", "7", "new upstream title", 77),
        )
        .expect("publish provider replacement");
    let provider_publication = created.camera.publication();
    assert_eq!(title(&created.camera), "new upstream title");
    cache
        .save(&created.camera, &mut authority)
        .expect("reapply canonical override");
    assert_eq!(title(&created.camera), "Holding");
    assert_eq!(
        created
            .camera
            .complete_record()
            .expect("complete camera")
            .car_capacity,
        Some(650)
    );
    assert_eq!(
        provider_publication.title,
        CameraPatchField::Value("new upstream title".to_owned())
    );
    assert_eq!(
        initial_publication.title,
        CameraPatchField::Value("Holding".to_owned())
    );
    assert_eq!(authority.calls, ["9035", "9035"]);
}

/// Keep absent configured fields distinct from explicit nested null assignments.
#[test]
fn configured_patch_preserves_absent_and_null() {
    let mut cache = WsfCameraModelCache::new();
    let mut authority = OverrideAuthority::default();
    let created = cache
        .get_or_create(wsf_record("fyi-camera", "7", "Original", 1), &mut authority)
        .expect("create complete configured target");
    let mut patch = empty_patch("fyi-camera");
    patch.car_capacity = CameraPatchField::Value(None);
    patch.owner = CameraPatchField::Value(None);
    patch.title = CameraPatchField::Value("Configured".to_owned());
    cache
        .update::<&'static str>(&created.camera, CameraRefreshRecord::Configured(patch))
        .expect("apply configured partial patch");
    let publication = created.camera.publication();
    assert_eq!(publication.car_capacity, CameraPatchField::Value(None));
    assert_eq!(publication.owner, CameraPatchField::Value(None));
    assert_eq!(publication.cars_to_boat, CameraPatchField::Value(Some(4)));
    assert_eq!(
        publication.terminal_id,
        CameraPatchField::Value("7".to_owned())
    );
    assert_eq!(
        publication.title,
        CameraPatchField::Value("Configured".to_owned())
    );
}

/// Match Object.values numeric-key ordering before non-index insertion ordering.
#[test]
fn ordered_handles_follow_javascript_own_key_order() {
    let mut cache = WsfCameraModelCache::new();
    let mut authority = OverrideAuthority::default();
    // save keys in an order deliberately different from numeric own-key order
    for id in ["10", "fyi-camera", "2", "01", "4294967295"] {
        cache
            .get_or_create(wsf_record(id, "7", id, 1), &mut authority)
            .expect("cache ordering fixture");
    }
    let ordered = cache
        .ordered_handles()
        .into_iter()
        .map(|camera| camera.id())
        .collect::<Vec<_>>();
    assert_eq!(ordered, ["2", "10", "fyi-camera", "01", "4294967295"]);
}

/// Filter by terminal and sort by numeric order before explicit title collation.
#[test]
fn terminal_lookup_and_display_sort_use_source_comparator_boundary() {
    let mut cache = WsfCameraModelCache::new();
    let mut authority = OverrideAuthority::default();
    for record in [
        wsf_record("3", "7", "Bravo", 1),
        wsf_record("1", "7", "Zulu", 0),
        wsf_record("2", "7", "Alpha", 1),
        wsf_record("4", "8", "Other terminal", 0),
    ] {
        cache
            .get_or_create(record, &mut authority)
            .expect("cache terminal sorting fixture");
    }
    let mut comparator = TitleComparator::default();
    let sorted = cache
        .sorted_by_terminal_id("7", &mut comparator)
        .expect("sort complete terminal cameras");
    let sorted_ids = sorted.iter().map(WsfCameraHandle::id).collect::<Vec<_>>();
    assert_eq!(sorted_ids, ["1", "2", "3"]);
    assert_eq!(comparator.calls, [("Alpha".to_owned(), "Bravo".to_owned())]);
}

/// Reject incomplete display rows instead of inventing order or title defaults.
#[test]
fn incomplete_display_patch_fails_closed() {
    let mut cache = WsfCameraModelCache::new();
    let mut authority = OverrideAuthority::default();
    cache
        .get_or_create(wsf_record("1", "7", "Complete", 0), &mut authority)
        .expect("cache complete display row");
    let mut partial = empty_patch("fyi-partial");
    partial.terminal_id = CameraPatchField::Value("7".to_owned());
    partial.title = CameraPatchField::Value("Partial".to_owned());
    cache
        .get_or_create(CameraRefreshRecord::Configured(partial), &mut authority)
        .expect("cache source-representable partial row");
    let mut comparator = TitleComparator::default();
    match cache.sorted_by_terminal_id("7", &mut comparator) {
        Err(WsfCameraModelCacheError::MissingDisplayField { camera_id, field }) => {
            assert_eq!(camera_id, "fyi-partial");
            assert_eq!(field, "orderFromTerminal");
        }
        Err(_) => panic!("incomplete display row returned the wrong typed error"),
        Ok(_) => panic!("incomplete display row must fail closed"),
    }
}

/// Reject CacheableModel's falsey empty index before override or cache mutation.
#[test]
fn empty_camera_identity_cannot_be_saved() {
    let mut cache = WsfCameraModelCache::new();
    let camera = cache
        .construct::<&'static str>(CameraRefreshRecord::Configured(empty_patch("")))
        .expect("construct source-shaped empty identity before save");
    let mut authority = OverrideAuthority::default();
    match cache.save(&camera, &mut authority) {
        Err(WsfCameraModelCacheError::MissingIdentity) => {}
        Err(_) => panic!("empty identity returned the wrong typed error"),
        Ok(()) => panic!("empty identity must not enter the Camera cache"),
    }
    assert!(authority.calls.is_empty());
    assert!(cache.is_empty());
}
