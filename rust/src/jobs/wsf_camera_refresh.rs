//! WSF camera refresh with ordered cache writes and configured-camera fallback.

use std::collections::HashSet;

/// Match `Number.MAX_SAFE_INTEGER` for cameras without reviewed display order.
pub const UNCONFIGURED_CAMERA_ORDER: i64 = 9_007_199_254_740_991;

/// Carry one raw WSF camera feed entry after provider decoding.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCameraFeedEntry {
    pub camera: WsfCamera,
    pub terminal_id: i64,
}

/// Carry the WSF camera fields read by the current projection.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCamera {
    pub id: i64,
    pub image_height: f64,
    pub image_url: String,
    pub image_width: f64,
    pub is_active: bool,
    pub latitude: f64,
    pub longitude: f64,
    pub owner_name: Option<String>,
    pub owner_url: WsfCameraOwnerUrl,
    pub title: String,
}

/// Distinguish an absent response from a present response with no feed rows.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCamerasResponse {
    pub feed_content_list: Vec<WsfCameraFeedEntry>,
}

/// Preserve the owner URL's missing property, explicit null, and present text states.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfCameraOwnerUrl {
    Absent,
    Null,
    Value(String),
}

impl WsfCameraOwnerUrl {
    /// Project an explicitly nullable source or static catalog property.
    pub fn from_nullable(value: Option<&str>) -> Self {
        match value {
            Some(value) => Self::Value(value.to_owned()),
            None => Self::Null,
        }
    }

    /// Borrow present text without changing its empty-string meaning.
    pub fn as_deref(&self) -> Option<&str> {
        match self {
            Self::Value(value) => Some(value),
            Self::Absent | Self::Null => None,
        }
    }
}

/// Preserve the nullable owner URL emitted when a truthy owner name exists.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraOwnerRecord {
    pub name: String,
    pub url: WsfCameraOwnerUrl,
}

/// Preserve the nested image projection without provider-specific names.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraImageRecord {
    pub height: f64,
    pub url: String,
    pub width: f64,
}

/// Preserve the nested coordinate projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraLocationRecord {
    pub latitude: f64,
    pub longitude: f64,
}

/// Carry one complete upstream camera mutation before model overrides apply.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCameraRecord {
    pub car_capacity: Option<i64>,
    pub cars_to_boat: Option<i64>,
    pub id: String,
    pub image: CameraImageRecord,
    pub is_active: bool,
    pub location: CameraLocationRecord,
    pub order_from_terminal: i64,
    pub owner: Option<CameraOwnerRecord>,
    pub terminal_id: String,
    pub title: String,
}

/// Represent presence separately from a nullable or false field value.
#[derive(Clone, Debug, PartialEq)]
pub enum CameraPatchField<T> {
    Absent,
    Value(T),
}

/// Carry one partial configured-camera mutation from the reviewed catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct ConfiguredCameraRecord {
    pub car_capacity: CameraPatchField<Option<i64>>,
    pub cars_to_boat: CameraPatchField<Option<i64>>,
    pub id: String,
    pub image: CameraPatchField<CameraImageRecord>,
    pub is_active: CameraPatchField<bool>,
    pub location: CameraPatchField<CameraLocationRecord>,
    pub order_from_terminal: CameraPatchField<i64>,
    pub owner: CameraPatchField<Option<CameraOwnerRecord>>,
    pub terminal_id: CameraPatchField<String>,
    pub title: CameraPatchField<String>,
}

/// Keep complete upstream data distinct from partial configured mutations.
#[derive(Clone, Debug, PartialEq)]
pub enum CameraRefreshRecord {
    Wsf(WsfCameraRecord),
    Configured(ConfiguredCameraRecord),
}

impl CameraRefreshRecord {
    /// Return the string-coerced camera ID used by `getOrCreate`.
    fn id(&self) -> &str {
        // both source variants have already crossed their string coercion boundary
        match self {
            Self::Wsf(record) => &record.id,
            Self::Configured(record) => &record.id,
        }
    }
}

/// Keep provider and cache effects injectable without production wiring.
pub trait WsfCameraRefreshEffects {
    type Camera;
    type Error;

    /// Fetch the current camera response from the fixed WSF origin.
    fn fetch_cameras(&mut self) -> Result<Option<WsfCamerasResponse>, Self::Error>;

    /// Return reviewed static camera entries in object-values order.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord>;

    /// Find one camera by its string-coerced public ID.
    fn find_camera(&mut self, camera_id: &str) -> Result<Option<Self::Camera>, Self::Error>;

    /// Construct one camera before `getOrCreate` performs its initial save.
    fn construct_camera(&mut self, data: CameraRefreshRecord) -> Result<Self::Camera, Self::Error>;

    /// Apply one complete or partial mutation to an existing camera.
    fn update_camera(
        &mut self,
        camera: &mut Self::Camera,
        data: CameraRefreshRecord,
    ) -> Result<(), Self::Error>;

    /// Save one camera and apply the model's reviewed metadata overrides.
    fn save_camera(&mut self, camera: &mut Self::Camera) -> Result<(), Self::Error>;

    /// Read the current cache size for completion telemetry.
    fn cached_camera_count(&mut self) -> usize;
}

/// Name every rejecting effect in source order and by source branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCameraRefreshPhase {
    FetchCameras,
    FindWsfCamera,
    ConstructWsfCamera,
    InitialWsfSave,
    CreatedWsfSave,
    UpdateWsfCamera,
    ExistingWsfSave,
    FindConfiguredCamera,
    ConstructConfiguredCamera,
    InitialConfiguredSave,
    CreatedConfiguredSave,
    UpdateConfiguredCamera,
    ExistingConfiguredSave,
}

/// Report only fixed progress counts and the rejecting dependency error.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfCameraRefreshError<E> {
    pub phase: WsfCameraRefreshPhase,
    pub processed_configured_cameras: usize,
    pub processed_wsf_cameras: usize,
    pub source: E,
}

/// Expose the source's skip distinction and sanitized completion summary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfCameraRefreshResult {
    SkippedNoResponse,
    Refreshed {
        cached_cameras: usize,
        configured_cameras: usize,
        terminal_ids: Vec<String>,
        wsf_cameras: usize,
    },
}

#[derive(Clone, Copy)]
struct UpsertPhases {
    construct: WsfCameraRefreshPhase,
    created_save: WsfCameraRefreshPhase,
    existing_save: WsfCameraRefreshPhase,
    find: WsfCameraRefreshPhase,
    initial_save: WsfCameraRefreshPhase,
    update: WsfCameraRefreshPhase,
}

const WSF_UPSERT_PHASES: UpsertPhases = UpsertPhases {
    construct: WsfCameraRefreshPhase::ConstructWsfCamera,
    created_save: WsfCameraRefreshPhase::CreatedWsfSave,
    existing_save: WsfCameraRefreshPhase::ExistingWsfSave,
    find: WsfCameraRefreshPhase::FindWsfCamera,
    initial_save: WsfCameraRefreshPhase::InitialWsfSave,
    update: WsfCameraRefreshPhase::UpdateWsfCamera,
};

const CONFIGURED_UPSERT_PHASES: UpsertPhases = UpsertPhases {
    construct: WsfCameraRefreshPhase::ConstructConfiguredCamera,
    created_save: WsfCameraRefreshPhase::CreatedConfiguredSave,
    existing_save: WsfCameraRefreshPhase::ExistingConfiguredSave,
    find: WsfCameraRefreshPhase::FindConfiguredCamera,
    initial_save: WsfCameraRefreshPhase::InitialConfiguredSave,
    update: WsfCameraRefreshPhase::UpdateConfiguredCamera,
};

/// Refresh provider cameras before adding configured camera records.
pub fn refresh_wsf_cameras<E: WsfCameraRefreshEffects>(
    effects: &mut E,
) -> Result<WsfCameraRefreshResult, WsfCameraRefreshError<E::Error>> {
    // missing responses skip all cache and configured-camera work
    let Some(response) = effects
        .fetch_cameras()
        .map_err(|source| camera_error(WsfCameraRefreshPhase::FetchCameras, 0, 0, source))?
    else {
        return Ok(WsfCameraRefreshResult::SkippedNoResponse);
    };
    let mut processed_wsf_cameras = 0;
    let mut processed_configured_cameras = 0;
    let mut terminal_id_set = HashSet::new();
    let mut terminal_ids = Vec::new();
    // provider entries are normalized and saved synchronously in response order
    for entry in response.feed_content_list {
        let terminal_id = entry.terminal_id.to_string();
        // preserve first-seen terminal ordering from the JavaScript Set
        if terminal_id_set.insert(terminal_id.clone()) {
            terminal_ids.push(terminal_id.clone());
        }
        let data = CameraRefreshRecord::Wsf(map_wsf_camera(entry.camera, terminal_id));
        upsert_camera(
            effects,
            data,
            WSF_UPSERT_PHASES,
            processed_wsf_cameras,
            processed_configured_cameras,
        )?;
        processed_wsf_cameras += 1;
    }
    // configured values run only after every upstream camera has settled
    for configured in effects.configured_cameras() {
        // source substr(0,4) equals the three-character literal only for the exact ID
        if configured.id != "fyi" {
            continue;
        }
        let data = CameraRefreshRecord::Configured(configured);
        upsert_camera(
            effects,
            data,
            CONFIGURED_UPSERT_PHASES,
            processed_wsf_cameras,
            processed_configured_cameras,
        )?;
        processed_configured_cameras += 1;
    }
    Ok(WsfCameraRefreshResult::Refreshed {
        cached_cameras: effects.cached_camera_count(),
        configured_cameras: processed_configured_cameras,
        terminal_ids,
        wsf_cameras: processed_wsf_cameras,
    })
}

/// Project provider camera fields before model-level reviewed overrides apply.
fn map_wsf_camera(camera: WsfCamera, terminal_id: String) -> WsfCameraRecord {
    // the source treats an empty owner name as absent
    let owner = camera
        .owner_name
        .filter(|name| !name.is_empty())
        .map(|name| CameraOwnerRecord {
            name,
            url: camera.owner_url,
        });
    WsfCameraRecord {
        car_capacity: None,
        cars_to_boat: None,
        id: camera.id.to_string(),
        image: CameraImageRecord {
            height: camera.image_height,
            url: camera.image_url,
            width: camera.image_width,
        },
        is_active: camera.is_active,
        location: CameraLocationRecord {
            latitude: camera.latitude,
            longitude: camera.longitude,
        },
        order_from_terminal: UNCONFIGURED_CAMERA_ORDER,
        owner,
        terminal_id,
        title: camera.title,
    }
}

/// Execute the exact create-or-update save sequence for one camera.
fn upsert_camera<E: WsfCameraRefreshEffects>(
    effects: &mut E,
    data: CameraRefreshRecord,
    phases: UpsertPhases,
    processed_wsf_cameras: usize,
    processed_configured_cameras: usize,
) -> Result<(), WsfCameraRefreshError<E::Error>> {
    let existing = effects.find_camera(data.id()).map_err(|source| {
        camera_error(
            phases.find,
            processed_wsf_cameras,
            processed_configured_cameras,
            source,
        )
    })?;
    // getOrCreate saves new cameras once before the branch-specific save
    match existing {
        Some(mut camera) => {
            effects.update_camera(&mut camera, data).map_err(|source| {
                camera_error(
                    phases.update,
                    processed_wsf_cameras,
                    processed_configured_cameras,
                    source,
                )
            })?;
            effects.save_camera(&mut camera).map_err(|source| {
                camera_error(
                    phases.existing_save,
                    processed_wsf_cameras,
                    processed_configured_cameras,
                    source,
                )
            })?;
        }
        None => {
            let mut camera = effects.construct_camera(data).map_err(|source| {
                camera_error(
                    phases.construct,
                    processed_wsf_cameras,
                    processed_configured_cameras,
                    source,
                )
            })?;
            effects.save_camera(&mut camera).map_err(|source| {
                camera_error(
                    phases.initial_save,
                    processed_wsf_cameras,
                    processed_configured_cameras,
                    source,
                )
            })?;
            effects.save_camera(&mut camera).map_err(|source| {
                camera_error(
                    phases.created_save,
                    processed_wsf_cameras,
                    processed_configured_cameras,
                    source,
                )
            })?;
        }
    }
    Ok(())
}

/// Construct one phase-tagged error without camera or provider details.
fn camera_error<E>(
    phase: WsfCameraRefreshPhase,
    processed_wsf_cameras: usize,
    processed_configured_cameras: usize,
    source: E,
) -> WsfCameraRefreshError<E> {
    WsfCameraRefreshError {
        phase,
        processed_configured_cameras,
        processed_wsf_cameras,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateCameras.ts");
    const NODE_TEST: &str = include_str!("../../../tests/server/wsf-cameras.test.ts");

    // prove a missing response closes every cache and configured-camera effect
    #[test]
    fn missing_response_skips_without_cache_work() {
        let mut effects = Effects::missing();
        assert_eq!(
            refresh_wsf_cameras(&mut effects).unwrap(),
            WsfCameraRefreshResult::SkippedNoResponse
        );
        assert_eq!(effects.calls, vec![Call::Fetch]);
        assert!(NODE_SOURCE.contains("if (!response)"));
    }

    // prove complete mapping and both create-or-update branches in source order
    #[test]
    fn refresh_maps_and_saves_wsf_then_configured_cameras() {
        let configured_a = configured_camera("fyi", "configured a");
        let configured_b = configured_camera("fyi-b", "configured b");
        let mut effects = Effects::present(vec![
            feed(100, 7, Some("owner"), Some("https://owner.test")),
            feed(101, 7, Some(""), Some("ignored")),
            feed(102, 3, None, None),
        ]);
        effects.configured = vec![
            configured_camera("9035", "reviewed override"),
            configured_a.clone(),
            configured_b,
        ];
        effects.existing_ids = HashSet::from(["101".to_owned()]);
        effects.cached_count = 4;
        assert_eq!(
            refresh_wsf_cameras(&mut effects).unwrap(),
            WsfCameraRefreshResult::Refreshed {
                cached_cameras: 4,
                configured_cameras: 1,
                terminal_ids: vec!["7".to_owned(), "3".to_owned()],
                wsf_cameras: 3,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Fetch,
                Call::Find("100".to_owned()),
                Call::Construct("100".to_owned()),
                Call::Save("100".to_owned()),
                Call::Save("100".to_owned()),
                Call::Find("101".to_owned()),
                Call::Update("101".to_owned()),
                Call::Save("101".to_owned()),
                Call::Find("102".to_owned()),
                Call::Construct("102".to_owned()),
                Call::Save("102".to_owned()),
                Call::Save("102".to_owned()),
                Call::Configured,
                Call::Find("fyi".to_owned()),
                Call::Construct("fyi".to_owned()),
                Call::Save("fyi".to_owned()),
                Call::Save("fyi".to_owned()),
                Call::CachedCount,
            ]
        );
        assert_eq!(effects.inputs.len(), 4);
        assert_eq!(
            effects.inputs[3],
            CameraRefreshRecord::Configured(configured_a)
        );
        let CameraRefreshRecord::Wsf(first) = &effects.inputs[0] else {
            panic!("expected WSF camera input");
        };
        assert_eq!(
            first,
            &WsfCameraRecord {
                car_capacity: None,
                cars_to_boat: None,
                id: "100".to_owned(),
                image: CameraImageRecord {
                    height: 480.0,
                    url: "https://images.test/camera.jpg".to_owned(),
                    width: 640.0,
                },
                is_active: true,
                location: CameraLocationRecord {
                    latitude: 47.6,
                    longitude: -122.34,
                },
                order_from_terminal: UNCONFIGURED_CAMERA_ORDER,
                owner: Some(CameraOwnerRecord {
                    name: "owner".to_owned(),
                    url: WsfCameraOwnerUrl::Value("https://owner.test".to_owned()),
                }),
                terminal_id: "7".to_owned(),
                title: "terminal camera".to_owned(),
            }
        );
        let CameraRefreshRecord::Wsf(falsey_owner) = &effects.inputs[1] else {
            panic!("expected WSF camera input");
        };
        assert_eq!(falsey_owner.owner, None);
        assert!(NODE_SOURCE.contains("String(id).substr(0, 4) === \"fyi\""));
        assert!(NODE_TEST.contains("imports new cameras as complete SSR-safe records"));
    }

    // prove the create-only second save is a distinct rejecting boundary
    #[test]
    fn created_camera_second_save_failure_stops_later_work() {
        let mut effects = Effects::present(vec![feed(100, 7, None, None)]);
        effects.fail_call = Some(5);
        let error = refresh_wsf_cameras(&mut effects).unwrap_err();
        assert_eq!(error.phase, WsfCameraRefreshPhase::CreatedWsfSave);
        assert_eq!(error.processed_wsf_cameras, 0);
        assert_eq!(error.processed_configured_cameras, 0);
        assert!(!effects.calls.contains(&Call::Configured));
    }

    // prove a provider failure is phased before any configured or cache effect
    #[test]
    fn provider_failure_has_no_downstream_effects() {
        let mut effects = Effects::present(Vec::new());
        effects.fail_call = Some(1);
        let error = refresh_wsf_cameras(&mut effects).unwrap_err();
        assert_eq!(error.phase, WsfCameraRefreshPhase::FetchCameras);
        assert_eq!(effects.calls, vec![Call::Fetch]);
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        CachedCount,
        Configured,
        Construct(String),
        Fetch,
        Find(String),
        Save(String),
        Update(String),
    }

    #[derive(Clone, Debug)]
    struct FakeCamera {
        id: String,
    }

    struct Effects {
        cached_count: usize,
        calls: Vec<Call>,
        configured: Vec<ConfiguredCameraRecord>,
        existing_ids: HashSet<String>,
        fail_call: Option<usize>,
        inputs: Vec<CameraRefreshRecord>,
        response: Option<Option<WsfCamerasResponse>>,
    }

    impl Effects {
        /// Construct an absent provider response.
        fn missing() -> Self {
            Self::new(Some(None))
        }

        /// Construct a present provider response.
        fn present(feed_content_list: Vec<WsfCameraFeedEntry>) -> Self {
            Self::new(Some(Some(WsfCamerasResponse { feed_content_list })))
        }

        /// Construct an effect double with no cache mutations configured.
        fn new(response: Option<Option<WsfCamerasResponse>>) -> Self {
            Self {
                cached_count: 0,
                calls: Vec::new(),
                configured: Vec::new(),
                existing_ids: HashSet::new(),
                fail_call: None,
                inputs: Vec::new(),
                response,
            }
        }

        /// Record and optionally reject one exact one-based call position.
        fn record(&mut self, call: Call) -> Result<(), &'static str> {
            self.calls.push(call);
            // deterministic failure injection distinguishes repeated saves
            if self.fail_call == Some(self.calls.len()) {
                return Err("fixture failure");
            }
            Ok(())
        }
    }

    impl WsfCameraRefreshEffects for Effects {
        type Camera = FakeCamera;
        type Error = &'static str;

        /// Return the scripted provider result once.
        fn fetch_cameras(&mut self) -> Result<Option<WsfCamerasResponse>, Self::Error> {
            self.record(Call::Fetch)?;
            Ok(self.response.take().unwrap())
        }

        /// Return configured records in fixture order.
        fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord> {
            self.calls.push(Call::Configured);
            std::mem::take(&mut self.configured)
        }

        /// Return a camera only for scripted existing IDs.
        fn find_camera(&mut self, camera_id: &str) -> Result<Option<Self::Camera>, Self::Error> {
            self.record(Call::Find(camera_id.to_owned()))?;
            Ok(self.existing_ids.contains(camera_id).then(|| FakeCamera {
                id: camera_id.to_owned(),
            }))
        }

        /// Capture and construct one new camera.
        fn construct_camera(
            &mut self,
            data: CameraRefreshRecord,
        ) -> Result<Self::Camera, Self::Error> {
            self.record(Call::Construct(data.id().to_owned()))?;
            let id = data.id().to_owned();
            self.inputs.push(data);
            Ok(FakeCamera { id })
        }

        /// Capture one existing-camera mutation.
        fn update_camera(
            &mut self,
            camera: &mut Self::Camera,
            data: CameraRefreshRecord,
        ) -> Result<(), Self::Error> {
            self.record(Call::Update(camera.id.clone()))?;
            self.inputs.push(data);
            Ok(())
        }

        /// Record one cache save.
        fn save_camera(&mut self, camera: &mut Self::Camera) -> Result<(), Self::Error> {
            self.record(Call::Save(camera.id.clone()))
        }

        /// Return and record the scripted cache size.
        fn cached_camera_count(&mut self) -> usize {
            self.calls.push(Call::CachedCount);
            self.cached_count
        }
    }

    /// Construct one raw provider feed fixture.
    fn feed(
        camera_id: i64,
        terminal_id: i64,
        owner_name: Option<&str>,
        owner_url: Option<&str>,
    ) -> WsfCameraFeedEntry {
        WsfCameraFeedEntry {
            camera: WsfCamera {
                id: camera_id,
                image_height: 480.0,
                image_url: "https://images.test/camera.jpg".to_owned(),
                image_width: 640.0,
                is_active: true,
                latitude: 47.6,
                longitude: -122.34,
                owner_name: owner_name.map(str::to_owned),
                owner_url: WsfCameraOwnerUrl::from_nullable(owner_url),
                title: "terminal camera".to_owned(),
            },
            terminal_id,
        }
    }

    /// Construct one complete configured-only camera patch.
    fn configured_camera(id: &str, title: &str) -> ConfiguredCameraRecord {
        ConfiguredCameraRecord {
            car_capacity: CameraPatchField::Value(None),
            cars_to_boat: CameraPatchField::Value(None),
            id: id.to_owned(),
            image: CameraPatchField::Value(CameraImageRecord {
                height: 480.0,
                url: "https://images.test/configured.jpg".to_owned(),
                width: 640.0,
            }),
            is_active: CameraPatchField::Value(true),
            location: CameraPatchField::Value(CameraLocationRecord {
                latitude: 47.6,
                longitude: -122.34,
            }),
            order_from_terminal: CameraPatchField::Value(1),
            owner: CameraPatchField::Value(None),
            terminal_id: CameraPatchField::Value("7".to_owned()),
            title: CameraPatchField::Value(title.to_owned()),
        }
    }
}
