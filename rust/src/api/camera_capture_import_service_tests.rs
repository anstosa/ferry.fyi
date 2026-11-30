use super::*;
use std::{
    future::ready,
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

type Json = CameraDiagnosticJsonValue;

/// Settle deliberately synchronous inert repository futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly pending"),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Promotion,
    Manifest,
    Session,
}

struct Storage {
    trace: Mutex<Vec<String>>,
    session: Option<Json>,
    records: Vec<CameraCaptureStoredRecord>,
    manifest: Option<Json>,
    failure: Option<Failure>,
    written_manifest: Mutex<Option<Json>>,
    written_session: Mutex<Option<Json>>,
}

impl CameraCaptureImportEffects for Storage {
    type Error = Failure;

    /// Return one inert identity after observing the repository selection phase.
    fn existing_capture_run<'effect>(
        &'effect self,
        requested_session_id: &'effect str,
    ) -> impl Future<Output = Result<CameraCaptureRunIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("existing".into());
        assert_eq!(requested_session_id, "capture-run");
        ready(Ok(CameraCaptureRunIdentity::from_contained_run(
            requested_session_id.into(),
        )
        .unwrap()))
    }

    /// Return the retained session without performing a physical read.
    fn read_capture_session(
        &self,
        run: &CameraCaptureRunIdentity,
    ) -> impl Future<Output = Result<Option<Json>, Self::Error>> + Send {
        self.trace.lock().unwrap().push("session".into());
        assert_eq!(run.session_id(), "capture-run");
        ready(Ok(self.session.clone()))
    }

    /// Model both concurrently started source reads in their source call order.
    fn read_import_sources(
        &self,
        run: &CameraCaptureRunIdentity,
    ) -> impl Future<Output = Result<CameraCaptureImportSources, Self::Error>> + Send {
        assert_eq!(run.session_id(), "capture-run");
        self.trace
            .lock()
            .unwrap()
            .extend(["records".to_owned(), "manifest".to_owned()]);
        ready(Ok(CameraCaptureImportSources {
            records: self.records.clone(),
            benchmark_manifest: self.manifest.clone(),
        }))
    }

    /// Observe the unconditional post-manifest-validation directory admission.
    fn ensure_benchmark_frames(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("ensure".into());
        ready(Ok(()))
    }

    /// Observe one selected promotion and optionally reject its physical operation.
    fn promote_capture_frame(
        &self,
        _run: &CameraCaptureRunIdentity,
        source: &CameraCaptureStoredFrame,
        destination: &CameraCaptureBenchmarkFrame,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push(format!(
            "promote:{}:{}",
            source.record_file(),
            destination.file_name()
        ));
        // configured promotion failure
        ready(if self.failure == Some(Failure::Promotion) {
            Err(Failure::Promotion)
        } else {
            Ok(())
        })
    }

    /// Retain the exact manifest payload at the atomic-write boundary.
    fn write_benchmark_manifest(
        &self,
        manifest: Json,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("atomic-manifest".into());
        *self.written_manifest.lock().unwrap() = Some(manifest);
        // configured manifest failure
        ready(if self.failure == Some(Failure::Manifest) {
            Err(Failure::Manifest)
        } else {
            Ok(())
        })
    }

    /// Return the fixed source clock while preserving its effect position.
    fn now_iso8601(&self) -> String {
        self.trace.lock().unwrap().push("clock".into());
        "2026-11-25T20:00:00.000Z".into()
    }

    /// Retain the exact final session payload at its ordinary-write boundary.
    fn write_capture_session(
        &self,
        _run: &CameraCaptureRunIdentity,
        session: Json,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("session-write".into());
        *self.written_session.lock().unwrap() = Some(session);
        // configured session failure
        ready(if self.failure == Some(Failure::Session) {
            Err(Failure::Session)
        } else {
            Ok(())
        })
    }
}

/// Build one admitted stored record with retained frame-size field order.
fn record(
    camera_id: &str,
    captured_at: &str,
    file: &str,
    sha256: &str,
) -> CameraCaptureStoredRecord {
    CameraCaptureStoredRecord {
        camera_id: camera_id.into(),
        camera_name: format!("Camera {camera_id}"),
        captured_at: captured_at.into(),
        content_type: "image/jpeg".into(),
        frame: CameraCaptureStoredFrame::from_manifest_file(file.into()).unwrap(),
        frame_size: Json::Object(vec![
            ("height".into(), Json::Number(100.0)),
            ("width".into(), Json::Number(200.0)),
        ]),
        sha256: sha256.into(),
        source_image_url: "https://example.test/camera.jpg".into(),
    }
}

/// Build the happy source fixture with one existing and two intra-run duplicates.
fn happy_storage(failure: Option<Failure>) -> Storage {
    Storage {
        trace: Mutex::default(),
        session: Some(Json::Object(vec![
            ("status".into(), Json::String("completed".into())),
            ("importedFrames".into(), Json::String("0x2".into())),
            ("retained".into(), Json::String("keep".into())),
        ])),
        records: vec![
            record(
                "camera-a",
                "2026-11-25T19:00:00.000Z",
                "frames/duplicate.jpg",
                "hash-a",
            ),
            record(
                "Camera B",
                "2026-11-25T19:01:00.000Z",
                "frames/new-frame.JPEG",
                "hash-b",
            ),
            record(
                "Camera B",
                "2026-11-25T19:02:00.000Z",
                "frames/later.jpg",
                "hash-b",
            ),
            record(
                "camera-c",
                "2026/11/25 19:03:00Z",
                "FRAMES/recovered.PNG",
                "hash-c",
            ),
        ],
        manifest: Some(Json::Object(vec![
            ("tag".into(), Json::String("retained".into())),
            (
                "frames".into(),
                Json::Array(vec![Json::Object(vec![
                    ("cameraId".into(), Json::String("camera-a".into())),
                    ("sha256".into(), Json::String("hash-a".into())),
                    ("file".into(), Json::String("frames/existing.jpg".into())),
                    ("frameId".into(), Json::String("existing".into())),
                    ("retained".into(), Json::Bool(true)),
                ])]),
            ),
        ])),
        failure,
        written_manifest: Mutex::default(),
        written_session: Mutex::default(),
    }
}

/// Borrow one object field in focused assertions.
fn field<'value>(value: &'value Json, key: &str) -> &'value Json {
    let Json::Object(fields) = value else {
        panic!("expected object");
    };
    fields
        .iter()
        .find(|(candidate, _)| candidate == key)
        .map(|(_, value)| value)
        .unwrap()
}

/// Project one benchmark frame into the stable differential observation.
fn frame_observation(frame: &Json) -> String {
    let string = |key| {
        let Json::String(value) = field(frame, key) else {
            panic!("expected string field");
        };
        value.as_str()
    };
    format!(
        "{}:{}:{}:{}",
        string("cameraId"),
        string("sha256"),
        string("file"),
        string("frameId")
    )
}

/// Execute the source-equivalent happy import and print its compact oracle observation.
#[test]
fn matches_actual_import_projection_and_order() {
    let storage = happy_storage(None);
    assert_eq!(
        settle(import_camera_capture_run(&storage, "capture-run")),
        Ok(2)
    );
    let trace = storage.trace.lock().unwrap().join(",");
    assert_eq!(
        trace,
        "existing,session,records,manifest,ensure,promote:frames/new-frame.JPEG:capture-run-camera-b-2026-11-25t19-01-00-000z.jpeg,promote:FRAMES/recovered.PNG:capture-run-camera-c-2026-11-25-19-03-00z.png,atomic-manifest,clock,session-write"
    );
    let manifest = storage.written_manifest.lock().unwrap().clone().unwrap();
    assert_eq!(field(&manifest, "tag"), &Json::String("retained".into()));
    let Json::Array(frames) = field(&manifest, "frames") else {
        panic!("expected frames");
    };
    assert_eq!(frames.len(), 3);
    assert_eq!(field(&frames[0], "retained"), &Json::Bool(true));
    assert_eq!(field(&frames[1], "role"), &Json::String("test".into()));
    assert_eq!(
        field(&frames[1], "frameSize"),
        &Json::Object(vec![
            ("height".into(), Json::Number(100.0)),
            ("width".into(), Json::Number(200.0)),
        ])
    );
    let session = storage.written_session.lock().unwrap().clone().unwrap();
    assert_eq!(field(&session, "importedFrames"), &Json::Number(4.0));
    assert_eq!(
        field(&session, "importedAt"),
        &Json::String("2026-11-25T20:00:00.000Z".into())
    );
    assert_eq!(field(&session, "retained"), &Json::String("keep".into()));
    let observations = frames
        .iter()
        .map(frame_observation)
        .collect::<Vec<_>>()
        .join(";");
    println!("capture import begin");
    println!("2|{trace}|{observations}|completed:4:2026-11-25T20:00:00.000Z:keep");
    println!("capture import end");
}

/// All three source terminal states are admitted and every other shape stops early.
#[test]
fn terminal_guard_precedes_source_reads() {
    // rejected status pass
    for status in ["starting", "", "complete"] {
        let mut storage = happy_storage(None);
        storage.session = Some(Json::Object(vec![(
            "status".into(),
            Json::String(status.into()),
        )]));
        let error = settle(import_camera_capture_run(&storage, "capture-run")).unwrap_err();
        assert_eq!(error, CameraCaptureImportError::TerminalRunRequired);
        assert_eq!(*storage.trace.lock().unwrap(), ["existing", "session"]);
    }
    // admitted status pass
    for status in ["completed", "failed", "stopped"] {
        let mut storage = happy_storage(None);
        storage.records.clear();
        storage.session = Some(Json::Object(vec![(
            "status".into(),
            Json::String(status.into()),
        )]));
        assert_eq!(
            settle(import_camera_capture_run(&storage, "capture-run")),
            Ok(0)
        );
    }
    let mut array_status = happy_storage(None);
    array_status.records.clear();
    array_status.session = Some(Json::Object(vec![(
        "status".into(),
        Json::Array(vec![Json::String("completed".into())]),
    )]));
    assert_eq!(
        settle(import_camera_capture_run(&array_status, "capture-run")),
        Ok(0)
    );
}

/// A missing or malformed manifest fails before the directory or promotion effects.
#[test]
fn manifest_guard_precedes_mutation() {
    // unavailable manifest pass
    for manifest in [None, Some(Json::Object(vec![])), Some(Json::Null)] {
        let mut storage = happy_storage(None);
        storage.manifest = manifest;
        let error = settle(import_camera_capture_run(&storage, "capture-run")).unwrap_err();
        assert_eq!(
            error,
            CameraCaptureImportError::BenchmarkManifestUnavailable
        );
        assert_eq!(
            *storage.trace.lock().unwrap(),
            ["existing", "session", "records", "manifest"]
        );
    }
}

/// Promotion and manifest failures prevent every later source effect.
#[test]
fn failures_stop_at_the_source_effect_boundary() {
    let promotion = happy_storage(Some(Failure::Promotion));
    assert_eq!(
        settle(import_camera_capture_run(&promotion, "capture-run")),
        Err(CameraCaptureImportError::Effect(Failure::Promotion))
    );
    assert!(
        !promotion
            .trace
            .lock()
            .unwrap()
            .contains(&"atomic-manifest".into())
    );

    let manifest = happy_storage(Some(Failure::Manifest));
    assert_eq!(
        settle(import_camera_capture_run(&manifest, "capture-run")),
        Err(CameraCaptureImportError::Effect(Failure::Manifest))
    );
    assert!(!manifest.trace.lock().unwrap().contains(&"clock".into()));
    assert!(manifest.written_session.lock().unwrap().is_none());

    let session = happy_storage(Some(Failure::Session));
    assert_eq!(
        settle(import_camera_capture_run(&session, "capture-run")),
        Err(CameraCaptureImportError::Effect(Failure::Session))
    );
    assert!(session.written_manifest.lock().unwrap().is_some());
    assert!(session.written_session.lock().unwrap().is_some());
}

/// The typed record identity rejects every traversal and unsupported extension shape.
#[test]
fn stored_frame_identity_matches_the_source_allowlist() {
    // rejected identity pass
    for invalid in [
        "../outside.jpg",
        "/outside.jpg",
        "frames/../outside.jpg",
        "frames/a.gif",
        "frames/.jpg",
        "frames/a/b.jpg",
    ] {
        assert!(CameraCaptureStoredFrame::from_manifest_file(invalid.into()).is_none());
    }
    // admitted identity pass
    for valid in ["frames/a.jpg", "FRAMES/A.JPEG", "frames/a_b-c.PNG"] {
        assert!(CameraCaptureStoredFrame::from_manifest_file(valid.into()).is_some());
    }
}

/// JSON-reachable Number coercions preserve session counter assignment semantics.
#[test]
fn session_counter_uses_javascript_number_coercion() {
    // coercion case pass
    for (value, expected) in [
        (Json::Null, 2.0),
        (Json::Bool(true), 3.0),
        (Json::String(" 5 ".into()), 7.0),
        (Json::String("0b11".into()), 5.0),
        (Json::Array(vec![Json::String("4".into())]), 6.0),
    ] {
        let mut session = Json::Object(vec![
            ("status".into(), Json::String("completed".into())),
            ("importedFrames".into(), value),
        ]);
        update_session(&mut session, 2, "now".into());
        assert_eq!(field(&session, "importedFrames"), &Json::Number(expected));
    }
    assert_eq!(
        js_string_number("0x1fffffffffffff"),
        9_007_199_254_740_991.0
    );
    assert_eq!(
        js_string_number("0x20000000000001"),
        9_007_199_254_740_992.0
    );
    assert_eq!(
        js_string_number("0x20000000000003"),
        9_007_199_254_740_996.0
    );
}
