//! Pure terminal-candidate proof policy before caller-owned persistence effects.

pub use crate::native_checkin_policy::AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS;
use crate::native_checkin_policy::AutomaticCheckinOutcome;

use super::{
    native_candidate_semantics::NativeCheckinCandidate,
    native_configuration::AutomaticTerminalRegion,
    native_terminal_config_loader::NativeTerminalConfigInstant,
};

const EARTH_RADIUS_METERS: f64 = 6_371_000.0;
const JAVASCRIPT_DATE_LIMIT_MS: f64 = 8_640_000_000_000_000.0;
const JAVASCRIPT_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Hold the validated configurable accuracy policy used before config loading.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalProofPolicy {
    max_location_accuracy_millimeters: u64,
}

impl NativeTerminalProofPolicy {
    /// Reject accuracy limits that TypeScript cannot represent exactly.
    pub const fn new(max_location_accuracy_millimeters: u64) -> Option<Self> {
        // the source constructor requires one non-negative safe integer
        if max_location_accuracy_millimeters > JAVASCRIPT_MAX_SAFE_INTEGER {
            return None;
        }
        Some(Self {
            max_location_accuracy_millimeters,
        })
    }

    /// Use the current production accuracy ceiling.
    pub const fn current() -> Self {
        Self {
            max_location_accuracy_millimeters: AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS
                as u64,
        }
    }
}

/// Carry one locked presence without any database mutation capability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalProofPresence<'a> {
    pub terminal_id: &'a str,
    pub exited_at: Option<NativeTerminalConfigInstant>,
    pub last_credited_at: Option<NativeTerminalConfigInstant>,
    pub last_observed_at: Option<NativeTerminalConfigInstant>,
}

/// Carry one exact retained configuration generation after loader validation.
#[derive(Clone, Copy, Debug)]
pub struct NativeTerminalProofConfig<'a> {
    pub activated_at: NativeTerminalConfigInstant,
    pub config_generation: u64,
    pub regions: &'a [AutomaticTerminalRegion<'a>],
}

/// Preserve the source loader's fixed-invalid versus transient-failure split.
#[derive(Clone, Copy, Debug)]
pub enum NativeTerminalProofConfigResult<'a> {
    Invalid,
    Retryable,
    Loaded(NativeTerminalProofConfig<'a>),
}

/// Preserve route-cache availability without performing provider or model reads.
#[derive(Clone, Copy, Debug)]
pub enum NativeTerminalCrossingDurations<'a> {
    Unavailable,
    Loaded(&'a [f64]),
}

/// Token proving terminal kind and accuracy passed before immutable-config loading.
#[derive(Clone, Copy, Debug)]
pub struct NativeTerminalConfigProofRequest<'a> {
    candidate: &'a NativeCheckinCandidate<'a>,
}

/// Token proving config, geometry and chronology reached route-cache evaluation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalCrossingProofRequest<'a> {
    captured_at_ms: i64,
    presence: NativeTerminalProofPresence<'a>,
    terminal_id: &'a str,
}

impl NativeTerminalCrossingProofRequest<'_> {
    /// Return the sole terminal whose current routes must be read.
    pub const fn terminal_id(&self) -> &str {
        self.terminal_id
    }
}

impl NativeTerminalConfigProofRequest<'_> {
    /// Return the exact generation requested from durable history.
    pub fn config_generation(&self) -> u64 {
        // only the terminal branch can construct this request
        let NativeCheckinCandidate::Terminal {
            config_generation, ..
        } = self.candidate
        else {
            unreachable!("terminal proof request must retain a terminal candidate")
        };
        *config_generation as u64
    }
}

/// Name the only caller-owned mutations allowed after pure proof evaluation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofCommand<'a> {
    RecordExit {
        event_at_ms: i64,
        terminal_id: &'a str,
    },
    RecordEntry {
        event_at_ms: i64,
        terminal_id: &'a str,
    },
}

impl NativeTerminalProofCommand<'_> {
    /// Return the source result after the caller commits this command.
    pub const fn completion(self) -> NativeTerminalProofCompletion {
        // bind each effect to its fixed post-commit proof shape
        match self {
            Self::RecordExit { .. } => NativeTerminalProofCompletion {
                credited: false,
                disposition: NativeTerminalProofDisposition::Final,
                outcome: AutomaticCheckinOutcome::OutsideTerminal,
            },
            Self::RecordEntry { .. } => NativeTerminalProofCompletion {
                credited: true,
                disposition: NativeTerminalProofDisposition::Final,
                outcome: AutomaticCheckinOutcome::Credited,
            },
        }
    }
}

/// Preserve whether a source proof is immutable-final or retryable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofDisposition {
    Final,
    Retryable,
}

impl NativeTerminalProofDisposition {
    /// Return the exact TypeScript literal.
    pub const fn as_str(self) -> &'static str {
        // preserve the response contract spelling
        match self {
            Self::Final => "final",
            Self::Retryable => "retryable",
        }
    }
}

/// Carry the proof shape available without a generated check-in identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalProofCompletion {
    pub credited: bool,
    pub disposition: NativeTerminalProofDisposition,
    pub outcome: AutomaticCheckinOutcome,
}

/// Return either a complete non-effect result or one caller-owned mutation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalProofDecision<'a> {
    Complete(NativeTerminalProofCompletion),
    Command(NativeTerminalProofCommand<'a>),
    ReadCrossings(NativeTerminalCrossingProofRequest<'a>),
}

impl NativeTerminalProofDecision<'_> {
    /// Project a completed shape while retaining an explicit route-read stage.
    pub const fn completion(self) -> Option<NativeTerminalProofCompletion> {
        // only the route-read request remains incomplete
        match self {
            Self::Complete(completion) => Some(completion),
            Self::Command(command) => Some(command.completion()),
            Self::ReadCrossings(_) => None,
        }
    }
}

/// Preserve the config-load boundary after terminal and accuracy checks.
#[derive(Clone, Copy, Debug)]
pub enum NativeTerminalProofStart<'a> {
    Complete(NativeTerminalProofCompletion),
    LoadConfig(NativeTerminalConfigProofRequest<'a>),
}

/// Reject unsupported candidate kinds and inaccurate terminal fixes before config work.
pub fn begin_native_terminal_candidate_proof<'a>(
    candidate: &'a NativeCheckinCandidate<'a>,
    policy: NativeTerminalProofPolicy,
) -> NativeTerminalProofStart<'a> {
    // vessel proof remains disabled before any terminal dependency is observed
    let NativeCheckinCandidate::Terminal { base, .. } = candidate else {
        return NativeTerminalProofStart::Complete(final_rejection(
            AutomaticCheckinOutcome::HistoryUnavailable,
        ));
    };
    // the strict parser already proves an exact unsigned 32-bit accuracy
    if base.accuracy_millimeters > policy.max_location_accuracy_millimeters as f64 {
        return NativeTerminalProofStart::Complete(final_rejection(
            AutomaticCheckinOutcome::LocationAccuracyTooLow,
        ));
    }
    NativeTerminalProofStart::LoadConfig(NativeTerminalConfigProofRequest { candidate })
}

/// Continue the pure proof after the caller resolves exact retained config history.
pub fn continue_native_terminal_candidate_proof<'a>(
    request: NativeTerminalConfigProofRequest<'a>,
    config_result: NativeTerminalProofConfigResult<'a>,
    presences: &'a [NativeTerminalProofPresence<'a>],
) -> NativeTerminalProofDecision<'a> {
    continue_native_terminal_candidate_proof_with_presence(
        request,
        config_result,
        // select the first transaction-locked presence for this terminal
        |terminal_id| {
            presences
                .iter()
                .find(|presence| presence.terminal_id == terminal_id)
                .copied()
        },
    )
}

/// Continue proof while deferring locked-presence observation until geometry is definitive.
pub fn continue_native_terminal_candidate_proof_with_presence<'a, F>(
    request: NativeTerminalConfigProofRequest<'a>,
    config_result: NativeTerminalProofConfigResult<'a>,
    locate_presence: F,
) -> NativeTerminalProofDecision<'a>
where
    F: FnOnce(&'a str) -> Option<NativeTerminalProofPresence<'a>>,
{
    let NativeCheckinCandidate::Terminal {
        base,
        config_generation,
        terminal_id,
    } = request.candidate
    else {
        unreachable!("terminal proof request must retain a terminal candidate")
    };
    // preserve fixed durable validation failure versus transient store failure
    let config = match config_result {
        NativeTerminalProofConfigResult::Invalid => {
            return NativeTerminalProofDecision::Complete(final_rejection(
                AutomaticCheckinOutcome::TerminalConfigUnavailable,
            ));
        }
        NativeTerminalProofConfigResult::Retryable => {
            return NativeTerminalProofDecision::Complete(retryable());
        }
        NativeTerminalProofConfigResult::Loaded(config) => config,
    };
    // require the requested generation and activation no later than capture
    if config.config_generation as f64 != *config_generation
        || config.activated_at.get() as f64 > base.captured_at_ms
    {
        return NativeTerminalProofDecision::Complete(final_rejection(
            AutomaticCheckinOutcome::TerminalConfigUnavailable,
        ));
    }
    let region = config.regions.iter().find(|region| {
        region.terminal_id.as_ref() == terminal_id.as_ref()
            && region.config_generation as f64 == *config_generation
    });
    // the exact generation must retain the addressed terminal
    let Some(region) = region else {
        return NativeTerminalProofDecision::Complete(final_rejection(
            AutomaticCheckinOutcome::TerminalNotFound,
        ));
    };
    let spatial = spatial_decision(
        base.latitude_e7,
        base.longitude_e7,
        base.accuracy_millimeters,
        region,
    );
    // boundary-crossing accuracy circles are never definitive observations
    if spatial == TerminalSpatialDecision::Uncertain {
        return NativeTerminalProofDecision::Complete(final_rejection(
            AutomaticCheckinOutcome::LocationAccuracyTooLow,
        ));
    }
    let presence = locate_presence(terminal_id.as_ref());
    // vanished proof locks keep the candidate retryable
    let Some(presence) = presence else {
        return NativeTerminalProofDecision::Complete(retryable());
    };
    let captured_at_ms = base.captured_at_ms as i64;
    let chronology_floor = chronology_floor(&presence);
    let equal_exit_entry = spatial == TerminalSpatialDecision::Inside
        && presence.exited_at.map(NativeTerminalConfigInstant::get) == Some(captured_at_ms);
    // reject chronology rollback and every equality except exit-to-entry
    if chronology_floor.is_some_and(|floor| {
        captured_at_ms < floor || (captured_at_ms == floor && !equal_exit_entry)
    }) {
        return NativeTerminalProofDecision::Complete(final_rejection(
            AutomaticCheckinOutcome::StaleEvent,
        ));
    }
    // a definitive outside event owns only chronology mutation
    if spatial == TerminalSpatialDecision::Outside {
        return NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordExit {
            event_at_ms: captured_at_ms,
            terminal_id: terminal_id.as_ref(),
        });
    }
    // enforce explicit departure chronology before route-cache work
    if presence.last_credited_at.is_some_and(|last_credited| {
        presence
            .exited_at
            .is_none_or(|exited| last_credited >= exited || exited.get() > captured_at_ms)
    }) {
        return NativeTerminalProofDecision::Complete(final_rejection(
            AutomaticCheckinOutcome::StaleEvent,
        ));
    }
    NativeTerminalProofDecision::ReadCrossings(NativeTerminalCrossingProofRequest {
        captured_at_ms,
        presence,
        terminal_id: terminal_id.as_ref(),
    })
}

/// Finish an admitted inside observation after the caller reads current routes.
pub fn finish_native_terminal_candidate_entry<'a>(
    request: NativeTerminalCrossingProofRequest<'a>,
    crossing_durations: NativeTerminalCrossingDurations<'_>,
) -> NativeTerminalProofDecision<'a> {
    let shortest_crossing = match crossing_durations {
        NativeTerminalCrossingDurations::Unavailable => None,
        NativeTerminalCrossingDurations::Loaded(values) => shortest_crossing_minutes(values),
    };
    // route-cache failures and empty usable duration sets remain retryable
    let Some(shortest_crossing) = shortest_crossing else {
        return NativeTerminalProofDecision::Complete(retryable());
    };
    // the eligibility helper denies only an active presence or live cooldown
    if !terminal_entry_eligible(&request.presence, request.captured_at_ms, shortest_crossing) {
        return NativeTerminalProofDecision::Complete(final_rejection(
            AutomaticCheckinOutcome::StaleEvent,
        ));
    }
    NativeTerminalProofDecision::Command(NativeTerminalProofCommand::RecordEntry {
        event_at_ms: request.captured_at_ms,
        terminal_id: request.terminal_id,
    })
}

/// Return one fixed immutable rejection.
const fn final_rejection(outcome: AutomaticCheckinOutcome) -> NativeTerminalProofCompletion {
    NativeTerminalProofCompletion {
        credited: false,
        disposition: NativeTerminalProofDisposition::Final,
        outcome,
    }
}

/// Return the source's sole retryable terminal proof.
const fn retryable() -> NativeTerminalProofCompletion {
    NativeTerminalProofCompletion {
        credited: false,
        disposition: NativeTerminalProofDisposition::Retryable,
        outcome: AutomaticCheckinOutcome::TemporarilyUnavailable,
    }
}

/// Classify the complete accuracy circle relative to one immutable region.
fn spatial_decision(
    latitude_e7: f64,
    longitude_e7: f64,
    accuracy_millimeters: f64,
    region: &AutomaticTerminalRegion<'_>,
) -> TerminalSpatialDecision {
    let distance_millimeters = distance_in_meters(
        latitude_e7 / 10_000_000.0,
        longitude_e7 / 10_000_000.0,
        f64::from(region.latitude_e7) / 10_000_000.0,
        f64::from(region.longitude_e7) / 10_000_000.0,
    ) * 1_000.0;
    let radius_millimeters = f64::from(region.radius_millimeters);
    // full containment includes exact boundary equality
    if distance_millimeters + accuracy_millimeters <= radius_millimeters {
        return TerminalSpatialDecision::Inside;
    }
    // full exclusion requires strict separation from the boundary
    if distance_millimeters - accuracy_millimeters > radius_millimeters {
        return TerminalSpatialDecision::Outside;
    }
    TerminalSpatialDecision::Uncertain
}

/// Port the source Haversine calculation in the same binary64 operation order.
fn distance_in_meters(
    left_latitude: f64,
    left_longitude: f64,
    right_latitude: f64,
    right_longitude: f64,
) -> f64 {
    let to_radians = |value: f64| (value * std::f64::consts::PI) / 180.0;
    let latitude_delta = to_radians(right_latitude - left_latitude);
    let longitude_delta = to_radians(right_longitude - left_longitude);
    let latitude_sine = (latitude_delta / 2.0).sin();
    let longitude_sine = (longitude_delta / 2.0).sin();
    let a = latitude_sine * latitude_sine
        + to_radians(left_latitude).cos()
            * to_radians(right_latitude).cos()
            * longitude_sine
            * longitude_sine;
    EARTH_RADIUS_METERS * 2.0 * a.sqrt().atan2((1.0 - a).sqrt())
}

/// Read the latest locked chronology timestamp, matching `Math.max` on valid dates.
fn chronology_floor(presence: &NativeTerminalProofPresence<'_>) -> Option<i64> {
    [
        presence.last_observed_at,
        presence.exited_at,
        presence.last_credited_at,
    ]
    .into_iter()
    .flatten()
    .map(NativeTerminalConfigInstant::get)
    .max()
}

/// Select the shortest finite positive current crossing duration.
fn shortest_crossing_minutes(values: &[f64]) -> Option<f64> {
    let mut shortest: Option<f64> = None;
    // preserve `filter(Number.isFinite && > 0)` before the minimum
    for value in values.iter().copied() {
        // invalid and non-positive route values cannot contribute
        if !value.is_finite() || value <= 0.0 {
            continue;
        }
        shortest = Some(match shortest {
            Some(current) if current <= value => current,
            _ => value,
        });
    }
    shortest
}

/// Apply active-presence and event-time cooldown policy without writes.
fn terminal_entry_eligible(
    presence: &NativeTerminalProofPresence<'_>,
    captured_at_ms: i64,
    shortest_crossing_minutes: f64,
) -> bool {
    // a first entry has no cooldown
    let Some(last_credited) = presence.last_credited_at else {
        return true;
    };
    // every subsequent entry requires a later recorded exit
    let Some(exited) = presence.exited_at else {
        return false;
    };
    // equality still represents an active terminal presence
    if exited <= last_credited {
        return false;
    }
    let cooldown_ends_at = last_credited.get() as f64 + shortest_crossing_minutes * 2.0 * 60_000.0;
    // an invalid JavaScript Date compares false and therefore does not deny
    let Some(cooldown_ends_at) = time_clip(cooldown_ends_at) else {
        return true;
    };
    captured_at_ms >= cooldown_ends_at
}

/// Match JavaScript Date TimeClip for finite cooldown arithmetic.
fn time_clip(value: f64) -> Option<i64> {
    // Date rejects non-finite values and magnitudes beyond this inclusive bound
    if !value.is_finite() || value.abs() > JAVASCRIPT_DATE_LIMIT_MS {
        return None;
    }
    Some(value.trunc() as i64)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TerminalSpatialDecision {
    Inside,
    Outside,
    Uncertain,
}

#[cfg(test)]
#[path = "native_terminal_candidate_proof_policy_tests.rs"]
mod tests;
