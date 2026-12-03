//! Bind durable camera rounds to scoped scheduler, WSDOT, detector, and OpenAI owners.

use super::{
    openai_camera_annotation_json::Canonical,
    openai_camera_https::{
        OpenaiCameraImageDetail, OpenaiCameraPromptImage, OpenaiCameraProvider,
        OpenaiCameraProviderConfiguration, prompt,
    },
    openai_camera_prepare::{Geometry, Processor, lower_hash},
    openai_camera_state::{Database, State},
    postgres::ReadinessDatabase,
};
use ferry_application::{
    api::admin_openai_camera::{
        AdminOpenaiCameraDefinition, AdminOpenaiCameraStatusInputs, OpenaiPhysicalLane,
        openai_camera_configuration,
    },
    jobs::{
        openai_camera_batch::{
            OpenaiCameraBatchDefinition, OpenaiCameraBatchEffects, OpenaiCameraOrderedPreparation,
            OpenaiCameraPreparationCompletion,
        },
        openai_camera_lane::{OpenaiCameraLaneImageResult, OpenaiCameraPhysicalLane},
        openai_camera_round::{
            OpenaiCameraClassification, OpenaiCameraLocalRoundState, OpenaiCameraRoundDeparture,
            OpenaiCameraRoundEffects,
        },
        openai_camera_run::OpenaiCameraRunDefinition,
        openai_camera_scheduled_driver::{
            OpenaiCameraScheduledDriverOutcome, drive_openai_camera_scheduled_round_with_departures,
        },
    },
};
use futures_util::{StreamExt, stream};
use rustls::RootCertStore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{runtime::Handle, sync::Semaphore, time::timeout};

const ANNOTATIONS: &str = include_str!("../../../shared/data/camera-detection-areas.json");
const CAMERA_METADATA: &str = include_str!("../../../shared/data/cameras.json");
const MAX_PARALLEL_PREPARATIONS: usize = 4;
const MAX_ROUND_CLOCK_MS: i64 = 270_000;
const FIXTURE_CLOCK_MS: i64 = 1_784_649_600_000;
const REQUIRED: [&str; 3] = [
    "OPENAI_CAMERA_API_KEY",
    "OPENAI_CAMERA_MODEL",
    "OPENAI_CAMERA_PREPROCESSOR_ENDPOINT",
];

const CLINTON: [[&str; 2]; 7] = [
    [
        "clinton_clinton_terminal_holding_lane_1_front",
        "clinton_clinton_terminal_holding_lane_1_back",
    ],
    [
        "clinton_clinton_terminal_holding_lane_2_front",
        "clinton_clinton_terminal_queue_lane_2_back",
    ],
    [
        "clinton_clinton_terminal_holding_lane_3_front",
        "clinton_clinton_terminal_queue_lane_3_back",
    ],
    [
        "clinton_clinton_terminal_holding_lane_4_front",
        "clinton_clinton_terminal_queue_lane_4_back",
    ],
    [
        "clinton_clinton_terminal_holding_lane_5_front",
        "clinton_clinton_terminal_queue_lane_5_back",
    ],
    [
        "clinton_clinton_terminal_holding_lane_6_front",
        "clinton_clinton_terminal_queue_lane_6",
    ],
    [
        "clinton_clinton_terminal_holding_lane_7_front",
        "clinton_clinton_terminal_queue_lane_7_back",
    ],
];

/// Bind production-only work to explicitly enabled dedicated configuration.
pub(super) struct Runtime {
    storage: Database,
    processor: Processor,
    provider: OpenaiCameraProvider,
    geometry: HashMap<String, Geometry>,
    definitions: Vec<OpenaiCameraRunDefinition>,
    inference_key: String,
    slots: Arc<Semaphore>,
    fixed_clock: Option<i64>,
}

#[derive(Clone, Copy, Debug)]
enum RuntimeError {
    Preparation,
    Provider,
    State,
    Cancelled,
    Departures,
}

impl Runtime {
    /// Start no providers when configuration, model, or explicit enablement is absent.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> io::Result<Option<Self>> {
        if env::var("OPENAI_CAMERA_ENABLED").ok().as_deref() != Some("true") {
            return Ok(None);
        }
        let [Some(key), Some(model), Some(detector)] = REQUIRED.map(nonempty_env) else {
            return Ok(None);
        };
        let detail = env::var("OPENAI_CAMERA_IMAGE_DETAIL").unwrap_or_else(|_| "auto".to_owned());
        let Some(parsed_detail) = OpenaiCameraImageDetail::from_environment(&detail) else {
            return Ok(None);
        };
        let mut configuration =
            OpenaiCameraProviderConfiguration::with_defaults(key, model.clone());
        configuration.detail = parsed_detail;
        let provider = OpenaiCameraProvider::production(roots.clone(), configuration)
            .map_err(|_| io::Error::other("invalid OpenAI camera provider configuration"))?;
        let processor = Processor::production(roots, &detector)
            .map_err(|_| io::Error::other("invalid camera preprocessor configuration"))?;
        Self::new(database, processor, provider, &model, &detail, None).map(Some)
    }

    /// Open a marked, exclusively loopback runtime with its own fake credential and clock.
    pub(super) async fn fixture(
        database: &ReadinessDatabase,
        roots: RootCertStore,
        source: SocketAddr,
        provider: SocketAddr,
        detector: &str,
    ) -> io::Result<Self> {
        database.verify_fixture().await?;
        let processor = Processor::fixture(source, roots.clone(), detector)
            .map_err(|_| io::Error::other("invalid camera preparation fixture"))?;
        let provider = OpenaiCameraProvider::local(
            provider,
            roots,
            OpenaiCameraProviderConfiguration::with_defaults(
                "fixture-camera-key".to_owned(),
                "fixture-camera-model".to_owned(),
            ),
        )
        .map_err(|_| io::Error::other("invalid camera provider fixture"))?;
        Self::new(
            database,
            processor,
            provider,
            "fixture-camera-model",
            "auto",
            Some(FIXTURE_CLOCK_MS),
        )
    }

    /// Build one reviewed config snapshot and independently bounded inference owner.
    fn new(
        database: &ReadinessDatabase,
        processor: Processor,
        provider: OpenaiCameraProvider,
        model: &str,
        detail: &str,
        fixed_clock: Option<i64>,
    ) -> io::Result<Self> {
        let (geometry, definitions, inference_key) = inventory(ANNOTATIONS, model, detail)?;
        Ok(Self {
            storage: Database::new(database),
            processor,
            provider,
            geometry,
            definitions,
            inference_key,
            slots: Arc::new(Semaphore::new(1)),
            fixed_clock,
        })
    }

    /// Run one loop behind the scheduler's physical fence and the database slot claim.
    pub(super) async fn run<D>(
        self: &Arc<Self>,
        fence: Arc<AtomicBool>,
        departures: D,
    ) -> io::Result<bool>
    where
        D: FnOnce(Handle) -> Option<Vec<OpenaiCameraRoundDeparture>> + Send + 'static,
    {
        let Ok(slot) = Arc::clone(&self.slots).try_acquire_owned() else {
            return Ok(false);
        };
        let owner = Arc::clone(self);
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let mut effects = Effects {
                owner: &owner,
                runtime,
                fence,
                expires_ms: None,
            };
            let mut active = OpenaiCameraLocalRoundState::idle();
            let result = drive_openai_camera_scheduled_round_with_departures(
                &mut active,
                &owner.definitions,
                &owner.inference_key,
                &mut effects,
                |effects| departures(effects.runtime.clone()).ok_or(RuntimeError::Departures),
            )
            .map_err(|diagnostic| {
                io::Error::other(format!(
                    "OpenAI camera round did not settle: {diagnostic:?}"
                ))
            })?;
            Ok(matches!(
                result,
                OpenaiCameraScheduledDriverOutcome::Completed(_)
            ))
        })
        .await
        .map_err(|_| io::Error::other("OpenAI camera round worker failed"))?
    }

    /// Use the same path to verify slot claims, source fetch, evidence storage and repeat suppression.
    pub(super) async fn verify(self: &Arc<Self>) -> io::Result<()> {
        let fence = Arc::new(AtomicBool::new(true));
        let terminal = self
            .definitions
            .iter()
            .find(|definition| definition.camera_id == "9172")
            .map(|definition| definition.terminal_id.clone())
            .ok_or_else(|| io::Error::other("missing reviewed fixture camera"))?;
        let success = self
            .run(Arc::clone(&fence), move |_| {
                Some(vec![OpenaiCameraRoundDeparture {
                    allows_vehicles: true,
                    is_cancelled: false,
                    predicted_departure_at_ms: Some(FIXTURE_CLOCK_MS + 2 * 60_000),
                    terminal_id: terminal.clone(),
                }])
            })
            .await?;
        let state = self
            .storage
            .read()
            .await
            .map_err(|_| io::Error::other("camera state fixture read failed"))?;
        let replay = self
            .run(fence, |_| panic!("duplicate claim projected departures"))
            .await?;
        let evidence = state
            .cameras
            .get("9172")
            .filter(|camera| camera.result.is_some() && !camera.lanes.is_empty());
        if success
            && !replay
            && evidence.is_some()
            && state.last_started_slot_ms == Some(FIXTURE_CLOCK_MS)
        {
            Ok(())
        } else {
            Err(io::Error::other("camera round fixture evidence missing"))
        }
    }

    /// Stop admitting rounds before retiring the pipeline's independent store.
    pub(super) async fn close(&self) {
        self.slots.close();
        self.storage.close().await;
    }
}

struct Effects<'a> {
    owner: &'a Runtime,
    runtime: Handle,
    fence: Arc<AtomicBool>,
    expires_ms: Option<i64>,
}

impl Effects<'_> {
    /// Preserve the fixture's single deterministic wall time, otherwise sample the system clock.
    fn now(&self) -> i64 {
        self.owner.fixed_clock.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|value| i64::try_from(value.as_millis()).ok())
                .unwrap_or(0)
        })
    }

    /// Do not start new sends after the slot deadline or any scheduler fence loss.
    fn current(&self) -> bool {
        self.fence.load(Ordering::Acquire)
            && self.expires_ms.is_none_or(|expires| self.now() < expires)
    }
}

impl OpenaiCameraRoundEffects for Effects<'_> {
    type Error = RuntimeError;
    type Image = OpenaiCameraPromptImage;
    type Result = OpenaiCameraLaneImageResult;

    /// Read the same wall clock for slot, deadline, evidence and completion facts.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        self.now()
    }

    /// Resolve durable ownership of a new five-minute clock slot.
    fn begin_round(&mut self, slot: i64) -> Result<Option<State>, RuntimeError> {
        self.expires_ms = slot.checked_add(MAX_ROUND_CLOCK_MS);
        let state = self
            .runtime
            .block_on(self.owner.storage.claim(slot, || self.current()))
            .map_err(|_| RuntimeError::State)?;
        Ok(state)
    }

    /// Preserve the round's scheduler cancellation signal through its own finalization.
    fn is_aborted(&self) -> bool {
        !self.current()
    }

    /// Publish only derived metadata under the exact persisted slot and live scheduler fence.
    fn save_state(&mut self, state: &State) -> Result<(), RuntimeError> {
        // the source saves timeout evidence after its own deadline but never after owner loss
        self.runtime
            .block_on(
                self.owner
                    .storage
                    .save(state, || self.fence.load(Ordering::Acquire)),
            )
            .map_err(|_| RuntimeError::State)
    }

    /// Submit precisely one selected image batch without retrying an uncertain paid call.
    fn classify(
        &mut self,
        images: &[Self::Image],
    ) -> Result<Vec<OpenaiCameraClassification<Self::Result>>, RuntimeError> {
        if !self.current() {
            return Err(RuntimeError::Cancelled);
        }
        let remaining = self
            .expires_ms
            .ok_or(RuntimeError::Cancelled)?
            .saturating_sub(self.now());
        let result = self
            .runtime
            .block_on(async {
                timeout(
                    Duration::from_millis(remaining.max(0) as u64),
                    self.owner.provider.classify(images),
                )
                .await
            })
            .map_err(|_| RuntimeError::Cancelled)?
            .map_err(|_| RuntimeError::Provider)?;
        // a handed call may settle after cancellation, but its stale result cannot publish
        if !self.current() {
            return Err(RuntimeError::Cancelled);
        }
        Ok(result.classifications)
    }
}

impl OpenaiCameraBatchEffects for Effects<'_> {
    /// Prepare bounded parallel images while preserving selected order for the shared submit.
    fn prepare_concurrently(
        &mut self,
        definitions: &[OpenaiCameraBatchDefinition],
    ) -> Vec<OpenaiCameraOrderedPreparation<Self::Image>> {
        let this = &*self;
        self.runtime.block_on(async {
            stream::iter(definitions.iter().map(|definition| async move {
                let prepared = async {
                    if !this.current() {
                        return Err(RuntimeError::Cancelled);
                    }
                    let geometry = this
                        .owner
                        .geometry
                        .get(&definition.camera_id)
                        .ok_or(RuntimeError::Preparation)?;
                    let remaining = this
                        .expires_ms
                        .ok_or(RuntimeError::Cancelled)?
                        .saturating_sub(this.now());
                    let frame = timeout(
                        Duration::from_millis(remaining.max(0) as u64),
                        this.owner.processor.prepare(geometry),
                    )
                    .await
                    .map_err(|_| RuntimeError::Cancelled)?
                    .map_err(|_| RuntimeError::Preparation)?;
                    frame
                        .into_inference(geometry)
                        .map_err(|_| RuntimeError::Preparation)
                }
                .await;
                let checked_at_ms = this.now();
                let completion = match prepared {
                    Ok(frame) if this.current() => OpenaiCameraPreparationCompletion::Prepared {
                        frame,
                        checked_at_ms,
                    },
                    _ => OpenaiCameraPreparationCompletion::Failed {
                        checked_at_ms,
                        expired: !this.current(),
                    },
                };
                OpenaiCameraOrderedPreparation {
                    camera_id: definition.camera_id.clone(),
                    completion,
                }
            }))
            .buffered(MAX_PARALLEL_PREPARATIONS)
            .collect()
            .await
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SignatureDefinition<'a> {
    camera_id: &'a str,
    terminal_id: &'a str,
    order: i64,
    marker_id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SignatureLane<'a> {
    lane_id: &'a str,
    section_ids: &'a [String],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Signature<'a> {
    model: &'a str,
    detail: &'a str,
    prompt: &'a str,
    prompt_version: &'a str,
}

#[derive(Deserialize)]
struct SavedSignatureConfig {
    cameras: HashMap<String, Canonical>,
}

/// Build only reviewed enabled saved geometry, preserving map order and physical lanes.
pub(super) fn inventory(
    annotations_json: &str,
    model: &str,
    detail: &str,
) -> io::Result<(
    HashMap<String, Geometry>,
    Vec<OpenaiCameraRunDefinition>,
    String,
)> {
    let annotations: Value = serde_json::from_str(annotations_json).map_err(|_| bad_inventory())?;
    let metadata: Value = serde_json::from_str(CAMERA_METADATA).map_err(|_| bad_inventory())?;
    let camera_ids = annotations["cameraIds"]
        .as_array()
        .ok_or_else(bad_inventory)?;
    let mut geometry = HashMap::new();
    let mut definitions = Vec::new();
    // skip every unreviewed or disabled camera before any image read can be prepared
    for id in camera_ids {
        let id = id.as_str().ok_or_else(bad_inventory)?;
        let saved = &annotations["cameras"][id];
        if saved["reviewed"].as_bool() != Some(true)
            || saved["detectionEnabled"].as_bool() == Some(false)
            || saved["allowedAreas"].as_array().is_none_or(Vec::is_empty)
        {
            continue;
        }
        let config = Geometry::new(id, saved).map_err(|_| bad_inventory())?;
        let terminal_id = saved["terminalId"]
            .as_str()
            .ok_or_else(bad_inventory)?
            .to_owned();
        let order = metadata[id]["orderFromTerminal"]
            .as_i64()
            .unwrap_or(9_007_199_254_740_991);
        let marker_id = match id {
            "9394" | "9728" => "mukilteo-5th-street".to_owned(),
            _ => id.to_owned(),
        };
        let physical_lanes = grouped_lanes(id, &config.lane_ids);
        if geometry.insert(id.to_owned(), config).is_some() {
            return Err(bad_inventory());
        }
        definitions.push(OpenaiCameraRunDefinition {
            camera_id: id.to_owned(),
            marker_id,
            order,
            physical_lanes,
            reviewed: true,
            terminal_id,
        });
    }
    definitions.sort_by(|left, right| {
        left.terminal_id
            .cmp(&right.terminal_id)
            .then(left.order.cmp(&right.order))
    });
    let prompt_version = prompt_version().ok_or_else(bad_inventory)?;
    let head = Signature {
        model,
        detail,
        prompt: prompt().map_err(|_| bad_inventory())?,
        prompt_version,
    };
    let raw: SavedSignatureConfig =
        serde_json::from_str(annotations_json).map_err(|_| bad_inventory())?;
    let mut signature = json_object_head(&head)?;
    signature.push_str(",\"definitions\":[");
    // append the camera config in the source object's original property order
    for (index, value) in definitions.iter().enumerate() {
        if index > 0 {
            signature.push(',');
        }
        let identity = SignatureDefinition {
            camera_id: &value.camera_id,
            terminal_id: &value.terminal_id,
            order: value.order,
            marker_id: &value.marker_id,
        };
        let geometry = &raw
            .cameras
            .get(&value.camera_id)
            .ok_or_else(bad_inventory)?
            .0;
        signature.push_str(&json_object_head(&identity)?);
        signature.push_str(",\"config\":");
        signature.push_str(geometry);
        signature.push_str(",\"physicalLanes\":");
        let lanes: Vec<_> = value
            .physical_lanes
            .iter()
            .map(|lane| SignatureLane {
                lane_id: &lane.lane_id,
                section_ids: &lane.section_ids,
            })
            .collect();
        signature.push_str(&serde_json::to_string(&lanes).map_err(|_| bad_inventory())?);
        signature.push('}');
    }
    signature.push_str("]}");
    Ok((
        geometry,
        definitions,
        lower_hash(&Sha256::digest(signature)),
    ))
}

/// Read the exact version paired with the bundled prompt text.
fn prompt_version() -> Option<&'static str> {
    include_str!("../../../server/lib/openaiCameraPrompt.ts")
        .split_once("export const OPENAI_CAMERA_PROMPT_VERSION = \"")
        .and_then(|(_, value)| value.split_once('"'))
        .map(|(version, _)| version)
}

/// Return only credential-free settings and static reviewed geometry identities.
pub(super) fn status_inputs() -> AdminOpenaiCameraStatusInputs {
    let values = [
        "OPENAI_CAMERA_ENABLED",
        "OPENAI_CAMERA_API_KEY",
        "OPENAI_CAMERA_MODEL",
        "OPENAI_CAMERA_PREPROCESSOR_ENDPOINT",
        "OPENAI_CAMERA_IMAGE_DETAIL",
    ]
    .map(|name| env::var(name).ok());
    let [enabled, key, model, detector, detail] = values.each_ref().map(|value| value.as_deref());
    let configuration = openai_camera_configuration(enabled, key, model, detector, detail);
    let cameras = inventory(ANNOTATIONS, "", "")
        .map(|(_, definitions, _)| {
            definitions
                .into_iter()
                .map(|camera| AdminOpenaiCameraDefinition {
                    camera_id: camera.camera_id,
                    terminal_id: camera.terminal_id,
                    order: camera.order as f64,
                    marker_id: camera.marker_id,
                    physical_lanes: camera
                        .physical_lanes
                        .into_iter()
                        .map(|lane| OpenaiPhysicalLane {
                            lane_id: lane.lane_id,
                            section_ids: lane.section_ids,
                        })
                        .collect(),
                })
                .collect()
        })
        .unwrap_or_default();
    AdminOpenaiCameraStatusInputs {
        configuration,
        prompt: prompt().unwrap_or_default().to_owned(),
        prompt_version: prompt_version().unwrap_or_default().to_owned(),
        cameras,
    }
}

/// Leave a nonempty serialized struct open for the final source-ordered fields.
fn json_object_head(value: &impl Serialize) -> io::Result<String> {
    let mut encoded = serde_json::to_string(value).map_err(|_| bad_inventory())?;
    // only internally typed object heads can reach this writer
    if encoded.pop() != Some('}') {
        return Err(bad_inventory());
    }
    Ok(encoded)
}

/// Preserve explicit front/back groups plus future separately reviewed lanes.
fn grouped_lanes(id: &str, ids: &[String]) -> Vec<OpenaiCameraPhysicalLane> {
    let mut lanes = Vec::new();
    if id == "9166" {
        lanes.extend(CLINTON.iter().enumerate().map(|(index, section_ids)| {
            OpenaiCameraPhysicalLane {
                lane_id: format!("clinton_holding_lane_{}", index + 1),
                section_ids: section_ids.iter().map(|id| (*id).to_owned()).collect(),
            }
        }));
    }
    lanes.extend(
        ids.iter()
            .filter(|section| {
                id != "9166" || !CLINTON.iter().flatten().any(|id| *id == section.as_str())
            })
            .map(|id| OpenaiCameraPhysicalLane {
                lane_id: id.clone(),
                section_ids: vec![id.clone()],
            }),
    );
    lanes
}

/// Read only normalized nonblank dedicated configuration.
pub(super) fn nonempty_env(name: &str) -> Option<String> {
    let value = env::var(name).ok()?;
    let normalized = value.trim();
    (!normalized.is_empty()).then(|| normalized.to_owned())
}

/// Project invalid config without exposing its annotation or secret material.
fn bad_inventory() -> io::Error {
    io::Error::other("invalid reviewed camera inventory")
}
