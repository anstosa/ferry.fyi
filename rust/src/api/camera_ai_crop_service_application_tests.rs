use std::{
    collections::BTreeMap,
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{
        CameraAreaOccupancyType, CameraDetectionArea, CameraDetectionAreasConfig,
        CameraDetectionAreasConfigCoordinateSpace, CameraDetectionAreasConfigOrigin,
        CameraDetectionAreasConfigPointFormat, CameraDetectionAreasConfigSchemaVersion,
        CameraDetectionCameraConfig, CameraDetectionCameraConfigFrameSize, WsfStatus,
    },
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::OwnerAuthorizer,
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        rate_limit::IpPartition,
    },
};

use super::*;
use crate::api::{
    camera_ai_crop_service::{
        CameraAiCropPreparationRequest, CameraAiCropSourceEvidence, CameraAiPreparedCrop,
        CameraAiSavedCropConfig,
    },
    camera_ai_mutation::{
        CameraAiMutationAdmission, CameraAiMutationRequest, mutate_camera_ai_route,
    },
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
};

/// Poll only deliberately ready inert fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // fixture effects never yield to an executor
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one ordinary validated owner subject.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|fixture".into()),
        }))
    }

    /// Keep the inert token non-revoked.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain one verified-user proof through the actual auth boundary.
fn verified_user() -> crate::http::application_auth::AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            body_access_token: None,
            dpop_proof: None,
            form_encoded: false,
            method: "POST",
            query_access_token: None,
            request_url: "https://fixture.invalid/api/admin/camera-detection/crop-preview",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

struct Identity {
    events: Arc<Mutex<Vec<String>>>,
}

impl OwnerIdentityEffects for Identity {
    type Error = ();

    /// Freeze the owner cache clock.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the selected owner identity through the retained port.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.events.lock().unwrap().push("owner".into());
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: "auth0|fixture".into(),
        }))
    }

    /// Keep the compatibility lookup unreachable.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Identity {
    /// Delegate one inert byte comparison.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        provided == expected
    }
}

#[derive(Clone, Copy)]
enum CropMode {
    Success,
    PreparationFailure,
}

struct CropEffects {
    events: Arc<Mutex<Vec<String>>>,
    mode: CropMode,
}

impl CameraAiCropServiceEffects for CropEffects {
    type ReadError = ();
    type PreparationError = &'static str;

    /// Return one typed current saved camera and its exact raw JSON projection.
    fn read_saved_config(
        &mut self,
        camera_id: &str,
    ) -> impl Future<Output = Result<CameraAiSavedCropConfig, Self::ReadError>> + Send {
        self.events
            .lock()
            .unwrap()
            .push(format!("read:{camera_id}"));
        ready(Ok(saved_config()))
    }

    /// Return inert prepared evidence from the request-local owner.
    fn prepare(
        &mut self,
        request: &CameraAiCropPreparationRequest,
        _timeout_ms: u64,
    ) -> impl Future<Output = Result<CameraAiPreparedCrop, Self::PreparationError>> + Send {
        self.events
            .lock()
            .unwrap()
            .push(format!("prepare:{}", request.camera_id));
        ready(match self.mode {
            CropMode::PreparationFailure => Err("known preparation"),
            CropMode::Success => Ok(CameraAiPreparedCrop {
                source: Some(CameraAiCropSourceEvidence {
                    bytes: vec![0],
                    content_type: "image/png".into(),
                }),
                image: vec![
                    (
                        "fingerprint".into(),
                        CameraDiagnosticJsonValue::String("fixture-fingerprint".into()),
                    ),
                    (
                        "nested".into(),
                        CameraDiagnosticJsonValue::Object(vec![(
                            "kept".into(),
                            CameraDiagnosticJsonValue::Bool(true),
                        )]),
                    ),
                    (
                        "cameraId".into(),
                        CameraDiagnosticJsonValue::String(request.camera_id.clone()),
                    ),
                ],
            }),
        })
    }

    /// Return one deterministic digest while recording its exact input.
    fn sha256_hex(&mut self, value: &str) -> String {
        self.events.lock().unwrap().push(format!("digest:{value}"));
        "fixture-digest".into()
    }
}

struct Owner {
    events: Arc<Mutex<Vec<String>>>,
    mode: CropMode,
}

impl CameraAiMutationApplicationOwner for Owner {
    type CropEffects = CropEffects;

    /// Create a fresh effect owner for every manual preview request.
    fn crop_effects(&self) -> Self::CropEffects {
        self.events.lock().unwrap().push("crop-owner".into());
        CropEffects {
            events: Arc::clone(&self.events),
            mode: self.mode,
        }
    }

    /// Preserve one known preparation failure as a public 422 response.
    fn classify_preparation_failure(error: &'static str) -> CameraAiMutationFailure {
        CameraAiMutationFailure::Expected {
            status: 422,
            message: error.into(),
        }
    }

    /// Return one acknowledged inert run through the existing operation.
    fn start_diagnostic_run(
        &self,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.events.lock().unwrap().push("start".into());
        ready(Ok("run-fixture".into()))
    }

    /// return one acknowledged camera-scoped inert run through the existing operation.
    fn start_camera_diagnostic_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect {
        self.events
            .lock()
            .unwrap()
            .push(format!("start-camera:{camera_id}"));
        ready(Ok(format!("run-{camera_id}")))
    }

    /// Return one inert reset generation through the existing operation.
    fn reset_diagnostic_history(
        &self,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.events.lock().unwrap().push("reset".into());
        ready(Ok("generation-fixture".into()))
    }
}

/// Build one schema-proven disabled camera document.
fn saved_config() -> CameraAiSavedCropConfig {
    let mut cameras = BTreeMap::new();
    cameras.insert(
        "camera-a".into(),
        CameraDetectionCameraConfig {
            allowed_areas: vec![CameraDetectionArea {
                id: "lane-a".into(),
                label: "Lane A".into(),
                polygon: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
                r#type: CameraAreaOccupancyType::QueueLane,
            }],
            detection_enabled: Some(false),
            display_name: "Fixture".into(),
            excluded_area_notes: Vec::new(),
            excluded_areas: Vec::new(),
            frame_size: CameraDetectionCameraConfigFrameSize {
                height: 100.0,
                width: 200.0,
            },
            image_url: "https://images.wsdot.wa.gov/fixture.jpg".into(),
            requires_daylight_review: false,
            reviewed: false,
            terminal: "Fixture".into(),
            terminal_id: "1".into(),
            title: "Fixture".into(),
        },
    );
    CameraAiSavedCropConfig {
        config: CameraDetectionAreasConfig {
            camera_ids: vec!["camera-a".into()],
            cameras,
            coordinate_space: CameraDetectionAreasConfigCoordinateSpace::NormalizedImage,
            origin: CameraDetectionAreasConfigOrigin::TopLeft,
            point_format: CameraDetectionAreasConfigPointFormat,
            reviewed_camera_ids: Vec::new(),
            schema_version: CameraDetectionAreasConfigSchemaVersion,
            status: "draft".into(),
        },
        saved_config_json: Some("{\"reviewed\":false}".into()),
    }
}

/// Construct one full application with shared inert trace storage.
fn application(
    mode: CropMode,
) -> (
    CameraAiMutationApplication<Identity, Owner>,
    Arc<Mutex<Vec<String>>>,
) {
    let events = Arc::new(Mutex::new(Vec::new()));
    (
        CameraAiMutationApplication::new(
            Identity {
                events: Arc::clone(&events),
            },
            Owner {
                events: Arc::clone(&events),
                mode,
            },
        ),
        events,
    )
}

/// Run the actual crop route with the concrete application adapter.
#[test]
fn actual_crop_route_uses_request_local_native_service() {
    let (application, events) = application(CropMode::Success);
    let response = settle(mutate_camera_ai_route(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraAiMutationRequest::CropPreview(AdminTypedConfirmationBody::Object(vec![(
            "cameraId".into(),
            AdminConfirmationJsonValue::String("camera-a".into()),
        )])),
        CameraAiMutationAdmission {
            limits: &CameraDiagnosticRateLimits::default(),
            partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
            now_ms: 1_000,
            partition_digest: [0; 6],
        },
        || WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        },
        &application,
    ))
    .unwrap();
    assert_eq!(response.status, 200);
    assert_eq!(
        response.representation(),
        b"{\"cameraId\":\"camera-a\",\"annotationDigest\":\"fixture-digest\",\"savedConfigJson\":\"{\\\"reviewed\\\":false}\",\"source\":{\"imageBase64\":\"AA==\",\"contentType\":\"image/png\"},\"prepared\":{\"fingerprint\":\"fixture-fingerprint\",\"nested\":{\"kept\":true},\"cameraId\":\"camera-a\"}}\n"
    );
    assert_eq!(
        *events.lock().unwrap(),
        [
            "owner",
            "crop-owner",
            "read:camera-a",
            "prepare:camera-a",
            "digest:{\"reviewed\":false}",
        ]
    );
}

/// Preserve the retained preparation-error classification at the route boundary.
#[test]
fn preparation_classification_reaches_actual_route() {
    let (application, events) = application(CropMode::PreparationFailure);
    let response = settle(mutate_camera_ai_route(
        DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        &OwnerAuthorizer::new(),
        &verified_user(),
        CameraAiMutationRequest::CropPreview(AdminTypedConfirmationBody::Object(vec![(
            "cameraId".into(),
            AdminConfirmationJsonValue::String("camera-a".into()),
        )])),
        CameraAiMutationAdmission {
            limits: &CameraDiagnosticRateLimits::default(),
            partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
            now_ms: 1_000,
            partition_digest: [1; 6],
        },
        || WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        },
        &application,
    ))
    .unwrap();
    assert_eq!(response.status, 422);
    assert_eq!(
        response.representation(),
        b"{\"error\":\"known preparation\"}\n"
    );
    assert_eq!(
        *events.lock().unwrap(),
        ["owner", "crop-owner", "read:camera-a", "prepare:camera-a"]
    );
}

/// Delegate start and reset operations without routing them through crop effects.
#[test]
fn delegates_existing_durable_operations() {
    let (application, events) = application(CropMode::Success);
    // both delegated fixture operations must acknowledge success
    let Ok(run_id) = settle(CameraAiMutationEffects::start_run(&application)) else {
        panic!("fixture start failed");
    };
    assert_eq!(run_id, "run-fixture");
    // camera selection remains independent of crop-owner construction
    let Ok(camera_run_id) = settle(CameraAiMutationEffects::start_camera_run(
        &application,
        "9048",
    )) else {
        panic!("fixture selected start failed");
    };
    assert_eq!(camera_run_id, "run-9048");
    // reset remains independent of crop-owner construction
    let Ok(generation) = settle(CameraAiMutationEffects::reset(&application)) else {
        panic!("fixture reset failed");
    };
    assert_eq!(generation, "generation-fixture");
    assert_eq!(
        *events.lock().unwrap(),
        ["start", "start-camera:9048", "reset"]
    );
}
