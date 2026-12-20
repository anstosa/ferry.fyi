//! Preserve independent human labels beside immutable completed-trial evidence.

use super::*;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Label {
    lane_id: String,
    human_occupancy: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    generation: String,
    run_id: String,
    camera_id: String,
    source_sha256: String,
    prepared_sha256: String,
    labels: Vec<Label>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Frame {
    generation: String,
    run_id: String,
    camera_id: String,
    source_sha256: String,
    prepared_sha256: String,
    labels: Vec<Label>,
    run_started_at: i64,
    reviewed_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameIdentity<'a> {
    generation: &'a str,
    run_id: &'a str,
    camera_id: &'a str,
    source_sha256: &'a str,
    prepared_sha256: &'a str,
}

impl FrameIdentity<'_> {
    /// derive the cross-runtime key without weighting run aliases
    fn key(&self) -> Result<String, Error> {
        let bytes = serde_json::to_vec(&(
            self.generation,
            self.camera_id,
            self.source_sha256,
            self.prepared_sha256,
        ))
        .map_err(|_| Error::Storage)?;
        Ok(lower_hash(&Sha256::digest(bytes)))
    }
}

impl Request {
    /// retain only the evidence locator fields used for the shared frame key
    fn key(&self) -> Result<String, Error> {
        FrameIdentity {
            generation: &self.generation,
            run_id: &self.run_id,
            camera_id: &self.camera_id,
            source_sha256: &self.source_sha256,
            prepared_sha256: &self.prepared_sha256,
        }
        .key()
    }
}

impl Frame {
    /// revalidate persisted provenance through the same frozen identity boundary
    fn request(&self) -> Request {
        Request {
            generation: self.generation.clone(),
            run_id: self.run_id.clone(),
            camera_id: self.camera_id.clone(),
            source_sha256: self.source_sha256.clone(),
            prepared_sha256: self.prepared_sha256.clone(),
            labels: self.labels.clone(),
        }
    }
}

impl Store {
    /// read authoritative labels and unreviewed exact pairs without returning predictions
    pub(crate) fn trial_reviews(&self) -> Result<Value, Error> {
        let index = self.locked()?;
        let (root, limit) = self.review_root()?;
        let mut unreviewed = allowed_frames(&index, limit)?;
        let mut frames = Vec::new();
        // an untouched trial has no review directory yet
        let entries = match root.read_dir() {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(review_response(&index.generation, frames, unreviewed));
            }
            Err(_) => return Err(Error::Storage),
        };
        require_directory(&root)?;
        // admit only known immutable frame records and interrupted unpublished temporaries
        for (position, entry) in entries.enumerate() {
            let entry = entry.map_err(|_| Error::Storage)?;
            // unexpected remnants cannot turn a bounded review read into an unbounded scan
            if position >= 2 * TRIAL_REVIEW_FRAME_LIMIT
                || !entry.file_type().map_err(|_| Error::Storage)?.is_file()
            {
                return Err(Error::Storage);
            }
            let name = entry.file_name();
            let name = name.to_str().ok_or(Error::Storage)?;
            // unpublished crash remnants never become human labels
            if name.strip_prefix(".pending-").is_some_and(identifier_valid) {
                continue;
            }
            let key = name
                .strip_suffix(".json")
                .filter(|key| unreviewed.contains_key(*key))
                .ok_or(Error::Storage)?;
            let frame = read_frame(&entry.path(), &index, key)?;
            frames.push(frame);
            unreviewed.remove(key);
        }
        // another writer may have linked a complete record before syncing its directory
        File::open(&root)
            .and_then(|directory| directory.sync_all())
            .map_err(|_| Error::Storage)?;
        frames.sort_unstable_by(|a, b| {
            (&a.run_started_at, &a.camera_id, &a.prepared_sha256).cmp(&(
                &b.run_started_at,
                &b.camera_id,
                &b.prepared_sha256,
            ))
        });
        Ok(review_response(&index.generation, frames, unreviewed))
    }

    /// publish the first complete blind review atomically and acknowledge durable retries
    pub(crate) fn save_trial_review(&self, value: Value) -> Result<Value, Error> {
        // reject oversized bodies before allocating a second decoded request
        if serde_json::to_vec(&value)
            .map_err(|_| Error::ReviewInvalid)?
            .len()
            > 64 * 1024
        {
            return Err(Error::ReviewInvalid);
        }
        let request: Request = serde_json::from_value(value).map_err(|_| Error::ReviewInvalid)?;
        let index = self.locked()?;
        let (root, limit) = self.review_root()?;
        let (run, image, labels) = validate_request(&index, &request)?;
        let key = request.key()?;
        allowed_frames(&index, limit)?;
        // a valid manifest alone does not prove that the exact pixels remain readable
        for artifact in image.source.iter().chain(image.prepared.iter()) {
            let bytes = read_private(
                &self.root.join(&run.run_id).join(&artifact.artifact_id),
                artifact.size,
            )?;
            if bytes.len() != artifact.size
                || lower_hash(&Sha256::digest(&bytes)) != artifact.sha256
            {
                return Err(Error::Storage);
            }
        }
        let frame = Frame {
            generation: request.generation,
            run_id: request.run_id,
            camera_id: request.camera_id,
            source_sha256: request.source_sha256,
            prepared_sha256: request.prepared_sha256,
            labels,
            run_started_at: run.started_at,
            reviewed_at: super::super::camera_crop_http::iso8601_now(),
        };
        let bytes = serde_json::to_vec(&frame).map_err(|_| Error::Storage)?;
        // bound every immutable file so all admissible keys have a fixed maximum footprint
        if bytes.len() > TRIAL_REVIEW_RECORD_LIMIT {
            return Err(Error::Capacity);
        }
        // create only this trial's fixed private metadata directory
        match DirBuilder::new().mode(0o700).create(&root) {
            Ok(()) => File::open(root.parent().ok_or(Error::Storage)?)
                .and_then(|parent| parent.sync_all())
                .map_err(|_| Error::Storage)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(Error::Storage),
        }
        require_directory(&root)?;
        let target = root.join(format!("{key}.json"));
        let pending = root.join(format!(".pending-{}", identifier()?));
        write_private(&pending, &bytes)?;
        // hard-link publication exposes complete bytes without replacing another browser's labels
        let published = fs::hard_link(&pending, &target);
        let cleanup = fs::remove_file(&pending);
        // every acknowledged write includes the directory entry, including idempotent retries
        if cleanup.is_err()
            || File::open(&root)
                .and_then(|directory| directory.sync_all())
                .is_err()
        {
            return Err(Error::Storage);
        }
        // another backend may have won publication for the same immutable frame
        match published {
            Ok(()) => serde_json::to_value(frame).map_err(|_| Error::Storage),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let existing = read_frame(&target, &index, &key)?;
                if existing.labels != frame.labels {
                    return Err(Error::ReviewConflict);
                }
                serde_json::to_value(existing).map_err(|_| Error::Storage)
            }
            Err(_) => Err(Error::Storage),
        }
    }

    /// keep review writes outside ongoing inference and inside the approved private trial
    fn review_root(&self) -> Result<(PathBuf, usize), Error> {
        use crate::camera_shadow_trial::{Error as TrialError, review_history_limit};

        let root = self.root.parent().ok_or(Error::Storage)?;
        require_directory(root)?;
        let limit = review_history_limit(root, now()).map_err(|error| match error {
            TrialError::Invalid => Error::ReviewConflict,
            _ => Error::Storage,
        })?;
        Ok((root.join("human-reviews"), limit))
    }
}

type ReviewFrames<'a> = HashMap<String, (i64, FrameIdentity<'a>)>;

/// bind the immutable review namespace to the total trial budget before allowing writes
fn allowed_frames(index: &Index, limit: usize) -> Result<ReviewFrames<'_>, Error> {
    let index_bytes = serde_json::to_vec(index).map_err(|_| Error::Storage)?.len();
    // legacy overfull archives still permit ordinary immutable diagnostic reads
    if index
        .bytes()
        .saturating_add(index_bytes)
        .saturating_add(TRIAL_REVIEW_RESERVE)
        > limit
    {
        return Err(Error::Storage);
    }
    let mut frames = ReviewFrames::new();
    let mut runs: Vec<_> = index.runs.iter().filter(|run| run.reviewable()).collect();
    runs.sort_unstable_by(|a, b| (b.started_at, &b.run_id).cmp(&(a.started_at, &a.run_id)));
    // visit newest runs first so each exact pair receives a deterministic representative
    for run in runs {
        // pair validation matches the producer's admission rules
        for image in &run.images {
            // no historical placeholder or unusable geometry gets a random ticket
            let Some((source, prepared)) = image.review_pair() else {
                continue;
            };
            let frame = FrameIdentity {
                generation: &index.generation,
                run_id: &run.run_id,
                camera_id: &image.camera_id,
                source_sha256: &source.sha256,
                prepared_sha256: &prepared.sha256,
            };
            frames
                .entry(frame.key()?)
                .or_insert((run.started_at, frame));
            // do not publish a biased subset when the archive cannot admit all pairs
            if frames.len() > TRIAL_REVIEW_FRAME_LIMIT {
                return Err(Error::Storage);
            }
        }
    }
    Ok(frames)
}

/// emit a stable inventory of unique unsaved frames without exposing review key internals
fn review_response(generation: &str, frames: Vec<Frame>, eligible: ReviewFrames<'_>) -> Value {
    let mut remaining: Vec<_> = eligible.into_values().collect();
    remaining.sort_unstable_by(|(a_time, a), (b_time, b)| {
        (b_time, b.run_id)
            .cmp(&(a_time, a.run_id))
            .then_with(|| a.camera_id.cmp(b.camera_id))
    });
    let unreviewed: Vec<_> = remaining.into_iter().map(|(_, frame)| frame).collect();
    json!({"generation":generation,"frames":frames,"unreviewedFrames":unreviewed})
}

/// match complete independent labels to the exact recorded camera, pixels and lane inventory
fn validate_request<'a>(
    index: &'a Index,
    request: &Request,
) -> Result<(&'a Run, &'a Image, Vec<Label>), Error> {
    // generation changes require an explicit reload instead of rebinding stale labels
    if request.generation != index.generation {
        return Err(Error::ReviewGeneration);
    }
    let run = index
        .find(&request.run_id)
        .map_err(|_| Error::ReviewInvalid)?;
    let image = run
        .images
        .iter()
        .find(|image| image.camera_id == request.camera_id)
        .ok_or(Error::ReviewInvalid)?;
    let lane_ids = &image
        .dimensions
        .as_ref()
        .ok_or(Error::ReviewInvalid)?
        .lane_ids;
    let (source, prepared) = image.review_pair().ok_or(Error::ReviewInvalid)?;
    // reject missing pixels, unfinished observations and partial or duplicate label sets
    if !run.reviewable()
        || source.sha256 != request.source_sha256
        || prepared.sha256 != request.prepared_sha256
        || request.labels.len() != lane_ids.len()
    {
        return Err(Error::ReviewInvalid);
    }
    let mut seen = HashSet::new();
    // never accept model-derived fields or invented occupancy classes as human ground truth
    for label in &request.labels {
        if !seen.insert(&label.lane_id)
            || !lane_ids.contains(&label.lane_id)
            || !matches!(
                label.human_occupancy.as_str(),
                "empty" | "low" | "high" | "full" | "unreadable"
            )
        {
            return Err(Error::ReviewInvalid);
        }
    }
    let labels = lane_ids
        .iter()
        .map(|lane| {
            request
                .labels
                .iter()
                .find(|label| &label.lane_id == lane)
                .cloned()
                .ok_or(Error::ReviewInvalid)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((run, image, labels))
}

/// distrust persisted metadata before rehydrating another browser's comparison view
fn read_frame(path: &Path, index: &Index, key: &str) -> Result<Frame, Error> {
    let frame: Frame = serde_json::from_slice(&read_private(path, TRIAL_REVIEW_RECORD_LIMIT)?)
        .map_err(|_| Error::Storage)?;
    let request = frame.request();
    let (run, _, labels) = validate_request(index, &request).map_err(|_| Error::Storage)?;
    // timestamps and canonical order are server-owned provenance, not editable labels
    if request.key()? != key
        || frame.run_started_at != run.started_at
        || frame.reviewed_at.len() != 24
        || !frame.reviewed_at.ends_with('Z')
        || frame.labels != labels
    {
        return Err(Error::Storage);
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_shadow_trial::{review_fixture_journal, review_fixture_manifest};

    const START: i64 = 1_700_000_100_000;

    struct Fixture {
        root: PathBuf,
        store: Store,
        request: Value,
    }

    impl Fixture {
        /// create only synthetic completed evidence in disposable private scratch
        fn new() -> Self {
            let root = std::env::temp_dir().join(identifier().expect("scratch identity"));
            DirBuilder::new()
                .mode(0o700)
                .create(&root)
                .expect("private root");
            let manifest = review_fixture_manifest(START);
            write_private(
                &root.join("trial-manifest.json"),
                &serde_json::to_vec(&manifest).expect("manifest bytes"),
            )
            .expect("manifest");
            write_private(
                &root.join("trial-journal.json"),
                &serde_json::to_vec(&review_fixture_journal(&manifest)).expect("journal bytes"),
            )
            .expect("journal");
            let store = Store::open(&root.join("history")).expect("store");
            let (handle, _) = store.begin().expect("run");
            let mut index = store.locked().expect("index");
            let run = &mut index.runs[0];
            let source = store
                .add_artifact(run, "source", "image/jpeg", b"synthetic source")
                .expect("source");
            let prepared = store
                .add_artifact(run, "prepared", "image/png", b"synthetic prepared")
                .expect("prepared");
            run.status = "completed".to_owned();
            run.started_at = START;
            run.completed_at = Some(START + 1_000);
            run.images.push(Image {
                camera_id: "9164".to_owned(),
                disposition: "submitted".to_owned(),
                error: None,
                source: Some(source.clone()),
                prepared: Some(prepared.clone()),
                dimensions: Some(Prepared {
                    width: 1.0,
                    height: 1.0,
                    source_width: 1.0,
                    source_height: 1.0,
                    rotation_degrees: 0.0,
                    lane_ids: vec!["lane-a".to_owned(), "lane-b".to_owned()],
                    sections: None,
                }),
            });
            store.commit(&index).expect("commit evidence");
            drop(index);
            let request = json!({"generation":handle.generation,"runId":handle.run_id,
                "cameraId":"9164","sourceSha256":source.sha256,"preparedSha256":prepared.sha256,
                "labels":[{"laneId":"lane-b","humanOccupancy":"unreadable"},
                    {"laneId":"lane-a","humanOccupancy":"low"}]});
            Self {
                root,
                store,
                request,
            }
        }
    }

    impl Drop for Fixture {
        /// remove only this test's synthetic tree
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// preserve blind labels across process reopen without changing image or model history
    #[test]
    fn reviews_are_durable_idempotent_and_immutable() {
        let mut fixture = Fixture::new();
        let index_before = fs::read(fixture.root.join("history/index.json")).expect("index bytes");
        assert_eq!(
            fixture.store.trial_reviews().expect("empty")["frames"],
            json!([])
        );
        let saved = fixture
            .store
            .save_trial_review(fixture.request.clone())
            .expect("saved");
        assert_eq!(saved["labels"][0]["laneId"], "lane-a");
        assert_eq!(
            fixture
                .store
                .save_trial_review(fixture.request.clone())
                .expect("retry"),
            saved
        );
        let mut conflict = fixture.request.clone();
        conflict["labels"][1]["humanOccupancy"] = json!("empty");
        assert_eq!(
            fixture.store.save_trial_review(conflict),
            Err(Error::ReviewConflict)
        );
        assert_eq!(
            fs::read(fixture.root.join("history/index.json")).expect("unchanged"),
            index_before
        );
        let replacement =
            Store::open(&fixture.root.join("other-history")).expect("temporary replacement");
        drop(std::mem::replace(&mut fixture.store, replacement));
        let reopened = Store::open(&fixture.root.join("history")).expect("reopened owner");
        let reviews = reopened.trial_reviews().expect("reloaded from disk");
        assert_eq!(reviews["frames"], json!([saved]));
    }

    /// reject stale identities and incomplete or forged blind labels before publication
    #[test]
    fn reviews_require_exact_frozen_frame_and_lane_identity() {
        let fixture = Fixture::new();
        let mut invalid = fixture.request.clone();
        invalid["generation"] = json!("0".repeat(32));
        assert_eq!(
            fixture.store.save_trial_review(invalid),
            Err(Error::ReviewGeneration)
        );
        // vary one untrusted boundary at a time
        for (key, value) in [
            ("sourceSha256", json!("0".repeat(64))),
            ("labels", json!([])),
            ("modelOccupancy", json!("empty")),
            (
                "labels",
                json!([
                {"laneId":"lane-a","humanOccupancy":"empty"},
                {"laneId":"lane-a","humanOccupancy":"low"}]),
            ),
        ] {
            let mut request = fixture.request.clone();
            request[key] = value;
            assert_eq!(
                fixture.store.save_trial_review(request),
                Err(Error::ReviewInvalid)
            );
        }
        assert_eq!(
            fixture.store.trial_reviews().expect("still empty")["frames"],
            json!([])
        );
    }

    /// refuse broken evidence and active experiments rather than recording misleading labels
    #[test]
    fn reviews_verify_artifacts_and_completed_trial_fence() {
        let fixture = Fixture::new();
        let index = fixture.store.locked().expect("index");
        let run = &index.runs[0];
        let source = run.images[0].source.as_ref().expect("source");
        fs::write(
            fixture
                .root
                .join("history")
                .join(&run.run_id)
                .join(&source.artifact_id),
            b"tampered",
        )
        .expect("tamper fixture");
        drop(index);
        assert_eq!(
            fixture.store.save_trial_review(fixture.request.clone()),
            Err(Error::Storage)
        );
        let mut active = review_fixture_journal(&review_fixture_manifest(START));
        active["status"] = json!("active");
        fs::write(
            fixture.root.join("trial-journal.json"),
            serde_json::to_vec(&active).expect("active fixture"),
        )
        .expect("active fixture");
        assert_eq!(
            fixture.store.save_trial_review(fixture.request.clone()),
            Err(Error::ReviewConflict)
        );
    }

    /// keep expired halted journals immutable even if a remote charge remains reserved
    #[test]
    fn halted_review_accepts_only_expired_valid_terminal_ledgers() {
        let fixture = Fixture::new();
        let manifest = review_fixture_manifest(START);
        let journal_file = fixture.root.join("trial-journal.json");
        let mut journal = review_fixture_journal(&manifest);
        journal["status"] = json!("halted");
        journal["lastSlotMs"] = json!(START);
        journal["ticks"] = json!([{
            "slotMs": START, "observedAtMs": START, "claimed": true,
            "completedAtMs": null, "outcome": null, "runId": fixture.request["runId"],
            "selectedCameraIds": ["9164"], "selectedTerminalIds": ["5"],
        }]);
        // use a complete durable journal for every recognized stop reason
        for (reason, reservation) in [
            ("operator_stop", Some("reserved")),
            ("deadline", Some("reserved")),
            ("storage_failure", Some("reserved")),
            ("configuration_mismatch", Some("reserved")),
            ("budget_exhausted", None),
            ("usage_invalid", Some("outcome_unknown")),
            ("provider_outcome_unknown", Some("outcome_unknown")),
            ("runtime_failure", Some("reserved")),
        ] {
            journal["haltReason"] = json!(reason);
            // an unresolved reservation keeps its full cost even in review mode
            if let Some(status) = reservation {
                journal["reservedNanoUsd"] = json!(550_000_000);
                journal["reservations"] = json!([{
                    "reservationId": "a".repeat(32), "slotMs": START,
                    "runId": fixture.request["runId"], "reservedAtMs": START,
                    "amountNanoUsd": 550_000_000, "status": status,
                    "actualNanoUsd": null, "settledAtMs": null,
                }]);
            } else {
                journal["reservedNanoUsd"] = json!(0);
                journal["reservations"] = json!([]);
            }
            let bytes = serde_json::to_vec(&journal).expect("halted fixture");
            fs::write(&journal_file, &bytes).expect("halted journal");
            fixture.store.trial_reviews().expect("expired halted trial");
            fixture
                .store
                .save_trial_review(fixture.request.clone())
                .expect("save or retry");
            assert_eq!(fs::read(&journal_file).expect("journal"), bytes);
        }
        journal["haltReason"] = json!("unknown_halt");
        fs::write(
            &journal_file,
            serde_json::to_vec(&journal).expect("invalid halt"),
        )
        .expect("journal");
        assert_eq!(fixture.store.trial_reviews(), Err(Error::ReviewConflict));
        journal["haltReason"] = json!("operator_stop");
        journal["reservedNanoUsd"] = json!(0);
        fs::write(
            &journal_file,
            serde_json::to_vec(&journal).expect("mismatched counter"),
        )
        .expect("journal");
        assert_eq!(fixture.store.trial_reviews(), Err(Error::Storage));

        let later = review_fixture_manifest((now() / 300_000) * 300_000);
        fs::write(
            fixture.root.join("trial-manifest.json"),
            serde_json::to_vec(&later).expect("unexpired fixture"),
        )
        .expect("manifest");
        fs::write(
            &journal_file,
            serde_json::to_vec(&review_fixture_journal(&later)).expect("early completed fixture"),
        )
        .expect("journal");
        assert_eq!(fixture.store.trial_reviews(), Err(Error::ReviewConflict));
    }

    /// exact aliases receive one ticket while a distinct source remains independently reviewable
    #[test]
    fn canonical_unreviewed_pairs_exclude_saved_aliases_and_ineligible_runs() {
        let fixture = Fixture::new();
        let mut index = fixture.store.locked().expect("index");
        let mut alias = index.runs[0].clone();
        alias.run_id = "a".repeat(32);
        alias.started_at += 300_000;
        alias.completed_at = Some(alias.started_at + 1_000);
        let mut distinct = index.runs[0].clone();
        distinct.run_id = "b".repeat(32);
        distinct.images[0].source.as_mut().expect("source").sha256 = "b".repeat(64);
        let mut interrupted = alias.clone();
        interrupted.run_id = "c".repeat(32);
        interrupted.status = "interrupted".to_owned();
        let mut unavailable = alias.clone();
        unavailable.run_id = "d".repeat(32);
        unavailable.images[0]
            .dimensions
            .as_mut()
            .expect("dimensions")
            .width = 0.0;
        index
            .runs
            .extend([alias, distinct, interrupted, unavailable]);
        drop(index);

        let reviews = fixture.store.trial_reviews().expect("exact pair inventory");
        let unreviewed = reviews["unreviewedFrames"].as_array().expect("inventory");
        assert_eq!(unreviewed.len(), 2);
        assert_eq!(unreviewed[0]["runId"], "a".repeat(32));
        assert_eq!(unreviewed[1]["runId"], "b".repeat(32));
        fixture
            .store
            .save_trial_review(fixture.request.clone())
            .expect("save older alias");
        assert_eq!(
            fixture.store.trial_reviews().expect("remaining pairs")["unreviewedFrames"],
            json!([unreviewed[1]])
        );
    }

    /// gate the complete review namespace and byte reserve without truncating the candidate pool
    #[test]
    fn review_capacity_refuses_extra_pairs_and_a_missing_byte_of_reserve() {
        let fixture = Fixture::new();
        let mut index = fixture.store.locked().expect("index");
        let seed = index.runs[0].clone();
        // model the bounded producer with eight camera records per retained run
        for offset in (1..TRIAL_REVIEW_FRAME_LIMIT).step_by(8) {
            let mut run = seed.clone();
            run.run_id = format!("{offset:032x}");
            run.images.clear();
            // create distinct source digests without allocating any image bytes
            for position in offset..(offset + 8).min(TRIAL_REVIEW_FRAME_LIMIT) {
                let mut image = seed.images[0].clone();
                image.camera_id = (9161 + position % 8).to_string();
                image.source.as_mut().expect("source").sha256 = format!("{position:064x}");
                run.images.push(image);
            }
            index.runs.push(run);
        }
        let limit = index.bytes()
            + serde_json::to_vec(&*index).expect("index bytes").len()
            + TRIAL_REVIEW_RESERVE;
        assert_eq!(
            allowed_frames(&index, limit)
                .expect("full admissible inventory")
                .len(),
            TRIAL_REVIEW_FRAME_LIMIT
        );
        assert!(matches!(
            allowed_frames(&index, limit - 1),
            Err(Error::Storage)
        ));
        let mut excess = seed;
        excess.run_id = "c".repeat(32);
        excess.images[0].source.as_mut().expect("source").sha256 = "c".repeat(64);
        index.runs.push(excess);
        assert!(matches!(
            allowed_frames(&index, STORE_LIMIT),
            Err(Error::Storage)
        ));
        drop(index);
        assert_eq!(fixture.store.trial_reviews(), Err(Error::Storage));
    }

    /// make skipped camera rows invisible to automatic frame selection
    #[test]
    fn idle_runs_have_zero_retained_image_count() {
        let fixture = Fixture::new();
        let mut index = fixture.store.locked().expect("index");
        let generation = index.generation.clone();
        let run = &mut index.runs[0];
        run.images[0].source = None;
        run.images[0].prepared = None;
        run.images[0].disposition = "skipped".to_owned();
        assert_eq!(run.summary(&generation).expect("summary").image_count, 0.0);
    }
}
