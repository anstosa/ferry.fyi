//! Bind authenticated foreground leaderboard account routes to physical PostgreSQL.

use super::postgres::{Lease, Pool, ReadinessDatabase};
use ferry_application::api::authenticated_leaderboard_route::{
    AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardPreferences,
    AuthenticatedLeaderboardPreferencesOutcome, AuthenticatedLeaderboardPreferencesUpdate,
    AuthenticatedTerminalCheckinOutcome, AuthenticatedTerminalCheckinReason,
    AuthenticatedTerminalLocation, AuthenticatedTerminalPresenceOutcome,
    AuthenticatedTerminalPresenceReason, AuthenticatedVesselCheckin,
    AuthenticatedVesselCheckinOutcome, AuthenticatedVesselCheckinReason,
};
use ferry_application::api::leaderboard_ordinary_dispatch::{
    LeaderboardOrdinaryDispatchBody, LeaderboardOrdinaryDispatchInput,
};
use ferry_application::http::http_date::parse_header_date;
use ferry_application::ssr::snapshot_scalars::ecmascript_iso;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::Row;

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
const LEADERBOARDS_FLAG: &str = "leaderboards";
const AUTOMATIC_FLAG: &str = "automaticLeaderboardCheckins";
const MAX_LOCATION_AGE_MS: i64 = 5 * 60_000;
const MAX_FUTURE_LOCATION_MS: i64 = 60_000;
const MAX_LOCATION_ACCURACY_METERS: f64 = 100.0;
const TERMINAL_GEOFENCE_METERS: f64 = 304.8;
const VESSEL_PROXIMITY_METERS: f64 = 250.0;
const MIN_OFFSHORE_DISTANCE_METERS: f64 = 152.4;
const CORE_DATA: &str = include_str!("../../../shared/data/wsf-core.json");
const COASTLINE_DATA: &str = include_str!("../../../server/data/noaa-enc-harbour-puget-sound.json");

/// Identify the source parser error selected before a typed leaderboard mutation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum InputError {
    Preferences,
    TerminalLocation,
    VesselCheckin,
}

impl InputError {
    /// Return the exact source error message for the selected body profile.
    pub(super) const fn message(self) -> &'static str {
        match self {
            Self::Preferences => "Invalid leaderboard preferences",
            Self::TerminalLocation => "Invalid foreground location payload",
            Self::VesselCheckin => "Invalid vessel check-in payload",
        }
    }
}

/// Decode and sanitize one generic leaderboard preference body.
pub(super) fn preferences_input(
    value: &serde_json::Value,
) -> Result<LeaderboardOrdinaryDispatchInput<'static>, InputError> {
    let fields = value.as_object().ok_or(InputError::Preferences)?;
    let display = fields.get("displayName");
    let initials = fields.get("initials");
    // the two source aliases are mutually exclusive even when either is null
    if display.is_some() && initials.is_some() {
        return Err(InputError::Preferences);
    }
    let label = display.or(initials);
    let display_name = match label {
        Some(serde_json::Value::String(value)) => {
            Some(normalize_display_name(value).ok_or(InputError::Preferences)?)
        }
        Some(_) => return Err(InputError::Preferences),
        None => None,
    };
    let update = AuthenticatedLeaderboardPreferencesUpdate {
        automatic_checkins_enabled: optional_boolean(fields, "automaticCheckinsEnabled")?,
        display_name,
        notifications_enabled: optional_boolean(fields, "notificationsEnabled")?,
        opted_out: optional_boolean(fields, "optedOut")?,
        supporter_badge_visible: optional_boolean(fields, "supporterBadgeVisible")?,
        use_full_name: optional_boolean(fields, "useFullName")?,
        verbose_notifications_enabled: optional_boolean(fields, "verboseNotificationsEnabled")?,
    };
    Ok(LeaderboardOrdinaryDispatchInput {
        body: LeaderboardOrdinaryDispatchBody::Preferences(update),
    })
}

/// Decode one foreground terminal entry or exit body.
pub(super) fn terminal_location_input(
    value: &serde_json::Value,
) -> Result<LeaderboardOrdinaryDispatchInput<'static>, InputError> {
    let location = parse_location(value).ok_or(InputError::TerminalLocation)?;
    Ok(LeaderboardOrdinaryDispatchInput {
        body: LeaderboardOrdinaryDispatchBody::TerminalLocation(location),
    })
}

/// Decode one foreground vessel body without trusting a caller-supplied terminal id.
pub(super) fn vessel_checkin_input(
    value: &serde_json::Value,
) -> Result<LeaderboardOrdinaryDispatchInput<'static>, InputError> {
    let fields = value.as_object().ok_or(InputError::VesselCheckin)?;
    let vessel_id = fields
        .get("vesselId")
        .and_then(serde_json::Value::as_str)
        .ok_or(InputError::VesselCheckin)?
        .to_owned();
    let sailing_id = fields
        .get("sailingId")
        .and_then(serde_json::Value::as_str)
        .ok_or(InputError::VesselCheckin)?
        .to_owned();
    let location = parse_location_fields(fields, "vessel").ok_or(InputError::VesselCheckin)?;
    Ok(LeaderboardOrdinaryDispatchInput {
        body: LeaderboardOrdinaryDispatchBody::VesselCheckin(AuthenticatedVesselCheckin {
            accuracy_meters: location.accuracy_meters,
            latitude: location.latitude,
            longitude: location.longitude,
            observed_at: location.observed_at,
            sailing_id,
            vessel_id,
        }),
    })
}

const SUBJECT_FEATURE_SQL: &str = r#"
SELECT NOT "killSwitch" AND (
  "enabled" OR EXISTS (
    SELECT 1 FROM "FeatureFlagAllowlists" WHERE "name" = $1 AND "subject" = $2
  )
)
FROM "FeatureFlags"
WHERE "name" = $1
"#;

const PROFILE_INSERT_SQL: &str = r#"
INSERT INTO "LeaderboardProfiles" (
  "subject", "automaticCheckinsEnabled", "displayName", "notificationsEnabled",
  "optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", "useFullName",
  "verboseNotificationsEnabled", "createdAt", "updatedAt"
) VALUES ($1, FALSE, '', TRUE, FALSE, FALSE, TRUE, FALSE, FALSE, NOW(), NOW())
ON CONFLICT ("subject") DO NOTHING
"#;

const PROFILE_SELECT_SQL: &str = r#"
SELECT "automaticCheckinsEnabled", "displayName", "notificationsEnabled", "optedOut",
  "supporterBadgePreferenceSet", "supporterBadgeVisible", "useFullName",
  "verboseNotificationsEnabled"
FROM "LeaderboardProfiles"
WHERE "subject" = $1
"#;

const TERMINAL_STATUS_SQL: &str = r#"
SELECT COALESCE((
  SELECT "lastCreditedAt" IS NOT NULL
    AND ("exitedAt" IS NULL OR "exitedAt" < "lastCreditedAt")
  FROM "LeaderboardTerminalPresences"
  WHERE "subject" = $1 AND "terminalId" = $2
), FALSE)
"#;

const VESSEL_STATUS_SQL: &str = r#"
SELECT EXISTS (
  SELECT 1
  FROM "LeaderboardCheckins" AS checkin
  WHERE checkin."subject" = $1
    AND checkin."kind" = 'vessel'
    AND checkin."sailingId" = (
      SELECT snapshot."sailingId"
      FROM "LeaderboardVesselVerificationSnapshots" AS snapshot
      WHERE snapshot."vesselId" = $2
        AND snapshot."inService" = TRUE
        AND snapshot."isAtDock" = FALSE
        AND snapshot."sailingId" IS NOT NULL
        AND snapshot."sourceObservedAtMs" >=
          (EXTRACT(EPOCH FROM clock_timestamp()) * 1000)::bigint - 300000
        AND snapshot."sourceObservedAtMs" <=
          (EXTRACT(EPOCH FROM clock_timestamp()) * 1000)::bigint + 60000
      ORDER BY snapshot."sourceObservedAtMs" DESC
      LIMIT 1
    )
)
"#;

/// Decode one optional boolean preference while rejecting null and non-boolean values.
fn optional_boolean(
    fields: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<Option<bool>, InputError> {
    match fields.get(name) {
        None => Ok(None),
        Some(serde_json::Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(InputError::Preferences),
    }
}

/// Decode only the source foreground location fields while ignoring unrelated keys.
fn parse_location(value: &serde_json::Value) -> Option<AuthenticatedTerminalLocation> {
    let fields = value.as_object()?;
    let terminal_id = fields.get("terminalId")?.as_str()?;
    parse_location_fields(fields, terminal_id)
}

/// Decode one location with a caller-selected terminal identity.
fn parse_location_fields(
    fields: &serde_json::Map<String, serde_json::Value>,
    terminal_id: &str,
) -> Option<AuthenticatedTerminalLocation> {
    let accuracy_meters = fields.get("accuracyMeters")?.as_f64()?;
    let latitude = fields.get("latitude")?.as_f64()?;
    let longitude = fields.get("longitude")?.as_f64()?;
    let observed_at = fields.get("observedAt")?.as_str()?;
    // JSON numbers are finite, but retain the source's explicit coordinate bounds
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return None;
    }
    Some(AuthenticatedTerminalLocation {
        accuracy_meters,
        latitude,
        longitude,
        observed_at: observed_at.to_owned(),
        terminal_id: terminal_id.to_owned(),
    })
}

/// Normalize and moderate one public label without reading account profile names.
fn normalize_display_name(value: &str) -> Option<String> {
    // source NFC normally arrives from browser strings; reject unsafe scalar categories first
    if value.chars().any(unsafe_label_character) {
        return None;
    }
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut characters = normalized.chars();
    let first = characters.next()?;
    let length = normalized.encode_utf16().count();
    if length > 80 || !label_word_character(first) {
        return None;
    }
    // permit letters, marks, numbers, spaces, periods, apostrophes, and hyphens only
    for character in characters {
        if !label_word_character(character) && !matches!(character, ' ' | '.' | '\'' | '-') {
            return None;
        }
    }
    let policy = policy_label(&normalized);
    if matches!(
        policy.as_str(),
        "admin"
            | "administrator"
            | "anonymous"
            | "deleted"
            | "ferry fyi"
            | "ferryfyi"
            | "moderator"
            | "support"
            | "system"
    ) {
        return None;
    }
    // compare complete normalized words rather than unrelated substrings
    if policy.split([' ', '.', '\'', '-']).any(|word| {
        matches!(
            word,
            "asshole" | "bitch" | "cunt" | "fuck" | "motherfucker" | "shit"
        )
    }) {
        return None;
    }
    Some(normalized)
}

/// Reject controls, format controls, private-use scalars, and noncharacters.
fn unsafe_label_character(character: char) -> bool {
    let value = u32::from(character);
    character.is_control()
        || matches!(
            value,
            0x00ad
                | 0x0600..=0x0605
                | 0x061c
                | 0x06dd
                | 0x070f
                | 0x0890..=0x0891
                | 0x08e2
                | 0x180e
                | 0x200b..=0x200f
                | 0x202a..=0x202e
                | 0x2060..=0x2064
                | 0x2066..=0x206f
                | 0xfeff
                | 0xfff9..=0xfffb
                | 0x110bd
                | 0x110cd
                | 0x13430..=0x1343f
                | 0x1bca0..=0x1bca3
                | 0x1d173..=0x1d17a
                | 0xe000..=0xf8ff
                | 0xf0000..=0xffffd
                | 0x100000..=0x10fffd
        )
        || value & 0xffff >= 0xfffe
}

/// Accept Unicode letters, numbers, and the combining-mark blocks used by names.
fn label_word_character(character: char) -> bool {
    let value = u32::from(character);
    character.is_alphanumeric()
        || matches!(
            value,
            0x0300..=0x036f
                | 0x0483..=0x0489
                | 0x0591..=0x05bd
                | 0x05bf
                | 0x05c1..=0x05c2
                | 0x05c4..=0x05c5
                | 0x05c7
                | 0x0610..=0x061a
                | 0x064b..=0x065f
                | 0x0670
                | 0x06d6..=0x06ed
                | 0x1ab0..=0x1aff
                | 0x1dc0..=0x1dff
                | 0x20d0..=0x20ff
                | 0xfe20..=0xfe2f
        )
}

/// Fold common Latin diacritics and source leetspeak before word moderation.
fn policy_label(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    // lower case first, then drop combining marks and fold common Latin bases
    for character in value.chars().flat_map(char::to_lowercase) {
        if combining_mark(character) {
            continue;
        }
        let folded = match character {
            '0' => 'o',
            '1' => 'i',
            '3' => 'e',
            '4' | '@' => 'a',
            '$' => 's',
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ĥ' | 'ħ' => 'h',
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ĵ' => 'j',
            'ķ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' => 's',
            'ţ' | 'ť' | 'ŧ' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ŵ' => 'w',
            'ý' | 'ÿ' | 'ŷ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            other => other,
        };
        output.push(folded);
    }
    output
}

/// Recognize combining marks removed by the source's NFKD moderation view.
fn combining_mark(character: char) -> bool {
    matches!(
        u32::from(character),
        0x0300..=0x036f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f
    )
}

/// Name physical failures without retaining subject or profile values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Driver,
    Projection,
    Unavailable,
}

/// Retain only the physical capacity dedicated to foreground leaderboard requests.
pub(super) struct Database {
    coastline: Arc<CoastlinePolicy>,
    pool: Pool,
    terminals: Arc<HashMap<String, TerminalPolicy>>,
}

impl Database {
    /// Allocate a bounded foreground pool without issuing a query.
    pub(super) fn new(database: &ReadinessDatabase) -> Arc<Self> {
        Arc::new(Self {
            coastline: Arc::new(coastline_policy()),
            pool: database.pool(6),
            terminals: Arc::new(terminal_policy()),
        })
    }

    /// Create one independently mutable request-local effect adapter.
    pub(super) fn effects(self: &Arc<Self>) -> Effects {
        Effects(Arc::clone(self))
    }

    /// Close every idle session after request admission has stopped.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// Check out one session inside the foreground operation budget.
    async fn checkout(&self, deadline: Instant) -> Result<Lease, DatabaseError> {
        timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(DatabaseError::Unavailable)
    }

    /// Run one bounded query and return its session to the pool.
    async fn query_opt(
        &self,
        sql: &'static str,
        params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
    ) -> Result<Option<Row>, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.checkout(deadline).await?;
        let row = lease
            .bounded(deadline, lease.client().query_opt(sql, params))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.pool.release(lease);
        Ok(row)
    }
}

/// Implement the typed private route surface over one retained physical pool.
pub(super) struct Effects(Arc<Database>);

impl AuthenticatedLeaderboardEffects for Effects {
    type Error = DatabaseError;

    /// Evaluate kill, global enablement, then exact subject allowlisting.
    async fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> Result<bool, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"INSERT INTO "FeatureFlags" ("name","enabled","killSwitch","serverPolicyGeneration","createdAt","updatedAt") VALUES ($1,FALSE,FALSE,0,NOW(),NOW()) ON CONFLICT ("name") DO NOTHING"#,
                    &[&LEADERBOARDS_FLAG],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        let enabled = lease
            .bounded(
                deadline,
                lease
                    .client()
                    .query_one(SUBJECT_FEATURE_SQL, &[&LEADERBOARDS_FLAG, &subject]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?
            .try_get(0)
            .map_err(|_| DatabaseError::Projection)?;
        self.0.pool.release(lease);
        Ok(enabled)
    }

    /// Remove private leaderboard state while retaining scores under one random identity.
    async fn delete_account<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> Result<(), Self::Error> {
        let anonymized = anonymized_subject()?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        let result = delete_account(&lease, deadline, subject, &anonymized).await;
        // a failed transaction must not return an open transaction to the pool
        if result.is_err() {
            let _ = lease
                .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
                .await;
        }
        self.0.pool.release(lease);
        result
    }

    /// Read only active subject-and-terminal presence chronology.
    async fn terminal_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        terminal_id: &'effect str,
    ) -> Result<bool, Self::Error> {
        self.0
            .query_opt(TERMINAL_STATUS_SQL, &[&subject, &terminal_id])
            .await?
            .ok_or(DatabaseError::Projection)?
            .try_get(0)
            .map_err(|_| DatabaseError::Projection)
    }

    /// Join only a fresh stable vessel snapshot to an existing credited sailing.
    async fn vessel_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        vessel_id: &'effect str,
    ) -> Result<bool, Self::Error> {
        self.0
            .query_opt(VESSEL_STATUS_SQL, &[&subject, &vessel_id])
            .await?
            .ok_or(DatabaseError::Projection)?
            .try_get(0)
            .map_err(|_| DatabaseError::Projection)
    }

    /// Find or create the source-default profile without allocating any other account state.
    async fn read_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> Result<AuthenticatedLeaderboardPreferences, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        ensure_profile(&lease, deadline, subject).await?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(PROFILE_SELECT_SQL, &[&subject]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        let preferences = project_preferences(&row)?;
        self.0.pool.release(lease);
        Ok(preferences)
    }

    /// Apply one sanitized update under the canonical policy lock order.
    async fn update_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
        update: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        let result = update_preferences(&lease, deadline, subject, &update).await;
        // preserve transaction atomicity on driver, projection, or policy failures
        if result.is_err() {
            let _ = lease
                .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
                .await;
        }
        self.0.pool.release(lease);
        result
    }

    /// Validate and serialize one manual vessel credit against durable live snapshots.
    async fn checkin_vessel<'effect>(
        &'effect mut self,
        subject: &'effect str,
        checkin: AuthenticatedVesselCheckin,
    ) -> Result<AuthenticatedVesselCheckinOutcome, Self::Error> {
        let now_ms = now_millis()?;
        if let Err(reason) = vessel_location_time(&checkin.observed_at, now_ms) {
            return Ok(AuthenticatedVesselCheckinOutcome::Rejected(reason));
        }
        // reject imprecise coordinates before reading live state or policy storage
        if !accurate(checkin.accuracy_meters) {
            return Ok(AuthenticatedVesselCheckinOutcome::Rejected(
                AuthenticatedVesselCheckinReason::LocationAccuracyTooLow,
            ));
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        let snapshot = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "sailingId","receivedAtMs","latitude","longitude","inService","isAtDock","departedAtSeconds","departingTerminalId","arrivingTerminalId" FROM "LeaderboardVesselVerificationSnapshots" WHERE "vesselId"=$1 ORDER BY "sourceObservedAtMs" DESC LIMIT 1"#,
                    &[&checkin.vessel_id],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        let Some(snapshot) = snapshot else {
            self.0.pool.release(lease);
            return Ok(AuthenticatedVesselCheckinOutcome::Rejected(
                AuthenticatedVesselCheckinReason::UnknownOrUnstableSailing,
            ));
        };
        let stable = stable_vessel_snapshot(&snapshot, now_ms)?;
        let Some(stable) = stable.filter(|snapshot| snapshot.sailing_id == checkin.sailing_id)
        else {
            self.0.pool.release(lease);
            return Ok(AuthenticatedVesselCheckinOutcome::Rejected(
                AuthenticatedVesselCheckinReason::UnknownOrUnstableSailing,
            ));
        };
        let distance = point_distance_meters(
            checkin.latitude,
            checkin.longitude,
            stable.latitude,
            stable.longitude,
        );
        // require the complete accuracy circle to remain within vessel proximity
        if distance + checkin.accuracy_meters > VESSEL_PROXIMITY_METERS {
            self.0.pool.release(lease);
            return Ok(AuthenticatedVesselCheckinOutcome::Rejected(
                AuthenticatedVesselCheckinReason::NotNearLiveVessel,
            ));
        }
        if let Err(reason) = offshore(
            checkin.latitude,
            checkin.longitude,
            checkin.accuracy_meters,
            &self.0.coastline,
        ) {
            self.0.pool.release(lease);
            return Ok(AuthenticatedVesselCheckinOutcome::Rejected(reason));
        }
        let result = vessel_checkin(
            &lease,
            deadline,
            subject,
            &checkin.vessel_id,
            &stable.sailing_id,
        )
        .await;
        // never return an open failed transaction to shared capacity
        if result.is_err() {
            let _ = lease
                .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
                .await;
        }
        self.0.pool.release(lease);
        result
    }

    /// Validate and serialize one terminal entry against reviewed static geography.
    async fn checkin_terminal<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> Result<AuthenticatedTerminalCheckinOutcome, Self::Error> {
        let now_ms = now_millis()?;
        let event_ms = match location_time(&location.observed_at, now_ms) {
            Ok(value) => value,
            Err(reason) => {
                return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
                    cooldown_ends_at: None,
                    reason,
                });
            }
        };
        // reject imprecise coordinates before reading terminal policy or storage
        if !accurate(location.accuracy_meters) {
            return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
                cooldown_ends_at: None,
                reason: AuthenticatedTerminalCheckinReason::LocationAccuracyTooLow,
            });
        }
        let Some(terminal) = self.0.terminals.get(&location.terminal_id) else {
            return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
                cooldown_ends_at: None,
                reason: AuthenticatedTerminalCheckinReason::TerminalNotFound,
            });
        };
        let distance = distance_meters(location.latitude, location.longitude, terminal);
        let inside = distance + location.accuracy_meters <= TERMINAL_GEOFENCE_METERS;
        let outside = distance - location.accuracy_meters > TERMINAL_GEOFENCE_METERS;
        // an accuracy circle intersecting the geofence boundary cannot drive state
        if !inside && !outside {
            return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
                cooldown_ends_at: None,
                reason: AuthenticatedTerminalCheckinReason::LocationUncertain,
            });
        }
        let Some(crossing_minutes) = terminal.shortest_crossing_minutes else {
            return Ok(AuthenticatedTerminalCheckinOutcome::RouteDataWarming);
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        let result = terminal_checkin(
            &lease,
            deadline,
            subject,
            &location.terminal_id,
            event_ms,
            crossing_minutes,
            outside,
        )
        .await;
        // never return an open failed transaction to shared capacity
        if result.is_err() {
            let _ = lease
                .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
                .await;
        }
        self.0.pool.release(lease);
        result
    }

    /// Validate and serialize one terminal exit against reviewed static geography.
    async fn record_terminal_presence<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> Result<AuthenticatedTerminalPresenceOutcome, Self::Error> {
        let now_ms = now_millis()?;
        let event_ms = match presence_location_time(&location.observed_at, now_ms) {
            Ok(value) => value,
            Err(reason) => return Ok(AuthenticatedTerminalPresenceOutcome::Rejected(reason)),
        };
        // reject imprecise coordinates before reading terminal policy or storage
        if !accurate(location.accuracy_meters) {
            return Ok(AuthenticatedTerminalPresenceOutcome::Rejected(
                AuthenticatedTerminalPresenceReason::LocationAccuracyTooLow,
            ));
        }
        let Some(terminal) = self.0.terminals.get(&location.terminal_id) else {
            return Ok(AuthenticatedTerminalPresenceOutcome::Rejected(
                AuthenticatedTerminalPresenceReason::TerminalNotFound,
            ));
        };
        let distance = distance_meters(location.latitude, location.longitude, terminal);
        // only an accuracy circle wholly outside the terminal can close presence
        if distance - location.accuracy_meters <= TERMINAL_GEOFENCE_METERS {
            return Ok(AuthenticatedTerminalPresenceOutcome::Rejected(
                AuthenticatedTerminalPresenceReason::NotOutsideGeofence,
            ));
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        let result =
            terminal_exit(&lease, deadline, subject, &location.terminal_id, event_ms).await;
        // never return an open failed transaction to shared capacity
        if result.is_err() {
            let _ = lease
                .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
                .await;
        }
        self.0.pool.release(lease);
        result
    }
}

/// Retain only public terminal coordinates and the shortest route crossing policy.
struct TerminalPolicy {
    latitude: f64,
    longitude: f64,
    shortest_crossing_minutes: Option<i64>,
}

/// One longitude-latitude coordinate from the reviewed ENC snapshot.
#[derive(Clone, Copy)]
struct Point {
    latitude: f64,
    longitude: f64,
}

type Ring = Vec<Point>;
type Polygon = Vec<Ring>;

/// Retain coverage polygons separately from coastline segments for fail-closed evaluation.
struct CoastlinePolicy {
    coastline: Vec<Vec<Point>>,
    coverage: Vec<Polygon>,
}

/// Retain one stable live vessel projection from durable WSF snapshot ingestion.
struct StableVesselSnapshot {
    latitude: f64,
    longitude: f64,
    sailing_id: String,
}

/// Parse the reviewed embedded core snapshot into the minimal foreground policy.
fn terminal_policy() -> HashMap<String, TerminalPolicy> {
    let root: serde_json::Value = serde_json::from_str(CORE_DATA).expect("reviewed WSF core JSON");
    let terminals = root
        .get("terminals")
        .and_then(serde_json::Value::as_object)
        .expect("reviewed WSF terminals");
    let routes = root
        .get("routes")
        .and_then(serde_json::Value::as_object)
        .expect("reviewed WSF routes");
    let mut crossings: HashMap<&str, i64> = HashMap::new();
    // preserve the source's shortest positive crossing across every terminal route
    for route in routes.values() {
        let Some(minutes) = route
            .get("crossingTime")
            .and_then(serde_json::Value::as_i64)
        else {
            continue;
        };
        if minutes <= 0 {
            continue;
        }
        let Some(ids) = route
            .get("terminalIds")
            .and_then(serde_json::Value::as_array)
        else {
            continue;
        };
        for id in ids.iter().filter_map(serde_json::Value::as_str) {
            crossings
                .entry(id)
                .and_modify(|current| *current = (*current).min(minutes))
                .or_insert(minutes);
        }
    }
    let mut policy = HashMap::with_capacity(terminals.len());
    // retain only finite coordinate pairs addressable by canonical terminal id
    for (id, terminal) in terminals {
        let Some(location) = terminal.get("location") else {
            continue;
        };
        let Some(latitude) = location.get("latitude").and_then(serde_json::Value::as_f64) else {
            continue;
        };
        let Some(longitude) = location
            .get("longitude")
            .and_then(serde_json::Value::as_f64)
        else {
            continue;
        };
        if !latitude.is_finite() || !longitude.is_finite() {
            continue;
        }
        policy.insert(
            id.clone(),
            TerminalPolicy {
                latitude,
                longitude,
                shortest_crossing_minutes: crossings.get(id.as_str()).copied(),
            },
        );
    }
    policy
}

/// Parse only coverage polygons and coastline lines from the reviewed ENC snapshot.
fn coastline_policy() -> CoastlinePolicy {
    let root: serde_json::Value =
        serde_json::from_str(COASTLINE_DATA).expect("reviewed NOAA ENC JSON");
    let features = root
        .get("features")
        .and_then(serde_json::Value::as_array)
        .expect("reviewed NOAA ENC features");
    let mut policy = CoastlinePolicy {
        coastline: Vec::new(),
        coverage: Vec::new(),
    };
    // accept only the two snapshot layers and their reviewed GeoJSON geometry families
    for feature in features {
        let Some(layer) = feature
            .get("properties")
            .and_then(|properties| properties.get("snapshotLayer"))
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let Some(geometry) = feature
            .get("geometry")
            .and_then(serde_json::Value::as_object)
        else {
            continue;
        };
        let Some(kind) = geometry.get("type").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Some(coordinates) = geometry.get("coordinates") else {
            continue;
        };
        match (layer, kind) {
            ("coverage", "Polygon") => {
                if let Some(polygon) = parse_polygon(coordinates) {
                    policy.coverage.push(polygon);
                }
            }
            ("coverage", "MultiPolygon") => {
                let Some(polygons) = coordinates.as_array() else {
                    continue;
                };
                // preserve every independently addressable coverage polygon
                for polygon in polygons {
                    if let Some(polygon) = parse_polygon(polygon) {
                        policy.coverage.push(polygon);
                    }
                }
            }
            ("coastline", "LineString") => {
                if let Some(line) = parse_line(coordinates) {
                    policy.coastline.push(line);
                }
            }
            ("coastline", "MultiLineString") => {
                let Some(lines) = coordinates.as_array() else {
                    continue;
                };
                // preserve every independently addressable coastline string
                for line in lines {
                    if let Some(line) = parse_line(line) {
                        policy.coastline.push(line);
                    }
                }
            }
            _ => {}
        }
    }
    policy
}

/// Decode one complete GeoJSON polygon without retaining arbitrary properties.
fn parse_polygon(value: &serde_json::Value) -> Option<Polygon> {
    let rings = value.as_array()?;
    let mut polygon = Vec::with_capacity(rings.len());
    // one malformed ring rejects the containing geometry like the source evaluator
    for ring in rings {
        polygon.push(parse_line(ring)?);
    }
    (!polygon.is_empty()).then_some(polygon)
}

/// Decode one complete GeoJSON coordinate sequence.
fn parse_line(value: &serde_json::Value) -> Option<Vec<Point>> {
    let positions = value.as_array()?;
    let mut line = Vec::with_capacity(positions.len());
    // one malformed position rejects the containing line
    for position in positions {
        let coordinates = position.as_array()?;
        let longitude = coordinates.first()?.as_f64()?;
        let latitude = coordinates.get(1)?.as_f64()?;
        if !longitude.is_finite() || !latitude.is_finite() {
            return None;
        }
        line.push(Point {
            latitude,
            longitude,
        });
    }
    Some(line)
}

/// Sample integral Unix milliseconds for source-equivalent location age checks.
fn now_millis() -> Result<i64, DatabaseError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .ok_or(DatabaseError::Unavailable)
}

/// Parse a foreground entry timestamp and classify source age failures.
fn location_time(
    observed_at: &str,
    now_ms: i64,
) -> Result<i64, AuthenticatedTerminalCheckinReason> {
    let Some(event_ms) = parse_header_date(Some(observed_at))
        .resolve(|_| None)
        .ok()
        .flatten()
    else {
        return Err(AuthenticatedTerminalCheckinReason::StaleLocation);
    };
    if now_ms.saturating_sub(event_ms) > MAX_LOCATION_AGE_MS {
        return Err(AuthenticatedTerminalCheckinReason::StaleLocation);
    }
    if event_ms.saturating_sub(now_ms) > MAX_FUTURE_LOCATION_MS {
        return Err(AuthenticatedTerminalCheckinReason::FutureLocation);
    }
    Ok(event_ms)
}

/// Parse a foreground exit timestamp and classify source age failures.
fn presence_location_time(
    observed_at: &str,
    now_ms: i64,
) -> Result<i64, AuthenticatedTerminalPresenceReason> {
    let Some(event_ms) = parse_header_date(Some(observed_at))
        .resolve(|_| None)
        .ok()
        .flatten()
    else {
        return Err(AuthenticatedTerminalPresenceReason::StaleLocation);
    };
    if now_ms.saturating_sub(event_ms) > MAX_LOCATION_AGE_MS {
        return Err(AuthenticatedTerminalPresenceReason::StaleLocation);
    }
    if event_ms.saturating_sub(now_ms) > MAX_FUTURE_LOCATION_MS {
        return Err(AuthenticatedTerminalPresenceReason::FutureLocation);
    }
    Ok(event_ms)
}

/// Parse a foreground vessel timestamp and classify source age failures.
fn vessel_location_time(
    observed_at: &str,
    now_ms: i64,
) -> Result<i64, AuthenticatedVesselCheckinReason> {
    let Some(event_ms) = parse_header_date(Some(observed_at))
        .resolve(|_| None)
        .ok()
        .flatten()
    else {
        return Err(AuthenticatedVesselCheckinReason::StaleLocation);
    };
    if now_ms.saturating_sub(event_ms) > MAX_LOCATION_AGE_MS {
        return Err(AuthenticatedVesselCheckinReason::StaleLocation);
    }
    if event_ms.saturating_sub(now_ms) > MAX_FUTURE_LOCATION_MS {
        return Err(AuthenticatedVesselCheckinReason::FutureLocation);
    }
    Ok(event_ms)
}

/// Require a finite nonnegative accuracy circle within the source ceiling.
fn accurate(accuracy_meters: f64) -> bool {
    accuracy_meters.is_finite() && (0.0..=MAX_LOCATION_ACCURACY_METERS).contains(&accuracy_meters)
}

/// Reproduce the source haversine distance for one terminal coordinate.
fn distance_meters(latitude: f64, longitude: f64, terminal: &TerminalPolicy) -> f64 {
    point_distance_meters(latitude, longitude, terminal.latitude, terminal.longitude)
}

/// Reproduce the source haversine distance for two coordinate pairs.
fn point_distance_meters(
    latitude: f64,
    longitude: f64,
    other_latitude: f64,
    other_longitude: f64,
) -> f64 {
    let latitude_delta = (other_latitude - latitude).to_radians();
    let longitude_delta = (other_longitude - longitude).to_radians();
    let a = (latitude_delta / 2.0).sin().powi(2)
        + latitude.to_radians().cos()
            * other_latitude.to_radians().cos()
            * (longitude_delta / 2.0).sin().powi(2);
    6_371_000.0 * 2.0 * a.sqrt().atan2((1.0 - a).sqrt())
}

/// Reject stale, docked, incomplete, or temporally unstable vessel snapshots.
fn stable_vessel_snapshot(
    row: &Row,
    now_ms: i64,
) -> Result<Option<StableVesselSnapshot>, DatabaseError> {
    let sailing_id: Option<String> = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let received_at_ms: i64 = row.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let latitude: f64 = row.try_get(2).map_err(|_| DatabaseError::Projection)?;
    let longitude: f64 = row.try_get(3).map_err(|_| DatabaseError::Projection)?;
    let in_service: bool = row.try_get(4).map_err(|_| DatabaseError::Projection)?;
    let is_at_dock: bool = row.try_get(5).map_err(|_| DatabaseError::Projection)?;
    let departed_at_seconds: Option<i64> = row.try_get(6).map_err(|_| DatabaseError::Projection)?;
    let departing_terminal_id: i32 = row.try_get(7).map_err(|_| DatabaseError::Projection)?;
    let arriving_terminal_id: Option<i32> =
        row.try_get(8).map_err(|_| DatabaseError::Projection)?;
    let now_seconds = now_ms.div_euclid(1_000);
    let stable = in_service
        && !is_at_dock
        && latitude.is_finite()
        && longitude.is_finite()
        && received_at_ms >= now_ms.saturating_sub(300_000)
        && received_at_ms <= now_ms.saturating_add(60_000)
        && departed_at_seconds.is_some_and(|departed| {
            departed > 0
                && departed >= now_seconds.saturating_sub(12 * 60 * 60)
                && departed <= now_seconds.saturating_add(60)
        })
        && arriving_terminal_id.is_some_and(|arriving| arriving != departing_terminal_id);
    let Some(sailing_id) = sailing_id.filter(|_| stable) else {
        return Ok(None);
    };
    Ok(Some(StableVesselSnapshot {
        latitude,
        longitude,
        sailing_id,
    }))
}

/// Evaluate exact ENC coverage and minimum offshore distance for one location circle.
fn offshore(
    latitude: f64,
    longitude: f64,
    accuracy_meters: f64,
    policy: &CoastlinePolicy,
) -> Result<(), AuthenticatedVesselCheckinReason> {
    let point = Point {
        latitude,
        longitude,
    };
    if !policy
        .coverage
        .iter()
        .any(|polygon| point_in_polygon(point, polygon))
    {
        return Err(AuthenticatedVesselCheckinReason::CoastlineCoverageUnknown);
    }
    let mut nearest = f64::INFINITY;
    let mut found = false;
    // scan every reviewed coastline segment because the snapshot has no lossy spatial index
    for line in &policy.coastline {
        for segment in line.windows(2) {
            let [start, end] = segment else {
                continue;
            };
            found = true;
            nearest = nearest.min(segment_distance_meters(point, *start, *end));
        }
    }
    if !found || nearest - accuracy_meters < MIN_OFFSHORE_DISTANCE_METERS {
        return Err(AuthenticatedVesselCheckinReason::TooCloseToShore);
    }
    Ok(())
}

/// Test one coordinate against an outer ring and every hole.
fn point_in_polygon(point: Point, polygon: &Polygon) -> bool {
    let Some((outer, holes)) = polygon.split_first() else {
        return false;
    };
    point_in_ring(point, outer) && !holes.iter().any(|ring| point_in_ring(point, ring))
}

/// Apply the source ray-crossing test to one reviewed ring.
fn point_in_ring(point: Point, ring: &Ring) -> bool {
    let mut inside = false;
    let mut previous = None;
    // preserve source coordinate order and toggle on each eastward ray crossing
    for current in ring {
        if let Some(prior) = previous {
            let prior: &Point = prior;
            if (prior.latitude > point.latitude) != (current.latitude > point.latitude) {
                let crossing = (current.longitude - prior.longitude)
                    * (point.latitude - prior.latitude)
                    / (current.latitude - prior.latitude)
                    + prior.longitude;
                if point.longitude < crossing {
                    inside = !inside;
                }
            }
        }
        previous = Some(current);
    }
    inside
}

/// Project one local tangent-plane point for short shoreline distances.
fn local_meters(origin: Point, point: Point) -> (f64, f64) {
    let latitude_radians = origin.latitude.to_radians();
    (
        (point.longitude - origin.longitude).to_radians() * 6_371_000.0 * latitude_radians.cos(),
        (point.latitude - origin.latitude).to_radians() * 6_371_000.0,
    )
}

/// Measure the shortest local tangent-plane distance to one coastline segment.
fn segment_distance_meters(origin: Point, start: Point, end: Point) -> f64 {
    let a = local_meters(origin, start);
    let b = local_meters(origin, end);
    let delta = (b.0 - a.0, b.1 - a.1);
    let length_squared = delta.0.powi(2) + delta.1.powi(2);
    let fraction = if length_squared == 0.0 {
        0.0
    } else {
        (-(a.0 * delta.0 + a.1 * delta.1) / length_squared).clamp(0.0, 1.0)
    };
    (a.0 + fraction * delta.0).hypot(a.1 + fraction * delta.1)
}

/// Convert one validated nonnegative event millisecond to a PostgreSQL timestamp.
fn event_time(millis: i64) -> Result<SystemTime, DatabaseError> {
    u64::try_from(millis)
        .ok()
        .map(Duration::from_millis)
        .and_then(|duration| UNIX_EPOCH.checked_add(duration))
        .ok_or(DatabaseError::Projection)
}

/// Retain the policy and profile values needed by one locked manual mutation.
struct ManualPolicy {
    enabled: bool,
    notifications_enabled: bool,
}

/// Begin and lock parent, child, profile, and enrollments in canonical order.
async fn lock_manual_policy(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
) -> Result<ManualPolicy, DatabaseError> {
    lease
        .bounded(
            deadline,
            lease
                .client()
                .batch_execute("BEGIN; SET LOCAL statement_timeout = '2300ms'"),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    ensure_policy_flags(lease, deadline).await?;
    let flags = lease
        .bounded(
            deadline,
            lease.client().query(
                r#"SELECT "name","enabled","killSwitch" FROM "FeatureFlags" WHERE "name" IN ('leaderboards','automaticLeaderboardCheckins') ORDER BY CASE "name" WHEN 'leaderboards' THEN 0 ELSE 1 END FOR UPDATE"#,
                &[],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    let parent = flags.first().ok_or(DatabaseError::Projection)?;
    let parent_name: &str = parent.try_get(0).map_err(|_| DatabaseError::Projection)?;
    // deterministic ordering must produce the manual parent before its child flag
    if flags.len() != 2 || parent_name != LEADERBOARDS_FLAG {
        return Err(DatabaseError::Projection);
    }
    let globally_enabled: bool = parent.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let kill_switch: bool = parent.try_get(2).map_err(|_| DatabaseError::Projection)?;
    let allowlisted = lease
        .bounded(
            deadline,
            lease.client().query_opt(
                r#"SELECT 1 FROM "FeatureFlagAllowlists" WHERE "name" = $1 AND "subject" = $2"#,
                &[&LEADERBOARDS_FLAG, &subject],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?
        .is_some();
    ensure_profile(lease, deadline, subject).await?;
    let profile = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT "notificationsEnabled","optedOut" FROM "LeaderboardProfiles" WHERE "subject" = $1 FOR UPDATE"#,
                &[&subject],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    lease
        .bounded(
            deadline,
            lease.client().query(
                r#"SELECT "enrollmentId" FROM "LeaderboardAutomaticEnrollments" WHERE "subject" = $1 ORDER BY "enrollmentId" FOR UPDATE"#,
                &[&subject],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    let notifications_enabled = profile.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let opted_out: bool = profile.try_get(1).map_err(|_| DatabaseError::Projection)?;
    Ok(ManualPolicy {
        enabled: !kill_switch && (globally_enabled || allowlisted) && !opted_out,
        notifications_enabled,
    })
}

/// Insert and lock one subject-terminal chronology row after enrollment locks.
async fn lock_presence(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    terminal_id: &str,
) -> Result<Row, DatabaseError> {
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "LeaderboardTerminalPresences" ("subject","terminalId","lastCreditedAt","exitedAt","lastObservedAt","createdAt","updatedAt") VALUES ($1,$2,NULL,NULL,NULL,NOW(),NOW()) ON CONFLICT ("subject","terminalId") DO NOTHING"#,
                &[&subject, &terminal_id],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT "lastCreditedAt","exitedAt","lastObservedAt" FROM "LeaderboardTerminalPresences" WHERE "subject"=$1 AND "terminalId"=$2 FOR UPDATE"#,
                &[&subject, &terminal_id],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)
}

/// Commit one completed ordinary mutation before returning its public outcome.
async fn commit(lease: &Lease, deadline: Instant) -> Result<(), DatabaseError> {
    lease
        .bounded(deadline, lease.client().batch_execute("COMMIT"))
        .await
        .map_err(|_| DatabaseError::Driver)
}

/// Apply one validated terminal entry or verified outside observation atomically.
async fn terminal_checkin(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    terminal_id: &str,
    event_ms: i64,
    crossing_minutes: i64,
    outside: bool,
) -> Result<AuthenticatedTerminalCheckinOutcome, DatabaseError> {
    let policy = lock_manual_policy(lease, deadline, subject).await?;
    // recheck manual feature and opt-out state while policy rows remain locked
    if !policy.enabled {
        commit(lease, deadline).await?;
        return Ok(AuthenticatedTerminalCheckinOutcome::ParticipationDisabled);
    }
    let presence = lock_presence(lease, deadline, subject, terminal_id).await?;
    let last_credited: Option<SystemTime> =
        presence.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let exited: Option<SystemTime> = presence.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let last_observed: Option<SystemTime> =
        presence.try_get(2).map_err(|_| DatabaseError::Projection)?;
    let event = event_time(event_ms)?;
    // chronology equality is stale and cannot replay a prior entry or exit
    if last_observed.is_some_and(|last| event <= last) {
        commit(lease, deadline).await?;
        return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
            cooldown_ends_at: None,
            reason: AuthenticatedTerminalCheckinReason::StaleLocation,
        });
    }
    // an outside check-in closes active presence but never earns a score
    if outside {
        if last_credited.is_some() && exited.is_none() {
            lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"UPDATE "LeaderboardTerminalPresences" SET "exitedAt"=$3,"lastObservedAt"=$3,"updatedAt"=NOW() WHERE "subject"=$1 AND "terminalId"=$2"#,
                        &[&subject, &terminal_id, &event],
                    ),
                )
                .await
                .map_err(|_| DatabaseError::Driver)?;
        }
        commit(lease, deadline).await?;
        return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
            cooldown_ends_at: None,
            reason: AuthenticatedTerminalCheckinReason::OutsideGeofence,
        });
    }
    // a previous score requires a later verified exit before any cooldown can elapse
    if let Some(credited) = last_credited {
        if exited.is_none_or(|exit| exit <= credited) {
            commit(lease, deadline).await?;
            return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
                cooldown_ends_at: None,
                reason: AuthenticatedTerminalCheckinReason::MustLeaveTerminal,
            });
        }
        let cooldown_ms = crossing_minutes.saturating_mul(2).saturating_mul(60_000);
        let credited_ms = credited
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .ok_or(DatabaseError::Projection)?;
        let cooldown_end = credited_ms.saturating_add(cooldown_ms);
        if event_ms < cooldown_end {
            let cooldown_ends_at = ecmascript_iso(cooldown_end).ok_or(DatabaseError::Projection)?;
            commit(lease, deadline).await?;
            return Ok(AuthenticatedTerminalCheckinOutcome::Denied {
                cooldown_ends_at: Some(cooldown_ends_at),
                reason: AuthenticatedTerminalCheckinReason::Cooldown,
            });
        }
    }
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "LeaderboardCheckins" ("subject","kind","entityId","occurredAt","sailingId","createdAt","updatedAt") VALUES ($1,'terminal',$2,$3,NULL,NOW(),NOW())"#,
                &[&subject, &terminal_id, &event],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"UPDATE "LeaderboardTerminalPresences" SET "exitedAt"=NULL,"lastCreditedAt"=$3,"lastObservedAt"=$3,"updatedAt"=NOW() WHERE "subject"=$1 AND "terminalId"=$2"#,
                &[&subject, &terminal_id, &event],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    commit(lease, deadline).await?;
    Ok(AuthenticatedTerminalCheckinOutcome::Credited {
        notification_terminal_id: policy.notifications_enabled.then(|| terminal_id.to_owned()),
    })
}

/// Apply one validated terminal exit without retaining any location evidence.
async fn terminal_exit(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    terminal_id: &str,
    event_ms: i64,
) -> Result<AuthenticatedTerminalPresenceOutcome, DatabaseError> {
    let policy = lock_manual_policy(lease, deadline, subject).await?;
    // disabled participation ignores an exit without touching chronology
    if !policy.enabled {
        commit(lease, deadline).await?;
        return Ok(AuthenticatedTerminalPresenceOutcome::Ignored(None));
    }
    let presence = lock_presence(lease, deadline, subject, terminal_id).await?;
    let last_credited: Option<SystemTime> =
        presence.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let exited: Option<SystemTime> = presence.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let last_observed: Option<SystemTime> =
        presence.try_get(2).map_err(|_| DatabaseError::Projection)?;
    let event = event_time(event_ms)?;
    // chronology equality is stale and cannot replay a prior entry or exit
    if last_observed.is_some_and(|last| event <= last) {
        commit(lease, deadline).await?;
        return Ok(AuthenticatedTerminalPresenceOutcome::Rejected(
            AuthenticatedTerminalPresenceReason::StaleLocation,
        ));
    }
    // no active entry means the outside observation is an ordinary no-op
    if last_credited.is_none() || exited.is_some() {
        commit(lease, deadline).await?;
        return Ok(AuthenticatedTerminalPresenceOutcome::Ignored(None));
    }
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"UPDATE "LeaderboardTerminalPresences" SET "exitedAt"=$3,"lastObservedAt"=$3,"updatedAt"=NOW() WHERE "subject"=$1 AND "terminalId"=$2"#,
                &[&subject, &terminal_id, &event],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    commit(lease, deadline).await?;
    Ok(AuthenticatedTerminalPresenceOutcome::Recorded)
}

/// Apply one validated vessel credit under the global policy and sailing locks.
async fn vessel_checkin(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    vessel_id: &str,
    sailing_id: &str,
) -> Result<AuthenticatedVesselCheckinOutcome, DatabaseError> {
    let policy = lock_manual_policy(lease, deadline, subject).await?;
    let existing = lease
        .bounded(
            deadline,
            lease.client().query_opt(
                r#"SELECT "id" FROM "LeaderboardCheckins" WHERE "subject"=$1 AND "kind"='vessel' AND "sailingId"=$2 ORDER BY "id" FOR UPDATE LIMIT 1"#,
                &[&subject, &sailing_id],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?
        .is_some();
    // recheck manual feature and opt-out state while policy rows remain locked
    if !policy.enabled {
        commit(lease, deadline).await?;
        return Ok(AuthenticatedVesselCheckinOutcome::ParticipationDisabled);
    }
    if existing {
        commit(lease, deadline).await?;
        return Ok(AuthenticatedVesselCheckinOutcome::AlreadyCredited {
            sailing_id: sailing_id.to_owned(),
        });
    }
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "LeaderboardCheckins" ("subject","kind","entityId","occurredAt","sailingId","createdAt","updatedAt") VALUES ($1,'vessel',$2,NOW(),$3,NOW(),NOW())"#,
                &[&subject, &vessel_id, &sailing_id],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    commit(lease, deadline).await?;
    Ok(AuthenticatedVesselCheckinOutcome::Credited {
        sailing_id: sailing_id.to_owned(),
    })
}

/// Project the exact stored preference fields and unconfigured badge default.
fn project_preferences(row: &Row) -> Result<AuthenticatedLeaderboardPreferences, DatabaseError> {
    let badge_set: bool = row.try_get(4).map_err(|_| DatabaseError::Projection)?;
    let badge_visible: bool = row.try_get(5).map_err(|_| DatabaseError::Projection)?;
    Ok(AuthenticatedLeaderboardPreferences {
        automatic_checkins_enabled: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        display_name: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
        notifications_enabled: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
        opted_out: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
        supporter_badge_visible: if badge_set { badge_visible } else { true },
        use_full_name: row.try_get(6).map_err(|_| DatabaseError::Projection)?,
        verbose_notifications_enabled: row.try_get(7).map_err(|_| DatabaseError::Projection)?,
    })
}

/// Generate one RFC 4122 version-four pseudonymous score identity.
fn anonymized_subject() -> Result<String, DatabaseError> {
    let mut bytes = [0_u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| DatabaseError::Unavailable)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "deleted:{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    ))
}

/// Lock and anonymize one account in the source's global policy order.
async fn delete_account(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    anonymized: &str,
) -> Result<(), DatabaseError> {
    lease
        .bounded(
            deadline,
            lease
                .client()
                .batch_execute("BEGIN; SET LOCAL statement_timeout = '2300ms'"),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    ensure_policy_flags(lease, deadline).await?;
    lease
        .bounded(
            deadline,
            lease.client().query(
                r#"SELECT "name" FROM "FeatureFlags" WHERE "name" IN ('leaderboards','automaticLeaderboardCheckins') ORDER BY CASE "name" WHEN 'leaderboards' THEN 0 ELSE 1 END FOR UPDATE"#,
                &[],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    // follow profile, enrollment, receipt, presence, then check-in lock order
    for sql in [
        r#"SELECT "subject" FROM "LeaderboardProfiles" WHERE "subject" = $1 FOR UPDATE"#,
        r#"SELECT "enrollmentId" FROM "LeaderboardAutomaticEnrollments" WHERE "subject" = $1 ORDER BY "enrollmentId" FOR UPDATE"#,
        r#"SELECT receipt."id" FROM "LeaderboardAutomaticCandidateReceipts" AS receipt JOIN "LeaderboardAutomaticEnrollments" AS enrollment ON enrollment."enrollmentId" = receipt."enrollmentId" WHERE enrollment."subject" = $1 ORDER BY receipt."id" FOR UPDATE OF receipt"#,
        r#"SELECT "id" FROM "LeaderboardTerminalPresences" WHERE "subject" = $1 ORDER BY "terminalId" FOR UPDATE"#,
        r#"SELECT "id" FROM "LeaderboardCheckins" WHERE "subject" = $1 ORDER BY "id" FOR UPDATE"#,
    ] {
        lease
            .bounded(deadline, lease.client().query(sql, &[&subject]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
    }
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"DELETE FROM "LeaderboardAutomaticCandidateReceipts" WHERE "enrollmentId" IN (SELECT "enrollmentId" FROM "LeaderboardAutomaticEnrollments" WHERE "subject" = $1)"#,
                &[&subject],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"DELETE FROM "LeaderboardAutomaticEnrollments" WHERE "subject" = $1"#,
                &[&subject],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"UPDATE "LeaderboardCheckins" SET "subject" = $2, "updatedAt" = NOW() WHERE "subject" = $1"#,
                &[&subject, &anonymized],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    // remove private chronology and profile after retained scores lose their account join
    for sql in [
        r#"DELETE FROM "LeaderboardTerminalPresences" WHERE "subject" = $1"#,
        r#"DELETE FROM "LeaderboardProfiles" WHERE "subject" = $1"#,
    ] {
        lease
            .bounded(deadline, lease.client().execute(sql, &[&subject]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
    }
    advance_policy_generation(lease, deadline).await?;
    lease
        .bounded(deadline, lease.client().batch_execute("COMMIT"))
        .await
        .map_err(|_| DatabaseError::Driver)
}

/// Create both policy rows before taking their deterministic update locks.
async fn ensure_policy_flags(lease: &Lease, deadline: Instant) -> Result<(), DatabaseError> {
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "FeatureFlags" ("name","enabled","killSwitch","serverPolicyGeneration","createdAt","updatedAt") VALUES ($1,FALSE,FALSE,0,NOW(),NOW()),($2,FALSE,FALSE,0,NOW(),NOW()) ON CONFLICT ("name") DO NOTHING"#,
                &[&LEADERBOARDS_FLAG, &AUTOMATIC_FLAG],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    Ok(())
}

/// Create the source-default profile before a later read or update lock.
async fn ensure_profile(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
) -> Result<(), DatabaseError> {
    lease
        .bounded(
            deadline,
            lease.client().execute(PROFILE_INSERT_SQL, &[&subject]),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    Ok(())
}

/// Advance the automatic policy generation after one server-owned mutation.
async fn advance_policy_generation(lease: &Lease, deadline: Instant) -> Result<(), DatabaseError> {
    let changed = lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"UPDATE "FeatureFlags" SET "serverPolicyGeneration" = "serverPolicyGeneration" + 1, "updatedAt" = NOW() WHERE "name" = $1 AND "serverPolicyGeneration" < 9007199254740991"#,
                &[&AUTOMATIC_FLAG],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    // missing or exhausted policy rows cannot report a successful mutation
    if changed != 1 {
        return Err(DatabaseError::Projection);
    }
    Ok(())
}

/// Apply one profile mutation and native-credential revocation atomically.
async fn update_preferences(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    update: &AuthenticatedLeaderboardPreferencesUpdate,
) -> Result<AuthenticatedLeaderboardPreferencesOutcome, DatabaseError> {
    lease
        .bounded(
            deadline,
            lease
                .client()
                .batch_execute("BEGIN; SET LOCAL statement_timeout = '2300ms'"),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    ensure_policy_flags(lease, deadline).await?;
    lease
        .bounded(
            deadline,
            lease.client().query(
                r#"SELECT "name" FROM "FeatureFlags" WHERE "name" IN ('leaderboards','automaticLeaderboardCheckins') ORDER BY CASE "name" WHEN 'leaderboards' THEN 0 ELSE 1 END FOR UPDATE"#,
                &[],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    ensure_profile(lease, deadline, subject).await?;
    let current = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT "automaticCheckinsEnabled","displayName","notificationsEnabled","optedOut","supporterBadgePreferenceSet","supporterBadgeVisible","useFullName","verboseNotificationsEnabled" FROM "LeaderboardProfiles" WHERE "subject" = $1 FOR UPDATE"#,
                &[&subject],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    lease
        .bounded(
            deadline,
            lease.client().query(
                r#"SELECT "enrollmentId" FROM "LeaderboardAutomaticEnrollments" WHERE "subject" = $1 ORDER BY "enrollmentId" FOR UPDATE"#,
                &[&subject],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    // automatic enablement requires one currently healthy native boundary
    if update.automatic_checkins_enabled == Some(true) {
        let healthy = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT 1 FROM "LeaderboardAutomaticEnrollments" WHERE "subject" = $1 AND "health" = 'healthy' AND "revokedAt" IS NULL AND "tokenExpiresAt" > NOW() AND "detectorEnabled" = TRUE LIMIT 1"#,
                    &[&subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?
            .is_some();
        if !healthy {
            lease
                .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
                .await
                .map_err(|_| DatabaseError::Driver)?;
            return Ok(AuthenticatedLeaderboardPreferencesOutcome::HealthyEnrollmentRequired);
        }
    }
    let current_automatic: bool = current.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let current_opted_out: bool = current.try_get(3).map_err(|_| DatabaseError::Projection)?;
    let opted_out = update.opted_out.unwrap_or(current_opted_out);
    let requested_automatic = update.automatic_checkins_enabled;
    let automatic = if opted_out {
        false
    } else {
        requested_automatic.unwrap_or(current_automatic)
    };
    let policy_changed = automatic != current_automatic || opted_out != current_opted_out;
    let revoked = if opted_out || requested_automatic == Some(false) {
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"UPDATE "LeaderboardAutomaticEnrollments" SET "detectorEnabled" = FALSE, "health" = 'disabled', "healthUpdatedAt" = NOW(), "revokedAt" = NOW(), "updatedAt" = NOW() WHERE "subject" = $1 AND "revokedAt" IS NULL"#,
                    &[&subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?
    } else {
        0
    };
    let badge_set: bool = current.try_get(4).map_err(|_| DatabaseError::Projection)?;
    let badge_visible: bool = current.try_get(5).map_err(|_| DatabaseError::Projection)?;
    let display_name: String = current.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let notifications_enabled: bool = current.try_get(2).map_err(|_| DatabaseError::Projection)?;
    let use_full_name: bool = current.try_get(6).map_err(|_| DatabaseError::Projection)?;
    let verbose_notifications_enabled: bool =
        current.try_get(7).map_err(|_| DatabaseError::Projection)?;
    let next_display_name = update.display_name.as_ref().unwrap_or(&display_name);
    let next_notifications_enabled = update
        .notifications_enabled
        .unwrap_or(notifications_enabled);
    let next_badge_set = badge_set || update.supporter_badge_visible.is_some();
    let next_badge_visible = update.supporter_badge_visible.unwrap_or(badge_visible);
    let next_use_full_name = update.use_full_name.unwrap_or(use_full_name);
    let next_verbose_notifications_enabled = update
        .verbose_notifications_enabled
        .unwrap_or(verbose_notifications_enabled);
    let row = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"UPDATE "LeaderboardProfiles" SET "automaticCheckinsEnabled"=$2,"displayName"=$3,"notificationsEnabled"=$4,"optedOut"=$5,"supporterBadgePreferenceSet"=$6,"supporterBadgeVisible"=$7,"useFullName"=$8,"verboseNotificationsEnabled"=$9,"updatedAt"=NOW() WHERE "subject"=$1 RETURNING "automaticCheckinsEnabled","displayName","notificationsEnabled","optedOut","supporterBadgePreferenceSet","supporterBadgeVisible","useFullName","verboseNotificationsEnabled""#,
                &[
                    &subject,
                    &automatic,
                    &next_display_name,
                    &next_notifications_enabled,
                    &opted_out,
                    &next_badge_set,
                    &next_badge_visible,
                    &next_use_full_name,
                    &next_verbose_notifications_enabled,
                ],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    // advance generation only for policy or native credential changes
    if policy_changed || revoked > 0 {
        advance_policy_generation(lease, deadline).await?;
    }
    lease
        .bounded(deadline, lease.client().batch_execute("COMMIT"))
        .await
        .map_err(|_| DatabaseError::Driver)?;
    Ok(AuthenticatedLeaderboardPreferencesOutcome::Updated(
        project_preferences(&row)?,
    ))
}
