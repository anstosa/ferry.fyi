use super::*;
use crate::jobs::{
    public_camera_frame_service::PublicCameraFrameServiceStart,
    wsf_camera_model_cache::WsfCameraOverrideAuthority,
    wsf_camera_refresh::{
        CameraImageRecord, CameraPatchField, CameraRefreshRecord, ConfiguredCameraRecord,
    },
};

struct NoOverrides;

impl WsfCameraOverrideAuthority for NoOverrides {
    type Error = &'static str;

    /// Preserve each synthetic current publication without a static patch.
    fn camera_override(
        &mut self,
        _camera_id: &str,
    ) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        Ok(None)
    }
}

#[derive(Default)]
struct Clock {
    calls: usize,
    values: Vec<i64>,
}

impl WsfCameraFrameModelClock for Clock {
    /// Return fixture values in exact selected-occurrence order.
    fn now_ms(&mut self) -> i64 {
        let value = self.values[self.calls];
        self.calls += 1;
        value
    }
}

/// Build one partial configured publication with only the frame-owned image field present.
fn configured(id: &str, image_url: Option<&str>) -> ConfiguredCameraRecord {
    ConfiguredCameraRecord {
        car_capacity: CameraPatchField::Absent,
        cars_to_boat: CameraPatchField::Absent,
        id: id.to_owned(),
        image: image_url.map_or(CameraPatchField::Absent, |url| {
            CameraPatchField::Value(CameraImageRecord {
                height: 0.0,
                url: url.to_owned(),
                width: 0.0,
            })
        }),
        is_active: CameraPatchField::Absent,
        location: CameraPatchField::Absent,
        order_from_terminal: CameraPatchField::Absent,
        owner: CameraPatchField::Absent,
        terminal_id: CameraPatchField::Absent,
        title: CameraPatchField::Absent,
    }
}

/// Install one current model publication through the actual retained cache.
fn install(cache: &mut WsfCameraModelCache, id: &str, image_url: Option<&str>) {
    cache
        .get_or_create(
            CameraRefreshRecord::Configured(configured(id, image_url)),
            &mut NoOverrides,
        )
        .expect("cache camera fixture");
}

/// Extract pending commands without executing HTTP or timers.
fn pending(
    start: PublicCameraFrameServiceStart,
) -> Vec<crate::jobs::camera_frame_status_tracker::CameraFrameHeadCommand> {
    match start {
        PublicCameraFrameServiceStart::Pending { commands, .. } => commands,
        PublicCameraFrameServiceStart::Ready(_) => panic!("expected pending frame source"),
    }
}

/// Match actual source lookup, absent filtering, duplicate retention, and frame field projection.
#[test]
fn projection_matches_actual_model_selection_trace() {
    let mut cache = WsfCameraModelCache::new();
    install(&mut cache, "10", Some("https://frames/10.jpg"));
    install(&mut cache, "2", Some("https://frames/2.jpg"));
    let requested = ["missing", "10", "2", "10"].map(String::from);
    let projected = project_camera_sources(&cache, &requested).expect("exact image sources");
    let selected = projected
        .iter()
        .map(|camera| (camera.id.as_str(), camera.image_url.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        selected,
        [
            ("10", "https://frames/10.jpg"),
            ("2", "https://frames/2.jpg"),
            ("10", "https://frames/10.jpg"),
        ]
    );
    println!(
        "TRACE [\"camera-frame-model-source\",{{\"lookups\":[\"missing\",\"10\",\"2\",\"10\"],\"sources\":[[\"10\",\"https://frames/10.jpg\"],[\"2\",\"https://frames/2.jpg\"],[\"10\",\"https://frames/10.jpg\"]],\"sourceUpdatedAt\":10}}]"
    );
}

/// Feed duplicates and absent models through the existing tracker boundary unchanged.
#[test]
fn service_preserves_duplicate_waiters_and_drops_only_absent_models() {
    let mut cache = WsfCameraModelCache::new();
    install(&mut cache, "10", Some("https://frames/10.jpg"));
    install(&mut cache, "2", Some("https://frames/2.jpg"));
    let requested = ["missing", "10", "2", "10"].map(String::from);
    let mut tracker = CameraFrameStatusTracker::new();
    let mut clock = Clock {
        calls: 0,
        values: vec![10_000, 20_000, 10_001],
    };
    let commands = pending(
        begin_wsf_camera_frame_model_service(&mut tracker, &requested, &cache, &mut clock)
            .expect("current model sources"),
    );
    assert_eq!(clock.calls, 3);
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].camera_id(), "10");
    assert_eq!(commands[0].url(), "https://frames/10.jpg");
    assert_eq!(commands[1].camera_id(), "2");
    assert_eq!(commands[1].url(), "https://frames/2.jpg");
}

/// Reject a mixed partial publication before any clock or HEAD admission begins.
#[test]
fn partial_known_camera_reports_exact_preflight_gap() {
    let mut cache = WsfCameraModelCache::new();
    install(&mut cache, "10", Some("https://frames/10.jpg"));
    install(&mut cache, "partial", None);
    let requested = ["unknown", "10", "partial"].map(String::from);
    let mut tracker = CameraFrameStatusTracker::new();
    let mut clock = Clock {
        calls: 0,
        values: vec![10_000],
    };
    assert!(matches!(
        begin_wsf_camera_frame_model_service(&mut tracker, &requested, &cache, &mut clock),
        Err(WsfCameraFrameModelSourceError::MissingImage {
            camera_id,
            requested_index: 2,
            selected_before: 1,
        }) if camera_id == "partial"
    ));
    assert_eq!(clock.calls, 0);
    let commands = pending(
        begin_wsf_camera_frame_model_service(&mut tracker, &["10".to_owned()], &cache, &mut clock)
            .expect("tracker remained unstarted"),
    );
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].camera_id(), "10");
}

/// Resolve the current same-object image publication at the begin call.
#[test]
fn service_reads_latest_publication_without_complete_camera_projection() {
    let mut cache = WsfCameraModelCache::new();
    install(&mut cache, "10", Some("https://frames/old.jpg"));
    let retained = cache.get("10").expect("retained camera");
    cache
        .update::<&'static str>(
            &retained,
            CameraRefreshRecord::Configured(configured("10", Some("https://frames/current.jpg"))),
        )
        .expect("publish current image");
    assert!(retained.complete_record().is_none());
    let mut tracker = CameraFrameStatusTracker::new();
    let mut clock = Clock {
        calls: 0,
        values: vec![10_000],
    };
    let commands = pending(
        begin_wsf_camera_frame_model_service(&mut tracker, &["10".to_owned()], &cache, &mut clock)
            .expect("current partial model image"),
    );
    assert_eq!(commands[0].url(), "https://frames/current.jpg");
}

/// Keep an unknown-only source synchronous and free of clock or HEAD effects.
#[test]
fn unknown_only_selection_is_ready_without_clock() {
    let cache = WsfCameraModelCache::new();
    let mut tracker = CameraFrameStatusTracker::new();
    let mut clock = Clock::default();
    let start = begin_wsf_camera_frame_model_service(
        &mut tracker,
        &["missing".to_owned(), "missing".to_owned()],
        &cache,
        &mut clock,
    )
    .expect("unknown models are filtered");
    assert!(matches!(start, PublicCameraFrameServiceStart::Ready(_)));
    assert_eq!(clock.calls, 0);
}
