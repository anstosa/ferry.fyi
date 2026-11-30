//! Persist OpenAI round metadata without any credentials, frame bytes, or unsanitized errors.

use super::postgres::{Pool, ReadinessDatabase};
use bytes::{BufMut, BytesMut};
use ferry_application::{
    api::admin_openai_camera::{
        OpenaiCameraCachedJsonValue as AdminJson, OpenaiCameraPipelineState,
    },
    jobs::{
        openai_camera_lane::{
            OpenaiCameraLaneImageResult as ResultImage, OpenaiCameraOccupancy as Occupancy,
            OpenaiCameraPhysicalLaneResult, OpenaiCameraSectionResult,
        },
        openai_camera_round::{
            OpenaiCameraCoverage, OpenaiCameraFreshness, OpenaiCameraObservationError,
            OpenaiCameraRoundObservation, OpenaiCameraRoundState, OpenaiCameraRoundTerminalState,
        },
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Duration,
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::types::{FromSql, IsNull, ToSql, Type, to_sql_checked};

const READ: &str = r#"SELECT "state" FROM "OpenaiCameraPipelineStates" WHERE "key" = 'default'"#;
const LOCK: &str =
    r#"SELECT "state" FROM "OpenaiCameraPipelineStates" WHERE "key" = 'default' FOR UPDATE"#;
const INIT: &str = r#"INSERT INTO "OpenaiCameraPipelineStates" ("key","state","createdAt","updatedAt") VALUES ('default',$1,NOW(),NOW()) ON CONFLICT ("key") DO NOTHING"#;
const CLAIM: &str = r#"UPDATE "OpenaiCameraPipelineStates" SET "state"=$1, "updatedAt"=NOW() WHERE "key"='default'"#;
const SAVE: &str = r#"UPDATE "OpenaiCameraPipelineStates" SET "state"=$1, "updatedAt"=NOW() WHERE "key"='default' AND "state"->>'lastStartedSlot'=CAST($2::bigint AS text)"#;
const TIMEOUT: Duration = Duration::from_secs(4);
const MAX_STATE_BYTES: usize = 4 * 1024 * 1024;

pub(super) type State = OpenaiCameraRoundState<ResultImage>;

#[derive(Clone, Copy, Debug)]
pub(super) enum Error {
    Projection,
    Store,
    OwnerLost,
}

/// Use only the existing one-row pipeline store and its slot compare-and-update.
pub(super) struct Database(Arc<Pool>);

impl Database {
    /// Allocate bounded sessions for production state and status reads.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self(Arc::new(database.pool(2)))
    }

    /// Read the current detached on-disk snapshot without claiming a slot.
    pub(super) async fn read(&self) -> Result<State, Error> {
        let deadline = Instant::now() + TIMEOUT;
        let lease = timeout_at(deadline, self.0.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(Error::Store)?;
        let row = lease
            .bounded(deadline, lease.client().query_opt(READ, &[]))
            .await
            .map_err(|_| Error::Store)?;
        self.0.release(lease);
        match row {
            None => Ok(State::default()),
            Some(row) => row
                .try_get::<_, StateJson>(0)
                .map_err(|_| Error::Projection)?
                .0
                .into_state(),
        }
    }

    /// Project only revalidated cache metadata for the authorized admin status route.
    pub(super) async fn admin_state(&self) -> Result<OpenaiCameraPipelineState, Error> {
        let state = self.read().await?;
        let wire = StateWire::from_state(&state);
        let encoded = serde_json::to_value(wire).map_err(|_| Error::Projection)?;
        let AdminJson::Object(fields) = admin_value(encoded)? else {
            return Err(Error::Projection);
        };
        Ok(OpenaiCameraPipelineState { fields })
    }

    /// Claim only a new slot under a physical row lock before any provider call.
    pub(super) async fn claim(
        &self,
        slot: i64,
        current: impl Fn() -> bool,
    ) -> Result<Option<State>, Error> {
        let deadline = Instant::now() + TIMEOUT;
        let lease = timeout_at(deadline, self.0.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(Error::Store)?;
        let client = lease.client();
        // reject a cancelled slot before using its durable transaction
        if !current() {
            return Err(Error::OwnerLost);
        }
        lease
            .bounded(deadline, client.batch_execute("BEGIN"))
            .await
            .map_err(|_| Error::Store)?;
        let result = async {
            let empty = StateJson(StateWire::from_state(&State::default()));
            lease
                .bounded(deadline, client.execute(INIT, &[&empty]))
                .await
                .map_err(|_| Error::Store)?;
            let row = lease
                .bounded(deadline, client.query_one(LOCK, &[]))
                .await
                .map_err(|_| Error::Store)?;
            let mut state = row
                .try_get::<_, StateJson>(0)
                .map_err(|_| Error::Projection)?
                .0
                .into_state()?;
            // never transfer the same or older slot outside the locked row
            if state
                .last_started_slot_ms
                .is_some_and(|prior| prior >= slot)
            {
                return Ok(None);
            }
            if !current() {
                return Err(Error::OwnerLost);
            }
            state.last_started_slot_ms = Some(slot);
            let encoded = StateJson(StateWire::from_state(&state));
            let updated = lease
                .bounded(deadline, client.execute(CLAIM, &[&encoded]))
                .await
                .map_err(|_| Error::Store)?;
            if updated != 1 || !current() {
                return Err(Error::OwnerLost);
            }
            Ok(Some(state))
        }
        .await;
        let command = if result.is_ok() { "COMMIT" } else { "ROLLBACK" };
        lease
            .bounded(deadline, client.batch_execute(command))
            .await
            .map_err(|_| Error::Store)?;
        self.0.release(lease);
        result
    }

    /// Commit only while the original claimed slot still owns the row.
    pub(super) async fn save(
        &self,
        state: &State,
        current: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let slot = state.last_started_slot_ms.ok_or(Error::Projection)?;
        let deadline = Instant::now() + TIMEOUT;
        let lease = timeout_at(deadline, self.0.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(Error::Store)?;
        let encoded = StateJson(StateWire::from_state(state));
        let client = lease.client();
        // do not issue a stale write from work whose socket outlived its scheduler
        if !current() {
            return Err(Error::OwnerLost);
        }
        let affected = lease
            .bounded(deadline, client.execute(SAVE, &[&encoded, &slot]))
            .await
            .map_err(|_| Error::Store)?;
        self.0.release(lease);
        (affected == 1 && current())
            .then_some(())
            .ok_or(Error::OwnerLost)
    }

    /// Quiesce the independent database pool after the pipeline owner drains.
    pub(super) async fn close(&self) {
        self.0.close().await;
    }
}

/// Encode derived state for the isolated diagnostic store without using PostgreSQL.
pub(super) fn encode(state: &State) -> Result<String, Error> {
    serde_json::to_string(&StateWire::from_state(state)).map_err(|_| Error::Projection)
}

/// Recover only validated metadata before the next isolated run.
pub(super) fn decode(state_json: &str) -> Result<State, Error> {
    serde_json::from_str::<StateWire>(state_json)
        .map_err(|_| Error::Projection)?
        .into_state()
}

/// Encode only exact provider classifications in submission order.
pub(super) fn encode_results(
    results: &[ferry_application::jobs::openai_camera_round::OpenaiCameraClassification<
        ResultImage,
    >],
) -> Result<String, Error> {
    let images: Vec<_> = results
        .iter()
        .map(|entry| image_wire(&entry.result))
        .collect();
    serde_json::to_string(&images).map_err(|_| Error::Projection)
}

/// Retain only complete checked JSON values while switching to the route wire type.
fn admin_value(value: serde_json::Value) -> Result<AdminJson, Error> {
    use serde_json::Value::*;
    Ok(match value {
        Null => AdminJson::Null,
        Bool(value) => AdminJson::Boolean(value),
        Number(value) => AdminJson::Number(value.as_f64().ok_or(Error::Projection)?),
        String(value) => AdminJson::String(value),
        Array(values) => AdminJson::Array(
            values
                .into_iter()
                .map(admin_value)
                .collect::<Result<_, _>>()?,
        ),
        Object(values) => AdminJson::Object(
            values
                .into_iter()
                .map(|(key, value)| Ok((key, admin_value(value)?)))
                .collect::<Result<_, Error>>()?,
        ),
    })
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum OccupancyWire {
    Empty,
    Low,
    High,
    Full,
}

impl From<Occupancy> for OccupancyWire {
    /// Encode only the documented coarse occupancy names.
    fn from(value: Occupancy) -> Self {
        match value {
            Occupancy::Empty => Self::Empty,
            Occupancy::Low => Self::Low,
            Occupancy::High => Self::High,
            Occupancy::Full => Self::Full,
        }
    }
}

impl From<OccupancyWire> for Occupancy {
    /// Decode only the closed persisted occupancy vocabulary.
    fn from(value: OccupancyWire) -> Self {
        match value {
            OccupancyWire::Empty => Self::Empty,
            OccupancyWire::Low => Self::Low,
            OccupancyWire::High => Self::High,
            OccupancyWire::Full => Self::Full,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StateWire {
    version: u8,
    last_started_slot: Option<i64>,
    last_completed_at: Option<i64>,
    cameras: BTreeMap<String, CameraWire>,
    terminals: BTreeMap<String, TerminalWire>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CameraWire {
    camera_id: String,
    checked_at: i64,
    inferred_at: Option<i64>,
    frame_updated_at: Option<i64>,
    frame_unchanged_since: i64,
    frame_token: String,
    fingerprint: Option<String>,
    inference_key: Option<String>,
    last_submitted_slot: Option<i64>,
    result: Option<ImageWire>,
    lanes: Vec<LaneWire>,
    error: Option<String>,
    freshness: String,
    reused: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TerminalWire {
    last_checked_at: i64,
    last_full_scan_at: Option<i64>,
    next_check_at: i64,
    tail_camera_id: Option<String>,
    stable_rounds: u64,
    uncertain: bool,
    coverage: String,
    covered_camera_ids: Vec<String>,
    errors: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ImageWire {
    camera_id: String,
    visibility_problems: bool,
    lanes: Vec<SectionWire>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SectionWire {
    camera_id: String,
    lane_id: String,
    occupancy_state: Option<OccupancyWire>,
    passing: Option<bool>,
    skipped_due_to_visibility: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LaneWire {
    camera_id: String,
    lane_id: String,
    occupancy_state: Option<OccupancyWire>,
    section_ids: Vec<String>,
    skipped_due_to_visibility: bool,
}

impl StateWire {
    /// Project only the existing version-one JSON fields for durable storage.
    fn from_state(state: &State) -> Self {
        Self {
            version: 1,
            last_started_slot: state.last_started_slot_ms,
            last_completed_at: state.last_completed_at_ms,
            cameras: state
                .cameras
                .iter()
                .map(|(id, camera)| (id.clone(), CameraWire::from_observation(id, camera)))
                .collect(),
            terminals: state
                .terminals
                .iter()
                .map(|(id, terminal)| {
                    (
                        id.clone(),
                        TerminalWire {
                            last_checked_at: terminal.last_checked_at_ms,
                            last_full_scan_at: terminal.last_full_scan_at_ms,
                            next_check_at: terminal.next_check_at_ms,
                            tail_camera_id: terminal.tail_camera_id.clone(),
                            stable_rounds: terminal.stable_rounds,
                            uncertain: terminal.uncertain,
                            coverage: match terminal.coverage {
                                OpenaiCameraCoverage::Full => "full".to_owned(),
                                OpenaiCameraCoverage::TailSearch => "tail-search".to_owned(),
                            },
                            covered_camera_ids: terminal.covered_camera_ids.clone(),
                            errors: terminal.errors.clone(),
                        },
                    )
                })
                .collect(),
        }
    }

    /// Hydrate detached, bounded state without accepting arbitrary legacy JSON.
    fn into_state(self) -> Result<State, Error> {
        // bound durable state before taking any camera or provider custody
        if self.version != 1
            || self.cameras.len() > 128
            || self.terminals.len() > 64
            || !timestamps([self.last_started_slot, self.last_completed_at])
        {
            return Err(Error::Projection);
        }
        let cameras = self
            .cameras
            .into_iter()
            .map(|(id, observation)| {
                // prevent one corrupted row from borrowing a sibling camera classification
                if id != observation.camera_id {
                    return Err(Error::Projection);
                }
                Ok((id, observation.into_observation()?))
            })
            .collect::<Result<HashMap<_, _>, _>>()?;
        let terminals = self
            .terminals
            .into_iter()
            .map(|(id, terminal)| {
                if !timestamps([
                    Some(terminal.last_checked_at),
                    terminal.last_full_scan_at,
                    Some(terminal.next_check_at),
                ]) || terminal.covered_camera_ids.len() > 128
                    || terminal.errors.len() > 128
                {
                    return Err(Error::Projection);
                }
                let coverage = match terminal.coverage.as_str() {
                    "full" => OpenaiCameraCoverage::Full,
                    "tail-search" => OpenaiCameraCoverage::TailSearch,
                    _ => return Err(Error::Projection),
                };
                Ok((
                    id,
                    OpenaiCameraRoundTerminalState {
                        coverage,
                        covered_camera_ids: terminal.covered_camera_ids,
                        errors: terminal.errors,
                        last_checked_at_ms: terminal.last_checked_at,
                        last_full_scan_at_ms: terminal.last_full_scan_at,
                        next_check_at_ms: terminal.next_check_at,
                        stable_rounds: terminal.stable_rounds,
                        tail_camera_id: terminal.tail_camera_id,
                        uncertain: terminal.uncertain,
                    },
                ))
            })
            .collect::<Result<HashMap<_, _>, _>>()?;
        Ok(State {
            cameras,
            last_started_slot_ms: self.last_started_slot,
            last_completed_at_ms: self.last_completed_at,
            terminals,
        })
    }
}

/// Reuse the exact provider field projection for durable state and diagnostic JSON.
fn image_wire(image: &ResultImage) -> ImageWire {
    ImageWire {
        camera_id: image.camera_id.clone(),
        visibility_problems: image.visibility_problems,
        lanes: image
            .lanes
            .iter()
            .map(|lane| SectionWire {
                camera_id: lane.camera_id.clone(),
                lane_id: lane.lane_id.clone(),
                occupancy_state: lane.occupancy_state.map(Into::into),
                passing: lane.passing,
                skipped_due_to_visibility: lane.skipped_due_to_visibility,
            })
            .collect(),
    }
}

impl CameraWire {
    /// Copy only immutable observation proofs and classifications, never frame payloads.
    fn from_observation(id: &str, value: &OpenaiCameraRoundObservation<ResultImage>) -> Self {
        Self {
            camera_id: id.to_owned(),
            checked_at: value.checked_at_ms,
            inferred_at: value.inferred_at_ms,
            frame_updated_at: value.frame_updated_at_ms,
            frame_unchanged_since: value.frame_unchanged_since_ms,
            frame_token: value.frame_token.clone(),
            fingerprint: value.fingerprint.clone(),
            inference_key: value.inference_key.clone(),
            last_submitted_slot: value.last_submitted_slot_ms,
            result: value.result.as_ref().map(image_wire),
            lanes: value
                .lanes
                .iter()
                .map(|lane| LaneWire {
                    camera_id: lane.camera_id.clone(),
                    lane_id: lane.lane_id.clone(),
                    occupancy_state: lane.occupancy_state.map(Into::into),
                    section_ids: lane.section_ids.clone(),
                    skipped_due_to_visibility: lane.skipped_due_to_visibility,
                })
                .collect(),
            error: value.error.map(|error| error.as_str().to_owned()),
            freshness: match value.freshness {
                OpenaiCameraFreshness::Fresh => "fresh",
                OpenaiCameraFreshness::Stale => "stale",
                OpenaiCameraFreshness::Unknown => "unknown",
            }
            .to_owned(),
            reused: value.reused,
        }
    }

    /// Accept only coherent bounded observation facts from this camera.
    fn into_observation(self) -> Result<OpenaiCameraRoundObservation<ResultImage>, Error> {
        // ensure stored type-safe values do not introduce sibling or oversized identities
        if !timestamps([
            Some(self.checked_at),
            self.inferred_at,
            self.frame_updated_at,
            Some(self.frame_unchanged_since),
            self.last_submitted_slot,
        ]) || self.lanes.len() > 64
            || self
                .lanes
                .iter()
                .any(|lane| lane.camera_id != self.camera_id || lane.section_ids.len() > 64)
            || self.result.as_ref().is_some_and(|image| {
                image.camera_id != self.camera_id
                    || image.lanes.len() > 64
                    || image
                        .lanes
                        .iter()
                        .any(|lane| lane.camera_id != self.camera_id)
            })
        {
            return Err(Error::Projection);
        }
        let error = self
            .error
            .as_deref()
            .map(|error| {
                use OpenaiCameraObservationError as E;
                [
                    E::NoClassificationAvailable,
                    E::CameraSourceStale,
                    E::ImagePreparationFailed,
                    E::ClassificationPending,
                    E::ClassificationFailed,
                    E::RoundExpired,
                ]
                .into_iter()
                .find(|candidate| candidate.as_str() == error)
                .ok_or(Error::Projection)
            })
            .transpose()?;
        Ok(OpenaiCameraRoundObservation {
            checked_at_ms: self.checked_at,
            error,
            fingerprint: self.fingerprint,
            frame_unchanged_since_ms: self.frame_unchanged_since,
            frame_updated_at_ms: self.frame_updated_at,
            frame_token: self.frame_token,
            freshness: match self.freshness.as_str() {
                "fresh" => OpenaiCameraFreshness::Fresh,
                "stale" => OpenaiCameraFreshness::Stale,
                "unknown" => OpenaiCameraFreshness::Unknown,
                _ => return Err(Error::Projection),
            },
            inference_key: self.inference_key,
            inferred_at_ms: self.inferred_at,
            last_submitted_slot_ms: self.last_submitted_slot,
            lanes: self
                .lanes
                .into_iter()
                .map(|lane| OpenaiCameraPhysicalLaneResult {
                    camera_id: lane.camera_id,
                    lane_id: lane.lane_id,
                    section_ids: lane.section_ids,
                    occupancy_state: lane.occupancy_state.map(Into::into),
                    skipped_due_to_visibility: lane.skipped_due_to_visibility,
                })
                .collect(),
            result: self.result.map(|image| ResultImage {
                camera_id: image.camera_id,
                visibility_problems: image.visibility_problems,
                lanes: image
                    .lanes
                    .into_iter()
                    .map(|lane| OpenaiCameraSectionResult {
                        camera_id: lane.camera_id,
                        lane_id: lane.lane_id,
                        occupancy_state: lane.occupancy_state.map(Into::into),
                        passing: lane.passing,
                        skipped_due_to_visibility: lane.skipped_due_to_visibility,
                    })
                    .collect(),
            }),
            reused: self.reused,
        })
    }
}

/// Require nonnegative JavaScript-safe chronology.
fn timestamps(times: impl IntoIterator<Item = Option<i64>>) -> bool {
    times
        .into_iter()
        .flatten()
        .all(|time| (0..=9_007_199_254_740_991).contains(&time))
}

/// Scope binary JSONB custody to this exact typed pipeline projection.
#[derive(Debug)]
struct StateJson(StateWire);

impl std::fmt::Debug for StateWire {
    /// Do not expose camera observation data from driver error contexts.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StateWire")
    }
}

type WireError = Box<dyn std::error::Error + Sync + Send>;

impl ToSql for StateJson {
    /// Serialize only metadata into bounded, versioned PostgreSQL JSONB.
    fn to_sql(&self, _: &Type, bytes: &mut BytesMut) -> Result<IsNull, WireError> {
        let encoded = serde_json::to_vec(&self.0)?;
        if encoded.len() > MAX_STATE_BYTES {
            return Err("camera state too large".into());
        }
        bytes.put_u8(1);
        bytes.extend_from_slice(&encoded);
        Ok(IsNull::No)
    }

    /// Reject any alternate storage type before libpq framing.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSONB
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for StateJson {
    /// Parse only valid version-one JSONB inside the bounded state adapter.
    fn from_sql(_: &Type, bytes: &'a [u8]) -> Result<Self, WireError> {
        if bytes.len() > MAX_STATE_BYTES + 1 || bytes.first() != Some(&1) {
            return Err("invalid camera state framing".into());
        }
        Ok(Self(serde_json::from_slice(&bytes[1..])?))
    }

    /// Require the active table's declared column codec.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSONB
    }
}
