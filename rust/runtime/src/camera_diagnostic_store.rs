//! Own durable diagnostic history with a private exclusive root and atomic generation changes.

#[path = "camera_trial_reviews.rs"]
mod trial_reviews;

use super::{
    openai_camera_prepare::{Frame, lower_hash},
    openai_camera_state::{self, State},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ferry_application::{
    api::camera_ai_read_application::CameraAiArtifactReply,
    contract::generated_camera_diagnostics::{
        OpenaiCameraPreparedSection, OpenaiDiagnosticArtifact, OpenaiDiagnosticArtifactKind,
        OpenaiDiagnosticAttempt, OpenaiDiagnosticAttemptKind, OpenaiDiagnosticAttemptStatus,
        OpenaiDiagnosticImage, OpenaiDiagnosticImageDisposition, OpenaiDiagnosticRun,
        OpenaiDiagnosticRunSummary, OpenaiDiagnosticRunSummaryStatus,
    },
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

const STORE_LIMIT: usize = 2 * 1024 * 1024 * 1024;
const RUN_LIMIT: usize = 512 * 1024 * 1024;
const INDEX_LIMIT: usize = 16 * 1024 * 1024;
const REQUEST_LIMIT: usize = 42 * 1024 * 1024;
const RESPONSE_LIMIT: usize = 4 * 1024 * 1024;
const FINALIZATION_RESERVE: usize = 256 * 1024;
const TRIAL_REVIEW_FRAME_LIMIT: usize = 1024;
const TRIAL_REVIEW_RECORD_LIMIT: usize = 16 * 1024;
const TRIAL_REVIEW_RESERVE: usize = TRIAL_REVIEW_FRAME_LIMIT * TRIAL_REVIEW_RECORD_LIMIT;
const INDEX: &str = "index.json";
const FORMAT: &str = "ferry-camera-diagnostic-format";
const FORMAT_V1: &[u8] = b"ferry-rust-camera-diagnostics-v1\n";
const PENDING: &str = "index-pending";
const DEFAULT_PAGE: usize = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Storage,
    Capacity,
    Active,
    Missing,
    RunMissing,
    ArtifactMissing,
    Cursor,
    ReviewInvalid,
    ReviewConflict,
    ReviewGeneration,
}

impl Error {
    /// Keep trusted status text separate from filesystem and provider details.
    pub(super) fn reply(self) -> (u16, &'static str) {
        match self {
            Self::Storage => (503, "Diagnostic storage is unavailable"),
            Self::Capacity => (
                507,
                "Diagnostic storage limit reached; reset history to continue",
            ),
            Self::Active => (409, "A diagnostic run is already active"),
            Self::Missing | Self::RunMissing => (404, "Diagnostic run was not found"),
            Self::ArtifactMissing => (404, "Diagnostic artifact was not found"),
            Self::Cursor => (400, "Diagnostic history cursor is invalid"),
            Self::ReviewInvalid => (400, "Invalid retained-frame review"),
            Self::ReviewConflict => (409, "This frame already has different saved labels"),
            Self::ReviewGeneration => (409, "The retained trial generation has changed"),
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct RunId {
    pub(super) generation: String,
    pub(super) run_id: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Artifact {
    artifact_id: String,
    kind: String,
    content_type: String,
    size: usize,
    sha256: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Section {
    source_bounds: [f64; 4],
    packed_bounds: [f64; 4],
    rotation_degrees: f64,
    lane_ids: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prepared {
    width: f64,
    height: f64,
    source_width: f64,
    source_height: f64,
    rotation_degrees: f64,
    lane_ids: Vec<String>,
    sections: Option<Vec<Section>>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Image {
    camera_id: String,
    disposition: String,
    error: Option<String>,
    source: Option<Artifact>,
    prepared: Option<Artifact>,
    dimensions: Option<Prepared>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Attempt {
    attempt_id: String,
    kind: String,
    camera_ids: Vec<String>,
    status: String,
    request: Option<Artifact>,
    response: Option<Artifact>,
    http_status: Option<u16>,
    results_json: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Run {
    run_id: String,
    started_at: i64,
    completed_at: Option<i64>,
    status: String,
    error: Option<String>,
    images: Vec<Image>,
    attempts: Vec<Attempt>,
    state_json: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Index {
    version: u8,
    generation: String,
    runs: Vec<Run>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Cursor {
    generation: String,
    run_id: String,
    started_at: i64,
}

pub(super) struct Page {
    pub(super) active: Option<String>,
    pub(super) generation: String,
    pub(super) bytes: usize,
    pub(super) limit: usize,
    pub(super) runs: Vec<OpenaiDiagnosticRunSummary>,
    pub(super) next: Option<String>,
}

pub(super) struct Store {
    root: PathBuf,
    _owner: File,
    limit: usize,
    write_limit: usize,
    index: Mutex<Index>,
    unavailable: AtomicBool,
}

impl Store {
    /// Accept only a private dedicated directory and one owner on the current filesystem.
    pub(super) fn open(root: &Path) -> Result<Self, Error> {
        Self::open_with_limit(root, STORE_LIMIT)
    }

    /// Apply one explicit lower store cap without changing the default diagnostic history limit.
    fn open_with_limit(root: &Path, limit: usize) -> Result<Self, Error> {
        Self::open_with_policy(root, limit, 0)
    }

    /// Keep the manifest cap for old evidence and set aside review space for all new writes.
    pub(super) fn open_trial(root: &Path, limit: usize) -> Result<Self, Error> {
        Self::open_with_policy(root, limit, TRIAL_REVIEW_RESERVE)
    }

    /// Keep legacy evidence readable without allowing it to bypass new admission rules.
    fn open_with_policy(root: &Path, limit: usize, reserve: usize) -> Result<Self, Error> {
        let write_limit = limit.checked_sub(reserve).ok_or(Error::Storage)?;
        // prevent a custom caller from widening the reviewed default or starving metadata
        if write_limit < INDEX_LIMIT + FINALIZATION_RESERVE || limit > STORE_LIMIT {
            return Err(Error::Storage);
        }
        // honor the explicitly configured directory without creating arbitrary parent trees
        match DirBuilder::new().mode(0o700).create(root) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(Error::Storage),
        }
        let owner = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(root)
            .map_err(|_| Error::Storage)?;
        let mode = owner.metadata().map_err(|_| Error::Storage)?.mode();
        // never retain camera evidence in a directory visible to another account
        if mode & 0o077 != 0 || owner.try_lock().is_err() {
            return Err(Error::Storage);
        }
        let root = root.canonicalize().map_err(|_| Error::Storage)?;
        let marker = root.join(FORMAT);
        match fs::symlink_metadata(&marker) {
            Ok(_) if read_private(&marker, FORMAT_V1.len())? == FORMAT_V1 => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // never delete or repurpose contents from another application or store format
                if root
                    .read_dir()
                    .map_err(|_| Error::Storage)?
                    .next()
                    .is_some()
                {
                    return Err(Error::Storage);
                }
                write_private(&marker, FORMAT_V1)?;
                owner.sync_all().map_err(|_| Error::Storage)?;
            }
            _ => return Err(Error::Storage),
        }
        let index_path = root.join(INDEX);
        let mut index = match fs::symlink_metadata(&index_path) {
            Ok(_) => serde_json::from_slice(&read_private(&index_path, INDEX_LIMIT)?)
                .map_err(|_| Error::Storage)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Index {
                version: 1,
                generation: identifier()?,
                runs: vec![],
            },
            Err(_) => return Err(Error::Storage),
        };
        index.validate(limit)?;
        // never replay an attempt whose remote outcome might have escaped the interrupted worker
        for run in index.runs.iter_mut().filter(|run| run.status == "running") {
            run.finish_interrupted();
        }
        // scrub remnants of a previously interrupted commit before admitting new work
        for entry in root.read_dir().map_err(|_| Error::Storage)? {
            let entry = entry.map_err(|_| Error::Storage)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or(Error::Storage)?;
            if name == FORMAT {
                continue;
            }
            if name == PENDING {
                fs::remove_file(entry.path()).map_err(|_| Error::Storage)?;
            } else if name != INDEX && identifier_valid(name) {
                if let Some(run) = index.runs.iter().find(|run| run.run_id == name) {
                    run.clean_artifacts(&entry.path())?;
                } else {
                    remove_run(&entry.path())?;
                }
            } else if name != INDEX {
                return Err(Error::Storage);
            }
        }
        let store = Self {
            root,
            _owner: owner,
            limit,
            write_limit,
            index: Mutex::new(index),
            unavailable: AtomicBool::new(false),
        };
        {
            let index = store.index.lock().map_err(|_| Error::Storage)?;
            // recovery adds no reviewable pairs and must retain older archives above the new write cap
            store.write_index(&index, limit, 0)?;
        }
        Ok(store)
    }

    /// Enforce trial admission before publishing any new retained evidence.
    fn commit(&self, index: &Index) -> Result<(), Error> {
        let mut finalization = 0;
        // only trial archives have a sidecar namespace or need this additional storage fence
        if self.write_limit != self.limit {
            // reserve slots for the running round before it can become reviewable
            if !index.within_trial_review_limit() {
                return Err(Error::Capacity);
            }
            // an almost-full running index still needs room to reach a terminal state
            if index.active().is_some() {
                finalization = FINALIZATION_RESERVE;
            }
        }
        self.write_index(index, self.write_limit, finalization)
    }

    /// Commit a retained snapshot only after its bytes and directory rename are durable.
    fn write_index(&self, index: &Index, limit: usize, finalization: usize) -> Result<(), Error> {
        let bytes = serde_json::to_vec(index).map_err(|_| Error::Storage)?;
        // count the committed manifest and all indexed evidence against this store's cap
        let index_bytes = bytes.len().saturating_add(finalization);
        if index_bytes > INDEX_LIMIT || index.bytes().saturating_add(index_bytes) > limit {
            return Err(Error::Capacity);
        }
        let pending = self.root.join(PENDING);
        write_private(&pending, &bytes)?;
        if fs::rename(&pending, self.root.join(INDEX)).is_err() {
            let _ = fs::remove_file(pending);
            return Err(Error::Storage);
        }
        if self._owner.sync_all().is_err() {
            // the rename may already be visible; stop admission until startup can revalidate
            self.unavailable.store(true, Ordering::Release);
            return Err(Error::Storage);
        }
        Ok(())
    }

    /// Refuse stale in-memory views after an uncertain local commit.
    fn locked(&self) -> Result<std::sync::MutexGuard<'_, Index>, Error> {
        let index = self.index.lock().map_err(|_| Error::Storage)?;
        if self.unavailable.load(Ordering::Acquire) {
            return Err(Error::Storage);
        }
        Ok(index)
    }

    /// Mutate one current run atomically, keeping history visible until a successful commit.
    fn update<T>(
        &self,
        handle: &RunId,
        update: impl FnOnce(&Index, &mut Run) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut index = self.locked()?;
        let position = index.current(handle)?;
        let mut changed = index.runs[position].clone();
        let folder = self.root.join(&handle.run_id);
        let result = match update(&index, &mut changed) {
            Ok(result) => result,
            Err(error) => {
                index.runs[position].clean_artifacts(&folder)?;
                return Err(error);
            }
        };
        let previous = std::mem::replace(&mut index.runs[position], changed);
        if let Err(error) = self.commit(&index) {
            index.runs[position] = previous;
            // a failed sync may have published the newer index, so never discard its files
            if !self.unavailable.load(Ordering::Acquire) {
                index.runs[position].clean_artifacts(&folder)?;
            }
            return Err(error);
        }
        Ok(result)
    }

    /// Claim a run before acknowledging the click and carry forward only this store's state.
    pub(super) fn begin(&self) -> Result<(RunId, State), Error> {
        let mut index = self.locked()?;
        if index.active().is_some() {
            return Err(Error::Active);
        }
        index.capacity(self.write_limit, None, FINALIZATION_RESERVE)?;
        let state = index
            .runs
            .iter()
            .rev()
            .find_map(|run| run.state_json.as_deref())
            .map(openai_camera_state::decode)
            .transpose()
            .map_err(|_| Error::Storage)?
            .unwrap_or_default();
        let handle = RunId {
            generation: index.generation.clone(),
            run_id: identifier()?,
        };
        let folder = self.root.join(&handle.run_id);
        DirBuilder::new()
            .mode(0o700)
            .create(&folder)
            .map_err(|_| Error::Storage)?;
        index.runs.push(Run {
            run_id: handle.run_id.clone(),
            started_at: now(),
            completed_at: None,
            status: "running".to_owned(),
            error: None,
            images: vec![],
            attempts: vec![],
            state_json: None,
        });
        if let Err(error) = self.commit(&index) {
            index.runs.pop();
            if !self.unavailable.load(Ordering::Acquire) {
                let _ = fs::remove_dir(&folder);
            }
            return Err(error);
        }
        Ok((handle, state))
    }

    /// Verify that reset or another completion did not retire this run.
    pub(super) fn current(&self, handle: &RunId) -> bool {
        self.locked()
            .is_ok_and(|index| index.current(handle).is_ok())
    }

    /// Publish a clean history generation before deleting retired private evidence.
    pub(super) fn reset(&self) -> Result<String, Error> {
        let mut index = self.locked()?;
        let generation = identifier()?;
        let fresh = Index {
            version: 1,
            generation: generation.clone(),
            runs: vec![],
        };
        self.commit(&fresh)?;
        let old = std::mem::replace(&mut *index, fresh);
        // no stale writer can carry an old generation through update after this point
        for run in old.runs {
            if remove_run(&self.root.join(run.run_id)).is_err() {
                self.unavailable.store(true, Ordering::Release);
                return Err(Error::Storage);
            }
        }
        self._owner.sync_all().map_err(|_| Error::Storage)?;
        Ok(generation)
    }

    /// Read only current summaries and resume from a validated stable cursor.
    pub(super) fn page(&self, cursor: Option<&str>, limit: Option<u8>) -> Result<Page, Error> {
        let index = self.locked()?;
        let mut ordered: Vec<_> = index.runs.iter().collect();
        ordered.sort_unstable_by(|a, b| (b.started_at, &b.run_id).cmp(&(a.started_at, &a.run_id)));
        let start = if let Some(cursor) = cursor.filter(|cursor| !cursor.is_empty()) {
            let decoded = URL_SAFE_NO_PAD.decode(cursor).map_err(|_| Error::Cursor)?;
            let decoded: Cursor = serde_json::from_slice(&decoded).map_err(|_| Error::Cursor)?;
            if decoded.generation != index.generation {
                return Err(Error::Cursor);
            }
            ordered
                .iter()
                .position(|run| {
                    run.started_at == decoded.started_at && run.run_id == decoded.run_id
                })
                .ok_or(Error::Cursor)?
                + 1
        } else {
            0
        };
        let end = ordered
            .len()
            .min(start + limit.map_or(DEFAULT_PAGE, usize::from));
        let next = if end < ordered.len() && start < end {
            let last = ordered[end - 1];
            let encoded = serde_json::to_vec(&Cursor {
                generation: index.generation.clone(),
                run_id: last.run_id.clone(),
                started_at: last.started_at,
            })
            .map_err(|_| Error::Storage)?;
            Some(URL_SAFE_NO_PAD.encode(encoded))
        } else {
            None
        };
        Ok(Page {
            active: index.active().map(|run| run.run_id.clone()),
            generation: index.generation.clone(),
            bytes: index.bytes()
                + serde_json::to_vec(&*index)
                    .map_err(|_| Error::Storage)?
                    .len(),
            limit: self.limit,
            runs: ordered[start..end]
                .iter()
                .map(|run| run.summary(&index.generation))
                .collect::<Result<_, _>>()?,
            next,
        })
    }

    /// Resolve a run only from the committed current history index.
    pub(super) fn run(&self, run_id: &str) -> Result<OpenaiDiagnosticRun, Error> {
        let index = self.locked()?;
        index
            .find(run_id)
            .map_err(|_| Error::RunMissing)?
            .wire(&index.generation)
    }

    /// Return only indexed, verified bytes and never expose a filesystem locator.
    pub(super) fn artifact(
        &self,
        run_id: &str,
        artifact_id: &str,
    ) -> Result<CameraAiArtifactReply, Error> {
        let index = self.locked()?;
        if !identifier_valid(run_id) {
            return Err(Error::RunMissing);
        }
        let artifact = index
            .find(run_id)
            .map_err(|_| Error::ArtifactMissing)?
            .artifacts()
            .find(|artifact| artifact.artifact_id == artifact_id)
            .ok_or(Error::ArtifactMissing)?;
        let bytes = read_private(
            &self.root.join(run_id).join(&artifact.artifact_id),
            artifact.size,
        )?;
        if bytes.len() != artifact.size || lower_hash(&Sha256::digest(&bytes)) != artifact.sha256 {
            return Err(Error::Storage);
        }
        Ok(CameraAiArtifactReply {
            bytes,
            artifact: artifact.wire()?,
        })
    }

    /// Record both source and PNG before either can enter a paid request.
    pub(super) fn image(
        &self,
        handle: &RunId,
        camera: &str,
        frame: Option<&Frame>,
    ) -> Result<(), Error> {
        self.update(handle, |index, run| {
            let mut image = Image::empty(camera);
            if let Some(frame) = frame {
                let mut prepared = frame.prepared.clone();
                let encoded = prepared
                    .as_object_mut()
                    .and_then(|fields| {
                        // the engine retains the fingerprint separately from displayed geometry
                        fields.remove("fingerprint");
                        fields.remove("imageBase64")
                    })
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .ok_or(Error::Storage)?;
                let png = STANDARD.decode(encoded).map_err(|_| Error::Storage)?;
                let dimensions = serde_json::from_value(prepared).map_err(|_| Error::Storage)?;
                index.capacity(self.write_limit, Some(run), frame.source.len() + png.len())?;
                image.source =
                    Some(self.add_artifact(run, "source", frame.content_type, &frame.source)?);
                image.prepared = Some(self.add_artifact(run, "prepared", "image/png", &png)?);
                image.dimensions = Some(dimensions);
                image.disposition = "prepared".to_owned();
            } else {
                image.disposition = "failed".to_owned();
                image.error = Some("Camera preprocessing failed".to_owned());
            }
            // overwrite a prior ignored snapshot row without duplicating camera identity
            if let Some(existing) = run
                .images
                .iter_mut()
                .find(|entry| entry.camera_id == camera)
            {
                *existing = image;
            } else {
                run.images.push(image);
            }
            Ok(())
        })
    }

    /// Record the attempted camera identities without claiming anything was dispatched yet.
    pub(super) fn begin_attempt(
        &self,
        handle: &RunId,
        cameras: Vec<String>,
    ) -> Result<String, Error> {
        self.update(handle, |index, run| {
            index.capacity(self.limit, Some(run), FINALIZATION_RESERVE)?;
            let attempt_id = identifier()?;
            run.attempts.push(Attempt {
                attempt_id: attempt_id.clone(),
                kind: if run.attempts.is_empty() {
                    "initial"
                } else {
                    "follow-up"
                }
                .to_owned(),
                camera_ids: cameras,
                status: "preparing".to_owned(),
                request: None,
                response: None,
                http_status: None,
                results_json: None,
                error: None,
            });
            Ok(attempt_id)
        })
    }

    /// Reserve room for one response and record the exact body before network admission.
    pub(super) fn before_request(
        &self,
        handle: &RunId,
        attempt: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        self.update(handle, |index, run| {
            if bytes.len() > REQUEST_LIMIT {
                return Err(Error::Capacity);
            }
            index.capacity(
                self.write_limit,
                Some(run),
                bytes.len() + RESPONSE_LIMIT + FINALIZATION_RESERVE,
            )?;
            let artifact = self.add_artifact(run, "request", "application/json", bytes)?;
            let attempt = run.attempt(attempt)?;
            attempt.request = Some(artifact);
            attempt.status = "dispatching".to_owned();
            Ok(())
        })
    }

    /// Retain safe evidence from the actual bounded response, never sending a replacement request.
    pub(super) fn response(
        &self,
        handle: &RunId,
        attempt: &str,
        bytes: &[u8],
        status: u16,
    ) -> Result<(), Error> {
        self.update(handle, |_, run| {
            if bytes.len() > RESPONSE_LIMIT {
                return Err(Error::Capacity);
            }
            let artifact = self.add_artifact(run, "response", "application/json", bytes)?;
            let attempt = run.attempt(attempt)?;
            attempt.response = Some(artifact);
            attempt.http_status = Some(status);
            Ok(())
        })
    }

    /// Preserve an unknown remote outcome when dispatch outlived any response evidence.
    pub(super) fn finish_attempt(
        &self,
        handle: &RunId,
        attempt: &str,
        results: Option<String>,
    ) -> Result<(), Error> {
        self.update(handle, |_, run| {
            let attempt = run.attempt(attempt)?;
            let (status, error) = match (
                results.is_some(),
                attempt.status.as_str(),
                attempt.response.is_some(),
            ) {
                (true, _, _) => ("completed", None),
                (false, "dispatching", false) => {
                    ("outcome_unknown", Some("Provider outcome is unknown"))
                }
                _ => ("failed", Some("OpenAI camera classification failed")),
            };
            attempt.status = status.to_owned();
            attempt.error = error.map(str::to_owned);
            attempt.results_json = results;
            Ok(())
        })
    }

    /// Persist reusable state and display dispositions before any follow-up search prompt.
    pub(super) fn save(&self, handle: &RunId, state: &State) -> Result<(), Error> {
        self.update(handle, |_, run| {
            let state_json = openai_camera_state::encode(state).map_err(|_| Error::Storage)?;
            if state_json.len() > FINALIZATION_RESERVE {
                return Err(Error::Capacity);
            }
            for (id, observation) in &state.cameras {
                let index = run
                    .images
                    .iter()
                    .position(|image| &image.camera_id == id)
                    .unwrap_or_else(|| {
                        run.images.push(Image::empty(id));
                        run.images.len() - 1
                    });
                if observation.checked_at_ms < run.started_at {
                    continue;
                }
                let image = &mut run.images[index];
                if observation.reused {
                    image.disposition = "reused".to_owned();
                    image.error = None;
                } else if let Some(error) = observation.error {
                    image.disposition = "failed".to_owned();
                    image.error = Some(error.as_str().to_owned());
                } else if observation.result.is_some() && image.prepared.is_some() {
                    image.disposition = "submitted".to_owned();
                    image.error = None;
                }
            }
            run.state_json = Some(state_json);
            Ok(())
        })
    }

    /// Settle a run with explicit partial, cancelled, or unknown outcome semantics.
    pub(super) fn finish(
        &self,
        handle: &RunId,
        error: Option<&str>,
        cancelled: bool,
    ) -> Result<(), Error> {
        self.update(handle, |_, run| {
            run.completed_at = Some(now());
            run.error = error.map(str::to_owned);
            let uncertain = run.attempts.iter().any(|attempt| {
                attempt.status == "outcome_unknown"
                    || (attempt.status == "dispatching" && attempt.response.is_none())
            });
            let failed = error.is_some()
                || run
                    .attempts
                    .iter()
                    .any(|attempt| attempt.status == "failed")
                || run.images.iter().any(|image| image.disposition == "failed");
            let completed = run
                .attempts
                .iter()
                .any(|attempt| attempt.status == "completed");
            run.status = if uncertain {
                "outcome_unknown"
            } else if cancelled {
                "cancelled"
            } else if failed && completed {
                "partial"
            } else if failed {
                "failed"
            } else {
                "completed"
            }
            .to_owned();
            Ok(())
        })
    }

    /// Write one immutable private artifact; the index commit decides whether it is visible.
    fn add_artifact(
        &self,
        run: &Run,
        kind: &str,
        content: &str,
        bytes: &[u8],
    ) -> Result<Artifact, Error> {
        let folder = self.root.join(&run.run_id);
        let artifact_id = identifier()?;
        write_private(&folder.join(&artifact_id), bytes)?;
        File::open(folder)
            .and_then(|folder| folder.sync_all())
            .map_err(|_| Error::Storage)?;
        Ok(Artifact {
            artifact_id,
            kind: kind.to_owned(),
            content_type: content.to_owned(),
            size: bytes.len(),
            sha256: lower_hash(&Sha256::digest(bytes)),
        })
    }
}

impl Index {
    /// Count exact pairs once, including potential reviews in the sole in-flight round.
    fn within_trial_review_limit(&self) -> bool {
        let mut pairs = HashSet::new();
        // cancelled or interrupted rounds never occupy review slots
        for run in self
            .runs
            .iter()
            .filter(|run| run.reviewable() || run.status == "running")
        {
            // the generation is shared by every run in this index
            for image in &run.images {
                // both exact image identities are required before counting a slot
                if let Some((source, prepared)) = image.review_pair() {
                    pairs.insert((&image.camera_id, &source.sha256, &prepared.sha256));
                }
                // refuse to grow the review namespace beyond its fixed bound
                if pairs.len() > TRIAL_REVIEW_FRAME_LIMIT {
                    return false;
                }
            }
        }
        true
    }

    /// Validate identity and cardinality before opening any artifact.
    fn validate(&self, limit: usize) -> Result<(), Error> {
        let mut run_ids = HashSet::new();
        let mut active = 0;
        let index_bytes = serde_json::to_vec(self).map_err(|_| Error::Storage)?.len();
        // reject an existing store whose indexed retained total exceeds the selected cap
        if self.version != 1
            || !identifier_valid(&self.generation)
            || index_bytes > INDEX_LIMIT
            || self.bytes().saturating_add(index_bytes) > limit
        {
            return Err(Error::Storage);
        }
        for run in &self.runs {
            if run.status == "running" {
                active += 1;
            }
            if !identifier_valid(&run.run_id)
                || !run_ids.insert(&run.run_id)
                || OpenaiDiagnosticRunSummaryStatus::parse(&run.status).is_none()
                || run.bytes() > RUN_LIMIT
                || active > 1
            {
                return Err(Error::Storage);
            }
            let mut artifacts = HashSet::new();
            for artifact in run.artifacts() {
                if !identifier_valid(&artifact.artifact_id)
                    || !artifacts.insert(&artifact.artifact_id)
                    || artifact.size > REQUEST_LIMIT
                    || artifact.wire().is_err()
                {
                    return Err(Error::Storage);
                }
            }
        }
        Ok(())
    }

    /// Return only an indexed run from the current generation.
    fn find(&self, run_id: &str) -> Result<&Run, Error> {
        self.runs
            .iter()
            .find(|run| run.run_id == run_id)
            .ok_or(Error::Missing)
    }

    /// Enforce generation and retained active-run ownership before any effect.
    fn current(&self, handle: &RunId) -> Result<usize, Error> {
        if self.generation != handle.generation {
            return Err(Error::Missing);
        }
        self.runs
            .iter()
            .position(|run| run.run_id == handle.run_id && run.status == "running")
            .ok_or(Error::Missing)
    }

    /// At most one run may hold manual effect custody.
    fn active(&self) -> Option<&Run> {
        self.runs.iter().find(|run| run.status == "running")
    }

    /// Bound all retained artifact lengths without trusting integer overflow.
    fn bytes(&self) -> usize {
        self.runs
            .iter()
            .fold(0_usize, |sum, run| sum.saturating_add(run.bytes()))
    }

    /// Preserve file budgets and reserve final metadata separately.
    fn capacity(&self, limit: usize, run: Option<&Run>, additional: usize) -> Result<(), Error> {
        // reserve the bounded atomically replaced index outside the artifact budget
        if self.bytes().saturating_add(additional) > limit - INDEX_LIMIT
            || run.is_some_and(|run| run.bytes().saturating_add(additional) > RUN_LIMIT)
        {
            return Err(Error::Capacity);
        }
        Ok(())
    }
}

impl Run {
    /// A terminal retained run may contribute pairs to the human-review archive.
    fn reviewable(&self) -> bool {
        matches!(self.status.as_str(), "completed" | "partial" | "failed")
    }

    /// Enumerate only the manifest's image and prompt artifacts.
    fn artifacts(&self) -> impl Iterator<Item = &Artifact> {
        self.images
            .iter()
            .flat_map(|image| image.source.iter().chain(image.prepared.iter()))
            .chain(
                self.attempts
                    .iter()
                    .flat_map(|attempt| attempt.request.iter().chain(attempt.response.iter())),
            )
    }

    /// Count retained file bytes using checked accounting.
    fn bytes(&self) -> usize {
        self.artifacts()
            .fold(0_usize, |sum, asset| sum.saturating_add(asset.size))
    }

    /// Refuse an attempt ID not issued to this run.
    fn attempt(&mut self, id: &str) -> Result<&mut Attempt, Error> {
        self.attempts
            .iter_mut()
            .find(|attempt| attempt.attempt_id == id)
            .ok_or(Error::Missing)
    }

    /// Remove only uncommitted files under this exclusive diagnostic run directory.
    fn clean_artifacts(&self, dir: &Path) -> Result<(), Error> {
        require_directory(dir)?;
        let retained: HashSet<_> = self
            .artifacts()
            .map(|asset| asset.artifact_id.as_str())
            .collect();
        for entry in dir.read_dir().map_err(|_| Error::Storage)? {
            let entry = entry.map_err(|_| Error::Storage)?;
            let file = entry.file_name();
            let file = file
                .to_str()
                .filter(|name| identifier_valid(name))
                .ok_or(Error::Storage)?;
            if !retained.contains(file) {
                fs::remove_file(entry.path()).map_err(|_| Error::Storage)?;
            }
        }
        Ok(())
    }

    /// Mark previously running work without reopening any acquired or paid transport.
    fn finish_interrupted(&mut self) {
        let mut unknown = false;
        for attempt in &mut self.attempts {
            if attempt.status == "dispatching" && attempt.response.is_none() {
                attempt.status = "outcome_unknown".to_owned();
                attempt.error = Some("Provider outcome is unknown".to_owned());
                unknown = true;
            } else if matches!(attempt.status.as_str(), "dispatching" | "preparing") {
                attempt.status = "failed".to_owned();
                attempt.error = Some("Diagnostic run was interrupted".to_owned());
            }
        }
        self.completed_at = Some(now());
        self.status = if unknown {
            "outcome_unknown"
        } else {
            "interrupted"
        }
        .to_owned();
        self.error = Some("Diagnostic run was interrupted".to_owned());
    }

    /// Summarize current metadata without loading provider or frame bytes.
    fn summary(&self, generation: &str) -> Result<OpenaiDiagnosticRunSummary, Error> {
        Ok(OpenaiDiagnosticRunSummary {
            run_id: self.run_id.clone(),
            generation: generation.to_owned(),
            started_at: self.started_at as f64,
            completed_at: self.completed_at.map(|ms| ms as f64),
            status: OpenaiDiagnosticRunSummaryStatus::parse(&self.status).ok_or(Error::Storage)?,
            // exclude idle camera rows that have no retained image pair
            image_count: self
                .images
                .iter()
                .filter(|image| image.source.is_some() && image.prepared.is_some())
                .count() as f64,
            attempt_count: self.attempts.len() as f64,
            error: self.error.clone(),
        })
    }

    /// Project retained evidence through the generated TypeScript contract.
    fn wire(&self, generation: &str) -> Result<OpenaiDiagnosticRun, Error> {
        let core = self.summary(generation)?;
        Ok(OpenaiDiagnosticRun {
            run_id: core.run_id,
            generation: core.generation,
            started_at: core.started_at,
            completed_at: core.completed_at,
            status: core.status,
            image_count: core.image_count,
            attempt_count: core.attempt_count,
            error: core.error,
            state_json: self.state_json.clone(),
            images: self
                .images
                .iter()
                .map(Image::wire)
                .collect::<Result<_, _>>()?,
            attempts: self
                .attempts
                .iter()
                .map(Attempt::wire)
                .collect::<Result<_, _>>()?,
        })
    }
}

impl Artifact {
    /// Return the immutable fetch descriptor rather than its private location.
    fn wire(&self) -> Result<OpenaiDiagnosticArtifact, Error> {
        Ok(OpenaiDiagnosticArtifact {
            artifact_id: self.artifact_id.clone(),
            kind: OpenaiDiagnosticArtifactKind::parse(&self.kind).ok_or(Error::Storage)?,
            content_type: self.content_type.clone(),
            size: self.size as f64,
            sha256: self.sha256.clone(),
        })
    }
}

impl Image {
    /// Use the same exact review eligibility for writer reservations and archive reads.
    fn review_pair(&self) -> Option<(&Artifact, &Artifact)> {
        let source = self.source.as_ref()?;
        let prepared = self.prepared.as_ref()?;
        let dimensions = self.dimensions.as_ref()?;
        // only exact image roles with a valid positive frame and canonical lanes are reviewable
        (source.kind == "source"
            && prepared.kind == "prepared"
            && matches!(source.content_type.as_str(), "image/jpeg" | "image/png")
            && matches!(prepared.content_type.as_str(), "image/jpeg" | "image/png")
            && [
                dimensions.width,
                dimensions.height,
                dimensions.source_width,
                dimensions.source_height,
            ]
            .into_iter()
            .all(|value| value.is_finite() && value > 0.0)
            && !dimensions.lane_ids.is_empty()
            && dimensions.lane_ids.len() <= 256
            && dimensions.lane_ids.iter().collect::<HashSet<_>>().len()
                == dimensions.lane_ids.len()
            && dimensions
                .lane_ids
                .iter()
                .all(|lane| !lane.is_empty() && lane.encode_utf16().take(257).count() <= 256))
        .then_some((source, prepared))
    }

    /// Represent untouched prior observations without inventing current frame bytes.
    fn empty(camera_id: &str) -> Self {
        Self {
            camera_id: camera_id.to_owned(),
            disposition: "skipped".to_owned(),
            error: None,
            source: None,
            prepared: None,
            dimensions: None,
        }
    }

    /// Retain only the accepted prepared geometry and byte descriptors.
    fn wire(&self) -> Result<OpenaiDiagnosticImage, Error> {
        let shape = self.dimensions.as_ref();
        Ok(OpenaiDiagnosticImage {
            camera_id: self.camera_id.clone(),
            error: self.error.clone(),
            disposition: OpenaiDiagnosticImageDisposition::parse(&self.disposition)
                .ok_or(Error::Storage)?,
            source: self.source.as_ref().map(Artifact::wire).transpose()?,
            prepared: self.prepared.as_ref().map(Artifact::wire).transpose()?,
            width: shape.map(|shape| shape.width),
            height: shape.map(|shape| shape.height),
            source_width: shape.map(|shape| shape.source_width),
            source_height: shape.map(|shape| shape.source_height),
            source_lane_polygons: None,
            source_excluded_polygons: None,
            prepared_display: None,
            rotation_degrees: shape.map(|shape| shape.rotation_degrees),
            lane_ids: shape.map(|shape| shape.lane_ids.clone()),
            sections: shape
                .and_then(|shape| shape.sections.as_ref())
                .map(|sections| {
                    sections
                        .iter()
                        .map(|section| OpenaiCameraPreparedSection {
                            source_bounds: section.source_bounds,
                            packed_bounds: section.packed_bounds,
                            rotation_degrees: section.rotation_degrees,
                            lane_ids: section.lane_ids.clone(),
                        })
                        .collect()
                }),
        })
    }
}

impl Attempt {
    /// Expose validated result JSON without arbitrary provider errors or raw credentials.
    fn wire(&self) -> Result<OpenaiDiagnosticAttempt, Error> {
        Ok(OpenaiDiagnosticAttempt {
            attempt_id: self.attempt_id.clone(),
            kind: OpenaiDiagnosticAttemptKind::parse(&self.kind).ok_or(Error::Storage)?,
            camera_ids: self.camera_ids.clone(),
            status: OpenaiDiagnosticAttemptStatus::parse(&self.status).ok_or(Error::Storage)?,
            request: self.request.as_ref().map(Artifact::wire).transpose()?,
            response: self.response.as_ref().map(Artifact::wire).transpose()?,
            http_status: self.http_status.map(f64::from),
            results_json: self.results_json.clone(),
            error: self.error.clone(),
        })
    }
}

/// Generate a bounded opaque identifier without opening a new credential source.
fn identifier() -> Result<String, Error> {
    let mut bytes = [0_u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Storage)?;
    Ok(lower_hash(&bytes))
}

/// Reject all path syntax other than our fixed random identifier.
fn identifier_valid(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Refuse any storage path that resolves by symlink traversal or lacks private permissions.
fn require_directory(path: &Path) -> Result<(), Error> {
    let metadata = fs::symlink_metadata(path).map_err(|_| Error::Storage)?;
    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
        return Err(Error::Storage);
    }
    Ok(())
}

/// Remove only an expected diagnostic-owned directory and its opaque files.
fn remove_run(path: &Path) -> Result<(), Error> {
    require_directory(path)?;
    for entry in path.read_dir().map_err(|_| Error::Storage)? {
        let entry = entry.map_err(|_| Error::Storage)?;
        if !entry.file_name().to_str().is_some_and(identifier_valid) {
            return Err(Error::Storage);
        }
        fs::remove_file(entry.path()).map_err(|_| Error::Storage)?;
    }
    fs::remove_dir(path).map_err(|_| Error::Storage)
}

/// Open only private regular names and stop before exceeding the given size.
fn read_private(path: &Path, max: usize) -> Result<Vec<u8>, Error> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| Error::Storage)?;
    let metadata = file.metadata().map_err(|_| Error::Storage)?;
    if !metadata.is_file() || metadata.mode() & 0o077 != 0 || metadata.len() > max as u64 {
        return Err(Error::Storage);
    }
    let mut bytes = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Storage)?;
    if bytes.len() > max {
        return Err(Error::Storage);
    }
    Ok(bytes)
}

/// Create only new protected files and unlink partially written bytes after a failure.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| Error::Storage)?;
    if file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .is_err()
    {
        let _ = fs::remove_file(path);
        return Err(Error::Storage);
    }
    Ok(())
}

/// Use the wall clock shared by the manual round and its retained evidence.
pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Release only scratch owned by this test.
    struct Scratch(PathBuf);

    impl Scratch {
        /// Use a new disposable root name with no fixture credentials or production paths.
        fn root() -> Self {
            Self(std::env::temp_dir().join(identifier().expect("test directory identity")))
        }
    }

    impl Drop for Scratch {
        /// Reclaim only the exact diagnostic sandbox created by the test.
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Preserve a remote-unknown outcome across process loss and fence a retired generation.
    #[test]
    fn crash_recovery_does_not_replay_dispatched_requests() {
        let scratch = Scratch::root();
        let store = Store::open(&scratch.0).expect("private store");
        assert!(Store::open(&scratch.0).is_err());
        let (run, _) = store.begin().expect("new run");
        let attempt = store
            .begin_attempt(&run, vec!["9172".to_owned()])
            .expect("prepared request");
        let request = b"{\"input\":\"synthetic\"}";
        store
            .before_request(&run, &attempt, request)
            .expect("durably admitted send");
        let stored = store.run(&run.run_id).expect("read active run");
        let artifact = stored.attempts[0]
            .request
            .as_ref()
            .expect("request evidence")
            .artifact_id
            .clone();
        drop(store);
        let store = Store::open(&scratch.0).expect("recovered store");
        let stored = store.run(&run.run_id).expect("recovered old run");
        assert_eq!(
            stored.status,
            OpenaiDiagnosticRunSummaryStatus::OutcomeUnknown
        );
        assert_eq!(
            stored.attempts[0].status,
            OpenaiDiagnosticAttemptStatus::OutcomeUnknown
        );
        assert_eq!(
            store
                .artifact(&run.run_id, &artifact)
                .expect("request persists")
                .bytes,
            request
        );
        assert!(store.page(None, None).expect("page").active.is_none());
        assert_ne!(store.reset().expect("new generation"), run.generation);
        assert!(!store.current(&run));
        assert!(store.artifact(&run.run_id, &artifact).is_err());
    }

    /// Never treat an arbitrary existing nonempty directory as diagnostic-owned.
    #[test]
    fn refuses_an_unmarked_existing_directory() {
        let scratch = Scratch::root();
        DirBuilder::new()
            .mode(0o700)
            .create(&scratch.0)
            .expect("foreign directory");
        let sentinel = scratch.0.join(identifier().expect("foreign name"));
        write_private(&sentinel, b"foreign contents").expect("foreign bytes");
        assert!(Store::open(&scratch.0).is_err());
        assert_eq!(
            fs::read(sentinel).expect("unowned sentinel remains"),
            b"foreign contents"
        );
    }

    /// Enforce a caller-selected lower cap before any request artifact is written.
    #[test]
    fn lower_store_limit_is_reported_and_blocks_request_admission() {
        let scratch = Scratch::root();
        let limit = INDEX_LIMIT + FINALIZATION_RESERVE;
        let store = Store::open_with_limit(&scratch.0, limit).expect("bounded store");
        assert_eq!(store.page(None, None).expect("page").limit, limit);
        let (run, _) = store.begin().expect("run within metadata reserve");
        let attempt = store
            .begin_attempt(&run, vec!["9172".to_owned()])
            .expect("attempt metadata");
        assert_eq!(
            store.before_request(&run, &attempt, b"{}"),
            Err(Error::Capacity)
        );
        let stored = store.run(&run.run_id).expect("retained run");
        assert!(stored.attempts[0].request.is_none());
        drop(store);
        assert!(Store::open_with_limit(&scratch.0, INDEX_LIMIT).is_err());
    }

    /// Describe one inert prepared pair with stable bytes across retained run aliases.
    fn trial_frame(identity: usize) -> Frame {
        Frame {
            source: format!("synthetic source {identity}").into(),
            content_type: "image/jpeg",
            frame_token: String::new(),
            frame_updated_at_ms: None,
            prepared: serde_json::json!({
                "imageBase64": STANDARD.encode(b"synthetic prepared"),
                "width": 20,
                "height": 10,
                "sourceWidth": 20,
                "sourceHeight": 10,
                "rotationDegrees": 0,
                "laneIds": ["test-lane"],
            }),
        }
    }

    /// Build compact historical metadata without writing synthetic photo archives.
    fn archived_trial_run(ordinal: usize, status: &str, identities: &[usize]) -> Run {
        let mut run = Run {
            run_id: format!("{ordinal:032x}"),
            started_at: ordinal as i64,
            completed_at: Some(ordinal as i64 + 1),
            status: status.to_owned(),
            error: None,
            images: vec![],
            attempts: vec![],
            state_json: None,
        };
        // each retained round has the same eight camera positions but different evidence
        for (camera, identity) in identities.iter().enumerate() {
            let mut image = Image::empty(&(camera + 1).to_string());
            let frame = trial_frame(*identity);
            image.source = Some(Artifact {
                artifact_id: format!("{:032x}", camera * 2),
                kind: "source".to_owned(),
                content_type: frame.content_type.to_owned(),
                size: frame.source.len(),
                sha256: lower_hash(&Sha256::digest(&frame.source)),
            });
            image.prepared = Some(Artifact {
                artifact_id: format!("{:032x}", camera * 2 + 1),
                kind: "prepared".to_owned(),
                content_type: "image/png".to_owned(),
                size: b"synthetic prepared".len(),
                sha256: lower_hash(&Sha256::digest(b"synthetic prepared")),
            });
            image.dimensions = Some(Prepared {
                width: 20.0,
                height: 10.0,
                source_width: 20.0,
                source_height: 10.0,
                rotation_degrees: 0.0,
                lane_ids: vec!["test-lane".to_owned()],
                sections: None,
            });
            image.disposition = "prepared".to_owned();
            run.images.push(image);
        }
        run
    }

    /// Reserve slots before a new paired image can be committed or used for inference.
    #[test]
    fn trial_rejects_one_new_pair_at_capacity_without_discarding_retained_pairs() {
        let scratch = Scratch::root();
        let store = Store::open_trial(&scratch.0, 480 * 1024 * 1024).expect("trial store");
        {
            let mut index = store.locked().expect("fixture index");
            let count = TRIAL_REVIEW_FRAME_LIMIT / 8;
            // create exactly the permitted unique pairs across reviewable terminal statuses
            for round in 0..count {
                let identities: Vec<_> = (round * 8..round * 8 + 8).collect();
                index.runs.push(archived_trial_run(
                    round,
                    ["completed", "partial", "failed"][round % 3],
                    &identities,
                ));
            }
            index
                .runs
                .push(archived_trial_run(count, "completed", &[0]));
            index
                .runs
                .push(archived_trial_run(count + 1, "cancelled", &[9001]));
            index
                .runs
                .push(archived_trial_run(count + 2, "interrupted", &[9002]));
            let mut invalid = archived_trial_run(count + 3, "completed", &[9003]);
            invalid.images[0]
                .dimensions
                .as_mut()
                .expect("dimensions")
                .width = 0.0;
            index.runs.push(invalid);
            store
                .commit(&index)
                .expect("capacity includes only unique reviewable pairs");
        }
        let (run, _) = store
            .begin()
            .expect("a duplicate-only round is still admissible");
        store
            .image(&run, "1", Some(&trial_frame(0)))
            .expect("already counted across run aliases");
        let before = fs::read(scratch.0.join(INDEX)).expect("committed index");
        assert_eq!(
            store.image(&run, "2", Some(&trial_frame(9004))),
            Err(Error::Capacity)
        );
        assert_eq!(
            fs::read(scratch.0.join(INDEX)).expect("unchanged index"),
            before
        );
        assert_eq!(
            fs::read_dir(scratch.0.join(&run.run_id))
                .expect("retained files")
                .count(),
            2
        );
        store
            .finish(&run, Some("Trial capacity reached"), false)
            .expect("settle without the rejected pair");
        let retained = store
            .run(&run.run_id)
            .expect("retained failed run remains reviewable");
        assert_eq!(retained.status, OpenaiDiagnosticRunSummaryStatus::Failed);
        assert_eq!(retained.images.len(), 1);
        assert_eq!(retained.images[0].camera_id, "1");
        let mut index = store.locked().expect("fixture index");
        let legacy = archived_trial_run(TRIAL_REVIEW_FRAME_LIMIT / 8 + 4, "completed", &[9004]);
        let legacy_id = legacy.run_id.clone();
        index.runs.push(legacy);
        store
            .write_index(&index, store.limit, 0)
            .expect("legacy producer did not bound the review namespace");
        drop(index);
        drop(store);
        let old = Store::open_trial(&scratch.0, 480 * 1024 * 1024)
            .expect("old evidence remains readable");
        assert_eq!(
            old.run(&legacy_id)
                .expect("legacy image remains indexed")
                .images
                .len(),
            1
        );
        assert!(matches!(old.begin(), Err(Error::Capacity)));
    }

    /// Charge index metadata as well as artifacts against the space left after reserving reviews.
    #[test]
    fn trial_reserves_review_bytes_without_hiding_legacy_history() {
        let scratch = Scratch::root();
        let limit = INDEX_LIMIT + FINALIZATION_RESERVE + TRIAL_REVIEW_RESERVE;
        let store = Store::open_trial(&scratch.0, limit).expect("trial store");
        let mut run = archived_trial_run(1, "completed", &[0]);
        let folder = scratch.0.join(&run.run_id);
        DirBuilder::new()
            .mode(0o700)
            .create(&folder)
            .expect("fixture run folder");
        run.images[0].source.as_mut().expect("source").size = INDEX_LIMIT;
        let mut index = store.locked().expect("fixture index");
        index.runs.push(run);
        let index_bytes = serde_json::to_vec(&*index).expect("index bytes").len();
        let overage = store.write_limit - index.bytes() - index_bytes;
        index.runs[0].images[0]
            .source
            .as_mut()
            .expect("source")
            .size += overage;
        assert_eq!(
            index.bytes() + serde_json::to_vec(&*index).expect("index bytes").len(),
            store.write_limit
        );
        store.commit(&index).expect("at trial write capacity");
        index.runs[0].status = "running".to_owned();
        assert_eq!(store.commit(&index), Err(Error::Capacity));
        index.runs[0].status = "completed".to_owned();
        index.runs[0].images[0]
            .source
            .as_mut()
            .expect("source")
            .size += 1;
        assert_eq!(store.commit(&index), Err(Error::Capacity));
        // simulate bytes a legacy producer could retain before the review reserve existed
        store
            .write_index(&index, limit, 0)
            .expect("legacy history fits manifest cap");
        drop(index);
        drop(store);
        let store = Store::open_trial(&scratch.0, limit).expect("legacy history still readable");
        let page = store.page(None, None).expect("legacy history page");
        assert_eq!(page.limit, limit);
        assert_eq!(page.bytes, limit - TRIAL_REVIEW_RESERVE + 1);
        assert_eq!(page.runs.len(), 1);
        assert!(matches!(store.begin(), Err(Error::Capacity)));
    }
}
