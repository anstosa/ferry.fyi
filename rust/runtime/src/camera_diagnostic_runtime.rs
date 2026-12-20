//! Execute one owner-requested diagnostic using the same engine and separate private history.

use super::{
    camera_crop_http::read_annotations,
    camera_diagnostic_store::{self as history, Error as StorageError, RunId, Store},
    camera_shadow_trial::{Claim, Reservation, TickClaim, TickOutcome, TickResult, Trial},
    openai_camera_https::{
        DiagnosticTrace, OpenaiCameraImageDetail, OpenaiCameraPromptImage, OpenaiCameraProvider,
        OpenaiCameraProviderConfiguration,
    },
    openai_camera_prepare::{Geometry, Processor},
    openai_camera_runtime::{inventory, nonempty_env, status_inputs},
    openai_camera_state::{self, State},
    terminal_actor::TerminalActor,
};
use ferry_application::{
    api::{
        admin_openai_camera::OpenaiCameraConfiguration,
        camera_ai_mutation::CameraAiMutationFailure,
        camera_ai_read_application::CameraAiArtifactReply,
    },
    contract::generated_camera_diagnostics::{
        OpenaiCameraLanePolygon, OpenaiCameraSourcePoint, OpenaiDiagnosticRun,
        OpenaiDiagnosticStatus,
    },
    jobs::{
        openai_camera_batch::{
            OpenaiCameraBatchDefinition, OpenaiCameraBatchEffects, OpenaiCameraOrderedPreparation,
            OpenaiCameraPreparationCompletion,
        },
        openai_camera_lane::OpenaiCameraLaneImageResult,
        openai_camera_refresh::{OPENAI_CAMERA_PIPELINE_START_WINDOW_MS, OPENAI_CAMERA_SLOT_MS},
        openai_camera_round::{
            OpenaiCameraClassification, OpenaiCameraLocalRoundState, OpenaiCameraRoundDeparture,
            OpenaiCameraRoundEffects,
        },
        openai_camera_run::{OpenaiCameraRunDefinition, run_openai_camera_diagnostic},
        openai_camera_scheduled_driver::{
            OpenaiCameraScheduledDriverError, OpenaiCameraScheduledDriverOutcome,
            drive_openai_camera_scheduled_round_with_departures,
        },
    },
};
use futures_util::{StreamExt, stream};
use serde_json::Value;
use std::{
    collections::HashMap,
    env,
    future::Future,
    io,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    runtime::Handle,
    sync::{Mutex, watch},
    task::JoinHandle,
    time::{Instant, timeout},
};

const TIME_LIMIT: i64 = 270_000;
const MAX_PREPARATIONS: usize = 4;
const CONFIGURATION_ERROR: &str =
    "Configure the dedicated camera key, model and preprocessor first";
const TRIAL_MODEL: &str = "gpt-6-luna";
const TRIAL_DETAIL: &str = "auto";
const TRIAL_CAMERAS: [&str; 8] = [
    "9166", "9172", "9174", "9175", "9164", "9161", "9394", "9728",
];
const TRIAL_TERMINALS: [&str; 2] = ["5", "14"];

pub(super) struct Manual {
    store: Option<Arc<Store>>,
    configuration: OpenaiCameraConfiguration,
    provider: Option<OpenaiCameraProvider>,
    processor: Arc<Processor>,
    annotation_file: PathBuf,
    trial: Option<TrialMode>,
    terminals: OnceLock<Arc<TerminalActor>>,
    control: Mutex<Control>,
}

#[derive(Default)]
struct Control {
    draining: bool,
    active: Option<(watch::Sender<bool>, JoinHandle<()>)>,
    trial: Option<(watch::Sender<bool>, JoinHandle<()>)>,
}

#[derive(Clone)]
struct TrialMode {
    owner: Arc<Trial>,
    geometry: Arc<HashMap<String, Geometry>>,
    definitions: Vec<OpenaiCameraRunDefinition>,
    inference: String,
}

impl Manual {
    /// Open only an explicit development store and optionally marked fixture provider.
    pub(super) async fn open(
        root: PathBuf,
        processor: Arc<Processor>,
        annotation_file: PathBuf,
    ) -> io::Result<Arc<Self>> {
        if !root.is_absolute() {
            return Err(io::Error::other(
                "diagnostic store must use an absolute dedicated directory",
            ));
        }
        let store = tokio::task::spawn_blocking(move || Store::open(&root).ok().map(Arc::new))
            .await
            .map_err(|_| io::Error::other("diagnostic owner initialization was unavailable"))?;
        let (configuration, provider) = configured_provider()?;
        Ok(Arc::new(Self {
            store,
            configuration,
            provider,
            processor,
            annotation_file,
            trial: None,
            terminals: OnceLock::new(),
            control: Mutex::new(Control::default()),
        }))
    }

    /// Open a frozen, budgeted shadow trial without touching the ordinary manual history.
    pub(super) async fn open_trial(
        root: PathBuf,
        processor: Arc<Processor>,
    ) -> io::Result<Arc<Self>> {
        if !root.is_absolute() {
            return Err(io::Error::other(
                "camera AI trial must use an absolute dedicated directory",
            ));
        }
        // production credentials may never coexist with any signed local provider fixture
        if env::var_os("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").is_some()
            || env::var_os("FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE").is_some()
            || env::var_os("FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT").is_some()
        {
            return Err(io::Error::other(
                "camera AI trial cannot use fixture identities or providers",
            ));
        }
        let annotation_file = root.join(super::camera_shadow_trial::ANNOTATION_FILE);
        let (annotations, _) = read_annotations(&annotation_file)
            .await
            .map_err(|_| io::Error::other("frozen camera AI trial annotations are unavailable"))?;
        let (configuration, provider) = configured_provider()?;
        // bind the approved trial to the exact enabled Luna configuration
        if !configuration.configured
            || !configuration.enabled
            || configuration.model.as_deref() != Some(TRIAL_MODEL)
            || configuration.detail != TRIAL_DETAIL
            || provider.is_none()
        {
            return Err(io::Error::other(
                "camera AI trial requires enabled gpt-6-luna with auto image detail",
            ));
        }
        let (geometry, definitions, inference) = inventory(
            &annotations,
            configuration.model.as_deref().expect("trial model checked"),
            &configuration.detail,
        )
        .map_err(|_| io::Error::other("frozen camera AI trial inventory is invalid"))?;
        let (geometry, definitions) = scope_trial_inventory(geometry, definitions)?;
        let trial_root = root.clone();
        let trial_inference = inference.clone();
        let owner = tokio::task::spawn_blocking(move || {
            Trial::open(&trial_root, history::now(), &trial_inference)
        })
        .await
        .map_err(|_| io::Error::other("camera AI trial initialization was unavailable"))?
        .map_err(|_| io::Error::other("camera AI trial storage is unavailable"))?;
        let annotation_file = owner.annotation_file().to_path_buf();
        let store = Some(owner.store());
        Ok(Arc::new(Self {
            store,
            configuration,
            provider,
            processor,
            annotation_file,
            trial: Some(TrialMode {
                owner,
                geometry: Arc::new(geometry),
                definitions,
                inference,
            }),
            terminals: OnceLock::new(),
            control: Mutex::new(Control::default()),
        }))
    }

    /// Use the same passive predicted-departure snapshot as the production scheduler.
    pub(super) fn install_terminals(&self, terminals: Arc<TerminalActor>) -> bool {
        self.terminals.set(terminals).is_ok()
    }

    /// Sample credential-free readiness and a committed history page.
    pub(super) async fn status(
        &self,
        cursor: Option<&str>,
        limit: Option<u8>,
    ) -> Result<OpenaiDiagnosticStatus, StorageError> {
        let cursor = cursor.map(str::to_owned);
        let page = self
            .read(move |store| store.page(cursor.as_deref(), limit))
            .await;
        if matches!(page, Err(StorageError::Cursor)) {
            return Err(StorageError::Cursor);
        }
        let page = page.ok();
        Ok(OpenaiDiagnosticStatus {
            configured: self.configuration.configured,
            automatic_enabled: self.configuration.enabled,
            model: self.configuration.model.clone(),
            detail: self.configuration.detail.clone(),
            missing_configuration: self.configuration.missing_configuration.clone(),
            storage_available: page.is_some(),
            storage_bytes: page.as_ref().map_or(0, |page| page.bytes) as f64,
            storage_limit_bytes: page.as_ref().map_or(0, |page| page.limit) as f64,
            active_run_id: page.as_ref().and_then(|page| page.active.clone()),
            generation: page.as_ref().map(|page| page.generation.clone()),
            error: page
                .is_none()
                .then(|| "Diagnostic storage is unavailable".to_owned()),
            next_cursor: page.as_ref().and_then(|page| page.next.clone()),
            runs: page.map_or_else(Vec::new, |page| page.runs),
        })
    }

    /// Load only an indexed previous or active private run.
    pub(super) async fn run(&self, id: &str) -> Result<OpenaiDiagnosticRun, StorageError> {
        let run_id = id.to_owned();
        let lookup_id = run_id.clone();
        let trial = self.trial.as_ref().map(|trial| Arc::clone(&trial.owner));
        let (mut run, annotations) = self
            .read(move |store| {
                let mut run = store.run(&lookup_id)?;
                // regular diagnostics and idle slots never open frozen review geometry
                if run
                    .images
                    .iter()
                    .any(|image| image.source.is_some() && image.prepared.is_some())
                    && let Some(annotations) =
                        trial.and_then(|owner| owner.review_annotations().ok())
                {
                    attach_trial_source_polygons(&mut run, &annotations);
                    return Ok((run, Some(annotations)));
                }
                Ok((run, None))
            })
            .await?;
        // no archived geometry means original evidence only, without a synthetic display
        if let Some(annotations) = annotations {
            let deadline = Instant::now() + Duration::from_secs(15);
            stream::iter(&mut run.images)
                .for_each_concurrent(2, |image| {
                    let annotations = &annotations;
                    let run_id = &run_id;
                    async move {
                        // only matching verified source geometry can supply a detector recipe
                        if image.source_lane_polygons.is_none() {
                            return;
                        }
                        let Some(source_id) = image
                            .source
                            .as_ref()
                            .map(|source| source.artifact_id.clone())
                        else {
                            return;
                        };
                        let Ok(geometry) = Geometry::new(
                            &image.camera_id,
                            &annotations["cameras"][&image.camera_id],
                        ) else {
                            return;
                        };
                        image.prepared_display = self
                            .processor
                            .prepare_review(
                                &geometry,
                                image,
                                || {
                                    let run_id = run_id.clone();
                                    async move {
                                        self.read(move |store| store.artifact(&run_id, &source_id))
                                            .await
                                            .map(|source| source.bytes)
                                            .map_err(|_| {
                                                super::openai_camera_prepare::Error::Source
                                            })
                                    }
                                },
                                deadline,
                            )
                            .await
                            .ok();
                    }
                })
                .await;
        }
        Ok(run)
    }

    /// Load and verify one exact manifest-listed artifact.
    pub(super) async fn artifact(
        &self,
        run: &str,
        artifact: &str,
    ) -> Result<CameraAiArtifactReply, StorageError> {
        let (run, artifact) = (run.to_owned(), artifact.to_owned());
        self.read(move |store| store.artifact(&run, &artifact))
            .await
    }

    /// read independent labels from this explicitly installed completed trial only
    pub(super) async fn trial_reviews(&self) -> Result<serde_json::Value, StorageError> {
        // ordinary manual history must never impersonate the approved trial directory
        if self.trial.is_none() {
            return Err(StorageError::Storage);
        }
        self.read(Store::trial_reviews).await
    }

    /// acknowledge a blind frame only after its immutable server record is durable
    pub(super) async fn save_trial_review(
        &self,
        value: serde_json::Value,
    ) -> Result<serde_json::Value, StorageError> {
        // review admission cannot initialize a trial or dispatch any provider work
        if self.trial.is_none() {
            return Err(StorageError::Storage);
        }
        self.read(move |store| store.save_trial_review(value)).await
    }

    /// Bound regular filesystem work off the network workers.
    async fn read<T: Send + 'static>(
        &self,
        action: impl FnOnce(&Store) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, StorageError> {
        let store = Arc::clone(self.store.as_ref().ok_or(StorageError::Storage)?);
        tokio::task::spawn_blocking(move || action(&store))
            .await
            .map_err(|_| StorageError::Storage)?
    }

    /// Retain an owned task and durable claim before acknowledging a paid-capable iteration.
    pub(super) async fn start(self: &Arc<Self>) -> Result<String, CameraAiMutationFailure> {
        // protect the fixed trial dataset from manual and off-schedule paid requests
        if self.trial.is_some() {
            return Err(rejected(
                409,
                "Manual diagnostics are disabled during the camera AI trial",
            ));
        }
        self.start_selected(None).await
    }

    /// retain one saved camera selector while preserving the full production inference digest.
    pub(super) async fn start_camera(
        self: &Arc<Self>,
        camera_id: &str,
    ) -> Result<String, CameraAiMutationFailure> {
        // protect the fixed trial dataset from manual and off-schedule paid requests
        if self.trial.is_some() {
            return Err(rejected(
                409,
                "Manual diagnostics are disabled during the camera AI trial",
            ));
        }
        // reject malformed identities before reading history or opening any provider effect
        if camera_id.is_empty()
            || camera_id.len() > 16
            || !camera_id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(rejected(422, "Expected one numeric saved camera ID"));
        }
        self.start_selected(Some(camera_id.to_owned())).await
    }

    /// spawn one admission receipt that cannot be discarded with its HTTP caller.
    async fn start_selected(
        self: &Arc<Self>,
        camera_id: Option<String>,
    ) -> Result<String, CameraAiMutationFailure> {
        let (receipt, result) = tokio::sync::oneshot::channel();
        let this = Arc::clone(self);
        // a disconnected caller cannot discard a durable in-progress claim
        tokio::spawn(async move {
            let _ = receipt.send(this.admit(camera_id).await);
        });
        result
            .await
            .map_err(|_| rejected(503, "Diagnostic initialization failed"))?
    }

    /// Serialize actual start, reset, and close while external effects run independently.
    async fn admit(&self, camera_id: Option<String>) -> Result<String, CameraAiMutationFailure> {
        let mut control = self.control.lock().await;
        // refuse shutdown before reading any canonical camera source
        if control.draining {
            return Err(rejected(503, "The development server is draining"));
        }
        // preserve the single durable diagnostic claim across full and selected runs
        if control
            .active
            .as_ref()
            .is_some_and(|(_, task)| !task.is_finished())
        {
            return Err(rejected(409, "A diagnostic run is already active"));
        }
        let (annotations, _) = read_annotations(&self.annotation_file).await?;
        let detail = &self.configuration.detail;
        let model = self
            .configuration
            .model
            .as_deref()
            .ok_or_else(|| rejected(412, CONFIGURATION_ERROR))?;
        let (geometry, definitions, inference) = inventory(&annotations, model, detail)
            .map_err(|_| rejected(422, "Saved camera geometry is unavailable"))?;
        let (geometry, definitions, inference) =
            scope_camera_inventory(geometry, definitions, inference, camera_id.as_deref())?;
        // malformed or unreviewed-only inventory is a pre-spend refusal
        if definitions.is_empty() {
            return Err(rejected(
                422,
                "There are no enabled reviewed camera polygons",
            ));
        }
        let store = Arc::clone(
            self.store
                .as_ref()
                .ok_or_else(|| storage_failure(StorageError::Storage))?,
        );
        let provider = self
            .provider
            .as_ref()
            .ok_or_else(|| rejected(412, CONFIGURATION_ERROR))?
            .clone();
        let processor = Arc::clone(&self.processor);
        let terminal = self.terminals.get().cloned();
        let (id, state) = self.read(Store::begin).await.map_err(storage_failure)?;
        let run_id = id.run_id.clone();
        let (cancel_tx, cancel) = watch::channel(false);
        let runtime = Handle::current();
        // retain the whole paid attempt and optional display evidence under the same task
        let task = tokio::task::spawn_blocking(move || {
            let deadline = history::now().saturating_add(TIME_LIMIT);
            let mut effects = Effects {
                runtime,
                cancel,
                deadline,
                store,
                id: Some(id),
                provider,
                processor,
                geometry: Arc::new(geometry),
                trial: None,
                claim: None,
                selected_camera_ids: vec![],
                paid_halted: false,
                evidence_failed: false,
            };
            let departures = effects.departures(terminal);
            let outcome = run_openai_camera_diagnostic(
                state,
                &definitions,
                &departures,
                &inference,
                &mut effects,
            );
            let cancelled = *effects.cancel.borrow() || history::now() >= deadline;
            let error = if history::now() >= deadline {
                Some("Diagnostic round deadline exceeded")
            } else if outcome.is_err() || effects.evidence_failed {
                Some("Diagnostic camera run failed")
            } else {
                None
            };
            // a retired generation cannot restore history after reset
            if let Some(id) = &effects.id {
                let _ = effects.store.finish(id, error, cancelled);
            }
        });
        control.active = Some((cancel_tx, task));
        Ok(run_id)
    }

    /// Retire old evidence atomically and cancel any in-flight asynchronous provider exchange.
    pub(super) async fn reset(self: &Arc<Self>) -> Result<String, CameraAiMutationFailure> {
        // never destroy or replace evidence while the fixed trial root is installed
        if self.trial.is_some() {
            return Err(rejected(409, "Camera AI trial history cannot be reset"));
        }
        let (receipt, result) = tokio::sync::oneshot::channel();
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let control = this.control.lock().await;
            if let Some((cancel, _)) = &control.active {
                let _ = cancel.send(true);
            }
            let _ = receipt.send(this.read(Store::reset).await.map_err(storage_failure));
        });
        result
            .await
            .map_err(|_| rejected(503, "Diagnostic initialization failed"))?
    }

    /// Retain the exact slot-aligned shadow loop under this development owner's lifecycle.
    pub(super) async fn start_trial(self: &Arc<Self>) -> io::Result<()> {
        let mode = self
            .trial
            .clone()
            .ok_or_else(|| io::Error::other("camera AI trial is not configured"))?;
        let terminal =
            self.terminals.get().cloned().ok_or_else(|| {
                io::Error::other("camera AI trial departure source is unavailable")
            })?;
        let mut control = self.control.lock().await;
        // never install a second loop or start while the owner is draining
        if control.draining || control.trial.is_some() {
            return Err(io::Error::other("camera AI trial lifecycle is unavailable"));
        }
        let provider = self
            .provider
            .clone()
            .ok_or_else(|| io::Error::other(CONFIGURATION_ERROR))?;
        let processor = Arc::clone(&self.processor);
        let (cancel_tx, cancel) = watch::channel(false);
        let task = tokio::spawn(run_trial_loop(mode, terminal, provider, processor, cancel));
        control.trial = Some((cancel_tx, task));
        Ok(())
    }

    /// Hold directory ownership until accepted work settles during graceful shutdown.
    pub(super) async fn close(&self) {
        let (active, trial) = {
            let mut control = self.control.lock().await;
            control.draining = true;
            (control.active.take(), control.trial.take())
        };
        if let Some((cancel, task)) = active {
            let _ = cancel.send(true);
            let _ = task.await;
        }
        // stop the long-lived schedule before its terminal actor is retired
        if let Some((cancel, task)) = trial {
            let _ = cancel.send(true);
            let _ = task.await;
        }
    }
}

/// Attach only verified frozen outlines for a matching retained source and lane set.
fn attach_trial_source_polygons(run: &mut OpenaiDiagnosticRun, annotations: &Value) {
    // honor the annotation coordinate system before scaling saved vertices
    if annotations["schemaVersion"] != 2
        || annotations["coordinateSpace"] != "normalized-image"
        || annotations["origin"] != "top-left"
        || annotations["pointFormat"] != serde_json::json!(["x", "y"])
    {
        return;
    }
    // leave failed acquisitions and unsupported geometry without synthesized outlines
    for image in &mut run.images {
        // only complete retained pairs participate in side-by-side geometry review
        if let (Some(_), Some(_), Some(width), Some(height), Some(lanes)) = (
            image.source.as_ref(),
            image.prepared.as_ref(),
            image.source_width,
            image.source_height,
            image.lane_ids.as_deref(),
        ) && let Some((lane_polygons, excluded_polygons)) = trial_source_polygons(
            &annotations["cameras"][&image.camera_id],
            width,
            height,
            lanes,
        ) {
            image.source_lane_polygons = Some(lane_polygons);
            image.source_excluded_polygons = Some(excluded_polygons);
        }
    }
}

type TrialSourcePolygons = (
    Vec<OpenaiCameraLanePolygon>,
    Vec<Vec<OpenaiCameraSourcePoint>>,
);

/// Scale a complete frozen camera region set to its exact source-pixel coordinate space.
fn trial_source_polygons(
    camera: &Value,
    width: f64,
    height: f64,
    lanes: &[String],
) -> Option<TrialSourcePolygons> {
    let allowed = camera["allowedAreas"].as_array()?;
    let excluded = camera["excludedAreas"].as_array()?;
    // only the retained plate size and a complete camera geometry can produce an overlay
    if lanes.is_empty()
        || allowed.len() > 64
        || excluded.len() > 64
        || width <= 0.0
        || height <= 0.0
        || width.fract() != 0.0
        || height.fract() != 0.0
        || camera["frameSize"]["width"].as_f64()? != width
        || camera["frameSize"]["height"].as_f64()? != height
    {
        return None;
    }
    let mut lane_polygons = Vec::with_capacity(lanes.len());
    // use marker order and make ambiguous or missing lane geometry unavailable
    for lane in lanes {
        let mut matches = allowed
            .iter()
            .filter(|area| area["id"].as_str() == Some(lane));
        let points = trial_source_points(&matches.next()?["polygon"], width, height)?;
        // duplicate frozen IDs must never substitute a different outline
        if matches.next().is_some() {
            return None;
        }
        lane_polygons.push(OpenaiCameraLanePolygon {
            lane_id: lane.clone(),
            points,
        });
    }
    let excluded_polygons = excluded
        .iter()
        .map(|area| trial_source_points(&area["polygon"], width, height))
        .collect::<Option<Vec<_>>>()?;
    Some((lane_polygons, excluded_polygons))
}

/// Preserve authored fractional vertices without rounding or rounding-dependent expansion.
fn trial_source_points(
    polygon: &Value,
    width: f64,
    height: f64,
) -> Option<Vec<OpenaiCameraSourcePoint>> {
    let vertices = polygon.as_array()?;
    // bound each review contour and require enough vertices to close it
    if !(3..=256).contains(&vertices.len()) {
        return None;
    }
    vertices
        .iter()
        .map(|point| {
            let coordinates = point.as_array()?;
            let [x, y] = coordinates.as_slice() else {
                return None;
            };
            let (x, y) = (x.as_f64()?, y.as_f64()?);
            // do not project coordinates outside the authored normalized image
            ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y))
                .then_some([x * width, y * height])
        })
        .collect()
}

/// narrow only the executable inventory after its production-equivalent digest was computed.
fn scope_camera_inventory(
    mut geometry: HashMap<String, Geometry>,
    mut definitions: Vec<OpenaiCameraRunDefinition>,
    inference: String,
    camera_id: Option<&str>,
) -> Result<
    (
        HashMap<String, Geometry>,
        Vec<OpenaiCameraRunDefinition>,
        String,
    ),
    CameraAiMutationFailure,
> {
    let Some(camera_id) = camera_id else {
        return Ok((geometry, definitions, inference));
    };
    // absent definitions cover unknown, unreviewed, disabled, and missing-polygon cameras
    if !definitions
        .iter()
        .any(|definition| definition.camera_id == camera_id)
    {
        return Err(rejected(
            422,
            "Selected camera must be saved, reviewed, enabled, and have polygons",
        ));
    }
    definitions.retain(|definition| definition.camera_id == camera_id);
    geometry.retain(|id, _| id == camera_id);
    Ok((geometry, definitions, inference))
}

/// Restrict the frozen full digest to the approved Clinton and Mukilteo reviewed inventory.
fn scope_trial_inventory(
    mut geometry: HashMap<String, Geometry>,
    mut definitions: Vec<OpenaiCameraRunDefinition>,
) -> io::Result<(HashMap<String, Geometry>, Vec<OpenaiCameraRunDefinition>)> {
    definitions.retain(|definition| TRIAL_TERMINALS.contains(&definition.terminal_id.as_str()));
    geometry.retain(|camera_id, _| TRIAL_CAMERAS.contains(&camera_id.as_str()));
    let mut actual = definitions
        .iter()
        .map(|definition| definition.camera_id.as_str())
        .collect::<Vec<_>>();
    let mut expected = TRIAL_CAMERAS.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    // any added, removed, disabled, or remapped camera invalidates the fixed experiment
    if actual != expected
        || definitions.iter().any(|definition| {
            !TRIAL_CAMERAS.contains(&definition.camera_id.as_str())
                || !TRIAL_TERMINALS.contains(&definition.terminal_id.as_str())
        })
        || geometry.len() != TRIAL_CAMERAS.len()
    {
        return Err(io::Error::other(
            "frozen camera AI trial inventory does not match the approved scope",
        ));
    }
    Ok((geometry, definitions))
}

/// Construct the existing manual or production provider without exposing its credential.
fn configured_provider() -> io::Result<(OpenaiCameraConfiguration, Option<OpenaiCameraProvider>)> {
    let mut configuration = status_inputs().configuration;
    let provider = if env::var_os("FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT").is_some() {
        // the signed fixture-only constructor does not read any actual key
        if env::var("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").as_deref() != Ok("1")
            || env::var_os("FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE").is_none()
        {
            return Err(io::Error::other(
                "diagnostic fixture requires signed loopback fixtures",
            ));
        }
        let (endpoint, roots) = super::configure_provider_fixture(
            "FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT",
            "FERRY_LOCAL_CAMERA_AI_FIXTURE_CA",
        )?;
        configuration.configured = true;
        configuration.model = Some("fixture-camera-model".to_owned());
        configuration.detail = "auto".to_owned();
        configuration.missing_configuration.clear();
        Some(OpenaiCameraProvider::local(
            endpoint,
            roots,
            OpenaiCameraProviderConfiguration::with_defaults(
                "fixture-camera-key".to_owned(),
                "fixture-camera-model".to_owned(),
            ),
        ))
    } else if env::var("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").as_deref() == Ok("1") {
        // a disposable identity never borrows a real provider key from the process environment
        configuration.configured = false;
        configuration.enabled = false;
        configuration.model = None;
        configuration.missing_configuration =
            vec!["FERRY_LOCAL_CAMERA_AI_FIXTURE_ENDPOINT".to_owned()];
        None
    } else if configuration.configured {
        let key = nonempty_env("OPENAI_CAMERA_API_KEY").ok_or_else(transport_error)?;
        let model = configuration.model.clone().ok_or_else(transport_error)?;
        let detail = OpenaiCameraImageDetail::from_environment(&configuration.detail)
            .ok_or_else(transport_error)?;
        let mut selected = OpenaiCameraProviderConfiguration::with_defaults(key, model);
        selected.detail = detail;
        let roots = super::production_http::load_system_roots().map_err(|_| transport_error())?;
        Some(OpenaiCameraProvider::production(roots, selected))
    } else {
        None
    }
    .transpose()
    .map_err(|_| transport_error())?;
    Ok((configuration, provider))
}

/// Run only future real boundaries and never catch up a slot missed by this process.
async fn run_trial_loop(
    mode: TrialMode,
    terminal: Arc<TerminalActor>,
    provider: OpenaiCameraProvider,
    processor: Arc<Processor>,
    mut cancel: watch::Receiver<bool>,
) {
    let manifest = mode.owner.manifest();
    let mut next_slot = next_trial_slot(history::now(), manifest.start_at_ms);
    // keep one serial owner so adjacent slots can never overlap locally
    while next_slot < manifest.end_at_ms && !mode.owner.is_halted() {
        if !wait_for_trial_slot(&mut cancel, next_slot).await {
            return;
        }
        let now = history::now();
        // a late wake is recorded only as missed and is never replayed
        if now.saturating_sub(next_slot) > OPENAI_CAMERA_PIPELINE_START_WINDOW_MS {
            if mode
                .owner
                .record_unclaimed_tick(next_slot, now, TickOutcome::SkippedOffTick)
                .is_err()
            {
                let _ = mode.owner.halt("storage_failure");
                return;
            }
        } else {
            let runtime = Handle::current();
            let tick_mode = mode.clone();
            let tick_terminal = Arc::clone(&terminal);
            let tick_provider = provider.clone();
            let tick_processor = Arc::clone(&processor);
            let tick_cancel = cancel.clone();
            let result = tokio::task::spawn_blocking(move || {
                run_trial_tick(
                    tick_mode,
                    tick_terminal,
                    tick_provider,
                    tick_processor,
                    tick_cancel,
                    runtime,
                    next_slot,
                )
            })
            .await;
            // a lost blocking worker invalidates local evidence custody
            if result.is_err() {
                let _ = mode.owner.halt("runtime_failure");
                return;
            }
        }
        let Some(slot) = next_slot.checked_add(OPENAI_CAMERA_SLOT_MS) else {
            let _ = mode.owner.halt("configuration_mismatch");
            return;
        };
        next_slot = slot;
    }
    // remain owned through the immutable end instead of completing after the last early deadline
    if !mode.owner.is_halted()
        && wait_for_trial_slot(&mut cancel, manifest.end_at_ms).await
        && mode.owner.complete(history::now()).is_err()
    {
        let _ = mode.owner.halt("storage_failure");
    }
}

/// Choose the current start window or the next boundary without returning an older slot.
fn next_trial_slot(now_ms: i64, start_at_ms: i64) -> i64 {
    if now_ms <= start_at_ms {
        return start_at_ms;
    }
    let current = now_ms.div_euclid(OPENAI_CAMERA_SLOT_MS) * OPENAI_CAMERA_SLOT_MS;
    // retain the current boundary only while production admission could still accept it
    if current >= start_at_ms
        && now_ms.saturating_sub(current) <= OPENAI_CAMERA_PIPELINE_START_WINDOW_MS
    {
        current
    } else {
        current.saturating_add(OPENAI_CAMERA_SLOT_MS)
    }
}

/// Bound every admitted provider effect to both its slot and the immutable trial end.
fn trial_deadline(slot_ms: i64, end_at_ms: i64) -> i64 {
    slot_ms.saturating_add(TIME_LIMIT).min(end_at_ms)
}

/// Sleep against the runtime clock while allowing graceful shutdown to win immediately.
async fn wait_for_trial_slot(cancel: &mut watch::Receiver<bool>, slot_ms: i64) -> bool {
    // resample wall time after monotonic wakes so backward adjustments cannot start early
    loop {
        if *cancel.borrow() {
            return false;
        }
        let delay_ms = slot_ms.saturating_sub(history::now()).max(0) as u64;
        if delay_ms == 0 {
            return true;
        }
        let changed = std::pin::pin!(cancel.changed());
        let wait = std::pin::pin!(tokio::time::sleep(Duration::from_millis(delay_ms)));
        if matches!(
            futures_util::future::select(changed, wait).await,
            futures_util::future::Either::Left(_)
        ) {
            return false;
        }
    }
}

/// Execute one scheduled engine pass with private state, evidence, and budget custody.
fn run_trial_tick(
    mode: TrialMode,
    terminal: Arc<TerminalActor>,
    provider: OpenaiCameraProvider,
    processor: Arc<Processor>,
    cancel: watch::Receiver<bool>,
    runtime: Handle,
    scheduled_slot_ms: i64,
) {
    let end_at_ms = mode.owner.manifest().end_at_ms;
    let mut effects = Effects {
        runtime,
        cancel,
        deadline: end_at_ms,
        store: mode.owner.store(),
        id: None,
        provider,
        processor,
        geometry: Arc::clone(&mode.geometry),
        trial: Some(Arc::clone(&mode.owner)),
        claim: None,
        selected_camera_ids: vec![],
        paid_halted: false,
        evidence_failed: false,
    };
    let mut local = OpenaiCameraLocalRoundState::idle();
    let result = drive_openai_camera_scheduled_round_with_departures(
        &mut local,
        &mode.definitions,
        &mode.inference,
        &mut effects,
        |effects| effects.trial_departures(&terminal),
    );
    let cancelled = *effects.cancel.borrow() || history::now() >= end_at_ms;
    let tick_outcome = match &result {
        _ if effects.paid_halted => TickOutcome::BudgetHalted,
        _ if effects.evidence_failed => TickOutcome::Failed,
        Ok(OpenaiCameraScheduledDriverOutcome::Completed(_))
            if effects.selected_camera_ids.is_empty() =>
        {
            TickOutcome::NoEligibleCameras
        }
        Ok(OpenaiCameraScheduledDriverOutcome::Completed(_)) => TickOutcome::Completed,
        Ok(OpenaiCameraScheduledDriverOutcome::SkippedOffTick) => TickOutcome::SkippedOffTick,
        Ok(OpenaiCameraScheduledDriverOutcome::SkippedClaimedSlot)
        | Ok(OpenaiCameraScheduledDriverOutcome::Coalesced) => TickOutcome::Failed,
        Err(_) if cancelled => TickOutcome::Cancelled,
        Err(OpenaiCameraScheduledDriverError::Departures(_)) => TickOutcome::DepartureUnavailable,
        Err(_) if mode.owner.is_halted() => TickOutcome::BudgetHalted,
        Err(_) => TickOutcome::Failed,
    };
    let run_id = effects.id.as_ref().map(|id| id.run_id.clone());
    // persist a clock-boundary miss that occurred between the loop wake and engine admission
    if effects.claim.is_none()
        && tick_outcome == TickOutcome::SkippedOffTick
        && mode
            .owner
            .record_unclaimed_tick(scheduled_slot_ms, history::now(), tick_outcome)
            .is_err()
    {
        let _ = mode.owner.halt("storage_failure");
    }
    // settle the evidence run before publishing the journal's terminal tick outcome
    if let Some(id) = &effects.id {
        let error = (result.is_err() || effects.evidence_failed)
            .then_some("Scheduled camera AI trial tick failed");
        if effects.store.finish(id, error, cancelled).is_err() {
            effects.evidence_failed = true;
            let _ = mode.owner.halt("storage_failure");
        }
    }
    // only begin_round claims have a tick that can be finalized
    if let Some(claim) = &effects.claim {
        let mut tick = TickResult::new(tick_outcome);
        tick.run_id = run_id;
        tick.selected_camera_ids = effects.selected_camera_ids.clone();
        tick.selected_terminal_ids = mode
            .definitions
            .iter()
            .filter(|definition| effects.selected_camera_ids.contains(&definition.camera_id))
            .map(|definition| definition.terminal_id.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        tick.selected_terminal_ids.sort_unstable();
        if mode.owner.finish_tick(claim, tick).is_err() {
            let _ = mode.owner.halt("storage_failure");
        }
    }
}

struct Effects {
    runtime: Handle,
    cancel: watch::Receiver<bool>,
    deadline: i64,
    store: Arc<Store>,
    id: Option<RunId>,
    provider: OpenaiCameraProvider,
    processor: Arc<Processor>,
    geometry: Arc<HashMap<String, Geometry>>,
    trial: Option<Arc<Trial>>,
    claim: Option<Claim>,
    selected_camera_ids: Vec<String>,
    paid_halted: bool,
    evidence_failed: bool,
}

impl Effects {
    /// Apply the private generation fence and real deadline without using a scheduled claim.
    fn current(&self) -> bool {
        !self.evidence_failed
            && !*self.cancel.borrow()
            && history::now() < self.deadline
            && self.id.as_ref().is_some_and(|id| self.store.current(id))
            && self.trial.as_ref().is_none_or(|trial| !trial.is_halted())
    }

    /// Borrow the run only after manual admission or a durable scheduled claim installed it.
    fn id(&self) -> Result<&RunId, ()> {
        self.id.as_ref().ok_or(())
    }

    /// Use already available vehicle departure data without dispatching a refresh.
    fn departures(&self, terminal: Option<Arc<TerminalActor>>) -> Vec<OpenaiCameraRoundDeparture> {
        terminal
            .and_then(|terminal| {
                self.runtime
                    .block_on(during(
                        self.cancel.clone(),
                        self.deadline,
                        terminal.camera_departures(),
                    ))
                    .flatten()
            })
            .unwrap_or_default()
    }

    /// Require the live actor snapshot and retain only the experiment's two terminals.
    fn trial_departures(
        &self,
        terminal: &Arc<TerminalActor>,
    ) -> Result<Vec<OpenaiCameraRoundDeparture>, ()> {
        let departures = self
            .runtime
            .block_on(during(
                self.cancel.clone(),
                self.deadline,
                terminal.camera_departures(),
            ))
            .flatten()
            .ok_or(())?;
        Ok(departures
            .into_iter()
            .filter(|departure| TRIAL_TERMINALS.contains(&departure.terminal_id.as_str()))
            .collect())
    }
}

impl OpenaiCameraRoundEffects for Effects {
    type Error = ();
    type Image = OpenaiCameraPromptImage;
    type Result = OpenaiCameraLaneImageResult;

    /// Use the real clock instead of simulating an eligible five-minute tick.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        history::now()
    }

    /// Claim one trial-journal slot and one private evidence run before scheduled work.
    fn begin_round(&mut self, slot_ms: i64) -> Result<Option<State>, ()> {
        let trial = Arc::clone(self.trial.as_ref().ok_or(())?);
        let claim = match trial.begin_tick(slot_ms, history::now()).map_err(|_| {
            let _ = trial.halt("runtime_failure");
        })? {
            TickClaim::Claimed(claim) => claim,
            TickClaim::AlreadyClaimed | TickClaim::OutsideWindow | TickClaim::Halted => {
                return Ok(None);
            }
        };
        self.claim = Some(claim.clone());
        self.deadline = trial_deadline(slot_ms, trial.manifest().end_at_ms);
        let (id, mut state) = self.store.begin().map_err(|_| {
            let _ = trial.halt("storage_failure");
        })?;
        state.last_started_slot_ms = Some(slot_ms);
        // persist the detached scheduler claim before any departure, image, or provider effect
        if self.store.save(&id, &state).is_err() {
            let _ = self
                .store
                .finish(&id, Some("Trial slot claim failed"), false);
            let _ = trial.halt("storage_failure");
            return Err(());
        }
        self.id = Some(id);
        Ok(Some(state))
    }

    /// Bind engine bypasses to this owner and its independently persisted state.
    fn diagnostic(&self) -> bool {
        self.trial.is_none()
    }

    /// Stop opening effects after deadline, reset, shutdown, or evidence failure.
    fn is_aborted(&self) -> bool {
        !self.current()
    }

    /// Save derived state before the shared round can submit the next camera.
    fn save_state(&mut self, state: &State) -> Result<(), ()> {
        let id = self.id()?.clone();
        if self.evidence_failed || self.store.save(&id, state).is_err() {
            self.evidence_failed = true;
            // losing exact evidence halts the paid trial rather than continuing blind
            if let Some(trial) = &self.trial {
                let _ = trial.halt("storage_failure");
            }
            return Err(());
        }
        Ok(())
    }

    /// Persist exact prompt membership, request and response without retrying uncertain sends.
    fn classify(
        &mut self,
        images: &[Self::Image],
    ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, ()> {
        if !self.current() {
            return Err(());
        }
        let id = self.id()?.clone();
        let attempt = self
            .store
            .begin_attempt(
                &id,
                images.iter().map(|image| image.camera_id.clone()).collect(),
            )
            .map_err(|_| {
                self.evidence_failed = true;
                if let Some(trial) = &self.trial {
                    let _ = trial.halt("storage_failure");
                }
            })?;
        let mut trace = Trace {
            store: &self.store,
            id: &id,
            attempt: &attempt,
            trial: self.trial.as_deref(),
            claim: self.claim.as_ref(),
            reservation: None,
            responded: false,
            paid_halted: false,
            failed: false,
        };
        let result = self
            .runtime
            .block_on(during(
                self.cancel.clone(),
                self.deadline,
                self.provider.classify_with_trace(images, Some(&mut trace)),
            ))
            .and_then(Result::ok);
        // a dispatched request without any response callback has an unknowable remote outcome
        if !trace.responded
            && let Some(reservation) = trace.reservation.as_ref()
            && let Some(trial) = trace.trial
            && trial.unknown_response(reservation).is_err()
        {
            trace.failed = true;
        }
        self.paid_halted |= trace.paid_halted || (!trace.responded && trace.reservation.is_some());
        self.evidence_failed |= trace.failed;
        let results_json = result
            .as_ref()
            .and_then(|result| openai_camera_state::encode_results(&result.classifications).ok());
        if self
            .store
            .finish_attempt(&id, &attempt, results_json)
            .is_err()
        {
            self.evidence_failed = true;
            if let Some(trial) = &self.trial {
                let _ = trial.halt("storage_failure");
            }
        }
        result
            .filter(|_| !self.evidence_failed)
            .map(|result| result.classifications)
            .ok_or(())
    }
}

impl OpenaiCameraBatchEffects for Effects {
    /// Collect exact source and processed bytes concurrently but publish results in planner order.
    fn prepare_concurrently(
        &mut self,
        definitions: &[OpenaiCameraBatchDefinition],
    ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>> {
        // record every checked camera once even when it is reused or preparation fails
        for definition in definitions {
            if !self.selected_camera_ids.contains(&definition.camera_id) {
                self.selected_camera_ids.push(definition.camera_id.clone());
            }
        }
        let run_id = self.id.clone();
        let this = &*self;
        let frames = self.runtime.block_on(async {
            stream::iter(definitions.iter().map(|definition| async move {
                let geometry = this.geometry.get(&definition.camera_id)?;
                if !this.current() {
                    return None;
                }
                during(
                    this.cancel.clone(),
                    this.deadline,
                    this.processor.prepare(geometry),
                )
                .await
                .and_then(Result::ok)
            }))
            .buffered(MAX_PREPARATIONS)
            .collect::<Vec<_>>()
            .await
        });
        definitions
            .iter()
            .zip(frames)
            .map(|(definition, frame)| {
                let camera_id = definition.camera_id.clone();
                let checked_at_ms = history::now();
                if !self.evidence_failed
                    && run_id
                        .as_ref()
                        .is_none_or(|id| self.store.image(id, &camera_id, frame.as_ref()).is_err())
                {
                    self.evidence_failed = true;
                    if let Some(trial) = &self.trial {
                        let _ = trial.halt("storage_failure");
                    }
                }
                let value = self.geometry.get(&camera_id).and_then(|geometry| {
                    frame.and_then(|frame| frame.into_inference(geometry).ok())
                });
                let completion = match value {
                    Some(frame) if self.current() => OpenaiCameraPreparationCompletion::Prepared {
                        checked_at_ms,
                        frame,
                    },
                    _ => OpenaiCameraPreparationCompletion::Failed {
                        checked_at_ms,
                        expired: !self.current(),
                    },
                };
                OpenaiCameraOrderedPreparation {
                    camera_id,
                    completion,
                }
            })
            .collect()
    }
}

struct Trace<'a> {
    store: &'a Store,
    id: &'a RunId,
    attempt: &'a str,
    trial: Option<&'a Trial>,
    claim: Option<&'a Claim>,
    reservation: Option<Reservation>,
    responded: bool,
    paid_halted: bool,
    failed: bool,
}

impl DiagnosticTrace for Trace<'_> {
    /// Refuse a paid request if storage did not reserve and retain the exact JSON body.
    fn before_request(&mut self, body: &[u8]) -> bool {
        self.failed = self
            .store
            .before_request(self.id, self.attempt, body)
            .is_err();
        // a storage refusal invalidates the evidence contract for all later paid work
        if self.failed
            && let Some(trial) = self.trial
        {
            let _ = trial.halt("storage_failure");
        }
        // reserve the worst-case paid amount only after exact request evidence is durable
        if !self.failed
            && let (Some(trial), Some(claim)) = (self.trial, self.claim)
        {
            self.reservation = trial.reserve_request(claim, &self.id.run_id, body).ok();
            self.failed = self.reservation.is_none();
            self.paid_halted = self.failed;
        }
        !self.failed
    }

    /// Mark a response received even when its bounded response body did not complete.
    fn response(&mut self, body: &[u8], status: u16, complete: bool) -> bool {
        self.responded = true;
        let stored = self
            .store
            .response(self.id, self.attempt, body, status)
            .is_err();
        let settled = match (self.trial, self.reservation.as_ref()) {
            (Some(trial), Some(reservation)) => {
                let failed = trial
                    .settle_response(reservation, status, complete, body)
                    .is_err();
                self.paid_halted = failed;
                failed
            }
            (Some(_), None) => true,
            (None, _) => false,
        };
        self.failed = stored || settled;
        // a response storage refusal invalidates the evidence contract even after accounting
        if stored && let Some(trial) = self.trial {
            let _ = trial.halt("storage_failure");
        }
        !self.failed
    }
}

/// Cancel reads when the owner resets, stops, or exceeds the rolling hard deadline.
async fn during<T>(
    mut cancel: watch::Receiver<bool>,
    deadline: i64,
    action: impl Future<Output = T>,
) -> Option<T> {
    if *cancel.borrow() {
        return None;
    }
    let remaining = deadline.saturating_sub(history::now()).max(0) as u64;
    let changed = std::pin::pin!(cancel.changed());
    let work = std::pin::pin!(timeout(Duration::from_millis(remaining), action));
    // poll cancellation first without selecting any extra runtime dependency
    match futures_util::future::select(changed, work).await {
        futures_util::future::Either::Left(_) => None,
        futures_util::future::Either::Right((outcome, _)) => outcome.ok(),
    }
}

/// Convert storage capacity and lifecycle refusals without revealing private paths.
fn storage_failure(error: StorageError) -> CameraAiMutationFailure {
    let (status, description) = error.reply();
    rejected(status, description)
}

/// Keep literal diagnostics compatible with the raw owner API's message vocabulary.
fn rejected(status: u16, message: &str) -> CameraAiMutationFailure {
    CameraAiMutationFailure::Expected {
        status,
        message: message.to_owned(),
    }
}

/// Suppress endpoint, credentials, and underlying transport diagnostics.
fn transport_error() -> io::Error {
    io::Error::other("invalid private camera diagnostic provider configuration")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keep retained lane order and source-size alignment in the review projection.
    #[test]
    fn trial_source_polygons_use_only_frozen_retained_lanes() {
        let points = serde_json::json!([[0.1, 0.1], [0.5, 0.2], [1.0, 0.4]]);
        let camera = serde_json::json!({
            "frameSize": {"width": 400, "height": 200},
            "allowedAreas": [
                {"id": "back", "polygon": points},
                {"id": "unused", "polygon": points},
                {"id": "front", "polygon": points}
            ],
            "excludedAreas": [{"id": "break", "polygon": points}]
        });
        let lanes = ["front".to_owned(), "back".to_owned()];
        let (retained, excluded) =
            trial_source_polygons(&camera, 400.0, 200.0, &lanes).expect("matching source");
        let pixels = vec![[40.0, 20.0], [200.0, 40.0], [400.0, 80.0]];
        assert_eq!(retained.len(), 2);
        assert_eq!(retained[0].lane_id, "front");
        assert_eq!(retained[1].lane_id, "back");
        assert_eq!(retained[0].points, pixels);
        assert_eq!(excluded, vec![pixels]);
        assert!(trial_source_polygons(&camera, 399.0, 200.0, &lanes).is_none());
        assert!(trial_source_polygons(&camera, 400.0, 200.0, &["missing".into()]).is_none());
    }

    /// build the same complete checked-in production inventory without opening any source.
    fn fixture_inventory() -> (
        HashMap<String, Geometry>,
        Vec<OpenaiCameraRunDefinition>,
        String,
    ) {
        inventory(
            include_str!("../../../shared/data/camera-detection-areas.json"),
            "fixture-model",
            "auto",
        )
        .expect("checked-in camera inventory")
    }

    // selection keeps the full digest while exposing only one camera to preparation and prompts.
    #[test]
    fn selected_inventory_preserves_full_digest_and_narrows_all_effect_inputs() {
        let (geometry, definitions, inference) = fixture_inventory();
        assert!(definitions.len() > 1);
        let selected = definitions[0].camera_id.clone();
        let expected_inference = inference.clone();
        let Ok((geometry, definitions, inference)) =
            scope_camera_inventory(geometry, definitions, inference, Some(&selected))
        else {
            panic!("reviewed selected camera must remain available");
        };
        assert_eq!(inference, expected_inference);
        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0].camera_id, selected);
        assert_eq!(geometry.len(), 1);
        assert!(geometry.contains_key(&selected));
    }

    // an absent definition is rejected before the store or provider becomes reachable.
    #[test]
    fn selected_inventory_rejects_an_unavailable_camera() {
        let (geometry, definitions, inference) = fixture_inventory();
        let Err(error) =
            scope_camera_inventory(geometry, definitions, inference, Some("9999999999999999"))
        else {
            panic!("unknown camera must be refused");
        };
        assert!(matches!(
            error,
            CameraAiMutationFailure::Expected { status: 422, .. }
        ));
    }

    /// model a frozen trial independently of later edits to the live annotation inventory
    fn frozen_trial_inventory_fixture()
    -> (HashMap<String, Geometry>, Vec<OpenaiCameraRunDefinition>) {
        let mut geometry = HashMap::new();
        let mut definitions = Vec::new();
        // scope tests do not acquire or prepare images
        for (order, camera_id) in TRIAL_CAMERAS.iter().chain([&"999999"]).enumerate() {
            geometry.insert(
                (*camera_id).to_owned(),
                Geometry {
                    camera_id: (*camera_id).to_owned(),
                    uri: "https://images.wsdot.wa.gov/fixture.jpg"
                        .parse()
                        .expect("fixture uri"),
                    lane_ids: vec!["fixture-lane".to_owned()],
                    header_json: "{}".to_owned(),
                },
            );
            definitions.push(OpenaiCameraRunDefinition {
                camera_id: (*camera_id).to_owned(),
                marker_id: "fixture-marker".to_owned(),
                order: order as i64,
                physical_lanes: vec![],
                reviewed: true,
                terminal_id: if order < 4 {
                    "5"
                } else if order < 8 {
                    "14"
                } else {
                    "7"
                }
                .to_owned(),
            });
        }
        (geometry, definitions)
    }

    /// Confirm the frozen experiment narrows its own inventory to exactly eight cameras.
    #[test]
    fn trial_inventory_matches_the_approved_two_terminal_scope() {
        let (geometry, definitions) = frozen_trial_inventory_fixture();
        let (geometry, definitions) =
            scope_trial_inventory(geometry, definitions).expect("approved trial inventory");
        let mut camera_ids = definitions
            .iter()
            .map(|definition| definition.camera_id.as_str())
            .collect::<Vec<_>>();
        let mut expected = TRIAL_CAMERAS.to_vec();
        camera_ids.sort_unstable();
        expected.sort_unstable();
        assert_eq!(camera_ids, expected);
        assert_eq!(geometry.len(), TRIAL_CAMERAS.len());
        assert!(
            definitions
                .iter()
                .all(|definition| TRIAL_TERMINALS.contains(&definition.terminal_id.as_str()))
        );
    }

    /// keep the fixed experiment closed when frozen geometry or camera membership is missing
    #[test]
    fn trial_inventory_rejects_missing_frozen_camera() {
        let (mut geometry, mut definitions) = frozen_trial_inventory_fixture();
        geometry.remove(TRIAL_CAMERAS[0]);
        definitions.retain(|definition| definition.camera_id != TRIAL_CAMERAS[0]);
        assert!(scope_trial_inventory(geometry, definitions).is_err());
    }

    /// Keep restarts inside the current admission window without replaying an older boundary.
    #[test]
    fn trial_slot_selection_never_catches_up() {
        let start = 1_800_000_000_000;
        assert_eq!(next_trial_slot(start - 1, start), start);
        assert_eq!(next_trial_slot(start + 30_000, start), start);
        assert_eq!(
            next_trial_slot(start + 30_001, start),
            start + OPENAI_CAMERA_SLOT_MS
        );
        assert_eq!(
            next_trial_slot(start + OPENAI_CAMERA_SLOT_MS + 31_000, start),
            start + 2 * OPENAI_CAMERA_SLOT_MS
        );
    }

    /// End the final round at the frozen experiment boundary rather than extending its deadline.
    #[test]
    fn trial_deadline_is_bounded_by_the_fixed_end() {
        let slot = 1_800_000_000_000;
        assert_eq!(
            trial_deadline(slot, slot + TIME_LIMIT + 1),
            slot + TIME_LIMIT
        );
        assert_eq!(trial_deadline(slot, slot + 60_000), slot + 60_000);
    }
}
