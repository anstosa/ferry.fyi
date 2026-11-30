use super::*;
use crate::{
    jobs::{
        camera_frame_status_tracker::{
            CameraFrameDateParseBoundary, CameraFrameHeadHeaders, CameraFrameHeadObservation,
            CameraFrameHeadOutcome, CameraFrameStatusTracker,
        },
        public_camera_frame_service::{
            PublicCameraFrameServiceObservation, PublicCameraFrameServiceStart,
        },
        wsf_camera_frame_model_source::{
            WsfCameraFrameModelClock, begin_wsf_camera_frame_model_service,
        },
        wsf_camera_model_cache::{WsfCameraModelCache, WsfCameraOverrideAuthority},
        wsf_camera_refresh::{
            CameraImageRecord, CameraPatchField, CameraRefreshRecord, ConfiguredCameraRecord,
        },
    },
    persistence::public_content_sql::tests::fixture_content_from_sql_owner,
};

struct NoDates;

impl CameraFrameDateParseBoundary for NoDates {
    /// This fixture has no last-modified date.
    fn observed_milliseconds(&self, _: &str) -> Option<i64> {
        None
    }
}

struct NoOverrides;

impl WsfCameraOverrideAuthority for NoOverrides {
    type Error = ();

    /// Retain each fixture publication without static modification.
    fn camera_override(&mut self, _: &str) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        Ok(None)
    }
}

struct Clock(usize);

impl WsfCameraFrameModelClock for Clock {
    /// Sample a fixed instant once per known camera occurrence.
    fn now_ms(&mut self) -> i64 {
        self.0 += 1;
        10_000
    }
}

/// Borrow actual tracker results in JavaScript key order with actual SQL-owned content.
#[test]
fn retains_actual_frame_order_and_owned_notice_fields() {
    let mut tracker = CameraFrameStatusTracker::new();
    let mut cache = WsfCameraModelCache::new();
    // retain actual frame-source models with only the frame-owned image field set
    for id in ["10", "camera-x", "2"] {
        cache
            .get_or_create(
                CameraRefreshRecord::Configured(ConfiguredCameraRecord {
                    car_capacity: CameraPatchField::Absent,
                    cars_to_boat: CameraPatchField::Absent,
                    id: id.to_owned(),
                    image: CameraPatchField::Value(CameraImageRecord {
                        height: 480.0,
                        url: format!("https://frames.test/{id}.jpg"),
                        width: 640.0,
                    }),
                    is_active: CameraPatchField::Absent,
                    location: CameraPatchField::Absent,
                    order_from_terminal: CameraPatchField::Absent,
                    owner: CameraPatchField::Absent,
                    terminal_id: CameraPatchField::Absent,
                    title: CameraPatchField::Absent,
                }),
                &mut NoOverrides,
            )
            .expect("actual model");
    }
    let ids = ["10", "camera-x", "2", "missing", "10"].map(String::from);
    let mut clock = Clock(0);
    let PublicCameraFrameServiceStart::Pending { commands, mut read } =
        begin_wsf_camera_frame_model_service(&mut tracker, &ids, &cache, &mut clock)
            .expect("actual frame service")
    else {
        panic!("actual first read retains tracker commands");
    };
    assert_eq!(clock.0, 4);
    assert_eq!(commands.len(), 3);
    let mut settled = None;
    // settle the exact physical intent publications without invoking a transport
    for command in commands.into_iter().rev() {
        let CameraFrameHeadObservation::Published(publication) = tracker.observe_head(
            command,
            CameraFrameHeadOutcome::Response {
                status: 200,
                headers: CameraFrameHeadHeaders::default(),
            },
            &NoDates,
        ) else {
            panic!("exact held command");
        };
        match read.observe_publication(&publication) {
            PublicCameraFrameServiceObservation::Pending => {}
            PublicCameraFrameServiceObservation::Completed(result) => {
                assert!(settled.replace(result).is_none());
            }
            _ => panic!("unexpected tracker observation"),
        }
    }
    let frames = settled.expect("settled frame-service result");
    let notices = fixture_content_from_sql_owner();
    let frame_ptr = frames.envelope().frames.get("10").unwrap() as *const _;
    let notice_ptr = notices.announcements[0].body.as_ptr();
    let group = ActualCameraRouteGroup { frames, notices };
    group.with_public_values(|value| {
        assert_eq!(value.frame_order, ["2", "10", "camera-x"]);
        assert_eq!(
            value.frames.frames.get("10").unwrap() as *const _,
            frame_ptr
        );
        assert_eq!(value.notices.announcements[0].body.as_ptr(), notice_ptr);
    });
}
