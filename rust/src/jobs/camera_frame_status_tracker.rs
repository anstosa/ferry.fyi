//! process-local camera frame HEAD tracker with exact asynchronous publications

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::contract::{CameraFrameStatus, CameraFrameStatusResponse};

pub const CAMERA_FRAME_MIN_CHECK_INTERVAL_MS: i64 = 9_500;
pub const CAMERA_FRAME_STALE_THRESHOLD_MS: i64 = 5 * 60 * 1_000;
pub const CAMERA_FRAME_HEAD_TIMEOUT_MS: i64 = 5_000;

/// Carry only configured camera identity and current model image URL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraFrameSource {
    pub id: String,
    pub image_url: String,
}

/// Keep Date.parse breadth outside this tracker through a read-only observation port.
pub trait CameraFrameDateParseBoundary {
    /// Return JavaScript-compatible Date.parse milliseconds or none for malformed input.
    fn observed_milliseconds(&self, value: &str) -> Option<i64>;
}

/// Pin the only transport method allowed by one tracker command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraFrameRequestMethod {
    Head,
}

/// Fence one process-local camera promise to one tracker state instance.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct CameraFrameGeneration {
    sequence: u64,
    state_id: u64,
}

static NEXT_CAMERA_FRAME_STATE_ID: AtomicU64 = AtomicU64::new(1);

struct CameraFrameEntry {
    in_progress: Option<CameraFrameGeneration>,
    last_checked_at_ms: i64,
    status: Option<Arc<CameraFrameStatus>>,
}

/// Own process-local cached statuses and exact in-flight coalescing.
pub struct CameraFrameStatusTracker {
    entries: HashMap<String, CameraFrameEntry>,
    next_generation: u64,
    state_id: u64,
}

impl CameraFrameStatusTracker {
    /// Construct an empty tracker with one process-unique state identity.
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            next_generation: 1,
            state_id: next_camera_frame_state_id(),
        }
    }

    /// Borrow the latest cached status without granting publication authority.
    pub fn status(&self, camera_id: &str) -> Option<&CameraFrameStatus> {
        self.entries
            .get(camera_id)
            .and_then(|entry| entry.status.as_deref())
    }

    /// Observe one exact typed HEAD command and publish its immutable result snapshot.
    pub fn observe_head<P: CameraFrameDateParseBoundary>(
        &mut self,
        command: CameraFrameHeadCommand,
        outcome: CameraFrameHeadOutcome,
        parser: &P,
    ) -> CameraFrameHeadObservation {
        let owns = self.entries.get(&command.camera.id).is_some_and(|entry| {
            command.generation.state_id == self.state_id
                && entry.in_progress == Some(command.generation)
        });
        // replayed, replaced or foreign commands preserve their complete outcome custody
        if !owns {
            return CameraFrameHeadObservation::Rejected { command, outcome };
        }
        let status = match outcome {
            CameraFrameHeadOutcome::Response { status, headers }
                if (200..300).contains(&status) =>
            {
                status_from_success(&command, headers, parser)
            }
            CameraFrameHeadOutcome::Response { status, .. } => {
                status_from_failure(&command, format!("HEAD {status}"))
            }
            CameraFrameHeadOutcome::Failure { error } => status_from_failure(&command, error),
        };
        let snapshot = Arc::new(status);
        let entry = self
            .entries
            .get_mut(&command.camera.id)
            .expect("validated camera frame entry must remain present");
        entry.in_progress = None;
        entry.status = Some(snapshot.clone());
        CameraFrameHeadObservation::Published(CameraFramePublication {
            camera_id: command.camera.id,
            generation: command.generation,
            snapshot,
        })
    }

    /// Allocate one exact generation for a new stale or missing camera status.
    fn reserve(
        &mut self,
        camera: CameraFrameSource,
        now_ms: i64,
    ) -> (CameraFrameJoin, CameraFrameHeadCommand) {
        let generation = CameraFrameGeneration {
            sequence: self.next_generation,
            state_id: self.state_id,
        };
        self.next_generation = self
            .next_generation
            .checked_add(1)
            .expect("camera frame generation space exhausted");
        let previous = self
            .entries
            .get(&camera.id)
            .and_then(|entry| entry.status.clone());
        self.entries
            .entry(camera.id.clone())
            .and_modify(|entry| {
                entry.in_progress = Some(generation);
                entry.last_checked_at_ms = now_ms;
            })
            .or_insert(CameraFrameEntry {
                in_progress: Some(generation),
                last_checked_at_ms: now_ms,
                status: None,
            });
        let join = CameraFrameJoin {
            camera_id: camera.id.clone(),
            generation,
        };
        let command = CameraFrameHeadCommand {
            camera,
            checked_at: now_ms.div_euclid(1_000),
            generation,
            previous,
        };
        (join, command)
    }
}

impl Default for CameraFrameStatusTracker {
    /// Preserve explicit empty-tracker construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Allocate a state identity without wrapping after caught exhaustion.
fn next_camera_frame_state_id() -> u64 {
    NEXT_CAMERA_FRAME_STATE_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("camera frame state id space exhausted")
}

/// Carry one non-replayable HEAD obligation without executing transport or timers.
pub struct CameraFrameHeadCommand {
    camera: CameraFrameSource,
    checked_at: i64,
    generation: CameraFrameGeneration,
    previous: Option<Arc<CameraFrameStatus>>,
}

impl CameraFrameHeadCommand {
    /// Return the exact configured request URL.
    pub fn url(&self) -> &str {
        &self.camera.image_url
    }

    /// Return the only supported request method.
    pub const fn method(&self) -> CameraFrameRequestMethod {
        CameraFrameRequestMethod::Head
    }

    /// Return the required transport timeout budget.
    pub const fn timeout_ms(&self) -> i64 {
        CAMERA_FRAME_HEAD_TIMEOUT_MS
    }

    /// Return the camera whose exact promise owns this command.
    pub fn camera_id(&self) -> &str {
        &self.camera.id
    }
}

/// Supply only already-observed response headers or a precise transport error.
pub enum CameraFrameHeadOutcome {
    Response {
        status: u16,
        headers: CameraFrameHeadHeaders,
    },
    Failure {
        error: String,
    },
}

/// Preserve header presence and empty-string truthiness exactly.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CameraFrameHeadHeaders {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub content_length: Option<String>,
}

/// Return exact immutable publication or untouched rejected command custody.
pub enum CameraFrameHeadObservation {
    Published(CameraFramePublication),
    Rejected {
        command: CameraFrameHeadCommand,
        outcome: CameraFrameHeadOutcome,
    },
}

/// Retain exact identity and original immutable status across replacement generations.
#[derive(Clone)]
pub struct CameraFramePublication {
    camera_id: String,
    generation: CameraFrameGeneration,
    snapshot: Arc<CameraFrameStatus>,
}

/// Await one exact camera promise without transport or cache mutation authority.
#[derive(Clone, Debug, Eq, PartialEq)]
struct CameraFrameJoin {
    camera_id: String,
    generation: CameraFrameGeneration,
}

impl CameraFrameJoin {
    /// Borrow-match one publication and cheaply clone only its shared snapshot.
    fn observe(&self, publication: &CameraFramePublication) -> Option<Arc<CameraFrameStatus>> {
        (publication.camera_id == self.camera_id && publication.generation == self.generation)
            .then(|| publication.snapshot.clone())
    }
}

/// Preserve one input occurrence until cached status or exact promise publication is ready.
enum CameraFrameReadSlot {
    Ready(Arc<CameraFrameStatus>),
    Waiting(CameraFrameJoin),
}

/// Return every concurrently admitted HEAD command with the pending Promise-all read.
pub struct PendingCameraFrameStatusRead {
    slots: Option<Vec<CameraFrameReadSlot>>,
}

/// Distinguish all-cached synchronous completion from exact asynchronous work.
pub enum CameraFrameStatusReadStart {
    Ready(CameraFrameStatusReadResult),
    Pending {
        commands: Vec<CameraFrameHeadCommand>,
        read: PendingCameraFrameStatusRead,
    },
}

/// Report exact publication progress without consuming foreign snapshots.
pub enum CameraFrameReadObservation {
    Pending,
    Completed(CameraFrameStatusReadResult),
    Rejected,
    NotPending,
}

/// Pair the canonical DTO with source Object.fromEntries key order custody.
#[derive(Debug, PartialEq)]
pub struct CameraFrameStatusReadResult {
    response: CameraFrameStatusResponse,
    ordered_camera_ids: Vec<String>,
}

impl CameraFrameStatusReadResult {
    /// Borrow the canonical generated response.
    pub fn response(&self) -> &CameraFrameStatusResponse {
        &self.response
    }

    /// Borrow unique keys in their source Object.fromEntries insertion order.
    pub fn ordered_camera_ids(&self) -> &[String] {
        &self.ordered_camera_ids
    }

    /// Consume the order companion and return the canonical generated response.
    pub fn into_response(self) -> CameraFrameStatusResponse {
        self.response
    }
}

/// Concurrently admit every input occurrence while coalescing duplicate camera promises.
pub fn begin_camera_frame_status_read(
    tracker: &mut CameraFrameStatusTracker,
    cameras: Vec<CameraFrameSource>,
    mut now_ms: impl FnMut() -> i64,
) -> CameraFrameStatusReadStart {
    let mut commands = Vec::new();
    let mut slots = Vec::with_capacity(cameras.len());
    // Promise.all calls every getStatus immediately in input-map order
    for camera in cameras {
        let observed_now_ms = now_ms();
        let existing = tracker.entries.get(&camera.id);
        // duplicate and overlapping calls join before cache age evaluation
        if let Some(generation) = existing.and_then(|entry| entry.in_progress) {
            slots.push(CameraFrameReadSlot::Waiting(CameraFrameJoin {
                camera_id: camera.id,
                generation,
            }));
            continue;
        }
        let recent = existing.is_some_and(|entry| {
            entry.status.is_some()
                && i128::from(observed_now_ms) - i128::from(entry.last_checked_at_ms)
                    < i128::from(CAMERA_FRAME_MIN_CHECK_INTERVAL_MS)
        });
        // strict start-anchored freshness reuses the exact immutable status
        if recent {
            slots.push(CameraFrameReadSlot::Ready(
                existing
                    .and_then(|entry| entry.status.clone())
                    .expect("recent frame entry must retain status"),
            ));
            continue;
        }
        let (join, command) = tracker.reserve(camera, observed_now_ms);
        slots.push(CameraFrameReadSlot::Waiting(join));
        commands.push(command);
    }
    // an empty or entirely fresh input resolves without a fake command
    if commands.is_empty()
        && slots
            .iter()
            .all(|slot| matches!(slot, CameraFrameReadSlot::Ready(_)))
    {
        return CameraFrameStatusReadStart::Ready(result_from_slots(slots));
    }
    CameraFrameStatusReadStart::Pending {
        commands,
        read: PendingCameraFrameStatusRead { slots: Some(slots) },
    }
}

impl PendingCameraFrameStatusRead {
    /// Observe one borrowed publication for every duplicate exact waiter.
    pub fn observe_publication(
        &mut self,
        publication: &CameraFramePublication,
    ) -> CameraFrameReadObservation {
        let Some(slots) = self.slots.as_mut() else {
            return CameraFrameReadObservation::NotPending;
        };
        let mut matched = false;
        // duplicates share one promise, so the same publication settles every exact slot
        for slot in slots.iter_mut() {
            let CameraFrameReadSlot::Waiting(join) = slot else {
                continue;
            };
            let Some(snapshot) = join.observe(publication) else {
                continue;
            };
            *slot = CameraFrameReadSlot::Ready(snapshot);
            matched = true;
        }
        // foreign publications preserve both snapshot and pending exact waiters
        if !matched {
            return CameraFrameReadObservation::Rejected;
        }
        self.complete_if_ready()
    }

    /// Complete only after every Promise-all input occurrence has settled.
    fn complete_if_ready(&mut self) -> CameraFrameReadObservation {
        let Some(slots) = self.slots.as_ref() else {
            return CameraFrameReadObservation::NotPending;
        };
        // sibling cameras retain the response until their exact publications arrive
        if slots
            .iter()
            .any(|slot| matches!(slot, CameraFrameReadSlot::Waiting(_)))
        {
            return CameraFrameReadObservation::Pending;
        }
        let slots = self
            .slots
            .take()
            .expect("ready frame slots retain response custody");
        CameraFrameReadObservation::Completed(result_from_slots(slots))
    }
}

/// Build one success status from exact header order and JavaScript truthiness rules.
fn status_from_success<P: CameraFrameDateParseBoundary>(
    command: &CameraFrameHeadCommand,
    headers: CameraFrameHeadHeaders,
    parser: &P,
) -> CameraFrameStatus {
    let frame_token = frame_token(&headers);
    let last_modified_at = headers
        .last_modified
        .as_deref()
        .and_then(|value| parser.observed_milliseconds(value))
        .map(|milliseconds| milliseconds.div_euclid(1_000));
    let frame_updated_at = frame_updated_at(
        command.checked_at,
        frame_token.as_deref(),
        last_modified_at,
        command.previous.as_deref(),
    );
    CameraFrameStatus {
        camera_id: command.camera.id.clone(),
        checked_at: command.checked_at as f64,
        error: None,
        frame_token,
        frame_updated_at,
        image_url: command.camera.image_url.clone(),
        is_stale: is_frame_stale(command.checked_at, frame_updated_at),
    }
}

/// Reuse exact prior fields on failure or create a fresh unknown status.
fn status_from_failure(command: &CameraFrameHeadCommand, error: String) -> CameraFrameStatus {
    match command.previous.as_deref() {
        Some(previous) => CameraFrameStatus {
            camera_id: previous.camera_id.clone(),
            checked_at: command.checked_at as f64,
            error: Some(error),
            frame_token: previous.frame_token.clone(),
            frame_updated_at: previous.frame_updated_at,
            image_url: previous.image_url.clone(),
            is_stale: is_frame_stale(command.checked_at, previous.frame_updated_at),
        },
        None => CameraFrameStatus {
            camera_id: command.camera.id.clone(),
            checked_at: command.checked_at as f64,
            error: Some(error),
            frame_token: None,
            frame_updated_at: None,
            image_url: command.camera.image_url.clone(),
            is_stale: false,
        },
    }
}

/// Join truthy validators in exact etag, last-modified, content-length order.
fn frame_token(headers: &CameraFrameHeadHeaders) -> Option<String> {
    let parts = [
        headers.etag.as_deref(),
        headers.last_modified.as_deref(),
        headers.content_length.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|value| !value.is_empty())
    .collect::<Vec<_>>();
    // no truthy validator means the frame cannot be tracked
    (!parts.is_empty()).then(|| parts.join("|"))
}

/// Preserve authoritative nonzero dates, unchanged tokens and checked-at fallback order.
fn frame_updated_at(
    checked_at: i64,
    frame_token: Option<&str>,
    last_modified_at: Option<i64>,
    previous: Option<&CameraFrameStatus>,
) -> Option<f64> {
    // JavaScript treats epoch zero as false while negative parsed dates remain truthy
    if let Some(last_modified_at) = last_modified_at.filter(|value| *value != 0) {
        return Some(last_modified_at as f64);
    }
    let frame_token = frame_token?;
    // an unchanged token preserves the prior optional update time exactly
    if previous.and_then(|status| status.frame_token.as_deref()) == Some(frame_token) {
        return previous.and_then(|status| status.frame_updated_at);
    }
    Some(checked_at as f64)
}

/// Mark known nonzero frame times stale only beyond the strict five-minute threshold.
fn is_frame_stale(checked_at: i64, frame_updated_at: Option<f64>) -> bool {
    let Some(frame_updated_at) = frame_updated_at.filter(|value| *value != 0.0) else {
        return false;
    };
    checked_at as f64 * 1_000.0 - frame_updated_at * 1_000.0
        > CAMERA_FRAME_STALE_THRESHOLD_MS as f64
}

/// Convert slots while retaining Object.fromEntries insertion and overwrite behavior.
fn result_from_slots(slots: Vec<CameraFrameReadSlot>) -> CameraFrameStatusReadResult {
    let mut response = BTreeMap::new();
    let mut ordered_camera_ids = Vec::new();
    // duplicate camera ids overwrite with the same exact coalesced publication
    for slot in slots {
        let CameraFrameReadSlot::Ready(status) = slot else {
            unreachable!("frame response requires every exact publication");
        };
        // Object.fromEntries keeps a duplicate key in its first insertion position
        if !response.contains_key(&status.camera_id) {
            ordered_camera_ids.push(status.camera_id.clone());
        }
        response.insert(status.camera_id.clone(), Arc::unwrap_or_clone(status));
    }
    CameraFrameStatusReadResult {
        response,
        ordered_camera_ids,
    }
}

#[cfg(test)]
#[path = "camera_frame_status_tracker_tests.rs"]
mod tests;
