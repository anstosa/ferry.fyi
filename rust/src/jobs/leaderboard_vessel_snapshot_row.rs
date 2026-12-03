//! Project synthetic WSF vessel observations into aggregate-only retained snapshot rows.

use std::fmt;

use super::{
    wsf_schedule_pair_refresh::wsf_date_to_timestamp, wsf_short_refresh_json::WsfVesselLocation,
};

const JS_MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
const MINUTE_MS: i64 = 60_000;
const MAX_SAILING_AGE_SECONDS: i64 = 12 * 60 * 60;
const MAX_FUTURE_DEPARTURE_SECONDS: i64 = 60;

/// Keep the vessel detector disabled while only aggregate verification is retained.
pub const LEADERBOARD_VESSEL_DETECTOR_ENABLED: bool = false;
pub const LEADERBOARD_VESSEL_FUTURE_CEILING_MS: i64 = 5 * MINUTE_MS;
pub const LEADERBOARD_VESSEL_GAP_CEILING_MS: i64 = 10 * MINUTE_MS;
pub const LEADERBOARD_VESSEL_PROCESSING_CEILING_MS: i64 = 5 * MINUTE_MS;
pub const LEADERBOARD_VESSEL_SOURCE_CEILING_MS: i64 = 5 * MINUTE_MS;
pub const AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS: i64 = 12 * 60 * 60 * 1_000;

/// Carry every conservative pre-freeze retention input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSnapshotPolicy {
    pub candidate_retention_ms: i64,
    pub future_ceiling_ms: i64,
    pub gap_ceiling_ms: i64,
    pub processing_ceiling_ms: i64,
    pub source_ceiling_ms: i64,
}

pub const DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY: LeaderboardVesselSnapshotPolicy =
    LeaderboardVesselSnapshotPolicy {
        candidate_retention_ms: AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS,
        future_ceiling_ms: LEADERBOARD_VESSEL_FUTURE_CEILING_MS,
        gap_ceiling_ms: LEADERBOARD_VESSEL_GAP_CEILING_MS,
        processing_ceiling_ms: LEADERBOARD_VESSEL_PROCESSING_CEILING_MS,
        source_ceiling_ms: LEADERBOARD_VESSEL_SOURCE_CEILING_MS,
    };

/// Retain separately validated fields before any retention sum is attempted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ValidatedLeaderboardVesselSnapshotPolicy {
    candidate_retention_ms: i64,
    future_ceiling_ms: i64,
    gap_ceiling_ms: i64,
    processing_ceiling_ms: i64,
    source_ceiling_ms: i64,
}

impl ValidatedLeaderboardVesselSnapshotPolicy {
    /// Return the validated candidate retention term.
    pub const fn candidate_retention_ms(self) -> i64 {
        self.candidate_retention_ms
    }
    /// Return the validated future source-clock allowance.
    pub const fn future_ceiling_ms(self) -> i64 {
        self.future_ceiling_ms
    }
    /// Return the validated source-gap allowance.
    pub const fn gap_ceiling_ms(self) -> i64 {
        self.gap_ceiling_ms
    }
    /// Return the validated processing allowance.
    pub const fn processing_ceiling_ms(self) -> i64 {
        self.processing_ceiling_ms
    }
    /// Return the validated source-lag allowance.
    pub const fn source_ceiling_ms(self) -> i64 {
        self.source_ceiling_ms
    }
}

/// Hold invalid policy fields or arithmetic outside row outcomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotPolicyError {
    InvalidSnapshotPolicy,
}

impl fmt::Display for LeaderboardVesselSnapshotPolicyError {
    /// Preserve the exact source policy failure token.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid_snapshot_policy")
    }
}

/// Carry every already-decoded public WSF field consumed by row projection.
#[derive(Clone, Copy, PartialEq)]
pub struct LeaderboardVesselSnapshotLocation<'a> {
    pub arriving_terminal_id: Option<i64>,
    pub at_dock: bool,
    pub departing_terminal_id: i64,
    pub heading: f64,
    pub in_service: bool,
    pub latitude: f64,
    pub left_dock: Option<&'a str>,
    pub longitude: f64,
    pub speed: f64,
    pub time_stamp: &'a str,
    pub vessel_id: i64,
}

impl<'a> From<&'a WsfVesselLocation> for LeaderboardVesselSnapshotLocation<'a> {
    /// Borrow the accepted decoded provider shape without creating a second parser owner.
    fn from(location: &'a WsfVesselLocation) -> Self {
        Self {
            arriving_terminal_id: location.arriving_terminal_id.as_option().copied(),
            at_dock: location.at_dock,
            departing_terminal_id: location.departing_terminal_id,
            heading: location.heading,
            in_service: location.in_service,
            latitude: location.latitude,
            left_dock: location.left_dock.as_deref(),
            longitude: location.longitude,
            speed: location.speed,
            time_stamp: &location.time_stamp,
            vessel_id: location.vessel_id,
        }
    }
}

/// Retain one aggregate-verification row without exposing entity data in failures.
#[derive(Clone, PartialEq)]
pub struct LeaderboardVesselSnapshotRow {
    pub arriving_terminal_id: Option<i64>,
    pub departed_at_seconds: Option<i64>,
    pub departing_terminal_id: i64,
    pub heading_degrees: f64,
    pub in_maintenance: bool,
    pub in_service: bool,
    pub is_at_dock: bool,
    pub latitude: f64,
    pub longitude: f64,
    pub minute_bucket_start_ms: i64,
    pub received_at_ms: i64,
    pub retain_until_ms: i64,
    pub sailing_id: Option<String>,
    pub source_observed_at_ms: i64,
    pub speed_knots: f64,
    pub vessel_id: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotRowError {
    InvalidCoordinates,
    InvalidMotion,
    InvalidSourceTime,
    MissingVessel,
    UnstableSailing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotBuildError {
    Policy(LeaderboardVesselSnapshotPolicyError),
    Row(LeaderboardVesselSnapshotRowError),
}

impl From<LeaderboardVesselSnapshotRowError> for LeaderboardVesselSnapshotBuildError {
    /// Preserve ordinary row rejection separately from policy failure.
    fn from(error: LeaderboardVesselSnapshotRowError) -> Self {
        Self::Row(error)
    }
}

/// Validate policy fields without prematurely evaluating retention sums.
pub fn validate_leaderboard_vessel_snapshot_policy(
    policy: LeaderboardVesselSnapshotPolicy,
) -> Result<ValidatedLeaderboardVesselSnapshotPolicy, LeaderboardVesselSnapshotPolicyError> {
    let minimum = DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY;
    // every source duration must be nonnegative, safe, and no smaller than pre-freeze policy
    if !valid_duration(policy.candidate_retention_ms)
        || !valid_duration(policy.future_ceiling_ms)
        || !valid_duration(policy.gap_ceiling_ms)
        || !valid_duration(policy.processing_ceiling_ms)
        || !valid_duration(policy.source_ceiling_ms)
        || policy.candidate_retention_ms < minimum.candidate_retention_ms
        || policy.future_ceiling_ms < minimum.future_ceiling_ms
        || policy.gap_ceiling_ms < minimum.gap_ceiling_ms
        || policy.processing_ceiling_ms < minimum.processing_ceiling_ms
        || policy.source_ceiling_ms < minimum.source_ceiling_ms
    {
        return Err(LeaderboardVesselSnapshotPolicyError::InvalidSnapshotPolicy);
    }
    Ok(ValidatedLeaderboardVesselSnapshotPolicy {
        candidate_retention_ms: policy.candidate_retention_ms,
        future_ceiling_ms: policy.future_ceiling_ms,
        gap_ceiling_ms: policy.gap_ceiling_ms,
        processing_ceiling_ms: policy.processing_ceiling_ms,
        source_ceiling_ms: policy.source_ceiling_ms,
    })
}

/// Compute the exact conservative pre-freeze retention sum.
pub fn leaderboard_vessel_snapshot_retention_ms(
    policy: &ValidatedLeaderboardVesselSnapshotPolicy,
) -> Result<i64, LeaderboardVesselSnapshotPolicyError> {
    checked_safe_sum(&[
        policy.candidate_retention_ms,
        policy.future_ceiling_ms,
        policy.source_ceiling_ms,
        policy.gap_ceiling_ms,
        policy.processing_ceiling_ms,
    ])
}

/// Add one source-gap margin on both retained window edges.
pub fn leaderboard_vessel_snapshot_storage_retention_ms(
    policy: &ValidatedLeaderboardVesselSnapshotPolicy,
) -> Result<i64, LeaderboardVesselSnapshotPolicyError> {
    checked_safe_sum(&[
        leaderboard_vessel_snapshot_retention_ms(policy)?,
        policy.gap_ceiling_ms,
        policy.gap_ceiling_ms,
    ])
}

/// Build one retained row with metadata lookup deferred until public guards pass.
pub fn build_leaderboard_vessel_snapshot_row<F>(
    location: &LeaderboardVesselSnapshotLocation<'_>,
    received_at_ms: i64,
    policy: &ValidatedLeaderboardVesselSnapshotPolicy,
    metadata_lookup: F,
) -> Result<LeaderboardVesselSnapshotRow, LeaderboardVesselSnapshotBuildError>
where
    F: FnOnce(&str) -> Option<bool>,
{
    let source_observed_at_ms = parse_wsf_source_observed_at_ms(location.time_stamp)
        .ok_or(LeaderboardVesselSnapshotRowError::InvalidSourceTime)?;
    // source time precedes all other validation and entity access
    if !is_positive_safe_integer(received_at_ms)
        || i128::from(source_observed_at_ms)
            > i128::from(received_at_ms) + i128::from(policy.future_ceiling_ms())
    {
        return Err(LeaderboardVesselSnapshotRowError::InvalidSourceTime.into());
    }
    // coordinates precede motion, state, and metadata
    if !location.latitude.is_finite()
        || !location.longitude.is_finite()
        || !(-90.0..=90.0).contains(&location.latitude)
        || !(-180.0..=180.0).contains(&location.longitude)
    {
        return Err(LeaderboardVesselSnapshotRowError::InvalidCoordinates.into());
    }
    // motion precedes public state and metadata
    if !location.speed.is_finite()
        || !location.heading.is_finite()
        || !(0.0..=100.0).contains(&location.speed)
        || !(0.0..=360.0).contains(&location.heading)
    {
        return Err(LeaderboardVesselSnapshotRowError::InvalidMotion.into());
    }
    // decoded booleans already satisfy source type checks
    if !is_positive_safe_integer(location.vessel_id) {
        return Err(LeaderboardVesselSnapshotRowError::UnstableSailing.into());
    }
    let vessel_id = location.vessel_id.to_string();
    let in_maintenance =
        metadata_lookup(&vessel_id).ok_or(LeaderboardVesselSnapshotRowError::MissingVessel)?;
    // route validation intentionally follows hydrated metadata lookup
    if !is_positive_safe_integer(location.departing_terminal_id)
        || location
            .arriving_terminal_id
            .is_some_and(|value| !is_positive_safe_integer(value))
    {
        return Err(LeaderboardVesselSnapshotRowError::UnstableSailing.into());
    }
    let departed_at_seconds = parse_wsf_departed_at_seconds(location.left_dock);
    let underway = location.in_service && !location.at_dock;
    let sailing_id = if underway {
        Some(
            stable_sailing_id(location, departed_at_seconds, received_at_ms, &vessel_id)
                .ok_or(LeaderboardVesselSnapshotRowError::UnstableSailing)?,
        )
    } else {
        None
    };
    let minute_bucket_start_ms = source_observed_at_ms.div_euclid(MINUTE_MS) * MINUTE_MS;
    let retention_ms = leaderboard_vessel_snapshot_storage_retention_ms(policy)
        .map_err(LeaderboardVesselSnapshotBuildError::Policy)?;
    let retain_until_ms = source_observed_at_ms
        .checked_add(retention_ms)
        .filter(|value| *value <= JS_MAX_SAFE_INTEGER)
        .ok_or(LeaderboardVesselSnapshotRowError::InvalidSourceTime)?;
    Ok(LeaderboardVesselSnapshotRow {
        arriving_terminal_id: location.arriving_terminal_id,
        departed_at_seconds: (departed_at_seconds > 0).then_some(departed_at_seconds),
        departing_terminal_id: location.departing_terminal_id,
        heading_degrees: location.heading,
        in_maintenance,
        in_service: location.in_service,
        is_at_dock: location.at_dock,
        latitude: location.latitude,
        longitude: location.longitude,
        minute_bucket_start_ms,
        received_at_ms,
        retain_until_ms,
        sailing_id,
        source_observed_at_ms,
        speed_knots: location.speed,
        vessel_id,
    })
}

/// Accept one nonnegative JavaScript-safe duration.
fn valid_duration(value: i64) -> bool {
    (0..=JS_MAX_SAFE_INTEGER).contains(&value)
}

/// Accept one positive JavaScript-safe identity or clock.
fn is_positive_safe_integer(value: i64) -> bool {
    (1..=JS_MAX_SAFE_INTEGER).contains(&value)
}

/// Sum policy terms without JavaScript safe-integer overflow.
fn checked_safe_sum(values: &[i64]) -> Result<i64, LeaderboardVesselSnapshotPolicyError> {
    let mut total = 0_i64;
    // stop on arithmetic or JavaScript safe-integer overflow
    for value in values {
        total = total
            .checked_add(*value)
            .filter(|sum| *sum <= JS_MAX_SAFE_INTEGER)
            .ok_or(LeaderboardVesselSnapshotPolicyError::InvalidSnapshotPolicy)?;
    }
    Ok(total)
}

/// Parse the anchored source timestamp with an exact four-digit offset.
fn parse_wsf_source_observed_at_ms(value: &str) -> Option<i64> {
    let inner = value.strip_prefix("/Date(")?.strip_suffix(")/")?;
    // require one sign and exactly four offset digits
    if inner.len() < 6 || !inner.is_ascii() {
        return None;
    }
    let split = inner.len() - 5;
    let (milliseconds, offset) = inner.split_at(split);
    // milliseconds are positive unsigned source digits
    if !matches!(offset.as_bytes()[0], b'+' | b'-')
        || !offset.as_bytes()[1..].iter().all(u8::is_ascii_digit)
        || milliseconds.is_empty()
        || !milliseconds.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    milliseconds
        .parse::<i64>()
        .ok()
        .filter(|value| is_positive_safe_integer(*value))
}

/// Adapt the accepted WSF date helper into positive integer seconds.
fn parse_wsf_departed_at_seconds(value: Option<&str>) -> i64 {
    let seconds = value.map_or(0.0, wsf_date_to_timestamp);
    // the accepted integer row port fails closed outside helper-produced positive seconds
    if !seconds.is_finite()
        || seconds <= 0.0
        || seconds.fract() != 0.0
        || seconds > JS_MAX_SAFE_INTEGER as f64
    {
        return 0;
    }
    seconds as i64
}

/// Derive one stable underway sailing identity at exact freshness boundaries.
fn stable_sailing_id(
    location: &LeaderboardVesselSnapshotLocation<'_>,
    departed_at_seconds: i64,
    received_at_ms: i64,
    vessel_id: &str,
) -> Option<String> {
    let arriving_terminal_id = location.arriving_terminal_id?;
    let now_seconds = received_at_ms.div_euclid(1_000);
    // underway identity is bounded by distinct terminals and departure freshness
    if location.departing_terminal_id == arriving_terminal_id
        || departed_at_seconds <= 0
        || departed_at_seconds < now_seconds - MAX_SAILING_AGE_SECONDS
        || departed_at_seconds > now_seconds + MAX_FUTURE_DEPARTURE_SECONDS
    {
        return None;
    }
    Some(format!(
        "{vessel_id}:{departed_at_seconds}:{}:{arriving_terminal_id}",
        location.departing_terminal_id
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const RECEIVED_AT_MS: i64 = 1_755_432_030_000;
    const SOURCE_AT_MS: i64 = RECEIVED_AT_MS - 4_877;
    const LEFT_DOCK_SECONDS: i64 = RECEIVED_AT_MS / 1_000 - 60;

    // build one valid synthetic provider observation
    fn location() -> LeaderboardVesselSnapshotLocation<'static> {
        LeaderboardVesselSnapshotLocation {
            arriving_terminal_id: Some(2),
            at_dock: false,
            departing_terminal_id: 1,
            heading: 270.0,
            in_service: true,
            latitude: 47.61,
            left_dock: Some("/Date(1755431970000-0700)/"),
            longitude: -122.43,
            speed: 14.2,
            time_stamp: "/Date(1755432025123-0700)/",
            vessel_id: 123,
        }
    }

    // obtain the field-validated default policy
    fn policy() -> ValidatedLeaderboardVesselSnapshotPolicy {
        validate_leaderboard_vessel_snapshot_policy(DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY)
            .expect("default snapshot policy is valid")
    }

    // retain all unit-explicit SQL fields and stable sailing identity
    #[test]
    fn builds_exact_snapshot_row() {
        let row =
            build_leaderboard_vessel_snapshot_row(&location(), RECEIVED_AT_MS, &policy(), |_| {
                Some(false)
            })
            .unwrap();
        assert_eq!(row.arriving_terminal_id, Some(2));
        assert_eq!(row.departed_at_seconds, Some(LEFT_DOCK_SECONDS));
        assert_eq!(row.departing_terminal_id, 1);
        assert_eq!(row.heading_degrees, 270.0);
        assert!(!row.in_maintenance);
        assert!(row.in_service);
        assert!(!row.is_at_dock);
        assert_eq!(row.latitude, 47.61);
        assert_eq!(row.longitude, -122.43);
        assert_eq!(
            row.minute_bucket_start_ms,
            SOURCE_AT_MS.div_euclid(MINUTE_MS) * MINUTE_MS
        );
        assert_eq!(row.received_at_ms, RECEIVED_AT_MS);
        assert_eq!(row.retain_until_ms, SOURCE_AT_MS + 45_900_000);
        assert_eq!(
            row.sailing_id.as_deref(),
            Some(format!("123:{LEFT_DOCK_SECONDS}:1:2").as_str())
        );
        assert_eq!(row.source_observed_at_ms, SOURCE_AT_MS);
        assert_eq!(row.speed_knots, 14.2);
        assert_eq!(row.vessel_id, "123");
    }

    // prove public guards reject before lazy metadata access
    #[test]
    fn preserves_guard_order_and_lazy_metadata() {
        let lookups = Cell::new(0);
        let cases = [
            {
                let mut value = location();
                value.time_stamp = "invalid";
                value
            },
            {
                let mut value = location();
                value.latitude = f64::NAN;
                value
            },
            {
                let mut value = location();
                value.speed = f64::INFINITY;
                value
            },
        ];
        // source, coordinate and motion failures all avoid metadata
        for value in cases {
            let result =
                build_leaderboard_vessel_snapshot_row(&value, RECEIVED_AT_MS, &policy(), |_| {
                    lookups.set(lookups.get() + 1);
                    Some(false)
                });
            assert!(result.is_err());
        }
        assert_eq!(lookups.get(), 0);

        let missing =
            build_leaderboard_vessel_snapshot_row(&location(), RECEIVED_AT_MS, &policy(), |_| {
                lookups.set(lookups.get() + 1);
                None
            });
        assert!(matches!(
            missing,
            Err(LeaderboardVesselSnapshotBuildError::Row(
                LeaderboardVesselSnapshotRowError::MissingVessel
            ))
        ));
        let mut invalid_route = location();
        invalid_route.departing_terminal_id = 0;
        let invalid_route = build_leaderboard_vessel_snapshot_row(
            &invalid_route,
            RECEIVED_AT_MS,
            &policy(),
            |_| {
                lookups.set(lookups.get() + 1);
                Some(false)
            },
        );
        assert!(matches!(
            invalid_route,
            Err(LeaderboardVesselSnapshotBuildError::Row(
                LeaderboardVesselSnapshotRowError::UnstableSailing
            ))
        ));
        assert_eq!(lookups.get(), 2);
    }

    // retain nonsailing rows and enforce inclusive underway freshness
    #[test]
    fn preserves_sailing_boundaries() {
        let mut docked = location();
        docked.arriving_terminal_id = None;
        docked.at_dock = true;
        docked.left_dock = None;
        let row = build_leaderboard_vessel_snapshot_row(&docked, RECEIVED_AT_MS, &policy(), |_| {
            Some(true)
        })
        .unwrap();
        assert_eq!(row.sailing_id, None);
        assert_eq!(row.departed_at_seconds, None);
        assert!(row.in_maintenance);

        let mut boundary = location();
        boundary.left_dock = Some("/Date(1755388830000-0700)/");
        assert!(
            build_leaderboard_vessel_snapshot_row(&boundary, RECEIVED_AT_MS, &policy(), |_| Some(
                false
            ),)
            .is_ok()
        );
        boundary.left_dock = Some("/Date(1755388829000-0700)/");
        assert!(matches!(
            build_leaderboard_vessel_snapshot_row(&boundary, RECEIVED_AT_MS, &policy(), |_| Some(
                false
            ),),
            Err(LeaderboardVesselSnapshotBuildError::Row(
                LeaderboardVesselSnapshotRowError::UnstableSailing
            ))
        ));
    }

    // preserve anchored source timestamps and the accepted departure helper
    #[test]
    fn preserves_both_wsf_date_contracts() {
        assert_eq!(
            parse_wsf_source_observed_at_ms("/Date(1234+0700)/"),
            Some(1_234)
        );
        assert_eq!(parse_wsf_source_observed_at_ms("x/Date(1234-0700)/"), None);
        assert_eq!(parse_wsf_source_observed_at_ms("/Date(☃-0700)/"), None);
        assert_eq!(
            parse_wsf_departed_at_seconds(Some("x/Date(1500-7)/tail")),
            2
        );
        assert_eq!(parse_wsf_departed_at_seconds(Some("/Date(1500+0700)/")), 0);
    }

    // validate field minima independently from exceptional sum overflow
    #[test]
    fn validates_policy_and_retention() {
        let validated = policy();
        assert_eq!(
            leaderboard_vessel_snapshot_retention_ms(&validated),
            Ok(44_700_000)
        );
        assert_eq!(
            leaderboard_vessel_snapshot_storage_retention_ms(&validated),
            Ok(45_900_000)
        );
        assert_eq!(
            validate_leaderboard_vessel_snapshot_policy(LeaderboardVesselSnapshotPolicy {
                gap_ceiling_ms: LEADERBOARD_VESSEL_GAP_CEILING_MS - 1,
                ..DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY
            }),
            Err(LeaderboardVesselSnapshotPolicyError::InvalidSnapshotPolicy)
        );
        let overflow =
            validate_leaderboard_vessel_snapshot_policy(LeaderboardVesselSnapshotPolicy {
                candidate_retention_ms: JS_MAX_SAFE_INTEGER,
                ..DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY
            })
            .unwrap();
        assert_eq!(
            leaderboard_vessel_snapshot_storage_retention_ms(&overflow),
            Err(LeaderboardVesselSnapshotPolicyError::InvalidSnapshotPolicy)
        );
    }
}
