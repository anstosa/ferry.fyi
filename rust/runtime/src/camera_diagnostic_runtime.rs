//! Execute one owner-requested diagnostic using the same engine and separate private history.

use super::{
    camera_crop_http::read_annotations,
    camera_diagnostic_store::{self as history, Error as StorageError, RunId, Store},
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
    contract::generated_camera_diagnostics::{OpenaiDiagnosticRun, OpenaiDiagnosticStatus},
    jobs::{
        openai_camera_batch::{
            OpenaiCameraBatchDefinition, OpenaiCameraBatchEffects, OpenaiCameraOrderedPreparation,
            OpenaiCameraPreparationCompletion,
        },
        openai_camera_lane::OpenaiCameraLaneImageResult,
        openai_camera_round::{
            OpenaiCameraClassification, OpenaiCameraRoundDeparture, OpenaiCameraRoundEffects,
        },
        openai_camera_run::run_openai_camera_diagnostic,
    },
};
use futures_util::{StreamExt, stream};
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
    time::timeout,
};

const TIME_LIMIT: i64 = 270_000;
const MAX_PREPARATIONS: usize = 4;
const CONFIGURATION_ERROR: &str =
    "Configure the dedicated camera key, model and preprocessor first";

pub(super) struct Manual {
    store: Option<Arc<Store>>,
    configuration: OpenaiCameraConfiguration,
    provider: Option<OpenaiCameraProvider>,
    processor: Arc<Processor>,
    annotation_file: PathBuf,
    terminals: OnceLock<Arc<TerminalActor>>,
    control: Mutex<Control>,
}

#[derive(Default)]
struct Control {
    draining: bool,
    active: Option<(watch::Sender<bool>, JoinHandle<()>)>,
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
            let roots =
                super::production_http::load_system_roots().map_err(|_| transport_error())?;
            Some(OpenaiCameraProvider::production(roots, selected))
        } else {
            None
        }
        .transpose()
        .map_err(|_| transport_error())?;
        Ok(Arc::new(Self {
            store,
            configuration,
            provider,
            processor,
            annotation_file,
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
        let id = id.to_owned();
        self.read(move |store| store.run(&id)).await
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
        // manual operation is independent of automatic enablement
        if self.provider.is_none() {
            return Err(rejected(412, CONFIGURATION_ERROR));
        }
        let (receipt, result) = tokio::sync::oneshot::channel();
        let this = Arc::clone(self);
        // a disconnected caller cannot discard a durable in-progress claim
        tokio::spawn(async move {
            let _ = receipt.send(this.admit().await);
        });
        result
            .await
            .map_err(|_| rejected(503, "Diagnostic initialization failed"))?
    }

    /// Serialize actual start, reset, and close while external effects run independently.
    async fn admit(&self) -> Result<String, CameraAiMutationFailure> {
        let mut control = self.control.lock().await;
        if control.draining {
            return Err(rejected(503, "The development server is draining"));
        }
        if control
            .active
            .as_ref()
            .is_some_and(|(_, task)| !task.is_finished())
        {
            return Err(rejected(409, "A diagnostic run is already active"));
        }
        let (annotations, _) = read_annotations(&self.annotation_file).await?;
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
        let detail = &self.configuration.detail;
        let model = self
            .configuration
            .model
            .as_deref()
            .ok_or_else(|| rejected(412, CONFIGURATION_ERROR))?;
        let (geometry, definitions, inference) = inventory(&annotations, model, detail)
            .map_err(|_| rejected(422, "Saved camera geometry is unavailable"))?;
        // malformed or unreviewed-only inventory is a pre-spend refusal
        if definitions.is_empty() {
            return Err(rejected(
                422,
                "There are no enabled reviewed camera polygons",
            ));
        }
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
                id,
                provider,
                processor,
                geometry,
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
            let _ = effects.store.finish(&effects.id, error, cancelled);
        });
        control.active = Some((cancel_tx, task));
        Ok(run_id)
    }

    /// Retire old evidence atomically and cancel any in-flight asynchronous provider exchange.
    pub(super) async fn reset(self: &Arc<Self>) -> Result<String, CameraAiMutationFailure> {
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

    /// Hold directory ownership until accepted work settles during graceful shutdown.
    pub(super) async fn close(&self) {
        let active = {
            let mut control = self.control.lock().await;
            control.draining = true;
            control.active.take()
        };
        if let Some((cancel, task)) = active {
            let _ = cancel.send(true);
            let _ = task.await;
        }
    }
}

struct Effects {
    runtime: Handle,
    cancel: watch::Receiver<bool>,
    deadline: i64,
    store: Arc<Store>,
    id: RunId,
    provider: OpenaiCameraProvider,
    processor: Arc<Processor>,
    geometry: HashMap<String, Geometry>,
    evidence_failed: bool,
}

impl Effects {
    /// Apply the private generation fence and real deadline without using a scheduled claim.
    fn current(&self) -> bool {
        !self.evidence_failed
            && !*self.cancel.borrow()
            && history::now() < self.deadline
            && self.store.current(&self.id)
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
}

impl OpenaiCameraRoundEffects for Effects {
    type Error = ();
    type Image = OpenaiCameraPromptImage;
    type Result = OpenaiCameraLaneImageResult;

    /// Use the real clock instead of simulating an eligible five-minute tick.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        history::now()
    }

    /// Manual execution never borrows the production SQL slot-claim boundary.
    fn begin_round(&mut self, _: i64) -> Result<Option<State>, ()> {
        Err(())
    }

    /// Bind engine bypasses to this owner and its independently persisted state.
    fn diagnostic(&self) -> bool {
        true
    }

    /// Stop opening effects after deadline, reset, shutdown, or evidence failure.
    fn is_aborted(&self) -> bool {
        !self.current()
    }

    /// Save derived state before the shared round can submit the next camera.
    fn save_state(&mut self, state: &State) -> Result<(), ()> {
        if self.evidence_failed || self.store.save(&self.id, state).is_err() {
            self.evidence_failed = true;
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
        let attempt = self
            .store
            .begin_attempt(
                &self.id,
                images.iter().map(|image| image.camera_id.clone()).collect(),
            )
            .map_err(|_| {
                self.evidence_failed = true;
            })?;
        let mut trace = Trace {
            store: &self.store,
            id: &self.id,
            attempt: &attempt,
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
        self.evidence_failed |= trace.failed;
        let results_json = result
            .as_ref()
            .and_then(|result| openai_camera_state::encode_results(&result.classifications).ok());
        if self
            .store
            .finish_attempt(&self.id, &attempt, results_json)
            .is_err()
        {
            self.evidence_failed = true;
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
                    && self
                        .store
                        .image(&self.id, &camera_id, frame.as_ref())
                        .is_err()
                {
                    self.evidence_failed = true;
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
    failed: bool,
}

impl DiagnosticTrace for Trace<'_> {
    /// Refuse a paid request if storage did not reserve and retain the exact JSON body.
    fn before_request(&mut self, body: &[u8]) -> bool {
        self.failed = self
            .store
            .before_request(self.id, self.attempt, body)
            .is_err();
        !self.failed
    }

    /// Mark a response received even when its bounded response body did not complete.
    fn response(&mut self, body: &[u8], status: u16, _: bool) -> bool {
        self.failed = self
            .store
            .response(self.id, self.attempt, body, status)
            .is_err();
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
