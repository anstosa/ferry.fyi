//! Scheduled camera line-detection cache refresh orchestration.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const CAMERA_LINE_DETECTION_SCHEDULE_SECOND: u8 = 30;
pub const CAMERA_LINE_DETECTION_STARTUP_DELAY_MS: i64 = 60_000;
pub const CAMERA_LINE_DETECTION_MIN_CHECK_INTERVAL_MS: i64 = 60_000;
pub const CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS: i64 = 5_000;
pub const CAMERA_LINE_DETECTION_LEASE_MS: i64 = 15 * 60 * 1_000;
pub const CAMERA_LINE_DETECTION_LEASE_RENEWAL_MS: i64 = CAMERA_LINE_DETECTION_LEASE_MS / 2;

/// Fence one process-local camera refresh promise.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct CameraLineDetectionToken {
    sequence: u64,
    state_id: u64,
}

static NEXT_CAMERA_LINE_DETECTION_STATE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
struct CameraLineDetectionCacheEntry<S> {
    in_progress: Option<CameraLineDetectionToken>,
    last_checked_at_ms: i64,
    prior_checked_at_ms: Option<i64>,
    status: Option<Arc<S>>,
}

/// Keep cached statuses and in-flight coalescing process-local like the source service.
pub struct CameraLineDetectionCacheState<S> {
    entries: HashMap<String, CameraLineDetectionCacheEntry<S>>,
    next_token: u64,
    state_id: u64,
}

impl<S> CameraLineDetectionCacheState<S> {
    /// Construct an empty cache with the first process-local token.
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            next_token: 1,
            state_id: next_camera_line_detection_state_id(),
        }
    }

    /// Borrow one cached status for public-cache integration or tests.
    pub fn status(&self, camera_id: &str) -> Option<&S> {
        self.entries
            .get(camera_id)
            .and_then(|entry| entry.status.as_deref())
    }

    /// clone one immutable cached snapshot without exposing mutable entry state
    pub fn status_snapshot(&self, camera_id: &str) -> Option<Arc<S>> {
        self.entries
            .get(camera_id)
            .and_then(|entry| entry.status.clone())
    }

    /// Expose the active token used to coalesce a concurrent public request.
    pub fn in_progress(&self, camera_id: &str) -> Option<CameraLineDetectionToken> {
        self.entries
            .get(camera_id)
            .and_then(|entry| entry.in_progress)
    }

    /// prove exact state-bound reservation ownership before consuming a status
    pub fn owns_in_progress(&self, camera_id: &str, token: CameraLineDetectionToken) -> bool {
        token.state_id == self.state_id && self.in_progress(camera_id) == Some(token)
    }

    /// distinguish this cache instance from a foreign state without exposing its identity
    pub fn is_reservation_scope(&self, token: CameraLineDetectionToken) -> bool {
        token.state_id == self.state_id
    }

    /// return an opaque exact join for an existing per-camera promise
    pub fn join_in_progress(&self, camera_id: &str) -> Option<CameraLineDetectionJoin> {
        self.in_progress(camera_id)
            .map(|token| CameraLineDetectionJoin {
                camera_id: camera_id.to_owned(),
                token,
            })
    }

    /// return one typed waiter for the exact status owned by an existing promise
    pub fn join_snapshot(&self, camera_id: &str) -> Option<CameraLineDetectionSnapshotJoin<S>> {
        self.join_in_progress(camera_id)
            .map(|join| CameraLineDetectionSnapshotJoin {
                join,
                marker: core::marker::PhantomData,
            })
    }

    /// report source-strict one-minute reuse without exposing cached contents
    pub fn is_recent(&self, camera_id: &str, now_ms: i64) -> bool {
        self.entries.get(camera_id).is_some_and(|entry| {
            entry.status.is_some()
                && now_ms - entry.last_checked_at_ms < CAMERA_LINE_DETECTION_MIN_CHECK_INTERVAL_MS
        })
    }

    /// Begin external camera work or return its existing in-flight token.
    pub fn begin_in_progress(&mut self, camera_id: &str, now_ms: i64) -> CameraLineDetectionToken {
        // callers join the exact existing promise instead of replacing it
        if let Some(token) = self.in_progress(camera_id) {
            return token;
        }
        let token = self.next_token();
        // preserve any prior cached status while the new promise is active
        if let Some(entry) = self.entries.get_mut(camera_id) {
            entry.prior_checked_at_ms = Some(entry.last_checked_at_ms);
            entry.in_progress = Some(token);
            entry.last_checked_at_ms = now_ms;
        } else {
            self.entries.insert(
                camera_id.to_owned(),
                CameraLineDetectionCacheEntry {
                    in_progress: Some(token),
                    last_checked_at_ms: now_ms,
                    prior_checked_at_ms: None,
                    status: None,
                },
            );
        }
        token
    }

    /// Finish only the exact in-flight camera promise and replace its cached status.
    pub fn finish_in_progress(
        &mut self,
        camera_id: &str,
        token: CameraLineDetectionToken,
        checked_at_ms: i64,
        status: S,
    ) -> bool {
        self.complete_in_progress(camera_id, token, checked_at_ms, status)
            .is_some()
    }

    /// publish one exact sanitized status and mint opaque join proof
    pub fn complete_in_progress(
        &mut self,
        camera_id: &str,
        token: CameraLineDetectionToken,
        checked_at_ms: i64,
        status: S,
    ) -> Option<CameraLineDetectionCompletionReceipt> {
        self.complete_arc_in_progress(camera_id, token, checked_at_ms, Arc::new(status))
    }

    /// apply one exact shared snapshot to the cache and return identity proof
    fn complete_arc_in_progress(
        &mut self,
        camera_id: &str,
        token: CameraLineDetectionToken,
        checked_at_ms: i64,
        status: Arc<S>,
    ) -> Option<CameraLineDetectionCompletionReceipt> {
        let entry = self.entries.get_mut(camera_id)?;
        // stale completions cannot overwrite a replacement camera promise
        if token.state_id != self.state_id || entry.in_progress != Some(token) {
            return None;
        }
        entry.in_progress = None;
        entry.last_checked_at_ms = checked_at_ms;
        entry.prior_checked_at_ms = None;
        entry.status = Some(status);
        Some(CameraLineDetectionCompletionReceipt {
            camera_id: camera_id.to_owned(),
            outcome: CameraLineDetectionJoinOutcome::Completed,
            token,
        })
    }

    /// publish and capture one typed immutable snapshot under the same exclusive mutation
    pub fn complete_with_publication(
        &mut self,
        camera_id: &str,
        token: CameraLineDetectionToken,
        checked_at_ms: i64,
        status: S,
    ) -> Option<CameraLineDetectionPublication<S>> {
        let snapshot = Arc::new(status);
        self.complete_arc_in_progress(camera_id, token, checked_at_ms, snapshot.clone())
            .map(|receipt| CameraLineDetectionPublication { receipt, snapshot })
    }

    /// retire one exact reservation without cache publication or cancellation claims
    pub fn abandon_in_progress(
        &mut self,
        camera_id: &str,
        token: CameraLineDetectionToken,
    ) -> Option<CameraLineDetectionCompletionReceipt> {
        let remove_empty_entry = {
            let entry = self.entries.get_mut(camera_id)?;
            // foreign state or replacement reservations remain untouched
            if token.state_id != self.state_id || entry.in_progress != Some(token) {
                return None;
            }
            entry.in_progress = None;
            // abandoned attempts cannot make an older published status newly fresh
            if let Some(prior_checked_at_ms) = entry.prior_checked_at_ms.take() {
                entry.last_checked_at_ms = prior_checked_at_ms;
            }
            entry.status.is_none()
        };
        // first-use abandoned reservations leave no synthetic cache entry behind
        if remove_empty_entry {
            self.entries.remove(camera_id);
        }
        Some(CameraLineDetectionCompletionReceipt {
            camera_id: camera_id.to_owned(),
            outcome: CameraLineDetectionJoinOutcome::Abandoned,
            token,
        })
    }

    /// Allocate one bounded process-local token.
    fn next_token(&mut self) -> CameraLineDetectionToken {
        let token = CameraLineDetectionToken {
            sequence: self.next_token,
            state_id: self.state_id,
        };
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("camera line-detection token space exhausted");
        token
    }
}

/// allocate one process-unique state identity without mutation on exhaustion
fn next_camera_line_detection_state_id() -> u64 {
    NEXT_CAMERA_LINE_DETECTION_STATE_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("camera line-detection state id space exhausted")
}

/// await only one exact state-bound per-camera promise
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraLineDetectionJoin {
    camera_id: String,
    token: CameraLineDetectionToken,
}

impl CameraLineDetectionJoin {
    /// settle only from core-minted proof for this camera and generation
    pub fn observe(
        self,
        receipt: CameraLineDetectionCompletionReceipt,
    ) -> Result<CameraLineDetectionJoinOutcome, Self> {
        // unrelated camera, state or generation proof cannot settle this join
        if receipt.camera_id != self.camera_id || receipt.token != self.token {
            return Err(self);
        }
        Ok(receipt.outcome)
    }
}

/// distinguish ordinary cache publication from explicit local reservation retirement
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraLineDetectionJoinOutcome {
    Completed,
    Abandoned,
}

/// carry exact core-minted completion identity without exposing token fields
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraLineDetectionCompletionReceipt {
    camera_id: String,
    outcome: CameraLineDetectionJoinOutcome,
    token: CameraLineDetectionToken,
}

/// retain the exact status published by one core completion mutation
#[derive(Clone)]
pub struct CameraLineDetectionPublication<S> {
    receipt: CameraLineDetectionCompletionReceipt,
    snapshot: Arc<S>,
}

impl<S> CameraLineDetectionPublication<S> {
    /// clone identity proof for non-payload actor joins
    pub fn receipt(&self) -> CameraLineDetectionCompletionReceipt {
        self.receipt.clone()
    }
}

/// await one typed exact-generation publication without cache mutation authority
#[derive(Clone, Debug)]
pub struct CameraLineDetectionSnapshotJoin<S> {
    join: CameraLineDetectionJoin,
    marker: core::marker::PhantomData<fn() -> S>,
}

impl<S> CameraLineDetectionSnapshotJoin<S> {
    /// settle only from the publication captured by this exact promise generation
    pub fn observe(&self, publication: &CameraLineDetectionPublication<S>) -> Option<Arc<S>> {
        match self.join.clone().observe(publication.receipt.clone()) {
            Ok(CameraLineDetectionJoinOutcome::Completed) => Some(publication.snapshot.clone()),
            Ok(CameraLineDetectionJoinOutcome::Abandoned) | Err(_) => None,
        }
    }

    /// settle explicit exact-generation abandonment without inventing a status
    pub fn observe_abandoned(&self, receipt: &CameraLineDetectionCompletionReceipt) -> bool {
        matches!(
            self.join.clone().observe(receipt.clone()),
            Ok(CameraLineDetectionJoinOutcome::Abandoned)
        )
    }
}

impl<S> Default for CameraLineDetectionCacheState<S> {
    /// Preserve the same empty state as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Name the request stage whose error becomes an empty cached status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraLineDetectionFailurePhase {
    Image,
    Detector,
}

/// Keep camera selection, clock, provider, detector, and cache shaping injectable.
pub trait CameraLineDetectionRefreshEffects {
    type Error;
    type Image;
    type Status: Clone;

    /// Snapshot active reviewed camera IDs in configured order.
    fn camera_ids(&mut self) -> Vec<String>;

    /// Read the wall clock separately for each serial camera.
    fn now_ms(&mut self) -> i64;

    /// Check whether one camera still has a usable reviewed configuration.
    fn is_configured(&mut self, camera_id: &str) -> bool;

    /// Await an existing per-camera promise without starting provider work.
    fn join_in_progress(
        &mut self,
        camera_id: &str,
        token: CameraLineDetectionToken,
    ) -> Self::Status;

    /// Fetch one camera image with the source timeout.
    fn fetch_image(&mut self, camera_id: &str, timeout_ms: i64)
    -> Result<Self::Image, Self::Error>;

    /// Run one detector request after its image fetch settles.
    fn detect_vehicles(
        &mut self,
        camera_id: &str,
        image: Self::Image,
        checked_at: i64,
        timeout_ms: i64,
    ) -> Result<Self::Status, Self::Error>;

    /// Build the non-cached status returned for an unknown camera.
    fn unconfigured_status(&mut self, camera_id: &str, checked_at: i64) -> Self::Status;

    /// Convert a request failure into the cached empty-area status.
    fn fallback_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
        phase: CameraLineDetectionFailurePhase,
        error: &Self::Error,
    ) -> Self::Status;

    /// Remove optional QA detections before a status enters the public cache.
    fn strip_detection_details(&mut self, status: &Self::Status) -> Self::Status;
}

/// Report sanitized orchestration counts while the source operation still returns void.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CameraLineDetectionRefreshReport {
    pub cameras: usize,
    pub failed: usize,
    pub joined: usize,
    pub refreshed: usize,
    pub reused: usize,
    pub unconfigured: usize,
}

/// Refresh configured camera detections serially with per-camera cache admission.
pub fn refresh_camera_line_detection_cache<E: CameraLineDetectionRefreshEffects>(
    state: &mut CameraLineDetectionCacheState<E::Status>,
    effects: &mut E,
) -> CameraLineDetectionRefreshReport {
    let camera_ids = effects.camera_ids();
    let mut report = CameraLineDetectionRefreshReport {
        cameras: camera_ids.len(),
        ..CameraLineDetectionRefreshReport::default()
    };
    // source `for await` ordering allows only one camera pipeline at a time
    for camera_id in camera_ids {
        let now_ms = effects.now_ms();
        let checked_at = now_ms.div_euclid(1_000);
        // unknown cameras return an empty status but never enter the service cache
        if !effects.is_configured(&camera_id) {
            effects.unconfigured_status(&camera_id, checked_at);
            report.unconfigured += 1;
            continue;
        }
        // overlapping public or scheduled callers await the exact camera promise
        if let Some(token) = state.in_progress(&camera_id) {
            let owner_checked_at_ms = state
                .entries
                .get(&camera_id)
                .expect("in-progress camera entry exists")
                .last_checked_at_ms;
            let status = effects.join_in_progress(&camera_id, token);
            let cached_status = effects.strip_detection_details(&status);
            state.finish_in_progress(&camera_id, token, owner_checked_at_ms, cached_status);
            report.joined += 1;
            continue;
        }
        let recent_status = state.entries.get(&camera_id).is_some_and(|entry| {
            entry.status.is_some()
                && now_ms - entry.last_checked_at_ms < CAMERA_LINE_DETECTION_MIN_CHECK_INTERVAL_MS
        });
        // scheduled requests reuse only statuses strictly inside the one-minute interval
        if recent_status {
            report.reused += 1;
            continue;
        }
        let token = state.begin_in_progress(&camera_id, now_ms);
        let image = match effects.fetch_image(&camera_id, CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS)
        {
            Ok(image) => image,
            Err(error) => {
                let fallback = effects.fallback_status(
                    &camera_id,
                    checked_at,
                    CameraLineDetectionFailurePhase::Image,
                    &error,
                );
                state.finish_in_progress(&camera_id, token, now_ms, fallback);
                report.failed += 1;
                continue;
            }
        };
        let status = match effects.detect_vehicles(
            &camera_id,
            image,
            checked_at,
            CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS,
        ) {
            Ok(status) => {
                report.refreshed += 1;
                status
            }
            Err(error) => {
                report.failed += 1;
                effects.fallback_status(
                    &camera_id,
                    checked_at,
                    CameraLineDetectionFailurePhase::Detector,
                    &error,
                )
            }
        };
        let cached_status = effects.strip_detection_details(&status);
        state.finish_in_progress(&camera_id, token, now_ms, cached_status);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CONTRACT_SOURCE: &str = include_str!("../../../shared/contracts/backendOperations.ts");
    const DETECTION_SOURCE: &str = include_str!("../../../server/lib/cameraLineDetection.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");

    /// Prove serial image-detector ordering and per-camera clock reads.
    #[test]
    fn refreshes_each_camera_pipeline_serially() {
        let mut state = CameraLineDetectionCacheState::new();
        let mut effects = Effects::new(vec!["9164", "9166"]);
        effects.now_values = vec![1_600, 2_999];
        let report = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(
            effects.events,
            vec![
                Event::Clock,
                Event::Configured("9164".to_owned()),
                Event::Image("9164".to_owned(), 5_000),
                Event::Detector("9164".to_owned(), 5_000),
                Event::Strip("9164".to_owned()),
                Event::Clock,
                Event::Configured("9166".to_owned()),
                Event::Image("9166".to_owned(), 5_000),
                Event::Detector("9166".to_owned(), 5_000),
                Event::Strip("9166".to_owned()),
            ]
        );
        assert_eq!(
            report,
            CameraLineDetectionRefreshReport {
                cameras: 2,
                refreshed: 2,
                ..CameraLineDetectionRefreshReport::default()
            }
        );
        assert_eq!(state.status("9164").expect("cached").checked_at, 1);
        assert_eq!(state.status("9166").expect("cached").checked_at, 2);
    }

    /// Prove strict one-minute freshness reuse and equality-triggered refresh.
    #[test]
    fn reuses_only_statuses_strictly_inside_minimum_interval() {
        let mut state = CameraLineDetectionCacheState::new();
        let mut effects = Effects::new(vec!["9164"]);
        effects.now_values = vec![100_000];
        let first = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(first.refreshed, 1);

        effects.events.clear();
        effects.now_values = vec![159_999];
        let recent = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(recent.reused, 1);
        assert!(
            !effects
                .events
                .iter()
                .any(|event| matches!(event, Event::Image(..)))
        );

        effects.events.clear();
        effects.now_values = vec![160_000];
        let due = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(due.refreshed, 1);
        assert!(
            effects
                .events
                .iter()
                .any(|event| matches!(event, Event::Image(..)))
        );
    }

    /// Prove an existing promise is joined without a duplicate image or detector request.
    #[test]
    fn joins_existing_camera_work_before_starting_next_camera() {
        let mut state = CameraLineDetectionCacheState::new();
        let token = state.begin_in_progress("9164", 100_000);
        let mut effects = Effects::new(vec!["9164", "9166"]);
        effects.now_values = vec![101_000, 102_000];
        let report = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(report.joined, 1);
        assert_eq!(report.refreshed, 1);
        assert_eq!(effects.joined_tokens, vec![token]);
        assert!(
            !effects
                .events
                .iter()
                .any(|event| matches!(event, Event::Image(camera_id, _) if camera_id == "9164"))
        );
        assert_eq!(state.in_progress("9164"), None);

        effects = Effects::new(vec!["9164"]);
        effects.now_values = vec![160_000];
        let due_from_owner_clock = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(due_from_owner_clock.refreshed, 1);
    }

    /// Prove image and detector failures cache fallbacks and never stop later cameras.
    #[test]
    fn isolates_request_failures_and_continues_serial_work() {
        let mut state = CameraLineDetectionCacheState::new();
        let mut effects = Effects::new(vec!["image-fail", "detector-fail", "9164"]);
        effects.now_values = vec![1_000, 2_000, 3_000];
        let report = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(report.failed, 2);
        assert_eq!(report.refreshed, 1);
        assert!(!effects.events.iter().any(
            |event| matches!(event, Event::Detector(camera_id, _) if camera_id == "image-fail")
        ));
        assert!(state.status("image-fail").expect("fallback").error);
        assert!(state.status("detector-fail").expect("fallback").error);
        assert!(!state.status("9164").expect("success").error);
    }

    /// Prove missing configuration returns an uncached empty status.
    #[test]
    fn unconfigured_camera_starts_no_provider_work_or_cache_entry() {
        let mut state = CameraLineDetectionCacheState::new();
        let mut effects = Effects::new(vec!["unknown"]);
        effects.unconfigured.insert("unknown".to_owned(), true);
        effects.now_values = vec![1_900];
        let report = refresh_camera_line_detection_cache(&mut state, &mut effects);
        assert_eq!(report.unconfigured, 1);
        assert_eq!(state.status("unknown"), None);
        assert!(
            !effects
                .events
                .iter()
                .any(|event| matches!(event, Event::Image(..)))
        );
    }

    /// Prove token-fenced completion cannot overwrite replacement work.
    #[test]
    fn stale_completion_cannot_replace_camera_cache() {
        let mut state = CameraLineDetectionCacheState::new();
        let token = state.begin_in_progress("9164", 1_000);
        let status = Status {
            camera_id: "9164".to_owned(),
            checked_at: 1,
            details: false,
            error: false,
        };
        assert!(state.finish_in_progress("9164", token, 1_000, status.clone()));
        assert!(!state.finish_in_progress("9164", token, 2_000, status));
    }

    /// Prove abandonment restores the previous publication clock instead of refreshing it.
    #[test]
    fn abandoned_attempt_does_not_make_expired_status_recent() {
        let mut state = CameraLineDetectionCacheState::new();
        let first = state.begin_in_progress("7", 0);
        assert!(state.finish_in_progress("7", first, 0, "old".to_owned()));
        let abandoned = state.begin_in_progress("7", 60_000);
        assert!(state.abandon_in_progress("7", abandoned).is_some());
        assert!(!state.is_recent("7", 60_000));
        assert_eq!(state.status("7").map(String::as_str), Some("old"));
    }

    /// Prove cache and typed publication share one exact allocation without deep cloning.
    #[test]
    fn typed_publication_shares_the_exact_cached_snapshot() {
        let mut state = CameraLineDetectionCacheState::new();
        let token = state.begin_in_progress("7", 100_000);
        let publication = state
            .complete_with_publication("7", token, 100_000, "exact".to_owned())
            .unwrap();
        let cached = state.entries["7"].status.as_ref().unwrap();
        assert!(Arc::ptr_eq(cached, &publication.snapshot));
        assert_eq!(state.status("7").map(String::as_str), Some("exact"));
    }

    /// Prove cadence, deferred startup, lease, and service defaults match current sources.
    #[test]
    fn metadata_matches_scheduler_and_operation_sources() {
        assert_eq!(CAMERA_LINE_DETECTION_SCHEDULE_SECOND, 30);
        assert_eq!(CAMERA_LINE_DETECTION_STARTUP_DELAY_MS, 60_000);
        assert_eq!(CAMERA_LINE_DETECTION_MIN_CHECK_INTERVAL_MS, 60_000);
        assert_eq!(CAMERA_LINE_DETECTION_REQUEST_TIMEOUT_MS, 5_000);
        assert_eq!(CAMERA_LINE_DETECTION_LEASE_MS, 900_000);
        assert_eq!(CAMERA_LINE_DETECTION_LEASE_RENEWAL_MS, 450_000);
        assert!(SERVER_SOURCE.contains("const STARTUP_MAINTENANCE_DELAY_MS = 60_000"));
        assert!(SERVER_SOURCE.contains("{ second: 30 }"));
        assert!(SERVER_SOURCE.contains("deferStartupMaintenance(\"camera line detection\""));
        assert!(ADMIN_SOURCE.contains("run: refreshCameraLineDetectionCache"));
        assert!(ADMIN_SOURCE.contains("ADMIN_OPERATION_LEASE_MS = 15 * 60 * 1000"));
        assert!(ADMIN_SOURCE.contains("ADMIN_OPERATION_LEASE_MS / 2"));
        assert!(DETECTION_SOURCE.contains("const DEFAULT_MIN_CHECK_INTERVAL_MS = 60 * 1000"));
        assert!(DETECTION_SOURCE.contains("const DEFAULT_TIMEOUT_MS = 5000"));
        assert!(DETECTION_SOURCE.contains("for (const cameraId of cameraIds)"));
        assert!(CONTRACT_SOURCE.contains("id: \"job.camera-line-detection-refresh\""));
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct Status {
        camera_id: String,
        checked_at: i64,
        details: bool,
        error: bool,
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Event {
        Clock,
        Configured(String),
        Detector(String, i64),
        Fallback(String, CameraLineDetectionFailurePhase),
        Image(String, i64),
        Join(String),
        Strip(String),
        Unconfigured(String),
    }

    struct Effects {
        camera_ids: Vec<String>,
        events: Vec<Event>,
        joined_tokens: Vec<CameraLineDetectionToken>,
        now_values: Vec<i64>,
        unconfigured: HashMap<String, bool>,
    }

    impl Effects {
        /// Construct configured camera fixtures in caller order.
        fn new(camera_ids: Vec<&str>) -> Self {
            Self {
                camera_ids: camera_ids.into_iter().map(str::to_owned).collect(),
                events: Vec::new(),
                joined_tokens: Vec::new(),
                now_values: Vec::new(),
                unconfigured: HashMap::new(),
            }
        }

        /// Build one deterministic cached status.
        fn status(&self, camera_id: &str, checked_at: i64, error: bool) -> Status {
            Status {
                camera_id: camera_id.to_owned(),
                checked_at,
                details: true,
                error,
            }
        }
    }

    impl CameraLineDetectionRefreshEffects for Effects {
        type Error = &'static str;
        type Image = String;
        type Status = Status;

        /// Snapshot camera IDs in configured order.
        fn camera_ids(&mut self) -> Vec<String> {
            self.camera_ids.clone()
        }

        /// Consume the next per-camera clock fixture.
        fn now_ms(&mut self) -> i64 {
            self.events.push(Event::Clock);
            self.now_values.remove(0)
        }

        /// Return whether the fixture camera has configuration.
        fn is_configured(&mut self, camera_id: &str) -> bool {
            self.events.push(Event::Configured(camera_id.to_owned()));
            !self.unconfigured.contains_key(camera_id)
        }

        /// Resolve one existing camera promise without provider work.
        fn join_in_progress(
            &mut self,
            camera_id: &str,
            token: CameraLineDetectionToken,
        ) -> Self::Status {
            self.events.push(Event::Join(camera_id.to_owned()));
            self.joined_tokens.push(token);
            self.status(camera_id, 100, false)
        }

        /// Capture one image request and its timeout.
        fn fetch_image(
            &mut self,
            camera_id: &str,
            timeout_ms: i64,
        ) -> Result<Self::Image, Self::Error> {
            self.events
                .push(Event::Image(camera_id.to_owned(), timeout_ms));
            // isolate the explicit image failure fixture
            if camera_id == "image-fail" {
                return Err("image failed");
            }
            Ok(format!("image:{camera_id}"))
        }

        /// Capture one detector request after its image.
        fn detect_vehicles(
            &mut self,
            camera_id: &str,
            _image: Self::Image,
            checked_at: i64,
            timeout_ms: i64,
        ) -> Result<Self::Status, Self::Error> {
            self.events
                .push(Event::Detector(camera_id.to_owned(), timeout_ms));
            // isolate the explicit detector failure fixture
            if camera_id == "detector-fail" {
                return Err("detector failed");
            }
            Ok(self.status(camera_id, checked_at, false))
        }

        /// Capture an unknown-camera result without cache mutation.
        fn unconfigured_status(&mut self, camera_id: &str, checked_at: i64) -> Self::Status {
            self.events.push(Event::Unconfigured(camera_id.to_owned()));
            self.status(camera_id, checked_at, true)
        }

        /// Capture a source failure as an empty cached status.
        fn fallback_status(
            &mut self,
            camera_id: &str,
            checked_at: i64,
            phase: CameraLineDetectionFailurePhase,
            _error: &Self::Error,
        ) -> Self::Status {
            self.events
                .push(Event::Fallback(camera_id.to_owned(), phase));
            self.status(camera_id, checked_at, true)
        }

        /// Remove QA-only detection details from cached statuses.
        fn strip_detection_details(&mut self, status: &Self::Status) -> Self::Status {
            self.events.push(Event::Strip(status.camera_id.clone()));
            let mut stripped = status.clone();
            stripped.details = false;
            stripped
        }
    }
}
