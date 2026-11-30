//! Bind anonymous public leaderboard reads to bounded physical PostgreSQL sessions.

use super::{
    feature_sql,
    postgres::{Pool, ReadinessDatabase},
};
use bytes::BytesMut;
use ferry_application::{
    api::{
        leaderboards::{
            PublicLeaderboardKind, PublicLeaderboardProfile, PublicLeaderboardReadRequest,
            PublicLeaderboardRow,
        },
        public_feature_read::PublicFeatureReadEffects,
        public_features::FeatureFlagReadRequest,
        public_leaderboard_read::get_public_leaderboard,
        public_leaderboard_read::{PublicLeaderboardReadEffects, PublicLeaderboardRowsRead},
    },
    contract::LeaderboardPeriod,
    persistence::{
        public_feature_sql::PublicFeatureSqlEffects,
        public_leaderboard_sql::{
            PublicLeaderboardRowsBind, PublicLeaderboardSqlEffects, PublicLeaderboardSqlTransport,
            PublicSupporterAuthorityEntry, PublicSupporterAuthorityEnvironment,
            PublicSupporterAuthorityPolicy, PublicSupporterAuthoritySet, PublicSupporterCustomer,
            PublicSupporterEntitlement, PublicSupporterEntitlementBind,
        },
    },
};
use serde_json::Value as JsonValue;
use std::{
    error::Error,
    fmt, io,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{
    Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
const FIXTURE_NOW_MILLIS: i64 = 1_800_000_000_000;

/// Retain one bounded session pool without opening it during application composition.
pub(super) struct Database {
    pool: Arc<Pool>,
}

impl Database {
    /// Allocate only the capacity used by independent leaderboard reads.
    pub(super) fn new(database: &ReadinessDatabase) -> Arc<Self> {
        Arc::new(Self {
            pool: Arc::new(database.pool(4)),
        })
    }

    /// Expose only the existing typed leaderboard effect surface.
    pub(super) fn effects(self: &Arc<Self>, features: &Arc<feature_sql::Database>) -> Effects {
        Effects {
            leaderboard: PublicLeaderboardSqlEffects::new(Transport {
                database: Arc::clone(self),
                fixed_now_millis: None,
            }),
            features: features.effects(),
        }
    }

    /// Close every idle physical session after request admission has stopped.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }
}

/// Join the already-installed feature owner to this disjoint ranking SQL surface.
pub(super) struct Effects {
    leaderboard: PublicLeaderboardSqlEffects<Transport>,
    features: PublicFeatureSqlEffects<feature_sql::Owner>,
}

impl PublicFeatureReadEffects for Effects {
    type Error = <PublicFeatureSqlEffects<feature_sql::Owner> as PublicFeatureReadEffects>::Error;
    type Read = <PublicFeatureSqlEffects<feature_sql::Owner> as PublicFeatureReadEffects>::Read;

    /// Delegate the canonical parent feature gate without duplicating SQL ownership.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        self.features.start_public_flag(request)
    }
}

impl PublicLeaderboardReadEffects for Effects {
    type Error = <PublicLeaderboardSqlEffects<Transport> as PublicLeaderboardReadEffects>::Error;

    /// Sample the period clock from the physical leaderboard transport.
    fn sample_period_now_millis(&mut self) -> i64 {
        self.leaderboard.sample_period_now_millis()
    }

    /// Run one grouped ranking read through the typed SQL owner.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl std::future::Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a
    {
        self.leaderboard.read_grouped_rows(read)
    }

    /// Run the conditional public profile query without widening its projection.
    fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl std::future::Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a
    {
        self.leaderboard.read_profiles(subjects)
    }

    /// Resolve badge subjects only through stored runtime authority and entitlement rows.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl std::future::Future<Output = Result<std::collections::BTreeSet<String>, Self::Error>> + 'a
    {
        self.leaderboard.read_active_supporter_subjects(subjects)
    }
}

/// Name physical failures without retaining query text or private row values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Projection,
    Statement,
    Unavailable,
}

pub(super) struct Transport {
    database: Arc<Database>,
    fixed_now_millis: Option<i64>,
}

impl PublicLeaderboardSqlTransport for Transport {
    type Error = DatabaseError;

    /// Sample one wall clock for period selection at the service boundary.
    fn sample_period_now_millis(&mut self) -> i64 {
        self.now_millis()
    }

    /// Execute only the exact grouped statement selected by the typed owner.
    async fn select_grouped_rows<'a>(
        &'a mut self,
        sql: &'static str,
        bind: &'a PublicLeaderboardRowsBind,
    ) -> Result<Vec<PublicLeaderboardRow>, DatabaseError> {
        let expected = if bind.start_at_millis.is_some() {
            ferry_application::persistence::public_leaderboard_sql::PUBLIC_LEADERBOARD_ROWS_SINCE_SQL
        } else {
            ferry_application::persistence::public_leaderboard_sql::PUBLIC_LEADERBOARD_ROWS_ALL_SQL
        };
        require_statement(sql, expected)?;
        let kind = bind.kind.as_str();
        let rows = match bind.start_at_millis {
            Some(start) => {
                let start = timestamp(start)?;
                self.query(sql, &[&bind.entity_id, &kind, &start]).await?
            }
            None => self.query(sql, &[&bind.entity_id, &kind]).await?,
        };
        rows.into_iter().map(project_grouped_row).collect()
    }

    /// Decode only the five public profile fields in database-provided order.
    async fn select_profiles<'a>(
        &'a mut self,
        sql: &'static str,
        subjects: &'a [String],
    ) -> Result<Vec<PublicLeaderboardProfile>, DatabaseError> {
        require_statement(
            sql,
            ferry_application::persistence::public_leaderboard_sql::PUBLIC_LEADERBOARD_PROFILES_SQL,
        )?;
        self.query(sql, &[&subjects])
            .await?
            .into_iter()
            .map(project_profile)
            .collect()
    }

    /// Sample the helper default argument independently from the period clock.
    fn sample_supporter_now_millis(&mut self) -> i64 {
        self.now_millis()
    }

    /// Parse only the singleton JSON authority collection used by badge eligibility.
    async fn select_supporter_authority(
        &mut self,
        sql: &'static str,
        policy_id: &'static str,
    ) -> Result<Option<PublicSupporterAuthorityPolicy>, DatabaseError> {
        require_statement(
            sql,
            ferry_application::persistence::public_leaderboard_sql::PUBLIC_SUPPORTER_AUTHORITY_SQL,
        )?;
        let rows = self.query(sql, &[&policy_id]).await?;
        // a primary-key read can return at most one physical row
        // reject duplicate primary rows
        if rows.len() > 1 {
            return Err(DatabaseError::Projection);
        }
        rows.into_iter().next().map(project_authority).transpose()
    }

    /// Preserve the raw runtime switch consumed by the typed authority owner.
    fn supporter_sandbox_runtime_enabled_value(&mut self) -> Option<String> {
        std::env::var("SUPPORTER_SANDBOX_RUNTIME_ENABLED").ok()
    }

    /// Decode only pseudonymous customer identifiers for the ranked subjects.
    async fn select_supporter_customers<'a>(
        &'a mut self,
        sql: &'static str,
        subjects: &'a [String],
    ) -> Result<Vec<PublicSupporterCustomer>, DatabaseError> {
        require_statement(
            sql,
            ferry_application::persistence::public_leaderboard_sql::PUBLIC_SUPPORTER_CUSTOMERS_SQL,
        )?;
        self.query(sql, &[&subjects])
            .await?
            .into_iter()
            .map(project_customer)
            .collect()
    }

    /// Bind exact customer UUIDs, authorized scope arrays and the active cutoff.
    async fn select_supporter_entitlements<'a>(
        &'a mut self,
        sql: &'static str,
        bind: &'a PublicSupporterEntitlementBind,
    ) -> Result<Vec<PublicSupporterEntitlement>, DatabaseError> {
        require_statement(
            sql,
            ferry_application::persistence::public_leaderboard_sql::PUBLIC_SUPPORTER_ENTITLEMENTS_SQL,
        )?;
        let customer_ids = bind
            .customer_ids
            .iter()
            .map(|value| SqlUuid::parse(value))
            .collect::<Result<Vec<_>, _>>()?;
        let environments = bind
            .scopes
            .iter()
            .map(|scope| environment_text(scope.environment))
            .collect::<Result<Vec<_>, _>>()?;
        let provider_keys = bind
            .scopes
            .iter()
            .map(|scope| scope.provider_project_key.as_str())
            .collect::<Vec<_>>();
        let now = timestamp(bind.now_millis)?;
        self.query(
            sql,
            &[
                &customer_ids,
                &environments,
                &provider_keys,
                &bind.access_state,
                &now,
                &bind.entitlement_identifier,
            ],
        )
        .await?
        .into_iter()
        .map(project_entitlement)
        .collect()
    }
}

impl Transport {
    /// Share one strict deadline across checkout and the complete statement result.
    async fn query(
        &self,
        sql: &'static str,
        binds: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = timeout_at(deadline, self.database.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(DatabaseError::Unavailable)?;
        let result = lease
            .bounded(deadline, lease.client().query(sql, binds))
            .await;
        // recycle only a completely successful query session
        // release only completed reads
        match result {
            Ok(rows) => {
                self.database.pool.release(lease);
                Ok(rows)
            }
            Err(_) => Err(DatabaseError::Unavailable),
        }
    }

    /// Use a fixed fixture clock when explicitly selected, otherwise the wall clock.
    fn now_millis(&self) -> i64 {
        self.fixed_now_millis.unwrap_or_else(system_now_millis)
    }
}

/// Require the reviewed source statement byte-for-byte before any database effect.
fn require_statement(actual: &str, expected: &str) -> Result<(), DatabaseError> {
    (actual == expected)
        .then_some(())
        .ok_or(DatabaseError::Statement)
}

/// Convert the grouped PostgreSQL bigint count through JavaScript's binary64 shape.
fn project_grouped_row(row: Row) -> Result<PublicLeaderboardRow, DatabaseError> {
    let score: i64 = row.try_get(1).map_err(|_| DatabaseError::Projection)?;
    Ok(PublicLeaderboardRow {
        subject: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        score: score as f64,
    })
}

/// Decode one public profile without exposing any authentication preferences.
fn project_profile(row: Row) -> Result<PublicLeaderboardProfile, DatabaseError> {
    Ok(PublicLeaderboardProfile {
        display_name: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        opted_out: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
        subject: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
        supporter_badge_preference_set: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
        supporter_badge_visible: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
    })
}

/// Convert the stored JSONB authority through the source's permissive filter semantics.
fn project_authority(row: Row) -> Result<PublicSupporterAuthorityPolicy, DatabaseError> {
    let StoredJson(value) = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let value = match value {
        JsonValue::String(serialized) => {
            serde_json::from_str(&serialized).unwrap_or(JsonValue::Null)
        }
        value => value,
    };
    let authority_set = match value {
        JsonValue::Array(entries) => PublicSupporterAuthoritySet::Entries(
            entries
                .into_iter()
                .filter_map(|entry| {
                    let JsonValue::Object(fields) = entry else {
                        return None;
                    };
                    let environment = match fields.get("environment").and_then(JsonValue::as_str) {
                        Some("production") => PublicSupporterAuthorityEnvironment::Production,
                        Some("sandbox") => PublicSupporterAuthorityEnvironment::Sandbox,
                        _ => PublicSupporterAuthorityEnvironment::Invalid,
                    };
                    Some(PublicSupporterAuthorityEntry {
                        environment,
                        provider_project_key: fields
                            .get("providerProjectKey")
                            .and_then(JsonValue::as_str)
                            .map(str::to_owned),
                        runtime_authorized: fields
                            .get("runtimeAuthorized")
                            .and_then(JsonValue::as_bool)
                            == Some(true),
                    })
                })
                .collect(),
        ),
        _ => PublicSupporterAuthoritySet::Invalid,
    };
    Ok(PublicSupporterAuthorityPolicy { authority_set })
}

/// Decode the private customer mapping while preserving nullable detached subjects.
fn project_customer(row: Row) -> Result<PublicSupporterCustomer, DatabaseError> {
    let id: SqlUuid = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    Ok(PublicSupporterCustomer {
        id: id.canonical(),
        subject: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
    })
}

/// Decode only the customer key required to recover an eligible subject.
fn project_entitlement(row: Row) -> Result<PublicSupporterEntitlement, DatabaseError> {
    let customer_id: SqlUuid = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    Ok(PublicSupporterEntitlement {
        customer_id: customer_id.canonical(),
    })
}

/// Convert only the two source-authorized environments to SQL discriminator text.
fn environment_text(
    environment: PublicSupporterAuthorityEnvironment,
) -> Result<&'static str, DatabaseError> {
    // admit stored scope kinds
    match environment {
        PublicSupporterAuthorityEnvironment::Production => Ok("production"),
        PublicSupporterAuthorityEnvironment::Sandbox => Ok("sandbox"),
        PublicSupporterAuthorityEnvironment::Invalid => Err(DatabaseError::Projection),
    }
}

/// Carry UUID bytes without broadening the driver feature surface.
#[derive(Clone, Copy, Eq, PartialEq)]
struct SqlUuid([u8; 16]);

impl SqlUuid {
    /// Parse only the fixed canonical UUID shape used by supporter customer IDs.
    fn parse(value: &str) -> Result<Self, DatabaseError> {
        let bytes = value.as_bytes();
        // enforce uuid punctuation
        if bytes.len() != 36
            || bytes[8] != b'-'
            || bytes[13] != b'-'
            || bytes[18] != b'-'
            || bytes[23] != b'-'
        {
            return Err(DatabaseError::Projection);
        }
        let mut output = [0; 16];
        let mut source = bytes.iter().copied().filter(|byte| *byte != b'-');
        // consume exactly two hexadecimal digits per UUID byte
        // decode sixteen byte pairs
        for byte in &mut output {
            let high = hex(source.next().ok_or(DatabaseError::Projection)?)?;
            let low = hex(source.next().ok_or(DatabaseError::Projection)?)?;
            *byte = high << 4 | low;
        }
        // reject trailing hex digits
        if source.next().is_some() {
            return Err(DatabaseError::Projection);
        }
        Ok(Self(output))
    }

    /// Render one canonical lowercase identifier for the typed source map.
    fn canonical(self) -> String {
        let bytes = self.0;
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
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
        )
    }
}

impl fmt::Debug for SqlUuid {
    /// Keep pseudonymous customer identifiers out of diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SqlUuid(..)")
    }
}

impl ToSql for SqlUuid {
    /// Encode only PostgreSQL's fixed-width UUID wire type.
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        // refuse implicit conversions
        if *ty != Type::UUID {
            return Err(Box::new(io::Error::other("invalid uuid bind type")));
        }
        output.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }

    /// Refuse text and other implicit UUID conversions.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for SqlUuid {
    /// Decode one exact binary UUID without intermediate private text.
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        // require exact wire shape
        if *ty != Type::UUID || raw.len() != 16 {
            return Err(Box::new(io::Error::other("invalid uuid projection")));
        }
        let mut bytes = [0; 16];
        bytes.copy_from_slice(raw);
        Ok(Self(bytes))
    }

    /// Admit only PostgreSQL UUID results.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }
}

/// Decode JSON/JSONB without enabling an extra PostgreSQL driver feature.
struct StoredJson(JsonValue);

impl<'a> FromSql<'a> for StoredJson {
    /// Remove the JSONB version byte before strict serde decoding.
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        let bytes = if *ty == Type::JSONB {
            // require jsonb version one
            if raw.first() != Some(&1) {
                return Err(Box::new(io::Error::other("unsupported jsonb version")));
            }
            &raw[1..]
        } else {
            raw
        };
        Ok(Self(serde_json::from_slice(bytes)?))
    }

    /// Admit only the schema's JSON wire types.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSON || *ty == Type::JSONB
    }
}

/// Parse one hexadecimal digit without accepting punctuation or signs.
fn hex(value: u8) -> Result<u8, DatabaseError> {
    // decode one hex digit
    match value {
        b'0'..=b'9' => Ok(value - b'0'),
        b'a'..=b'f' => Ok(value - b'a' + 10),
        b'A'..=b'F' => Ok(value - b'A' + 10),
        _ => Err(DatabaseError::Projection),
    }
}

/// Convert signed source milliseconds to the driver's timestamp type.
fn timestamp(millis: i64) -> Result<SystemTime, DatabaseError> {
    let duration = Duration::from_millis(millis.unsigned_abs());
    // preserve pre epoch values
    if millis < 0 {
        UNIX_EPOCH.checked_sub(duration)
    } else {
        UNIX_EPOCH.checked_add(duration)
    }
    .ok_or(DatabaseError::Projection)
}

/// Sample signed Unix milliseconds without panicking when the local clock drifts.
fn system_now_millis() -> i64 {
    // preserve clock direction
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// Exercise ranking, privacy and badge authority on a marked disposable database.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> Result<(), DatabaseError> {
    database
        .require_fixture()
        .map_err(|_| DatabaseError::Unavailable)?;
    let store = Database::new(database);
    let mut effects = PublicLeaderboardSqlEffects::new(Transport {
        database: Arc::clone(&store),
        fixed_now_millis: Some(FIXTURE_NOW_MILLIS),
    });
    let board = get_public_leaderboard(
        &mut effects,
        PublicLeaderboardReadRequest {
            entity_id: "fixture-terminal".to_owned(),
            kind: PublicLeaderboardKind::Terminal,
            period: LeaderboardPeriod::All,
        },
    )
    .await
    .map_err(|_| DatabaseError::Unavailable)?;
    let valid = board.entity_id == "fixture-terminal"
        && board.period == LeaderboardPeriod::All
        && board.ranks.len() == 4
        && board.ranks[0].label == "Alpha Rider"
        && board.ranks[0].rank == 1.0
        && board.ranks[0].score == 3.0
        && board.ranks[0].supporter_badge
        && board.ranks[1].label == "Anonymous"
        && board.ranks[1].rank == 2.0
        && board.ranks[1].score == 2.0
        && !board.ranks[1].supporter_badge
        && board.ranks[2].label == "Expired"
        && !board.ranks[2].supporter_badge
        && board.ranks[3].label == "No Badge"
        && !board.ranks[3].supporter_badge;
    store.close().await;
    valid.then_some(()).ok_or(DatabaseError::Projection)
}
