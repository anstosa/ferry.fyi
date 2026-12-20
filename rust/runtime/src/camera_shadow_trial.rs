//! Own one bounded private camera shadow trial, its paid-call budget, and its tick journal.

use super::camera_diagnostic_store::{self as history, Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(super) const ANNOTATION_FILE: &str = "camera-detection-areas.json";
pub(super) const HISTORY_LIMIT_BYTES: usize = 480 * 1024 * 1024;
const MANIFEST_FILE: &str = "trial-manifest.json";
const JOURNAL_FILE: &str = "trial-journal.json";
const JOURNAL_PENDING: &str = "trial-journal.pending";
const STOP_FILE: &str = "stop.requested";
const HISTORY_DIRECTORY: &str = "history";
const ANNOTATION_LIMIT: usize = 2 * 1024 * 1024;
const MANIFEST_LIMIT: usize = 64 * 1024;
const JOURNAL_LIMIT: usize = 2 * 1024 * 1024;
const SLOT_MS: i64 = 5 * 60 * 1_000;
const DURATION_MS: i64 = 24 * 60 * 60 * 1_000;
const MODEL: &str = "gpt-6-luna";
const DETAIL: &str = "auto";
const SERVICE_TIER: &str = "default";
const MAX_OUTPUT_TOKENS: u64 = 4_000;
const MAX_INPUT_TOKENS: u64 = 1_050_000;
const LONG_CONTEXT_THRESHOLD: u64 = 272_000;
const BUDGET_NANO_USD: u64 = 1_000_000_000;
const RESERVATION_NANO_USD: u64 = 550_000_000;
const ORDINARY_INPUT_RATE: u64 = 100;
const CACHED_INPUT_RATE: u64 = 10;
const CACHE_WRITE_30M_RATE: u64 = 125;
const CACHE_WRITE_12H_RATE: u64 = 250;
const OUTPUT_RATE: u64 = 500;
const CAMERA_IDS: [&str; 8] = [
    "9161", "9164", "9166", "9172", "9174", "9175", "9394", "9728",
];
const TERMINAL_IDS: [&str; 2] = ["5", "14"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Storage,
    Configuration,
    Invalid,
    Budget,
    Halted,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Pricing {
    pub(super) ordinary_input_nano_usd: u64,
    pub(super) cached_input_nano_usd: u64,
    pub(super) cache_write_30m_nano_usd: u64,
    pub(super) cache_write_12h_nano_usd: u64,
    pub(super) output_nano_usd: u64,
    pub(super) long_context_threshold: u64,
    pub(super) long_input_multiplier: u64,
    pub(super) long_output_numerator: u64,
    pub(super) long_output_denominator: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Manifest {
    pub(super) version: u8,
    pub(super) created_at_ms: i64,
    pub(super) start_at_ms: i64,
    pub(super) end_at_ms: i64,
    pub(super) model: String,
    pub(super) detail: String,
    pub(super) service_tier: String,
    pub(super) max_input_tokens: u64,
    pub(super) max_output_tokens: u64,
    pub(super) budget_nano_usd: u64,
    pub(super) reservation_nano_usd: u64,
    pub(super) history_limit_bytes: usize,
    pub(super) annotation_file: String,
    pub(super) annotation_sha256: String,
    pub(super) inference_digest: String,
    pub(super) camera_ids: Vec<String>,
    pub(super) terminal_ids: Vec<String>,
    pub(super) pricing: Pricing,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Claim {
    pub(super) slot_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum TickClaim {
    Claimed(Claim),
    AlreadyClaimed,
    OutsideWindow,
    Halted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum TickOutcome {
    Completed,
    NoEligibleCameras,
    DepartureUnavailable,
    Failed,
    Cancelled,
    BudgetHalted,
    SkippedOffTick,
}

impl TickOutcome {
    /// Store one fixed vocabulary without admitting exception or credential text.
    fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::NoEligibleCameras => "no_eligible_cameras",
            Self::DepartureUnavailable => "departure_unavailable",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::BudgetHalted => "budget_halted",
            Self::SkippedOffTick => "skipped_off_tick",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TickResult {
    pub(super) outcome: TickOutcome,
    pub(super) run_id: Option<String>,
    pub(super) selected_camera_ids: Vec<String>,
    pub(super) selected_terminal_ids: Vec<String>,
}

impl TickResult {
    /// Start a bounded outcome without optional selection metadata.
    pub(super) fn new(outcome: TickOutcome) -> Self {
        Self {
            outcome,
            run_id: None,
            selected_camera_ids: vec![],
            selected_terminal_ids: vec![],
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Reservation {
    id: String,
    slot_ms: i64,
    amount_nano_usd: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Settlement {
    pub(super) actual_nano_usd: u64,
    pub(super) input_tokens: u64,
    pub(super) output_tokens: u64,
    pub(super) cached_input_tokens: u64,
    pub(super) cache_write_30m_tokens: u64,
    pub(super) cache_write_12h_tokens: u64,
    pub(super) reasoning_output_tokens: u64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TickRow {
    slot_ms: i64,
    observed_at_ms: i64,
    claimed: bool,
    completed_at_ms: Option<i64>,
    outcome: Option<String>,
    run_id: Option<String>,
    selected_camera_ids: Vec<String>,
    selected_terminal_ids: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReservationRow {
    reservation_id: String,
    slot_ms: i64,
    run_id: String,
    reserved_at_ms: i64,
    amount_nano_usd: u64,
    status: String,
    actual_nano_usd: Option<u64>,
    settled_at_ms: Option<i64>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Journal {
    version: u8,
    status: String,
    start_at_ms: i64,
    end_at_ms: i64,
    updated_at_ms: i64,
    last_slot_ms: Option<i64>,
    spent_nano_usd: u64,
    reserved_nano_usd: u64,
    halt_reason: Option<String>,
    ticks: Vec<TickRow>,
    reservations: Vec<ReservationRow>,
}

pub(super) struct Trial {
    root: PathBuf,
    annotation_file: PathBuf,
    _owner: File,
    manifest: Manifest,
    store: Arc<Store>,
    journal: Mutex<Journal>,
    unavailable: AtomicBool,
    halted: AtomicBool,
}

impl Trial {
    /// Open one explicit private trial root without ever extending its frozen window.
    pub(super) fn open(
        root: &Path,
        now_ms: i64,
        inference_digest: &str,
    ) -> Result<Arc<Self>, Error> {
        // require an absolute operator-selected root and a valid current inference identity
        if !root.is_absolute() || now_ms <= 0 || !digest_valid(inference_digest) {
            return Err(Error::Configuration);
        }
        let owner = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY)
            .open(root)
            .map_err(|_| Error::Storage)?;
        let metadata = owner.metadata().map_err(|_| Error::Storage)?;
        // keep all trial evidence private and single-owner
        if !metadata.is_dir() || metadata.mode() & 0o077 != 0 || owner.try_lock().is_err() {
            return Err(Error::Storage);
        }
        let root = root.canonicalize().map_err(|_| Error::Storage)?;
        inspect_root(&root)?;
        let annotation_file = root.join(ANNOTATION_FILE);
        let annotations = read_private(&annotation_file, ANNOTATION_LIMIT)?;
        let annotation_sha256 = lower_hash(&Sha256::digest(&annotations));
        let manifest_path = root.join(MANIFEST_FILE);
        let manifest = match fs::symlink_metadata(&manifest_path) {
            Ok(_) => serde_json::from_slice(&read_private(&manifest_path, MANIFEST_LIMIT)?)
                .map_err(|_| Error::Configuration)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // a prior journal cannot be rebound to a newly manufactured trial manifest
                if root.join(JOURNAL_FILE).exists() || root.join(HISTORY_DIRECTORY).exists() {
                    return Err(Error::Configuration);
                }
                let manifest = new_manifest(
                    now_ms,
                    annotation_sha256.clone(),
                    inference_digest.to_owned(),
                )?;
                let bytes =
                    serde_json::to_vec_pretty(&manifest).map_err(|_| Error::Configuration)?;
                write_new_private(&manifest_path, &bytes)?;
                owner.sync_all().map_err(|_| Error::Storage)?;
                manifest
            }
            Err(_) => return Err(Error::Storage),
        };
        validate_manifest(&manifest, &annotation_sha256, inference_digest)?;
        let pending = root.join(JOURNAL_PENDING);
        // discard only an uncommitted replacement while retaining the last durable journal
        if pending.exists() {
            fs::remove_file(&pending).map_err(|_| Error::Storage)?;
        }
        let journal_path = root.join(JOURNAL_FILE);
        let mut journal = match fs::symlink_metadata(&journal_path) {
            Ok(_) => serde_json::from_slice(&read_private(&journal_path, JOURNAL_LIMIT)?)
                .map_err(|_| Error::Configuration)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // only a pre-history manifest interruption can safely create its first budget
                if root.join(HISTORY_DIRECTORY).exists() {
                    return Err(Error::Configuration);
                }
                let journal = Journal::new(&manifest, now_ms);
                replace_private(&root, &journal_path, &pending, &journal)?;
                journal
            }
            Err(_) => return Err(Error::Storage),
        };
        journal.validate(&manifest)?;
        let pending_remote = journal
            .reservations
            .iter()
            .any(|reservation| reservation.status == "reserved");
        // preserve the full reservation and stop after any restart with an ambiguous dispatch
        if pending_remote && journal.status != "halted" {
            journal.status = "halted".to_owned();
            journal.halt_reason = Some("provider_outcome_unknown".to_owned());
            journal.updated_at_ms = now_ms;
            replace_private(&root, &journal_path, &pending, &journal)?;
        }
        // close a naturally expired window without modifying its immutable manifest
        if now_ms >= manifest.end_at_ms && journal.status != "halted" {
            journal.status = "completed".to_owned();
            journal.updated_at_ms = now_ms;
            replace_private(&root, &journal_path, &pending, &journal)?;
        }
        let store = Arc::new(
            Store::open_trial(&root.join(HISTORY_DIRECTORY), manifest.history_limit_bytes)
                .map_err(|_| Error::Storage)?,
        );
        let halted = journal.status == "halted";
        Ok(Arc::new(Self {
            root,
            annotation_file,
            _owner: owner,
            manifest,
            store,
            journal: Mutex::new(journal),
            unavailable: AtomicBool::new(false),
            halted: AtomicBool::new(halted),
        }))
    }

    /// Return the immutable operator-readable trial contract.
    pub(super) fn manifest(&self) -> Manifest {
        self.manifest.clone()
    }

    /// Return the immutable annotation snapshot selected for this trial.
    pub(super) fn annotation_file(&self) -> &Path {
        &self.annotation_file
    }

    /// Read the private snapshot only when it still matches the frozen trial digest.
    pub(super) fn review_annotations(&self) -> Result<Value, Error> {
        let bytes = read_private(&self.annotation_file, ANNOTATION_LIMIT)?;
        // do not project annotations edited after the trial or use the live camera file
        if lower_hash(&Sha256::digest(&bytes)) != self.manifest.annotation_sha256 {
            return Err(Error::Configuration);
        }
        serde_json::from_slice(&bytes).map_err(|_| Error::Configuration)
    }

    /// Share the separately bounded private history owner.
    pub(super) fn store(&self) -> Arc<Store> {
        Arc::clone(&self.store)
    }

    /// Report only durable or in-process terminal state without reading provider data.
    pub(super) fn is_halted(&self) -> bool {
        self.halted.load(Ordering::Acquire) || self.unavailable.load(Ordering::Acquire)
    }

    /// Durably mark natural completion only at or after the immutable end timestamp.
    pub(super) fn complete(&self, now_ms: i64) -> Result<(), Error> {
        // never permit a caller to shorten the approved observation window
        if now_ms < self.manifest.end_at_ms {
            return Err(Error::Invalid);
        }
        self.honor_operator_stop(now_ms)?;
        self.complete_window(now_ms)
    }

    /// Durably claim one in-window slot before the scheduled engine begins any work.
    pub(super) fn begin_tick(&self, slot_ms: i64, now_ms: i64) -> Result<TickClaim, Error> {
        self.honor_operator_stop(now_ms)?;
        // reject malformed or future slot identities before touching the journal
        if slot_ms % SLOT_MS != 0 || slot_ms > now_ms {
            return Err(Error::Invalid);
        }
        let manifest = &self.manifest;
        // never run before the frozen start or at and after the frozen end
        if slot_ms < manifest.start_at_ms || slot_ms >= manifest.end_at_ms {
            // publish natural completion once the end has passed
            if now_ms >= manifest.end_at_ms {
                self.complete_window(now_ms)?;
            }
            return Ok(TickClaim::OutsideWindow);
        }
        self.change_journal(|journal| {
            // preserve every paid-capable claim across restart
            if journal
                .ticks
                .iter()
                .any(|tick| tick.claimed && tick.slot_ms == slot_ms)
            {
                return Ok(TickClaim::AlreadyClaimed);
            }
            // a terminal journal cannot admit another paid-capable tick
            if journal.status == "halted" || journal.status == "completed" {
                return Ok(TickClaim::Halted);
            }
            journal.status = "active".to_owned();
            journal.updated_at_ms = now_ms;
            journal.last_slot_ms = Some(slot_ms);
            journal.ticks.push(TickRow {
                slot_ms,
                observed_at_ms: now_ms,
                claimed: true,
                completed_at_ms: None,
                outcome: None,
                run_id: None,
                selected_camera_ids: vec![],
                selected_terminal_ids: vec![],
            });
            Ok(TickClaim::Claimed(Claim { slot_ms }))
        })
    }

    /// Record a scheduler wake that intentionally did not claim paid-capable work.
    pub(super) fn record_unclaimed_tick(
        &self,
        slot_ms: i64,
        now_ms: i64,
        outcome: TickOutcome,
    ) -> Result<(), Error> {
        // only the fixed off-tick outcome may bypass an admitted claim
        if outcome != TickOutcome::SkippedOffTick
            || slot_ms % SLOT_MS != 0
            || slot_ms < self.manifest.start_at_ms
            || slot_ms >= self.manifest.end_at_ms
        {
            return Err(Error::Invalid);
        }
        self.honor_operator_stop(now_ms)?;
        self.change_journal(|journal| {
            // avoid duplicate observations from a repeated scheduler wake
            if journal.ticks.iter().any(|tick| tick.slot_ms == slot_ms) {
                return Ok(());
            }
            journal.updated_at_ms = now_ms;
            journal.last_slot_ms = Some(slot_ms);
            journal.ticks.push(TickRow {
                slot_ms,
                observed_at_ms: now_ms,
                claimed: false,
                completed_at_ms: Some(now_ms),
                outcome: Some(outcome.as_str().to_owned()),
                run_id: None,
                selected_camera_ids: vec![],
                selected_terminal_ids: vec![],
            });
            Ok(())
        })
    }

    /// Finish one claimed tick with bounded validation metadata and no provider text.
    pub(super) fn finish_tick(&self, claim: &Claim, result: TickResult) -> Result<(), Error> {
        let now_ms = history::now();
        validate_selection(&result)?;
        self.change_journal(|journal| {
            let tick = journal
                .ticks
                .iter_mut()
                .find(|tick| tick.claimed && tick.slot_ms == claim.slot_ms)
                .ok_or(Error::Invalid)?;
            // a claimed tick has exactly one durable terminal outcome
            if tick.outcome.is_some() {
                return Err(Error::Invalid);
            }
            tick.completed_at_ms = Some(now_ms);
            tick.outcome = Some(result.outcome.as_str().to_owned());
            tick.run_id = result.run_id;
            tick.selected_camera_ids = result.selected_camera_ids;
            tick.selected_terminal_ids = result.selected_terminal_ids;
            journal.updated_at_ms = now_ms;
            Ok(())
        })
    }

    /// Reserve the conservative maximum cost before the provider transport can start.
    pub(super) fn reserve_request(
        &self,
        claim: &Claim,
        run_id: &str,
        request_body: &[u8],
    ) -> Result<Reservation, Error> {
        let now_ms = history::now();
        self.honor_operator_stop(now_ms)?;
        validate_request(request_body)?;
        // refuse a request outside the frozen window or without a bounded run identity
        if now_ms < self.manifest.start_at_ms
            || now_ms >= self.manifest.end_at_ms
            || !run_id_valid(run_id)
        {
            self.halt("deadline")?;
            return Err(Error::Halted);
        }
        let reservation = Reservation {
            id: identifier()?,
            slot_ms: claim.slot_ms,
            amount_nano_usd: RESERVATION_NANO_USD,
        };
        let admitted =
            self.change_journal(|journal| {
                // recheck terminal state inside the durable budget lock
                if journal.status != "active" || self.is_halted() {
                    return Err(Error::Halted);
                }
                // require the exact unfinished durable tick claim
                if !journal.ticks.iter().any(|tick| {
                    tick.claimed && tick.slot_ms == claim.slot_ms && tick.outcome.is_none()
                }) {
                    return Err(Error::Invalid);
                }
                // serialize provider custody so every outstanding reservation has one meaning
                if journal
                    .reservations
                    .iter()
                    .any(|entry| entry.status == "reserved")
                {
                    set_halt(journal, "provider_outcome_unknown", now_ms);
                    return Ok(false);
                }
                let total = journal
                    .spent_nano_usd
                    .checked_add(journal.reserved_nano_usd)
                    .and_then(|total| total.checked_add(RESERVATION_NANO_USD));
                // stop before dispatch when the full conservative reservation no longer fits
                if total.is_none_or(|total| total > BUDGET_NANO_USD) {
                    set_halt(journal, "budget_exhausted", now_ms);
                    return Ok(false);
                }
                journal.reserved_nano_usd += RESERVATION_NANO_USD;
                journal.updated_at_ms = now_ms;
                journal.reservations.push(ReservationRow {
                    reservation_id: reservation.id.clone(),
                    slot_ms: reservation.slot_ms,
                    run_id: run_id.to_owned(),
                    reserved_at_ms: now_ms,
                    amount_nano_usd: reservation.amount_nano_usd,
                    status: "reserved".to_owned(),
                    actual_nano_usd: None,
                    settled_at_ms: None,
                });
                Ok(true)
            })?;
        // surface the durable budget stop without undoing its journal change
        if !admitted {
            self.halted.store(true, Ordering::Release);
            return Err(Error::Budget);
        }
        Ok(reservation)
    }

    /// Settle exact validated standard-tier usage and release unused reservation headroom.
    pub(super) fn settle_response(
        &self,
        reservation: &Reservation,
        status: u16,
        complete: bool,
        evidence: &[u8],
    ) -> Result<Settlement, Error> {
        let now_ms = history::now();
        let settlement = priced_usage(status, complete, evidence);
        let valid = settlement
            .as_ref()
            .is_ok_and(|value| value.actual_nano_usd <= reservation.amount_nano_usd);
        self.change_journal(|journal| {
            let position = journal
                .reservations
                .iter()
                .position(|entry| entry.reservation_id == reservation.id)
                .ok_or(Error::Invalid)?;
            let row = &journal.reservations[position];
            // a reservation may transition only once from durable provider custody
            if row.status != "reserved"
                || row.slot_ms != reservation.slot_ms
                || row.amount_nano_usd != reservation.amount_nano_usd
            {
                return Err(Error::Invalid);
            }
            // retain the full reservation and stop on incomplete or unpriceable evidence
            if !valid {
                journal.reservations[position].status = "outcome_unknown".to_owned();
                set_halt(journal, "usage_invalid", now_ms);
                return Ok(());
            }
            let actual = settlement
                .as_ref()
                .map_err(|_| Error::Invalid)?
                .actual_nano_usd;
            journal.reserved_nano_usd = journal
                .reserved_nano_usd
                .checked_sub(reservation.amount_nano_usd)
                .ok_or(Error::Invalid)?;
            journal.spent_nano_usd = journal
                .spent_nano_usd
                .checked_add(actual)
                .ok_or(Error::Invalid)?;
            let row = &mut journal.reservations[position];
            row.status = "settled".to_owned();
            row.actual_nano_usd = Some(actual);
            row.settled_at_ms = Some(now_ms);
            journal.updated_at_ms = now_ms;
            Ok(())
        })?;
        // return the parse error only after the conservative reservation is durably retained
        if !valid {
            self.halted.store(true, Ordering::Release);
            return Err(Error::Halted);
        }
        settlement
    }

    /// Preserve a full reservation when dispatch may have escaped without response evidence.
    pub(super) fn unknown_response(&self, reservation: &Reservation) -> Result<(), Error> {
        let now_ms = history::now();
        self.change_journal(|journal| {
            let position = journal
                .reservations
                .iter()
                .position(|entry| entry.reservation_id == reservation.id)
                .ok_or(Error::Invalid)?;
            let row = &journal.reservations[position];
            // retain only an exact outstanding reservation
            if row.status != "reserved"
                || row.slot_ms != reservation.slot_ms
                || row.amount_nano_usd != reservation.amount_nano_usd
            {
                return Err(Error::Invalid);
            }
            journal.reservations[position].status = "outcome_unknown".to_owned();
            set_halt(journal, "provider_outcome_unknown", now_ms);
            Ok(())
        })?;
        self.halted.store(true, Ordering::Release);
        Ok(())
    }

    /// Persist one allowlisted terminal reason without retaining arbitrary exception text.
    pub(super) fn halt(&self, reason: &str) -> Result<(), Error> {
        let reason = safe_halt_reason(reason);
        let now_ms = history::now();
        self.change_journal(|journal| {
            set_halt(journal, reason, now_ms);
            Ok(())
        })?;
        self.halted.store(true, Ordering::Release);
        Ok(())
    }

    /// Commit one cloned journal generation and stop after any uncertain local publication.
    fn change_journal<T>(
        &self,
        change: impl FnOnce(&mut Journal) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut current = self.journal.lock().map_err(|_| Error::Storage)?;
        // refuse a stale in-memory generation after a failed durable replacement
        if self.unavailable.load(Ordering::Acquire) {
            return Err(Error::Storage);
        }
        let mut changed = current.clone();
        let result = change(&mut changed)?;
        changed.validate(&self.manifest)?;
        let journal_path = self.root.join(JOURNAL_FILE);
        let pending = self.root.join(JOURNAL_PENDING);
        // an uncertain rename or directory sync permanently closes this process owner
        if replace_private(&self.root, &journal_path, &pending, &changed).is_err() {
            self.unavailable.store(true, Ordering::Release);
            self.halted.store(true, Ordering::Release);
            return Err(Error::Storage);
        }
        *current = changed;
        Ok(result)
    }

    /// Convert a private operator marker into a durable terminal journal state.
    fn honor_operator_stop(&self, now_ms: i64) -> Result<(), Error> {
        let stop = self.root.join(STOP_FILE);
        let requested = match fs::symlink_metadata(&stop) {
            Ok(metadata) => {
                // accept only a private regular empty marker
                if !metadata.is_file() || metadata.mode() & 0o077 != 0 || metadata.len() != 0 {
                    return Err(Error::Storage);
                }
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err(Error::Storage),
        };
        // record the operator stop before returning a terminal admission result
        if requested && !self.is_halted() {
            self.change_journal(|journal| {
                set_halt(journal, "operator_stop", now_ms);
                Ok(())
            })?;
            self.halted.store(true, Ordering::Release);
        }
        Ok(())
    }

    /// Publish natural expiry once while preserving any stronger halt reason.
    fn complete_window(&self, now_ms: i64) -> Result<(), Error> {
        self.change_journal(|journal| {
            // never replace a fail-closed terminal state with ordinary expiry
            if journal.status != "halted" {
                journal.status = "completed".to_owned();
                journal.updated_at_ms = now_ms;
            }
            Ok(())
        })
    }
}

/// Validate an expired trial for human review without acquiring paid-work custody.
pub(super) fn review_history_limit(root: &Path, now_ms: i64) -> Result<usize, Error> {
    let manifest: Manifest =
        serde_json::from_slice(&read_private(&root.join(MANIFEST_FILE), MANIFEST_LIMIT)?)
            .map_err(|_| Error::Configuration)?;
    validate_manifest(
        &manifest,
        &manifest.annotation_sha256,
        &manifest.inference_digest,
    )?;
    let journal: Journal =
        serde_json::from_slice(&read_private(&root.join(JOURNAL_FILE), JOURNAL_LIMIT)?)
            .map_err(|_| Error::Configuration)?;
    journal.validate(&manifest)?;
    let terminal = match journal.status.as_str() {
        "completed" => journal.reserved_nano_usd == 0,
        // a halted outcome keeps ambiguous charges reserved without allowing further requests
        "halted" => journal
            .halt_reason
            .as_deref()
            .is_some_and(|reason| safe_halt_reason(reason) == reason),
        _ => false,
    };
    // sidecars never open while scheduled work is still inside its immutable window
    if now_ms < manifest.end_at_ms || !terminal {
        return Err(Error::Invalid);
    }
    Ok(manifest.history_limit_bytes)
}

impl Journal {
    /// Create the first durable budget generation bound to the frozen manifest window.
    fn new(manifest: &Manifest, now_ms: i64) -> Self {
        Self {
            version: 1,
            status: "waiting".to_owned(),
            start_at_ms: manifest.start_at_ms,
            end_at_ms: manifest.end_at_ms,
            updated_at_ms: now_ms,
            last_slot_ms: None,
            spent_nano_usd: 0,
            reserved_nano_usd: 0,
            halt_reason: None,
            ticks: vec![],
            reservations: vec![],
        }
    }

    /// Recompute all bounded accounting before accepting a durable journal generation.
    fn validate(&self, manifest: &Manifest) -> Result<(), Error> {
        // bind status and budget totals to this exact immutable trial
        if self.version != 1
            || self.start_at_ms != manifest.start_at_ms
            || self.end_at_ms != manifest.end_at_ms
            || !matches!(
                self.status.as_str(),
                "waiting" | "active" | "completed" | "halted"
            )
            || self.spent_nano_usd > BUDGET_NANO_USD
            || self.reserved_nano_usd > BUDGET_NANO_USD
            || self
                .spent_nano_usd
                .checked_add(self.reserved_nano_usd)
                .is_none_or(|total| total > BUDGET_NANO_USD)
            || self.ticks.len() > 1_000
            || self.reservations.len() > 1_000
            || (self.status == "halted") != self.halt_reason.is_some()
        {
            return Err(Error::Configuration);
        }
        let mut claimed_slots = HashSet::new();
        // validate every persisted slot without trusting scheduler input
        for tick in &self.ticks {
            if tick.slot_ms % SLOT_MS != 0
                || tick.slot_ms < manifest.start_at_ms
                || tick.slot_ms >= manifest.end_at_ms
                || (tick.claimed && !claimed_slots.insert(tick.slot_ms))
                || tick.outcome.as_deref().is_some_and(|outcome| {
                    !matches!(
                        outcome,
                        "completed"
                            | "no_eligible_cameras"
                            | "departure_unavailable"
                            | "failed"
                            | "cancelled"
                            | "budget_halted"
                            | "skipped_off_tick"
                    )
                })
                || tick
                    .run_id
                    .as_deref()
                    .is_some_and(|run_id| !run_id_valid(run_id))
                || !identities_valid(&tick.selected_camera_ids, &CAMERA_IDS)
                || !identities_valid(&tick.selected_terminal_ids, &TERMINAL_IDS)
            {
                return Err(Error::Configuration);
            }
        }
        let mut reservation_ids = HashSet::new();
        let mut spent = 0_u64;
        let mut reserved = 0_u64;
        // reconstruct every dollar from the reservation ledger
        for reservation in &self.reservations {
            if !reservation_ids.insert(&reservation.reservation_id)
                || !identifier_valid(&reservation.reservation_id)
                || !run_id_valid(&reservation.run_id)
                || reservation.amount_nano_usd != RESERVATION_NANO_USD
                || !claimed_slots.contains(&reservation.slot_ms)
                || !matches!(
                    reservation.status.as_str(),
                    "reserved" | "settled" | "outcome_unknown"
                )
            {
                return Err(Error::Configuration);
            }
            match reservation.status.as_str() {
                "settled" => {
                    let actual = reservation.actual_nano_usd.ok_or(Error::Configuration)?;
                    // settled usage can never exceed its conservative reservation
                    if actual > reservation.amount_nano_usd || reservation.settled_at_ms.is_none() {
                        return Err(Error::Configuration);
                    }
                    spent = spent.checked_add(actual).ok_or(Error::Configuration)?;
                }
                "reserved" | "outcome_unknown" => {
                    // ambiguous transport retains the full charge reservation
                    if reservation.actual_nano_usd.is_some() || reservation.settled_at_ms.is_some()
                    {
                        return Err(Error::Configuration);
                    }
                    reserved = reserved
                        .checked_add(reservation.amount_nano_usd)
                        .ok_or(Error::Configuration)?;
                }
                _ => return Err(Error::Configuration),
            }
        }
        // reject edited summary counters that disagree with the append-only ledger
        if spent != self.spent_nano_usd || reserved != self.reserved_nano_usd {
            return Err(Error::Configuration);
        }
        Ok(())
    }
}

/// Construct the one immutable 24-hour contract at the next five-minute UTC boundary.
fn new_manifest(
    now_ms: i64,
    annotation_sha256: String,
    inference_digest: String,
) -> Result<Manifest, Error> {
    let start_at_ms = now_ms
        .checked_add(SLOT_MS - 1)
        .map(|value| value / SLOT_MS * SLOT_MS)
        .ok_or(Error::Configuration)?;
    let end_at_ms = start_at_ms
        .checked_add(DURATION_MS)
        .ok_or(Error::Configuration)?;
    Ok(Manifest {
        version: 1,
        created_at_ms: now_ms,
        start_at_ms,
        end_at_ms,
        model: MODEL.to_owned(),
        detail: DETAIL.to_owned(),
        service_tier: SERVICE_TIER.to_owned(),
        max_input_tokens: MAX_INPUT_TOKENS,
        max_output_tokens: MAX_OUTPUT_TOKENS,
        budget_nano_usd: BUDGET_NANO_USD,
        reservation_nano_usd: RESERVATION_NANO_USD,
        history_limit_bytes: HISTORY_LIMIT_BYTES,
        annotation_file: ANNOTATION_FILE.to_owned(),
        annotation_sha256,
        inference_digest,
        camera_ids: CAMERA_IDS.iter().map(|id| (*id).to_owned()).collect(),
        terminal_ids: TERMINAL_IDS.iter().map(|id| (*id).to_owned()).collect(),
        pricing: expected_pricing(),
    })
}

/// Refuse any existing manifest that no longer matches the reviewed trial contract.
fn validate_manifest(
    manifest: &Manifest,
    annotation_sha256: &str,
    inference_digest: &str,
) -> Result<(), Error> {
    // require exact scope, pricing, duration, and immutable source identities
    if manifest.version != 1
        || manifest.created_at_ms <= 0
        || manifest.start_at_ms % SLOT_MS != 0
        || manifest.end_at_ms.checked_sub(manifest.start_at_ms) != Some(DURATION_MS)
        || manifest.model != MODEL
        || manifest.detail != DETAIL
        || manifest.service_tier != SERVICE_TIER
        || manifest.max_input_tokens != MAX_INPUT_TOKENS
        || manifest.max_output_tokens != MAX_OUTPUT_TOKENS
        || manifest.budget_nano_usd != BUDGET_NANO_USD
        || manifest.reservation_nano_usd != RESERVATION_NANO_USD
        || manifest.history_limit_bytes != HISTORY_LIMIT_BYTES
        || manifest.annotation_file != ANNOTATION_FILE
        || !digest_valid(&manifest.annotation_sha256)
        || manifest.annotation_sha256 != annotation_sha256
        || !digest_valid(&manifest.inference_digest)
        || manifest.inference_digest != inference_digest
        || manifest.camera_ids != CAMERA_IDS
        || manifest.terminal_ids != TERMINAL_IDS
        || manifest.pricing != expected_pricing()
    {
        return Err(Error::Configuration);
    }
    Ok(())
}

/// Return exact documented Luna Standard token prices in nanoUSD per token.
fn expected_pricing() -> Pricing {
    Pricing {
        ordinary_input_nano_usd: ORDINARY_INPUT_RATE,
        cached_input_nano_usd: CACHED_INPUT_RATE,
        cache_write_30m_nano_usd: CACHE_WRITE_30M_RATE,
        cache_write_12h_nano_usd: CACHE_WRITE_12H_RATE,
        output_nano_usd: OUTPUT_RATE,
        long_context_threshold: LONG_CONTEXT_THRESHOLD,
        long_input_multiplier: 2,
        long_output_numerator: 3,
        long_output_denominator: 2,
    }
}

/// Price exact allowlisted usage or fail closed without releasing its reservation.
fn priced_usage(status: u16, complete: bool, evidence: &[u8]) -> Result<Settlement, Error> {
    let value: Value = serde_json::from_slice(evidence).map_err(|_| Error::Invalid)?;
    // require the known successful model and Standard served tier
    if !complete
        || !(200..300).contains(&status)
        || value.get("model").and_then(Value::as_str) != Some(MODEL)
        || value.get("service_tier").and_then(Value::as_str) != Some(SERVICE_TIER)
    {
        return Err(Error::Invalid);
    }
    let usage = value
        .get("usage")
        .and_then(Value::as_object)
        .ok_or(Error::Invalid)?;
    let input_tokens = exact_counter(usage.get("input_tokens"))?;
    let output_tokens = exact_counter(usage.get("output_tokens"))?;
    let total_tokens = exact_counter(usage.get("total_tokens"))?;
    let input_details = usage
        .get("input_tokens_details")
        .and_then(Value::as_object)
        .ok_or(Error::Invalid)?;
    let cached_input_tokens = exact_counter(input_details.get("cached_tokens"))?;
    let cache_write_tokens = exact_counter(input_details.get("cache_write_tokens"))?;
    let cache_write_details = input_details
        .get("cache_write_tokens_details")
        .and_then(Value::as_object)
        .ok_or(Error::Invalid)?;
    let cache_write_30m_tokens = exact_counter(cache_write_details.get("ttl_30m_tokens"))?;
    let cache_write_12h_tokens = exact_counter(cache_write_details.get("ttl_12h_tokens"))?;
    let output_details = usage
        .get("output_tokens_details")
        .and_then(Value::as_object)
        .ok_or(Error::Invalid)?;
    let reasoning_output_tokens = exact_counter(output_details.get("reasoning_tokens"))?;
    let detailed_input = cached_input_tokens
        .checked_add(cache_write_tokens)
        .ok_or(Error::Invalid)?;
    // all detail counters are portions of the root counters, never additional tokens
    if input_tokens > MAX_INPUT_TOKENS
        || output_tokens > MAX_OUTPUT_TOKENS
        || total_tokens
            != input_tokens
                .checked_add(output_tokens)
                .ok_or(Error::Invalid)?
        || detailed_input > input_tokens
        || cache_write_tokens
            != cache_write_30m_tokens
                .checked_add(cache_write_12h_tokens)
                .ok_or(Error::Invalid)?
        || reasoning_output_tokens > output_tokens
    {
        return Err(Error::Invalid);
    }
    let ordinary_input_tokens = input_tokens - detailed_input;
    let ordinary_cost = ordinary_input_tokens
        .checked_mul(ORDINARY_INPUT_RATE)
        .ok_or(Error::Invalid)?;
    let cached_cost = cached_input_tokens
        .checked_mul(CACHED_INPUT_RATE)
        .ok_or(Error::Invalid)?;
    let write_30m_cost = cache_write_30m_tokens
        .checked_mul(CACHE_WRITE_30M_RATE)
        .ok_or(Error::Invalid)?;
    let write_12h_cost = cache_write_12h_tokens
        .checked_mul(CACHE_WRITE_12H_RATE)
        .ok_or(Error::Invalid)?;
    let input_cost = ordinary_cost
        .checked_add(cached_cost)
        .and_then(|cost| cost.checked_add(write_30m_cost))
        .and_then(|cost| cost.checked_add(write_12h_cost))
        .ok_or(Error::Invalid)?;
    let output_cost = output_tokens
        .checked_mul(OUTPUT_RATE)
        .ok_or(Error::Invalid)?;
    let actual_nano_usd = if input_tokens > LONG_CONTEXT_THRESHOLD {
        // documented long-context pricing doubles input and multiplies output by three halves
        input_cost
            .checked_mul(2)
            .and_then(|cost| {
                output_cost
                    .checked_mul(3)
                    .and_then(|output| output.checked_div(2))
                    .and_then(|output| cost.checked_add(output))
            })
            .ok_or(Error::Invalid)?
    } else {
        input_cost.checked_add(output_cost).ok_or(Error::Invalid)?
    };
    Ok(Settlement {
        actual_nano_usd,
        input_tokens,
        output_tokens,
        cached_input_tokens,
        cache_write_30m_tokens,
        cache_write_12h_tokens,
        reasoning_output_tokens,
    })
}

/// Validate the exact paid request configuration before reserving provider custody.
fn validate_request(bytes: &[u8]) -> Result<(), Error> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    let details: Vec<_> = value
        .get("input")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|input| input.get("content").and_then(Value::as_array))
        .flatten()
        .filter_map(|content| content.get("detail").and_then(Value::as_str))
        .collect();
    // bind the reservation to the known Luna context and Standard request path
    if value.get("model").and_then(Value::as_str) != Some(MODEL)
        || value.get("max_output_tokens").and_then(Value::as_u64) != Some(MAX_OUTPUT_TOKENS)
        || value.get("store").and_then(Value::as_bool) != Some(false)
        || value.get("service_tier").is_some()
        || value.get("prompt_cache_retention").is_some()
        || details.is_empty()
        || details.iter().any(|detail| *detail != DETAIL)
    {
        return Err(Error::Configuration);
    }
    Ok(())
}

/// Accept only exact JSON unsigned counters retained by the response sanitizer.
fn exact_counter(value: Option<&Value>) -> Result<u64, Error> {
    value.and_then(Value::as_u64).ok_or(Error::Invalid)
}

/// Restrict human-validation metadata to the immutable approved scope.
fn validate_selection(result: &TickResult) -> Result<(), Error> {
    // reject unbounded or out-of-scope identities before journal serialization
    if result
        .run_id
        .as_deref()
        .is_some_and(|run_id| !run_id_valid(run_id))
        || !identities_valid(&result.selected_camera_ids, &CAMERA_IDS)
        || !identities_valid(&result.selected_terminal_ids, &TERMINAL_IDS)
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

/// Require unique selected identities from the manifest allowlist.
fn identities_valid(values: &[String], allowed: &[&str]) -> bool {
    let mut unique = HashSet::new();
    values.len() <= allowed.len()
        && values
            .iter()
            .all(|value| allowed.contains(&value.as_str()) && unique.insert(value))
}

/// Accept store IDs and bounded numeric camera-run aliases without path syntax.
fn run_id_valid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// Check the private outer directory for only reviewed trial-owned names.
fn inspect_root(root: &Path) -> Result<(), Error> {
    // reject unrelated data instead of repurposing an ambiguous operator directory
    for entry in root.read_dir().map_err(|_| Error::Storage)? {
        let entry = entry.map_err(|_| Error::Storage)?;
        let name = entry.file_name();
        let name = name.to_str().ok_or(Error::Storage)?;
        if !matches!(
            name,
            ANNOTATION_FILE
                | MANIFEST_FILE
                | JOURNAL_FILE
                | JOURNAL_PENDING
                | STOP_FILE
                | HISTORY_DIRECTORY
                | "human-reviews"
        ) {
            return Err(Error::Storage);
        }
    }
    Ok(())
}

/// Replace one bounded private JSON file and sync the containing directory.
fn replace_private<T: Serialize>(
    root: &Path,
    target: &Path,
    pending: &Path,
    value: &T,
) -> Result<(), Error> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| Error::Storage)?;
    // enforce the sidecar cap before writing any replacement bytes
    if bytes.len() > JOURNAL_LIMIT {
        return Err(Error::Storage);
    }
    write_new_private(pending, &bytes)?;
    // rename publishes either the previous or complete next generation
    if fs::rename(pending, target).is_err() {
        let _ = fs::remove_file(pending);
        return Err(Error::Storage);
    }
    File::open(root)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| Error::Storage)
}

/// Open only a private regular file and stop before its fixed maximum length.
fn read_private(path: &Path, limit: usize) -> Result<Vec<u8>, Error> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| Error::Storage)?;
    let metadata = file.metadata().map_err(|_| Error::Storage)?;
    // reject public, special, or oversized sidecars
    if !metadata.is_file() || metadata.mode() & 0o077 != 0 || metadata.len() > limit as u64 {
        return Err(Error::Storage);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Storage)?;
    // catch growth after metadata inspection
    if bytes.len() > limit {
        return Err(Error::Storage);
    }
    Ok(bytes)
}

/// Create one new mode-0600 file and remove partial bytes on failure.
fn write_new_private(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|_| Error::Storage)?;
    // never retain a partial manifest or journal generation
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

/// Generate a bounded opaque ledger identity from the system random source.
fn identifier() -> Result<String, Error> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0_u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Storage)?;
    Ok(lower_hash(&bytes))
}

/// Render lowercase digest bytes without exposing a source locator.
fn lower_hash(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // encode each byte as two lowercase hexadecimal digits
    for byte in bytes {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    output
}

/// Require one lowercase SHA-256 digest.
fn digest_valid(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Require one opaque lowercase ledger identifier.
fn identifier_valid(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Preserve the first terminal reason while refreshing no later failure text.
fn set_halt(journal: &mut Journal, reason: &str, now_ms: i64) {
    // first failure or operator stop remains the causal audit reason
    if journal.status != "halted" {
        journal.status = "halted".to_owned();
        journal.halt_reason = Some(reason.to_owned());
        journal.updated_at_ms = now_ms;
    }
}

/// Map arbitrary runtime text to a fixed credential-free halt vocabulary.
fn safe_halt_reason(reason: &str) -> &'static str {
    match reason {
        "operator_stop" => "operator_stop",
        "deadline" => "deadline",
        "storage_failure" => "storage_failure",
        "configuration_mismatch" => "configuration_mismatch",
        "budget_exhausted" => "budget_exhausted",
        "usage_invalid" => "usage_invalid",
        "provider_outcome_unknown" => "provider_outcome_unknown",
        _ => "runtime_failure",
    }
}

/// Make an exact synthetic manifest for isolated native review fixtures.
#[cfg(test)]
pub(super) fn review_fixture_manifest(start_at_ms: i64) -> Manifest {
    let hash = "0".repeat(64);
    let manifest = new_manifest(start_at_ms - 1, hash.clone(), hash).expect("fixture manifest");
    assert_eq!(manifest.start_at_ms, start_at_ms);
    manifest
}

/// Make a complete zero-charge synthetic journal for isolated native review fixtures.
#[cfg(test)]
pub(super) fn review_fixture_journal(manifest: &Manifest) -> Value {
    let mut journal = Journal::new(manifest, manifest.end_at_ms);
    journal.status = "completed".to_owned();
    serde_json::to_value(journal).expect("fixture journal")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    /// Release only scratch trial data owned by the current test.
    struct Scratch(PathBuf);

    impl Scratch {
        /// Create one private outer root with an explicit frozen annotation snapshot.
        fn new() -> Self {
            let root = std::env::temp_dir().join(identifier().expect("scratch identity"));
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&root)
                .expect("private trial root");
            fs::write(root.join(ANNOTATION_FILE), b"{\"cameras\":{}}")
                .expect("annotation snapshot");
            fs::set_permissions(
                root.join(ANNOTATION_FILE),
                fs::Permissions::from_mode(0o600),
            )
            .expect("private annotation mode");
            Self(root)
        }
    }

    impl Drop for Scratch {
        /// Remove only the disposable exact trial root.
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Return a fixed valid inference digest without coupling to production fixtures.
    fn digest() -> String {
        "a".repeat(64)
    }

    /// Reject changed frozen annotation bytes even with the original owner still open.
    #[test]
    fn review_annotations_require_the_committed_trial_digest() {
        let scratch = Scratch::new();
        let owner = Trial::open(&scratch.0, SLOT_MS, &digest()).expect("trial owner");
        assert_eq!(
            owner.review_annotations().expect("frozen annotations"),
            serde_json::json!({"cameras": {}})
        );
        fs::write(
            scratch.0.join(ANNOTATION_FILE),
            b"{\"cameras\":{\"9166\":{}}}",
        )
        .expect("tamper disposable fixture");
        assert_eq!(owner.review_annotations(), Err(Error::Configuration));
    }

    /// Return one exact Standard response with caller-selected usage counters.
    fn evidence(input: u64, output: u64, cached: u64, write_30m: u64, write_12h: u64) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "model": MODEL,
            "service_tier": SERVICE_TIER,
            "usage": {
                "input_tokens": input,
                "output_tokens": output,
                "total_tokens": input + output,
                "input_tokens_details": {
                    "cached_tokens": cached,
                    "cache_write_tokens": write_30m + write_12h,
                    "cache_write_tokens_details": {
                        "ttl_30m_tokens": write_30m,
                        "ttl_12h_tokens": write_12h
                    }
                },
                "output_tokens_details": {"reasoning_tokens": output / 2}
            }
        }))
        .expect("response evidence")
    }

    /// Return one minimal request carrying the exact paid configuration fields.
    fn request() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "model": MODEL,
            "store": false,
            "max_output_tokens": MAX_OUTPUT_TOKENS,
            "input": [{"content": [{"type": "input_image", "detail": DETAIL}]}]
        }))
        .expect("request evidence")
    }

    /// Prove the conservative reservation covers the full documented Luna context maximum.
    #[test]
    fn maximum_usage_cost_is_below_reservation() {
        let settled = priced_usage(
            200,
            true,
            &evidence(MAX_INPUT_TOKENS, MAX_OUTPUT_TOKENS, 0, 0, MAX_INPUT_TOKENS),
        )
        .expect("maximum priced usage");
        assert_eq!(settled.actual_nano_usd, 528_000_000);
        assert!(settled.actual_nano_usd <= RESERVATION_NANO_USD);
    }

    /// Keep an ambiguous paid reservation across restart and block every later request.
    #[test]
    fn unknown_response_retains_reservation_and_halts() {
        let scratch = Scratch::new();
        let now_ms = history::now();
        let trial = Trial::open(&scratch.0, now_ms - SLOT_MS, &digest()).expect("trial");
        let start = trial.manifest().start_at_ms;
        let TickClaim::Claimed(claim) = trial.begin_tick(start, now_ms).expect("claim") else {
            panic!("expected claim");
        };
        let reservation = trial
            .reserve_request(&claim, "run_1", &request())
            .expect("reservation");
        trial
            .unknown_response(&reservation)
            .expect("unknown outcome");
        assert!(trial.is_halted());
        drop(trial);
        let reopened = Trial::open(&scratch.0, start + 1, &digest()).expect("reopen");
        assert!(reopened.is_halted());
        let journal = reopened.journal.lock().expect("journal");
        assert_eq!(journal.reserved_nano_usd, RESERVATION_NANO_USD);
        assert_eq!(
            journal.halt_reason.as_deref(),
            Some("provider_outcome_unknown")
        );
    }

    /// Never replay a previously persisted paid-capable slot claim after restart.
    #[test]
    fn slot_claim_survives_restart() {
        let scratch = Scratch::new();
        let now_ms = history::now();
        let trial = Trial::open(&scratch.0, now_ms - SLOT_MS, &digest()).expect("trial");
        let start = trial.manifest().start_at_ms;
        assert!(matches!(
            trial.begin_tick(start, now_ms).expect("claim"),
            TickClaim::Claimed(_)
        ));
        drop(trial);
        let reopened = Trial::open(&scratch.0, now_ms, &digest()).expect("reopen");
        assert_eq!(
            reopened.begin_tick(start, now_ms).expect("duplicate"),
            TickClaim::AlreadyClaimed
        );
    }

    /// Refuse to manufacture a fresh budget when a prior history outlives its journal.
    #[test]
    fn missing_journal_with_history_fails_closed() {
        let scratch = Scratch::new();
        let now_ms = history::now();
        let trial = Trial::open(&scratch.0, now_ms - SLOT_MS, &digest()).expect("trial");
        drop(trial);
        fs::remove_file(scratch.0.join(JOURNAL_FILE)).expect("remove test journal");
        assert!(matches!(
            Trial::open(&scratch.0, now_ms, &digest()),
            Err(Error::Configuration)
        ));
    }

    /// Reject a queued request after any prior durable halt without adding a reservation.
    #[test]
    fn halted_trial_cannot_reserve_another_request() {
        let scratch = Scratch::new();
        let now_ms = history::now();
        let trial = Trial::open(&scratch.0, now_ms - SLOT_MS, &digest()).expect("trial");
        let start = trial.manifest().start_at_ms;
        let TickClaim::Claimed(claim) = trial.begin_tick(start, now_ms).expect("claim") else {
            panic!("expected claim");
        };
        trial.halt("storage_failure").expect("halt");
        assert_eq!(
            trial.reserve_request(&claim, "run_1", &request()),
            Err(Error::Halted)
        );
        let journal = trial.journal.lock().expect("journal");
        assert!(journal.reservations.is_empty());
        assert_eq!(journal.halt_reason.as_deref(), Some("storage_failure"));
    }

    /// Enforce both edges of the immutable 24-hour deadline without extending it.
    #[test]
    fn frozen_deadline_rejects_early_and_expired_slots() {
        let scratch = Scratch::new();
        let trial = Trial::open(&scratch.0, 2_000_001, &digest()).expect("trial");
        let manifest = trial.manifest();
        assert_eq!(
            trial
                .begin_tick(manifest.start_at_ms - SLOT_MS, manifest.start_at_ms - 1)
                .expect("early"),
            TickClaim::OutsideWindow
        );
        assert_eq!(
            trial
                .begin_tick(manifest.end_at_ms, manifest.end_at_ms)
                .expect("expired"),
            TickClaim::OutsideWindow
        );
        let journal = trial.journal.lock().expect("journal");
        assert_eq!(journal.status, "completed");
        assert_eq!(manifest.end_at_ms - manifest.start_at_ms, DURATION_MS);
    }

    /// All approved terminal halts remain reviewable without releasing uncertain charges.
    #[test]
    fn expired_halted_journal_allows_review_without_changing_accounting() {
        let scratch = Scratch::new();
        let now_ms = history::now();
        let trial = Trial::open(&scratch.0, now_ms - SLOT_MS, &digest()).expect("trial");
        let manifest = trial.manifest();
        let TickClaim::Claimed(claim) = trial
            .begin_tick(manifest.start_at_ms, now_ms)
            .expect("claim")
        else {
            panic!("expected claim");
        };
        assert_eq!(
            review_history_limit(&scratch.0, manifest.end_at_ms),
            Err(Error::Invalid)
        );
        let reservation = trial
            .reserve_request(&claim, "run_1", &request())
            .expect("reservation");
        trial
            .unknown_response(&reservation)
            .expect("unknown outcome");
        let mut journal = trial.journal.lock().expect("journal").clone();
        assert_eq!(journal.reserved_nano_usd, RESERVATION_NANO_USD);
        drop(trial);
        // every durable reason preserves existing history without opening another paid slot
        for reason in [
            "operator_stop",
            "deadline",
            "storage_failure",
            "configuration_mismatch",
            "budget_exhausted",
            "usage_invalid",
            "provider_outcome_unknown",
            "runtime_failure",
        ] {
            journal.halt_reason = Some(reason.to_owned());
            replace_private(
                &scratch.0,
                &scratch.0.join(JOURNAL_FILE),
                &scratch.0.join(JOURNAL_PENDING),
                &journal,
            )
            .expect("halted fixture");
            let before = fs::read(scratch.0.join(JOURNAL_FILE)).expect("retained ledger");
            assert_eq!(
                review_history_limit(&scratch.0, manifest.end_at_ms - 1),
                Err(Error::Invalid)
            );
            assert_eq!(
                review_history_limit(&scratch.0, manifest.end_at_ms),
                Ok(HISTORY_LIMIT_BYTES)
            );
            assert_eq!(
                fs::read(scratch.0.join(JOURNAL_FILE)).expect("unchanged ledger"),
                before
            );
        }
        journal.halt_reason = Some("unrecognized".to_owned());
        replace_private(
            &scratch.0,
            &scratch.0.join(JOURNAL_FILE),
            &scratch.0.join(JOURNAL_PENDING),
            &journal,
        )
        .expect("invalid halt fixture");
        assert_eq!(
            review_history_limit(&scratch.0, manifest.end_at_ms),
            Err(Error::Invalid)
        );
        journal.halt_reason = Some("usage_invalid".to_owned());
        journal.reserved_nano_usd = 0;
        replace_private(
            &scratch.0,
            &scratch.0.join(JOURNAL_FILE),
            &scratch.0.join(JOURNAL_PENDING),
            &journal,
        )
        .expect("inconsistent ledger fixture");
        assert_eq!(
            review_history_limit(&scratch.0, manifest.end_at_ms),
            Err(Error::Configuration)
        );
    }

    /// Waiting trials remain unavailable even after expiry until a terminal seal exists.
    #[test]
    fn expired_completed_journal_allows_review_only_after_terminal_seal() {
        let scratch = Scratch::new();
        let manifest = review_fixture_manifest(2_100_000);
        write_new_private(
            &scratch.0.join(MANIFEST_FILE),
            &serde_json::to_vec(&manifest).expect("manifest fixture"),
        )
        .expect("retained manifest");
        // publish the same journal fixture under different lifecycle states
        let write_journal = |journal: Value| {
            replace_private(
                &scratch.0,
                &scratch.0.join(JOURNAL_FILE),
                &scratch.0.join(JOURNAL_PENDING),
                &journal,
            )
            .expect("retained journal");
        };
        let mut waiting = review_fixture_journal(&manifest);
        waiting["status"] = serde_json::json!("waiting");
        write_journal(waiting);
        assert_eq!(
            review_history_limit(&scratch.0, manifest.end_at_ms),
            Err(Error::Invalid)
        );
        write_journal(review_fixture_journal(&manifest));
        assert_eq!(
            review_history_limit(&scratch.0, manifest.end_at_ms - 1),
            Err(Error::Invalid)
        );
        assert_eq!(
            review_history_limit(&scratch.0, manifest.end_at_ms),
            Ok(HISTORY_LIMIT_BYTES)
        );
    }
}
