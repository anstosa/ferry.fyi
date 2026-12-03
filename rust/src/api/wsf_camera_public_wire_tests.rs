use super::*;
use crate::jobs::{
    wsf_camera_model_cache::WsfCameraModelCache,
    wsf_camera_refresh::{CameraRefreshRecord, WsfCameraRecord},
};

/// Build one complete source projection with false, zero, null and escaped text values.
fn complete_record() -> CameraRefreshRecord {
    CameraRefreshRecord::Wsf(WsfCameraRecord {
        car_capacity: None,
        cars_to_boat: Some(0),
        id: "9".to_owned(),
        image: CameraImageRecord {
            height: 480.0,
            url: "https://images.test/a\"b.jpg".to_owned(),
            width: 640.0,
        },
        is_active: false,
        location: CameraLocationRecord {
            latitude: 47.6,
            longitude: -122.3,
        },
        order_from_terminal: 0,
        owner: Some(CameraOwnerRecord {
            name: "owner\nname".to_owned(),
            url: WsfCameraOwnerUrl::Null,
        }),
        terminal_id: "7".to_owned(),
        title: "Camera ☃".to_owned(),
    })
}

/// Build one source-representable partial Camera with explicit nulls.
fn partial_record() -> CameraRefreshRecord {
    CameraRefreshRecord::Configured(ConfiguredCameraRecord {
        car_capacity: CameraPatchField::Value(None),
        cars_to_boat: CameraPatchField::Absent,
        id: "fyi".to_owned(),
        image: CameraPatchField::Absent,
        is_active: CameraPatchField::Value(false),
        location: CameraPatchField::Absent,
        order_from_terminal: CameraPatchField::Value(0),
        owner: CameraPatchField::Value(None),
        terminal_id: CameraPatchField::Absent,
        title: CameraPatchField::Value(String::new()),
    })
}

/// Build one complete source object whose nonfinite numbers stringify as null.
fn nonfinite_record() -> CameraRefreshRecord {
    CameraRefreshRecord::Configured(ConfiguredCameraRecord {
        car_capacity: CameraPatchField::Absent,
        cars_to_boat: CameraPatchField::Absent,
        id: "nan".to_owned(),
        image: CameraPatchField::Value(CameraImageRecord {
            height: f64::NEG_INFINITY,
            url: "image".to_owned(),
            width: f64::NAN,
        }),
        is_active: CameraPatchField::Absent,
        location: CameraPatchField::Value(CameraLocationRecord {
            latitude: f64::INFINITY,
            longitude: f64::NAN,
        }),
        order_from_terminal: CameraPatchField::Absent,
        owner: CameraPatchField::Absent,
        terminal_id: CameraPatchField::Absent,
        title: CameraPatchField::Absent,
    })
}

/// Encode one uncached retained Camera publication without a completeness precondition.
fn wire(record: CameraRefreshRecord) -> String {
    let cache = WsfCameraModelCache::new();
    let camera = cache
        .construct::<&'static str>(record)
        .expect("construct source-shaped Camera");
    String::from_utf8(encode_wsf_camera_public_wire(&camera).unwrap()).unwrap()
}

/// Match actual Camera.serialize bytes for complete, partial and nonfinite publications.
#[test]
fn emits_actual_camera_serialize_oracle() {
    let complete = wire(complete_record());
    let partial = wire(partial_record());
    let nonfinite = wire(nonfinite_record());
    let mut no_url = match complete_record() {
        CameraRefreshRecord::Wsf(record) => record,
        CameraRefreshRecord::Configured(_) => unreachable!(),
    };
    no_url.owner = Some(CameraOwnerRecord {
        name: "owner".to_owned(),
        url: WsfCameraOwnerUrl::Absent,
    });
    let no_url = wire(CameraRefreshRecord::Wsf(no_url));
    assert!(no_url.contains("\"owner\":{\"name\":\"owner\"}"));
    assert_eq!(
        complete,
        "{\"carCapacity\":null,\"carsToBoat\":0,\"id\":\"9\",\"image\":{\"url\":\"https://images.test/a\\\"b.jpg\",\"width\":640,\"height\":480},\"isActive\":false,\"location\":{\"latitude\":47.6,\"longitude\":-122.3},\"orderFromTerminal\":0,\"owner\":{\"name\":\"owner\\nname\",\"url\":null},\"terminalId\":\"7\",\"title\":\"Camera ☃\"}"
    );
    assert_eq!(
        partial,
        "{\"carCapacity\":null,\"id\":\"fyi\",\"isActive\":false,\"orderFromTerminal\":0,\"owner\":null,\"title\":\"\"}"
    );
    assert_eq!(
        nonfinite,
        "{\"id\":\"nan\",\"image\":{\"url\":\"image\",\"width\":null,\"height\":null},\"location\":{\"latitude\":null,\"longitude\":null}}"
    );
    println!("wsf camera public wire oracle begin");
    println!("case;complete;{complete}");
    println!("case;partial;{partial}");
    println!("case;nonfinite;{nonfinite}");
    println!("case;no-owner-url;{no_url}");
    println!("wsf camera public wire oracle end");
}
