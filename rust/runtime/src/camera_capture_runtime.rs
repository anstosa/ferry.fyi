//! Physical repository and recorder ports for development camera capture runs.

use ferry_application::{
    api::{
        camera_capture_import_service::{
            CameraCaptureImportEffects as CameraCaptureRepositoryImportEffects,
            CameraCaptureImportSources, CameraCaptureRunIdentity, CameraCaptureStoredFrame,
            CameraCaptureStoredRecord, import_camera_capture_run,
        },
        camera_capture_lifecycle_service::{
            CameraCaptureImportEffects as CameraCaptureLifecycleImportEffects,
            CameraCaptureLifecycleEffects, CameraCaptureRecorderEnding, CameraCaptureRecorderPlan,
            CameraCaptureRunHandle,
        },
        camera_capture_mutation::{CameraCaptureFailure, CameraCaptureRunRequest},
        camera_capture_summary_service::{
            CameraCaptureDirectoryEntry, CameraCaptureListEffects, CameraCaptureRequestFacts,
            CameraCaptureRunFacts, CameraCaptureSessionFacts,
        },
        camera_capture_validation::valid_session_id,
        camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
        camera_diagnostic_document_mutation_wire::encode_camera_diagnostic_document,
    },
    contract::{
        CameraAreaOccupancyType, CameraDetectionArea, CameraDetectionAreasConfig,
        CameraDetectionAreasConfigCoordinateSpace, CameraDetectionAreasConfigOrigin,
        CameraDetectionAreasConfigPointFormat, CameraDetectionAreasConfigSchemaVersion,
        CameraDetectionCameraConfig, CameraDetectionCameraConfigFrameSize,
    },
};
use serde::{
    Deserialize,
    de::{MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use std::{
    cmp::Ordering,
    collections::BTreeMap,
    ffi::OsStr,
    fmt,
    fs::OpenOptions,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Mutex,
    sync::atomic::{AtomicU64, Ordering as AtomicOrdering},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
    task::JoinHandle,
};

const MAX_CAPTURE_JSON: u64 = 4 * 1024 * 1024;
const MAX_CAPTURE_MANIFEST: u64 = 64 * 1024 * 1024;
const MAX_CAPTURE_FRAME: u64 = 32 * 1024 * 1024;
const MAX_CAPTURE_LOG_TAIL_READ: u64 = 16 * 1024;
static CAPTURE_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Own fixed repository paths and reap every recorder child retained by this server process.
pub(super) struct CameraCaptureRuntime {
    annotations: PathBuf,
    benchmark_manifest: PathBuf,
    benchmark_root: PathBuf,
    capture_root: PathBuf,
    recorder_script: PathBuf,
    recorders: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Clone)]
pub(super) struct CaptureRun {
    directory: PathBuf,
    session_id: String,
}

pub(super) struct CaptureLog {
    file: std::fs::File,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedConfig {
    camera_ids: Vec<String>,
    cameras: BTreeMap<String, SavedCamera>,
    coordinate_space: String,
    origin: String,
    point_format: [String; 2],
    reviewed_camera_ids: Vec<String>,
    schema_version: f64,
    status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedCamera {
    allowed_areas: Vec<SavedArea>,
    detection_enabled: Option<bool>,
    display_name: String,
    excluded_area_notes: Vec<String>,
    excluded_areas: Vec<SavedArea>,
    frame_size: SavedFrameSize,
    image_url: String,
    requires_daylight_review: bool,
    reviewed: bool,
    terminal: String,
    terminal_id: String,
    title: String,
}

#[derive(Deserialize)]
struct SavedFrameSize {
    height: f64,
    width: f64,
}

#[derive(Deserialize)]
struct SavedArea {
    id: String,
    label: String,
    polygon: Vec<[f64; 2]>,
    #[serde(rename = "type")]
    area_type: String,
}

struct OrderedDiagnostic(CameraDiagnosticJsonValue);

impl<'de> Deserialize<'de> for OrderedDiagnostic {
    /// Preserve source object order while decoding JSON into the typed diagnostic value.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(OrderedDiagnosticVisitor)
    }
}

struct OrderedDiagnosticVisitor;

impl<'de> Visitor<'de> for OrderedDiagnosticVisitor {
    type Value = OrderedDiagnostic;

    /// Name the bounded JSON value expected by capture storage.
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a camera capture JSON value")
    }

    /// Preserve JSON null.
    fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::Null))
    }

    /// Preserve JSON null from optional deserializers.
    fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
        self.visit_unit()
    }

    /// Preserve one JSON boolean.
    fn visit_bool<E: serde::de::Error>(self, value: bool) -> Result<Self::Value, E> {
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::Bool(value)))
    }

    /// Preserve one signed JSON integer in the contract's numeric representation.
    fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Self::Value, E> {
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::Number(
            value as f64,
        )))
    }

    /// Preserve one unsigned JSON integer in the contract's numeric representation.
    fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Self::Value, E> {
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::Number(
            value as f64,
        )))
    }

    /// Preserve one JSON floating-point number.
    fn visit_f64<E: serde::de::Error>(self, value: f64) -> Result<Self::Value, E> {
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::Number(value)))
    }

    /// Preserve one borrowed JSON string.
    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::String(
            value.to_owned(),
        )))
    }

    /// Preserve one owned JSON string.
    fn visit_string<E: serde::de::Error>(self, value: String) -> Result<Self::Value, E> {
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::String(value)))
    }

    /// Preserve source array order.
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        let mut values = Vec::with_capacity(sequence.size_hint().unwrap_or(0));
        // retain every array value in source order
        while let Some(value) = sequence.next_element::<OrderedDiagnostic>()? {
            values.push(value.0);
        }
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::Array(values)))
    }

    /// Preserve source object order independently of serde_json map features.
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut fields = Vec::with_capacity(map.size_hint().unwrap_or(0));
        // retain every object field in source order
        while let Some((key, value)) = map.next_entry::<String, OrderedDiagnostic>()? {
            fields.push((key, value.0));
        }
        Ok(OrderedDiagnostic(CameraDiagnosticJsonValue::Object(fields)))
    }
}

impl CameraCaptureRuntime {
    /// Bind capture effects to the installed canonical repository or explicit signed fixture root.
    pub(super) fn open(root: PathBuf) -> Self {
        Self {
            annotations: root.join("shared/data/camera-detection-areas.json"),
            benchmark_manifest: root.join("benchmarks/camera-detection/manifest.json"),
            benchmark_root: root.join("benchmarks/camera-detection"),
            capture_root: root.join("benchmarks/camera-detection/captures"),
            recorder_script: root.join("scripts/record-camera-detection-frames.py"),
            recorders: Mutex::new(Vec::new()),
        }
    }

    /// Decode the current saved annotation file into the generated validation contract.
    pub(super) async fn read_saved_config(
        &self,
    ) -> Result<CameraDetectionAreasConfig, CameraCaptureFailure> {
        let bytes = read_bounded(&self.annotations, MAX_CAPTURE_JSON)
            .await
            .map_err(capture_error)?;
        let config: SavedConfig = serde_json::from_slice(&bytes).map_err(capture_error)?;
        // reject a structurally parseable file that is not the installed schema revision
        if config.schema_version != CameraDetectionAreasConfigSchemaVersion::VALUE
            || config.coordinate_space != "normalized-image"
            || config.origin != "top-left"
            || config.point_format != ["x", "y"]
        {
            return Err(message("Saved camera annotations are invalid"));
        }
        let cameras = config
            .cameras
            .into_iter()
            .map(|(id, camera)| saved_camera(camera).map(|camera| (id, camera)))
            .collect::<Result<_, _>>()?;
        Ok(CameraDetectionAreasConfig {
            camera_ids: config.camera_ids,
            cameras,
            coordinate_space: CameraDetectionAreasConfigCoordinateSpace::NormalizedImage,
            origin: CameraDetectionAreasConfigOrigin::TopLeft,
            point_format: CameraDetectionAreasConfigPointFormat,
            reviewed_camera_ids: config.reviewed_camera_ids,
            schema_version: CameraDetectionAreasConfigSchemaVersion,
            status: config.status,
        })
    }

    /// Select an existing direct-child run after resolving both sides physically.
    async fn existing_run(&self, session_id: &str) -> Result<CaptureRun, CameraCaptureFailure> {
        // reject route identities before observing capture storage
        if !valid_session_id(session_id) {
            return Err(message("Invalid capture session id"));
        }
        let root = tokio::fs::canonicalize(&self.capture_root)
            .await
            .map_err(capture_error)?;
        let mut entries = tokio::fs::read_dir(&root).await.map_err(capture_error)?;
        let mut selected = None;
        // select the exact physical directory entry rather than joining an unchecked path
        while let Some(entry) = entries.next_entry().await.map_err(capture_error)? {
            // retain only the requested direct-child directory
            if entry.file_name() == OsStr::new(session_id)
                && entry.file_type().await.map_err(capture_error)?.is_dir()
            {
                selected = Some(entry.path());
                break;
            }
        }
        let selected = selected.ok_or_else(|| message("Capture run does not exist"))?;
        let directory = tokio::fs::canonicalize(selected)
            .await
            .map_err(capture_error)?;
        // a symlinked or relocated directory cannot become a run capability
        if directory.parent() != Some(root.as_path()) {
            return Err(message("Capture run does not exist"));
        }
        Ok(CaptureRun {
            directory,
            session_id: session_id.to_owned(),
        })
    }

    /// Read the four source summary observations for one retained run.
    async fn facts(&self, run: &CaptureRun) -> Result<CameraCaptureRunFacts, CameraCaptureFailure> {
        let request = read_optional_json(&run.directory.join("request.json"), MAX_CAPTURE_JSON)
            .await?
            .map(request_facts);
        let session = read_optional_json(&run.directory.join("session.json"), MAX_CAPTURE_JSON)
            .await?
            .map(session_facts);
        let stored_bytes = stored_bytes(&run.directory.join("frames")).await?;
        let log_tail = log_tail(&run.directory.join("capture.log")).await?;
        Ok(CameraCaptureRunFacts {
            session_id: run.session_id.clone(),
            request,
            session,
            stored_bytes,
            log_tail,
        })
    }

    /// Retain one child waiter and discard only already-completed custody tasks.
    fn retain_recorder(&self, mut child: Child) -> Result<(), CameraCaptureFailure> {
        let mut tasks = self
            .recorders
            .lock()
            .map_err(|_| message("Capture recorder custody is unavailable"))?;
        tasks.retain(|task| !task.is_finished());
        tasks.push(tokio::spawn(async move {
            let _ = child.wait().await;
        }));
        Ok(())
    }
}

impl CameraCaptureRunHandle for CaptureRun {
    /// Return the identity sealed when the physical run capability was created or selected.
    fn session_id(&self) -> &str {
        &self.session_id
    }
}

impl CameraCaptureListEffects for CameraCaptureRuntime {
    type Error = CameraCaptureFailure;

    /// Create only the fixed capture root used by both public and owner list operations.
    async fn ensure_capture_root(&self) -> Result<(), Self::Error> {
        tokio::fs::create_dir_all(&self.capture_root)
            .await
            .map_err(capture_error)
    }

    /// Enumerate direct physical entries without converting symlinks into directories.
    async fn list_capture_directory(
        &self,
    ) -> Result<Vec<CameraCaptureDirectoryEntry>, Self::Error> {
        let mut directory = tokio::fs::read_dir(&self.capture_root)
            .await
            .map_err(capture_error)?;
        let mut entries = Vec::new();
        // preserve filesystem enumeration order for the typed stable-sort owner
        while let Some(entry) = directory.next_entry().await.map_err(capture_error)? {
            entries.push(CameraCaptureDirectoryEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_directory: entry.file_type().await.map_err(capture_error)?.is_dir(),
            });
        }
        Ok(entries)
    }

    /// Read each already-filtered run in the exact requested order.
    async fn read_capture_run_facts<'effect>(
        &'effect self,
        session_ids: &'effect [String],
    ) -> Result<Vec<CameraCaptureRunFacts>, Self::Error> {
        let mut facts = Vec::with_capacity(session_ids.len());
        // retain typed service ordering and fail the entire list on inconsistent storage
        for session_id in session_ids {
            facts.push(self.facts(&self.existing_run(session_id).await?).await?);
        }
        Ok(facts)
    }

    /// Use deterministic Unicode scalar ordering for the development runtime.
    fn compare_capture_sort_keys(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }
}

impl CameraCaptureLifecycleEffects for CameraCaptureRuntime {
    type Error = CameraCaptureFailure;
    type Run = CaptureRun;
    type Log = CaptureLog;
    type Recorder = Child;

    /// Create the fixed capture root before selecting any run.
    async fn ensure_capture_root(&self) -> Result<(), Self::Error> {
        <Self as CameraCaptureListEffects>::ensure_capture_root(self).await
    }

    /// Exclusively create one validated direct-child directory.
    async fn create_capture_run<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> Result<Self::Run, Self::Error> {
        // keep the repository port independently safe if invoked outside the typed service
        if !valid_session_id(session_id) {
            return Err(message("Invalid capture session id"));
        }
        let directory = self.capture_root.join(session_id);
        tokio::fs::create_dir(&directory)
            .await
            .map_err(capture_error)?;
        Ok(CaptureRun {
            directory,
            session_id: session_id.to_owned(),
        })
    }

    /// Persist the source-shaped request document before opening the recorder log.
    async fn write_capture_request<'effect>(
        &'effect self,
        run: &'effect Self::Run,
        request: &'effect CameraCaptureRunRequest,
    ) -> Result<(), Self::Error> {
        let value = serde_json::json!({
            "cameraIds": request.camera_ids,
            "durationSeconds": request.duration_seconds,
            "imageLimit": request.image_limit,
            "intervalSeconds": request.interval_seconds,
            "sessionId": request.session_id,
        });
        write_pretty_json(&run.directory.join("request.json"), &value).await
    }

    /// Sample the server clock after the request document is durable.
    fn now_epoch_milliseconds(&self) -> f64 {
        unix_milliseconds() as f64
    }

    /// Open one append-only log and retain its capability until launch settles.
    async fn open_capture_log<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> Result<Self::Log, Self::Error> {
        let path = run.directory.join("capture.log");
        let file = tokio::task::spawn_blocking(move || {
            OpenOptions::new()
                .create(true)
                .append(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(path)
        })
        .await
        .map_err(capture_error)?
        .map_err(capture_error)?;
        Ok(CaptureLog { file })
    }

    /// Start the fixed Python recorder with only application-validated typed arguments.
    async fn launch_recorder<'effect>(
        &'effect self,
        run: &'effect Self::Run,
        log: &'effect Self::Log,
        plan: CameraCaptureRecorderPlan<'effect>,
    ) -> Result<Self::Recorder, Self::Error> {
        let stdout = log.file.try_clone().map_err(capture_error)?;
        let stderr = log.file.try_clone().map_err(capture_error)?;
        let mut command = Command::new("python3");
        command
            .arg(&self.recorder_script)
            .arg("--camera-config")
            .arg(&self.annotations)
            .arg("--image-limit")
            .arg(plan.image_limit.to_string())
            .arg("--interval-seconds")
            .arg(plan.interval_seconds.to_string())
            .arg("--output-dir")
            .arg(&run.directory)
            .arg("--session-id")
            .arg(plan.session_id)
            .current_dir(
                self.recorder_script
                    .parent()
                    .ok_or_else(|| message("Capture recorder is unavailable"))?,
            )
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .kill_on_drop(false);
        match plan.ending {
            CameraCaptureRecorderEnding::Once => {
                command.arg("--once");
            }
            CameraCaptureRecorderEnding::StopAtEpochMilliseconds(milliseconds) => {
                command
                    .arg("--stop-at")
                    .arg(iso8601_from_milliseconds(milliseconds.max(0.0) as u64));
            }
        }
        // preserve request order for repeated camera arguments
        for camera_id in plan.camera_ids {
            command.arg("--camera-id").arg(camera_id);
        }
        command.spawn().map_err(capture_error)
    }

    /// Transfer the child into server-owned asynchronous wait custody.
    async fn detach_recorder(&self, recorder: Self::Recorder) -> Result<(), Self::Error> {
        self.retain_recorder(recorder)
    }

    /// Drop the parent's append handle after the child inherited its two descriptors.
    async fn close_capture_log(&self, log: Self::Log) -> Result<(), Self::Error> {
        drop(log);
        Ok(())
    }

    /// Summarize only the capability selected by the lifecycle service.
    async fn read_capture_run_facts<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> Result<CameraCaptureRunFacts, Self::Error> {
        self.facts(run).await
    }

    /// Select one existing contained run without exposing its physical path.
    async fn select_existing_capture_run<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> Result<Option<Self::Run>, Self::Error> {
        match self.existing_run(session_id).await {
            Ok(run) => Ok(Some(run)),
            Err(CameraCaptureFailure::Error(error)) if error == "Capture run does not exist" => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Write the recorder's fixed graceful stop marker.
    async fn write_stop_request<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> Result<(), Self::Error> {
        write_nofollow(run.directory.join(".stop-requested"), b"stop\n".to_vec())
            .await
            .map_err(capture_error)
    }

    /// Read only the optional string status from the selected session document.
    async fn read_capture_status<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> Result<Option<String>, Self::Error> {
        let session =
            read_optional_json(&run.directory.join("session.json"), MAX_CAPTURE_JSON).await?;
        Ok(session
            .as_ref()
            .and_then(|session| session.get("status"))
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    /// Remove only the direct-child run capability already proven terminal.
    async fn remove_capture_run(&self, run: Self::Run) -> Result<(), Self::Error> {
        tokio::fs::remove_dir_all(run.directory)
            .await
            .map_err(capture_error)
    }
}

impl CameraCaptureRepositoryImportEffects for CameraCaptureRuntime {
    type Error = CameraCaptureFailure;

    /// Select an existing contained run and seal its canonical identity.
    async fn existing_capture_run<'effect>(
        &'effect self,
        requested_session_id: &'effect str,
    ) -> Result<CameraCaptureRunIdentity, Self::Error> {
        let run = self.existing_run(requested_session_id).await?;
        CameraCaptureRunIdentity::from_contained_run(run.session_id)
            .ok_or_else(|| message("Invalid capture session id"))
    }

    /// Read the selected run's optional session as ordered diagnostic JSON.
    async fn read_capture_session(
        &self,
        run: &CameraCaptureRunIdentity,
    ) -> Result<Option<CameraDiagnosticJsonValue>, Self::Error> {
        let run = self.existing_run(run.session_id()).await?;
        read_optional_diagnostic_json(&run.directory.join("session.json"), MAX_CAPTURE_JSON).await
    }

    /// Read stored JSONL records and the optional benchmark manifest through fixed paths.
    async fn read_import_sources(
        &self,
        run: &CameraCaptureRunIdentity,
    ) -> Result<CameraCaptureImportSources, Self::Error> {
        let run = self.existing_run(run.session_id()).await?;
        let bytes = read_bounded(&run.directory.join("manifest.jsonl"), MAX_CAPTURE_MANIFEST)
            .await
            .map_err(capture_error)?;
        let text = String::from_utf8(bytes).map_err(capture_error)?;
        let mut records = Vec::new();
        // preserve manifest order while ignoring only blank and non-stored rows
        for line in text.lines() {
            // blank rows carry no recorder fact
            if line.trim().is_empty() {
                continue;
            }
            let value: Value = serde_json::from_str(line).map_err(capture_error)?;
            // only exact stored rows with an allowlisted frame identity are importable
            if value.get("status").and_then(Value::as_str) != Some("stored") {
                continue;
            }
            let Some(frame) = value
                .get("file")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .and_then(CameraCaptureStoredFrame::from_manifest_file)
            else {
                continue;
            };
            records.push(stored_record(&value, frame)?);
        }
        let benchmark_manifest =
            read_optional_diagnostic_json(&self.benchmark_manifest, MAX_CAPTURE_MANIFEST).await?;
        Ok(CameraCaptureImportSources {
            records,
            benchmark_manifest,
        })
    }

    /// Create the fixed benchmark frames directory before any promotion attempt.
    async fn ensure_benchmark_frames(&self) -> Result<(), Self::Error> {
        let frames = self.benchmark_root.join("frames");
        tokio::fs::create_dir_all(&frames)
            .await
            .map_err(capture_error)?;
        let benchmark = tokio::fs::canonicalize(&self.benchmark_root)
            .await
            .map_err(capture_error)?;
        let frames = tokio::fs::canonicalize(frames)
            .await
            .map_err(capture_error)?;
        // a symlinked frames directory cannot receive imported capture bytes
        if frames.parent() != Some(benchmark.as_path()) {
            return Err(message("Benchmark frame storage is unavailable"));
        }
        Ok(())
    }

    /// Copy one no-follow regular capture frame into an exclusive benchmark destination.
    async fn promote_capture_frame(
        &self,
        run: &CameraCaptureRunIdentity,
        source: &CameraCaptureStoredFrame,
        destination: &ferry_application::api::camera_capture_import_service::CameraCaptureBenchmarkFrame,
    ) -> Result<(), Self::Error> {
        let run = self.existing_run(run.session_id()).await?;
        let frames = tokio::fs::canonicalize(run.directory.join("frames"))
            .await
            .map_err(capture_error)?;
        // an intermediate capture symlink cannot escape the selected run
        if frames.parent() != Some(run.directory.as_path()) {
            return Err(message("Capture frame storage is unavailable"));
        }
        let name = Path::new(source.record_file())
            .file_name()
            .ok_or_else(|| message("Capture frame storage is unavailable"))?;
        let source = frames.join(name);
        let benchmark = tokio::fs::canonicalize(&self.benchmark_root)
            .await
            .map_err(capture_error)?;
        let benchmark_frames = tokio::fs::canonicalize(benchmark.join("frames"))
            .await
            .map_err(capture_error)?;
        // an intermediate benchmark symlink cannot receive promoted bytes
        if benchmark_frames.parent() != Some(benchmark.as_path()) {
            return Err(message("Benchmark frame storage is unavailable"));
        }
        let destination = benchmark_frames.join(destination.file_name());
        tokio::task::spawn_blocking(move || promote_frame(&source, &destination))
            .await
            .map_err(capture_error)?
            .map_err(capture_error)
    }

    /// Atomically replace the fixed benchmark manifest after all promotions succeed.
    async fn write_benchmark_manifest(
        &self,
        manifest: CameraDiagnosticJsonValue,
    ) -> Result<(), Self::Error> {
        let bytes = encode_camera_diagnostic_document(&manifest)
            .map_err(|_| message("Benchmark manifest is unavailable"))?;
        atomic_replace(&self.benchmark_manifest, &bytes)
            .await
            .map_err(capture_error)
    }

    /// Sample the UTC clock only after the manifest replacement succeeds.
    fn now_iso8601(&self) -> String {
        iso8601_from_milliseconds(unix_milliseconds())
    }

    /// Replace the fixed selected session document after the benchmark manifest commits.
    async fn write_capture_session(
        &self,
        run: &CameraCaptureRunIdentity,
        session: CameraDiagnosticJsonValue,
    ) -> Result<(), Self::Error> {
        let run = self.existing_run(run.session_id()).await?;
        let bytes = encode_camera_diagnostic_document(&session)
            .map_err(|_| message("Capture session is unavailable"))?;
        write_nofollow(run.directory.join("session.json"), bytes)
            .await
            .map_err(capture_error)
    }
}

impl CameraCaptureLifecycleImportEffects for CameraCaptureRuntime {
    /// Execute the typed import owner against the same physically contained repository.
    async fn import_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> Result<f64, CameraCaptureFailure> {
        import_camera_capture_run(self, session_id)
            .await
            .map(|count| count as f64)
            .map_err(|error| {
                // retain source-authored terminal and manifest errors when available
                error
                    .message()
                    .map_or_else(|| message("Capture import failed"), message)
            })
    }
}

/// Convert one saved camera into the generated validation contract.
fn saved_camera(camera: SavedCamera) -> Result<CameraDetectionCameraConfig, CameraCaptureFailure> {
    Ok(CameraDetectionCameraConfig {
        allowed_areas: camera
            .allowed_areas
            .into_iter()
            .map(saved_area)
            .collect::<Result<_, _>>()?,
        detection_enabled: camera.detection_enabled,
        display_name: camera.display_name,
        excluded_area_notes: camera.excluded_area_notes,
        excluded_areas: camera
            .excluded_areas
            .into_iter()
            .map(saved_area)
            .collect::<Result<_, _>>()?,
        frame_size: CameraDetectionCameraConfigFrameSize {
            height: camera.frame_size.height,
            width: camera.frame_size.width,
        },
        image_url: camera.image_url,
        requires_daylight_review: camera.requires_daylight_review,
        reviewed: camera.reviewed,
        terminal: camera.terminal,
        terminal_id: camera.terminal_id,
        title: camera.title,
    })
}

/// Convert one saved polygon while rejecting unknown occupancy literals.
fn saved_area(area: SavedArea) -> Result<CameraDetectionArea, CameraCaptureFailure> {
    Ok(CameraDetectionArea {
        id: area.id,
        label: area.label,
        polygon: area.polygon,
        r#type: CameraAreaOccupancyType::parse(&area.area_type)
            .ok_or_else(|| message("Saved camera annotations are invalid"))?,
    })
}

/// Extract one source capture record after the typed path allowlist succeeds.
fn stored_record(
    value: &Value,
    frame: CameraCaptureStoredFrame,
) -> Result<CameraCaptureStoredRecord, CameraCaptureFailure> {
    Ok(CameraCaptureStoredRecord {
        camera_id: required_string(value, "cameraId")?,
        camera_name: required_string(value, "cameraName")?,
        captured_at: required_string(value, "capturedAt")?,
        content_type: required_string(value, "contentType")?,
        frame,
        frame_size: json_to_diagnostic(
            value
                .get("frameSize")
                .cloned()
                .ok_or_else(|| message("Capture manifest is invalid"))?,
        ),
        sha256: required_string(value, "sha256")?,
        source_image_url: required_string(value, "sourceImageUrl")?,
    })
}

/// Read one required string field from a stored capture row.
fn required_string(value: &Value, field: &str) -> Result<String, CameraCaptureFailure> {
    value
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| message("Capture manifest is invalid"))
}

/// Convert a JSON value while preserving object iteration order supplied by serde_json.
fn json_to_diagnostic(value: Value) -> CameraDiagnosticJsonValue {
    match value {
        Value::Null => CameraDiagnosticJsonValue::Null,
        Value::Bool(value) => CameraDiagnosticJsonValue::Bool(value),
        Value::Number(value) => {
            CameraDiagnosticJsonValue::Number(value.as_f64().unwrap_or(f64::NAN))
        }
        Value::String(value) => CameraDiagnosticJsonValue::String(value),
        Value::Array(values) => {
            CameraDiagnosticJsonValue::Array(values.into_iter().map(json_to_diagnostic).collect())
        }
        Value::Object(values) => CameraDiagnosticJsonValue::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, json_to_diagnostic(value)))
                .collect(),
        ),
    }
}

/// Project nullable request fields without normalizing malformed optional values.
fn request_facts(value: Value) -> CameraCaptureRequestFacts {
    CameraCaptureRequestFacts {
        camera_ids: string_array(value.get("cameraIds")),
        image_limit: value.get("imageLimit").and_then(Value::as_f64),
        interval_seconds: value.get("intervalSeconds").and_then(Value::as_f64),
    }
}

/// Project nullable session fields through the source's summary fallbacks.
fn session_facts(value: Value) -> CameraCaptureSessionFacts {
    CameraCaptureSessionFacts {
        camera_ids: string_array(value.get("cameraIds")),
        started_at: optional_string(value.get("startedAt")),
        duplicate_frames: value.get("duplicateFrames").and_then(Value::as_f64),
        failed_frames: value.get("failedFrames").and_then(Value::as_f64),
        image_limit: value.get("imageLimit").and_then(Value::as_f64),
        imported_frames: value.get("importedFrames").and_then(Value::as_f64),
        interval_seconds: value.get("intervalSeconds").and_then(Value::as_f64),
        rounds_completed: value.get("roundsCompleted").and_then(Value::as_f64),
        status: optional_string(value.get("status")),
        stored_frames: value.get("storedFrames").and_then(Value::as_f64),
    }
}

/// Preserve only an all-string array as a valid optional field.
fn string_array(value: Option<&Value>) -> Option<Vec<String>> {
    value?.as_array().and_then(|values| {
        values
            .iter()
            .map(|value| value.as_str().map(str::to_owned))
            .collect()
    })
}

/// Preserve only one JSON string as a valid optional field.
fn optional_string(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).map(str::to_owned)
}

/// Sum immediate regular frame bytes and treat an absent directory as empty.
async fn stored_bytes(path: &Path) -> Result<f64, CameraCaptureFailure> {
    let mut directory = match tokio::fs::read_dir(path).await {
        Ok(directory) => directory,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0.0),
        Err(error) => return Err(capture_error(error)),
    };
    let mut total = 0u64;
    // count only regular direct-child frames
    while let Some(entry) = directory.next_entry().await.map_err(capture_error)? {
        let file_type = entry.file_type().await.map_err(capture_error)?;
        // exclude directories and symlinks before observing target metadata
        if file_type.is_file() {
            let metadata = entry.metadata().await.map_err(capture_error)?;
            total = total.saturating_add(metadata.len());
        }
    }
    Ok(total as f64)
}

/// Read a bounded UTF-8 tail without loading an unbounded recorder log.
async fn log_tail(path: &Path) -> Result<String, CameraCaptureFailure> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || log_tail_sync(&path))
        .await
        .map_err(capture_error)?
        .map_err(capture_error)
}

/// Read and parse one optional bounded JSON file.
async fn read_optional_json(
    path: &Path,
    limit: u64,
) -> Result<Option<Value>, CameraCaptureFailure> {
    let bytes = match read_bounded(path, limit).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(capture_error(error)),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(capture_error)
}

/// Read one optional bounded JSON file without losing source object order.
async fn read_optional_diagnostic_json(
    path: &Path,
    limit: u64,
) -> Result<Option<CameraDiagnosticJsonValue>, CameraCaptureFailure> {
    let bytes = match read_bounded(path, limit).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(capture_error(error)),
    };
    serde_json::from_slice::<OrderedDiagnostic>(&bytes)
        .map(|value| Some(value.0))
        .map_err(capture_error)
}

/// Read a regular file up to one explicit storage ceiling.
async fn read_bounded(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || read_bounded_sync(&path, limit))
        .await
        .map_err(std::io::Error::other)?
}

/// Read a bounded regular file without following its final path component.
fn read_bounded_sync(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    let metadata = file.metadata()?;
    // reject non-regular or oversized inputs before allocating their contents
    if !metadata.is_file() || metadata.len() > limit {
        return Err(std::io::Error::other("camera capture file is invalid"));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    // reject a racing append beyond the same ceiling
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::other(
            "camera capture file exceeds its limit",
        ));
    }
    Ok(bytes)
}

/// Pretty-encode one fixed JSON document with a terminal newline.
async fn write_pretty_json(path: &Path, value: &Value) -> Result<(), CameraCaptureFailure> {
    let mut bytes = serde_json::to_vec_pretty(value).map_err(capture_error)?;
    bytes.push(b'\n');
    write_nofollow(path.to_owned(), bytes)
        .await
        .map_err(capture_error)
}

/// Replace one ordinary capture file without following an attacker-controlled final symlink.
async fn write_nofollow(path: PathBuf, bytes: Vec<u8>) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || {
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        file.write_all(&bytes)?;
        file.sync_all()
    })
    .await
    .map_err(std::io::Error::other)?
}

/// Read the final recorder log window without following a replacement symlink.
fn log_tail_sync(path: &Path) -> std::io::Result<String> {
    use std::io::{Seek, SeekFrom};

    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    let length = file.metadata()?.len();
    let start = length.saturating_sub(MAX_CAPTURE_LOG_TAIL_READ);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::with_capacity((length - start) as usize);
    file.take(MAX_CAPTURE_LOG_TAIL_READ)
        .read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text
        .chars()
        .rev()
        .take(2_000)
        .collect::<String>()
        .chars()
        .rev()
        .collect())
}

/// Copy one no-follow regular source into a new destination or validate recovery state.
fn promote_frame(source: &Path, destination: &Path) -> std::io::Result<()> {
    // interrupted imports may reuse only an existing regular non-symlink destination
    if let Ok(metadata) = std::fs::symlink_metadata(destination) {
        if metadata.file_type().is_file() {
            return Ok(());
        }
        return Err(std::io::Error::other(
            "benchmark destination is not a regular file",
        ));
    }
    let source_file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(source)?;
    let metadata = source_file.metadata()?;
    // the capture manifest cannot promote devices, directories, or oversized files
    if !metadata.is_file() || metadata.len() > MAX_CAPTURE_FRAME {
        return Err(std::io::Error::other("capture frame is invalid"));
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    source_file
        .take(MAX_CAPTURE_FRAME + 1)
        .read_to_end(&mut bytes)?;
    // enforce the same ceiling after a racing append
    if bytes.len() as u64 > MAX_CAPTURE_FRAME {
        return Err(std::io::Error::other("capture frame exceeds its limit"));
    }
    let mut destination_file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)?;
    destination_file.write_all(&bytes)?;
    destination_file.sync_all()
}

/// Atomically replace one fixed document with a private exclusive temporary file.
async fn atomic_replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("capture document has no parent"))?;
    let name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| std::io::Error::other("capture document has no filename"))?;
    let sequence = CAPTURE_SEQUENCE.fetch_add(1, AtomicOrdering::Relaxed);
    let temporary = parent.join(format!(".{name}.{}.{sequence}.tmp", std::process::id()));
    let mut file = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .await?;
    let result = async {
        file.write_all(bytes).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&temporary, path).await
    }
    .await;
    // remove a failed temporary payload from the fixed benchmark directory
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temporary).await;
    }
    result
}

/// Convert a system clock sample to nonnegative Unix milliseconds.
fn unix_milliseconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

/// Format one Unix-millisecond timestamp as an exact UTC ISO instant.
fn iso8601_from_milliseconds(milliseconds: u64) -> String {
    let seconds = milliseconds / 1_000;
    let days = (seconds / 86_400) as i64;
    let within_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        within_day / 3_600,
        (within_day % 3_600) / 60,
        within_day % 60,
        milliseconds % 1_000,
    )
}

/// Convert days since the Unix epoch into one proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Preserve a bounded source message without exposing filesystem paths.
fn capture_error(error: impl std::fmt::Display) -> CameraCaptureFailure {
    eprintln!("camera capture storage or recorder operation failed: {error}");
    CameraCaptureFailure::Error("Camera capture storage is unavailable".into())
}

/// Construct one exact source-facing lifecycle failure.
fn message(message: &str) -> CameraCaptureFailure {
    CameraCaptureFailure::Error(message.into())
}
