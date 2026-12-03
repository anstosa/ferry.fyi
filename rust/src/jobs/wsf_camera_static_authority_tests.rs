use std::convert::Infallible;

use super::{
    WSF_CAMERA_CONFIGURED_INDEXES, WSF_CAMERA_STATIC_JSON_SHA256, WSF_CAMERA_STATIC_MODEL_SHA256,
    WSF_CAMERA_STATIC_REFRESH_SHA256, WsfCameraStaticAuthority,
};
use crate::jobs::{
    wsf_camera_model_cache::{WsfCameraModelCache, WsfCameraOverrideAuthority},
    wsf_camera_refresh::{
        CameraImageRecord, CameraLocationRecord, CameraPatchField, CameraRefreshRecord,
        WsfCameraRecord,
    },
    wsf_camera_refresh_async::WsfConfiguredCameraSource,
};

/// Pin the exact reviewed JSON and TypeScript owners used by the generator.
#[test]
fn generated_catalog_pins_actual_source_bytes() {
    assert_eq!(
        WSF_CAMERA_STATIC_JSON_SHA256,
        "6047fc5330f34e0dfc82332d72257210eaee7ab933a8aac7701ac056c149541a"
    );
    assert_eq!(
        WSF_CAMERA_STATIC_MODEL_SHA256,
        "41cb64d5ece723d1c261fa71274682a094d22652c7c0610d5245fc0eba1fdba3"
    );
    assert_eq!(
        WSF_CAMERA_STATIC_REFRESH_SHA256,
        "ad5d5161fc8750320b5a7a73aea440a47893fbabe2230925c33cc08e5621f9e4"
    );
}

/// Cover every generated source row and its native JavaScript numeric-key ordering.
#[test]
fn catalog_covers_all_source_rows_in_javascript_order() {
    let mut authority = WsfCameraStaticAuthority::new();
    let ids = authority.ordered_camera_ids().collect::<Vec<_>>();
    assert_eq!(authority.len(), 61);
    assert!(!authority.is_empty());
    assert_eq!(ids.first(), Some(&"1233"));
    assert_eq!(ids.last(), Some(&"10266"));
    let numeric_ids = ids
        .iter()
        .map(|id| id.parse::<u32>().expect("actual catalog key is numeric"))
        .collect::<Vec<_>>();
    assert!(numeric_ids.windows(2).all(|pair| pair[0] < pair[1]));
    // resolve every ordered source row through the independent lexical lookup index
    for id in ids {
        let patch = authority
            .camera_override(id)
            .expect("infallible static lookup")
            .expect("ordered source row has a lookup entry");
        assert_eq!(patch.id, id);
    }
    assert!(
        authority
            .camera_override("missing")
            .expect("infallible static lookup")
            .is_none()
    );
}

/// Preserve source absence independently of explicit null and numeric values.
#[test]
fn override_projection_preserves_absent_null_and_value_fields() {
    let mut authority = WsfCameraStaticAuthority::new();
    let holding = authority
        .camera_override("1233")
        .expect("infallible static lookup")
        .expect("reviewed camera");
    assert_eq!(holding.car_capacity, CameraPatchField::Value(Some(136)));
    assert_eq!(holding.cars_to_boat, CameraPatchField::Value(None));
    assert_eq!(holding.image, CameraPatchField::Absent);
    assert_eq!(holding.terminal_id, CameraPatchField::Absent);
    assert_eq!(
        holding.title,
        CameraPatchField::Value("Main Holding".to_owned())
    );

    let road = authority
        .camera_override("9039")
        .expect("infallible static lookup")
        .expect("reviewed camera");
    assert_eq!(road.car_capacity, CameraPatchField::Value(None));
    assert_eq!(road.cars_to_boat, CameraPatchField::Value(Some(160)));
    assert_eq!(road.order_from_terminal, CameraPatchField::Value(0));
}

/// Match updateCameras by returning only explicit `fyi` rows in own-key order.
#[test]
fn configured_source_matches_current_fyi_filter() {
    let mut authority = WsfCameraStaticAuthority::new();
    assert!(WSF_CAMERA_CONFIGURED_INDEXES.is_empty());
    assert!(authority.configured_cameras().is_empty());
}

/// Reapply canonical Camera.save overrides after every complete provider replacement.
#[test]
fn cache_save_reapplies_static_override_without_replacing_identity() {
    let mut authority = WsfCameraStaticAuthority::new();
    let mut cache = WsfCameraModelCache::new();
    let camera = cache
        .construct::<Infallible>(CameraRefreshRecord::Wsf(provider_camera("provider one", 8)))
        .expect("valid provider camera");
    cache
        .save(&camera, &mut authority)
        .expect("static save authority");
    let first_identity = camera.clone();
    let first = camera.publication();
    assert_eq!(
        first.title,
        CameraPatchField::Value("Main Holding".to_owned())
    );
    assert_eq!(first.car_capacity, CameraPatchField::Value(Some(136)));
    assert_eq!(first.cars_to_boat, CameraPatchField::Value(None));
    drop(first);

    cache
        .update::<Infallible>(
            &camera,
            CameraRefreshRecord::Wsf(provider_camera("provider two", 9)),
        )
        .expect("same camera provider replacement");
    cache
        .save(&camera, &mut authority)
        .expect("static save authority");
    let second = camera.publication();
    assert!(camera.same_object(&first_identity));
    assert_eq!(
        second.title,
        CameraPatchField::Value("Main Holding".to_owned())
    );
    assert_eq!(second.car_capacity, CameraPatchField::Value(Some(136)));
    assert_eq!(second.cars_to_boat, CameraPatchField::Value(None));
    assert_eq!(second.order_from_terminal, CameraPatchField::Value(1));
}

/// Build one complete upstream camera whose reviewed fields are overwritten on save.
fn provider_camera(title: &str, order_from_terminal: i64) -> WsfCameraRecord {
    WsfCameraRecord {
        car_capacity: None,
        cars_to_boat: Some(999),
        id: "1233".to_owned(),
        image: CameraImageRecord {
            height: 480.0,
            url: "https://fixture.invalid/camera.jpg".to_owned(),
            width: 640.0,
        },
        is_active: true,
        location: CameraLocationRecord {
            latitude: 47.0,
            longitude: -122.0,
        },
        order_from_terminal,
        owner: None,
        terminal_id: "7".to_owned(),
        title: title.to_owned(),
    }
}
