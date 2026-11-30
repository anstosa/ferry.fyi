//! Bind owner-admin feature, terminal, and ticket settings to PostgreSQL.

use super::{
    feature_sql,
    postgres::{Pool, ReadinessDatabase},
    wsf_seed_catalog::SeedCatalog,
    wsf_seed_input::WsfSeedInput,
};
use ferry_application::{
    api::{
        admin_feature_policy::{AdminFeaturePolicyState, AdminFeaturePolicyUpdate},
        admin_terminal_locations::{
            AdminTerminalLocation, AdminTerminalLocationSaveFailure,
            AdminTerminalLocationsResponse, TerminalLocationPoints,
        },
        admin_ticket_settings::{
            AdminTicketLookupSettings, AdminTicketSettingsMutationFailure,
            TicketLookupUserAgentProfileId,
        },
        public_features::FeatureFlagName,
    },
    contract::TerminalPoint,
    http::admin_typed_confirmation::AdminConfirmationJsonValue,
    jobs::{
        wsf_terminal_refresh::WsfTerminalCoordinatePresence,
        wsf_terminal_static_authority::WsfTerminalStaticAuthority,
    },
    persistence::admin_ticket_settings_sql::{
        TICKET_LOOKUP_CACHE_TTL_SECONDS, TICKET_LOOKUP_CONTROL_KEY, parse_ticket_profile,
        project_ticket_settings,
    },
};
use std::{cmp::Ordering, time::Duration};
use tokio::time::Instant;

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);

/// private physical settings error
#[derive(Clone, Copy, Debug)]
pub(super) struct DatabaseError;

#[derive(Clone)]
struct TerminalRecord {
    abbreviation: String,
    default_dock: Option<TerminalPoint>,
    name: String,
    terminal_id: String,
    rank: usize,
}

/// retained pools and reviewed terminal directory for owner settings
pub(super) struct AdminSettingsDatabase {
    features: Pool,
    terminals: Pool,
    tickets: Pool,
    public_features: std::sync::Arc<feature_sql::Database>,
    terminal_records: Vec<TerminalRecord>,
}

impl AdminSettingsDatabase {
    /// construct isolated settings pools from the vetted database
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        let seed = WsfSeedInput::bundled().expect("reviewed WSF seed");
        let catalog = SeedCatalog::bundled().expect("reviewed WSF catalog");
        let mut records = seed
            .terminal_records()
            .into_iter()
            .filter_map(|terminal| {
                let record = terminal.data.record;
                // expose only terminal identities in the generated public authority
                WsfTerminalStaticAuthority
                    .public_terminal_slug(&record.id)
                    .map(|_| TerminalRecord {
                        abbreviation: record.abbreviation,
                        default_dock: point(record.latitude, record.longitude),
                        name: record.name,
                        terminal_id: record.id,
                        rank: 0,
                    })
            })
            .collect::<Vec<_>>();
        // preserve the checked-in locale ordering without runtime locale dependence
        records.sort_by(|left, right| {
            catalog
                .compare_terminal_names(&left.name, &right.name)
                .unwrap_or(Ordering::Equal)
        });
        // retain a stable rank so projections can recover canonical order
        for (rank, record) in records.iter_mut().enumerate() {
            record.rank = rank;
        }
        Self {
            features: database.pool(2),
            terminals: database.pool(2),
            tickets: database.pool(2),
            public_features: feature_sql::Database::new(database),
            terminal_records: records,
        }
    }

    /// lend the existing public feature read owner to the legacy response
    pub(super) fn feature_reads(
        &self,
    ) -> ferry_application::persistence::public_feature_sql::PublicFeatureSqlEffects<
        feature_sql::Owner,
    > {
        self.public_features.effects()
    }

    /// read one complete private feature state
    pub(super) async fn read_feature(
        &self,
        feature: FeatureFlagName,
    ) -> Result<AdminFeaturePolicyState, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.features.checkout().await.ok_or(DatabaseError)?;
        ensure_feature(&lease, deadline, feature).await?;
        let flag = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"SELECT "enabled", "killSwitch" FROM "FeatureFlags" WHERE "name"=$1"#,
                    &[&feature.as_str()],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "subject" FROM "FeatureFlagAllowlists" WHERE "name"=$1"#,
                    &[&feature.as_str()],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let mut subjects = rows
            .into_iter()
            .map(|row| row.get::<_, String>(0))
            .collect::<Vec<_>>();
        subjects.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
        self.features.release(lease);
        Ok(AdminFeaturePolicyState {
            enabled: flag.get(0),
            kill_switch: flag.get(1),
            name: feature,
            subjects,
        })
    }

    /// update one feature under the canonical parent-before-child lock order
    pub(super) async fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> Result<AdminFeaturePolicyState, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.features.checkout().await.ok_or(DatabaseError)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError)?;
        ensure_feature(&lease, deadline, FeatureFlagName::Leaderboards).await?;
        ensure_feature(
            &lease,
            deadline,
            FeatureFlagName::AutomaticLeaderboardCheckins,
        )
        .await?;
        let locked = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "enabled", "killSwitch", "name", "serverPolicyGeneration" FROM "FeatureFlags" WHERE "name" IN ($1,$2) ORDER BY CASE "name" WHEN $1 THEN 0 ELSE 1 END FOR UPDATE"#,
                    &[
                        &FeatureFlagName::Leaderboards.as_str(),
                        &FeatureFlagName::AutomaticLeaderboardCheckins.as_str(),
                    ],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        // require both locked policy rows before any mutation
        if locked.len() != 2 {
            return Err(DatabaseError);
        }
        let current = locked
            .iter()
            .find(|row| row.get::<_, String>(2) == feature.as_str())
            .ok_or(DatabaseError)?;
        let automatic = locked
            .iter()
            .find(|row| {
                row.get::<_, String>(2) == FeatureFlagName::AutomaticLeaderboardCheckins.as_str()
            })
            .ok_or(DatabaseError)?;
        let enabled: bool = current.get(0);
        let kill_switch: bool = current.get(1);
        let rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "subject" FROM "FeatureFlagAllowlists" WHERE "name"=$1"#,
                    &[&feature.as_str()],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let mut current_subjects = rows
            .into_iter()
            .map(|row| row.get::<_, String>(0))
            .collect::<Vec<_>>();
        current_subjects.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
        let (next_enabled, next_kill, subjects) = match update {
            AdminFeaturePolicyUpdate::EnabledOnly { enabled } => {
                (enabled, kill_switch, current_subjects.clone())
            }
            AdminFeaturePolicyUpdate::EnabledSubjects { enabled, subjects } => {
                (enabled, kill_switch, normalize_subjects(subjects))
            }
            AdminFeaturePolicyUpdate::KillSwitch { enabled: kill } => {
                (enabled, kill, current_subjects.clone())
            }
        };
        let dirty =
            next_enabled != enabled || next_kill != kill_switch || subjects != current_subjects;
        // leave model timestamps and generation untouched for a true no-op
        if dirty {
            lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"UPDATE "FeatureFlags" SET "enabled"=$1,"killSwitch"=$2,"updatedAt"=NOW() WHERE "name"=$3"#,
                        &[&next_enabled, &next_kill, &feature.as_str()],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"DELETE FROM "FeatureFlagAllowlists" WHERE "name"=$1"#,
                        &[&feature.as_str()],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            // replace the normalized allowlist in one parameterized statement
            if !subjects.is_empty() {
                lease
                    .bounded(
                        deadline,
                        lease.client().execute(
                            r#"INSERT INTO "FeatureFlagAllowlists" ("name","subject","createdAt","updatedAt") SELECT $1, subject, NOW(), NOW() FROM UNNEST($2::text[]) subject"#,
                            &[&feature.as_str(), &subjects],
                        ),
                    )
                    .await
                    .map_err(|_| DatabaseError)?;
            }
            let generation: i64 = automatic.try_get(3).map_err(|_| DatabaseError)?;
            let next = generation.checked_add(1).ok_or(DatabaseError)?;
            // retain JavaScript safe-integer policy generations
            if next > 9_007_199_254_740_991 {
                return Err(DatabaseError);
            }
            lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"UPDATE "FeatureFlags" SET "serverPolicyGeneration"=$1,"updatedAt"=NOW() WHERE "name"=$2"#,
                        &[&next, &FeatureFlagName::AutomaticLeaderboardCheckins.as_str()],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
        }
        lease
            .bounded(deadline, lease.client().batch_execute("COMMIT"))
            .await
            .map_err(|_| DatabaseError)?;
        self.features.release(lease);
        Ok(AdminFeaturePolicyState {
            enabled: next_enabled,
            kill_switch: next_kill,
            name: feature,
            subjects,
        })
    }

    /// list current overrides beside every canonical reviewed terminal
    pub(super) async fn list_terminals(
        &self,
    ) -> Result<AdminTerminalLocationsResponse, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.terminals.checkout().await.ok_or(DatabaseError)?;
        let rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "terminalId","boothLatitude","boothLongitude","dockLatitude","dockLongitude",to_char("updatedAt" AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') FROM "TerminalLocationSettings""#,
                    &[],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.terminals.release(lease);
        let mut terminals = self
            .terminal_records
            .iter()
            .map(|record| {
                let row = rows
                    .iter()
                    .rev()
                    .find(|row| row.get::<_, String>(0) == record.terminal_id);
                project_terminal(record, row)
            })
            .collect::<Vec<_>>();
        terminals.sort_by_key(|terminal| {
            self.terminal_records
                .iter()
                .find(|record| record.terminal_id == terminal.terminal_id)
                .map_or(usize::MAX, |record| record.rank)
        });
        Ok(AdminTerminalLocationsResponse { terminals })
    }

    /// atomically replace both points for one canonical terminal
    pub(super) async fn save_terminal(
        &self,
        terminal_id: &str,
        points: TerminalLocationPoints,
    ) -> Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure> {
        let Some(record) = self
            .terminal_records
            .iter()
            .find(|record| record.terminal_id == terminal_id)
        else {
            return Err(AdminTerminalLocationSaveFailure::Validation(
                "Terminal unavailable".into(),
            ));
        };
        // reject nonfinite or out-of-region values before opening a write lease
        if !valid_optional_point(points.booth.as_ref())
            || !valid_optional_point(points.dock.as_ref())
        {
            return Err(AdminTerminalLocationSaveFailure::Validation(
                "Invalid terminal locations".into(),
            ));
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .terminals
            .checkout()
            .await
            .ok_or(AdminTerminalLocationSaveFailure::Private)?;
        let booth_lat = points.booth.as_ref().map(|point| point.latitude);
        let booth_lon = points.booth.as_ref().map(|point| point.longitude);
        let dock_lat = points.dock.as_ref().map(|point| point.latitude);
        let dock_lon = points.dock.as_ref().map(|point| point.longitude);
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"INSERT INTO "TerminalLocationSettings" ("terminalId","boothLatitude","boothLongitude","dockLatitude","dockLongitude","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,NOW(),NOW()) ON CONFLICT ("terminalId") DO UPDATE SET "boothLatitude"=EXCLUDED."boothLatitude","boothLongitude"=EXCLUDED."boothLongitude","dockLatitude"=EXCLUDED."dockLatitude","dockLongitude"=EXCLUDED."dockLongitude","updatedAt"=EXCLUDED."updatedAt" RETURNING "terminalId","boothLatitude","boothLongitude","dockLatitude","dockLongitude",to_char("updatedAt" AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"')"#,
                    &[&terminal_id, &booth_lat, &booth_lon, &dock_lat, &dock_lon],
                ),
            )
            .await
            .map_err(|_| AdminTerminalLocationSaveFailure::Private)?;
        self.terminals.release(lease);
        Ok(project_terminal(record, Some(&row)))
    }

    /// read or create the singleton ticket settings row
    pub(super) async fn read_ticket_settings(
        &self,
    ) -> Result<AdminTicketLookupSettings, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.tickets.checkout().await.ok_or(DatabaseError)?;
        let row = ticket_control(&lease, deadline).await?;
        self.tickets.release(lease);
        Ok(project_ticket_settings(&row))
    }

    /// validate and persist only one generated ticket profile
    pub(super) async fn save_ticket_settings(
        &self,
        body: Vec<(String, AdminConfirmationJsonValue)>,
    ) -> Result<AdminTicketLookupSettings, AdminTicketSettingsMutationFailure> {
        let profile = body.iter().find_map(|(key, value)| {
            // accept only the installed settings field and generated profile ids
            if key != "selectedUserAgentProfile" {
                return None;
            }
            let AdminConfirmationJsonValue::String(value) = value else {
                return None;
            };
            parse_ticket_profile(value)
        });
        let Some(profile) = profile else {
            return Err(AdminTicketSettingsMutationFailure::ErrorMessage(
                "Invalid ticket lookup settings".into(),
            ));
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .tickets
            .checkout()
            .await
            .ok_or(AdminTicketSettingsMutationFailure::NonError)?;
        let current = ticket_control(&lease, deadline)
            .await
            .map_err(|_| AdminTicketSettingsMutationFailure::NonError)?;
        // preserve the singleton timestamp on an exact no-op
        if current.user_agent_profile != profile.as_str() {
            lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"UPDATE "TicketLookupControls" SET "userAgentProfile"=$1,"updatedAt"=NOW() WHERE "key"=$2"#,
                        &[&profile.as_str(), &TICKET_LOOKUP_CONTROL_KEY],
                    ),
                )
                .await
                .map_err(|_| AdminTicketSettingsMutationFailure::NonError)?;
        }
        self.tickets.release(lease);
        Ok(ticket_settings(profile))
    }

    /// close every settings-owned pool after request admission stops
    pub(super) async fn close(&self) {
        futures_util::future::join4(
            self.features.close(),
            self.terminals.close(),
            self.tickets.close(),
            self.public_features.close(),
        )
        .await;
    }
}

/// create one absent feature with installed defaults
async fn ensure_feature(
    lease: &super::postgres::Lease,
    deadline: Instant,
    feature: FeatureFlagName,
) -> Result<(), DatabaseError> {
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "FeatureFlags" ("name","enabled","killSwitch","serverPolicyGeneration","createdAt","updatedAt") VALUES ($1,FALSE,FALSE,0,NOW(),NOW()) ON CONFLICT ("name") DO NOTHING"#,
                &[&feature.as_str()],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    Ok(())
}

/// normalize source subjects with ECMAScript whitespace and UTF-16 ordering
fn normalize_subjects(subjects: Vec<String>) -> Vec<String> {
    let mut subjects = subjects
        .into_iter()
        .map(|subject| subject.trim_matches(is_js_whitespace).to_owned())
        .filter(|subject| !subject.is_empty())
        .collect::<Vec<_>>();
    subjects.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    subjects.dedup();
    subjects
}

/// match ECMAScript TrimString whitespace without Rust-only additions
fn is_js_whitespace(value: char) -> bool {
    matches!(
        value,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// map one seed coordinate pair into the supported ferry region
fn point(
    latitude: WsfTerminalCoordinatePresence,
    longitude: WsfTerminalCoordinatePresence,
) -> Option<TerminalPoint> {
    let latitude = match latitude {
        WsfTerminalCoordinatePresence::Value(value) => value,
        WsfTerminalCoordinatePresence::Absent | WsfTerminalCoordinatePresence::Null => return None,
    };
    let longitude = match longitude {
        WsfTerminalCoordinatePresence::Value(value) => value,
        WsfTerminalCoordinatePresence::Absent | WsfTerminalCoordinatePresence::Null => return None,
    };
    valid_point(latitude, longitude).then_some(TerminalPoint {
        latitude,
        longitude,
    })
}

/// preserve only finite Washington-region points
fn valid_point(latitude: f64, longitude: f64) -> bool {
    latitude.is_finite()
        && longitude.is_finite()
        && (45.0..=50.0).contains(&latitude)
        && (-125.0..=-119.0).contains(&longitude)
}

/// validate an optional terminal point
fn valid_optional_point(point: Option<&TerminalPoint>) -> bool {
    point.is_none_or(|point| valid_point(point.latitude, point.longitude))
}

/// project one stored row beside immutable terminal identity
fn project_terminal(
    record: &TerminalRecord,
    row: Option<&tokio_postgres::Row>,
) -> AdminTerminalLocation {
    AdminTerminalLocation {
        booth: row.and_then(|row| {
            let latitude = row.get::<_, Option<f64>>(1)?;
            let longitude = row.get::<_, Option<f64>>(2)?;
            valid_point(latitude, longitude).then_some(TerminalPoint {
                latitude,
                longitude,
            })
        }),
        dock: row.and_then(|row| {
            let latitude = row.get::<_, Option<f64>>(3)?;
            let longitude = row.get::<_, Option<f64>>(4)?;
            valid_point(latitude, longitude).then_some(TerminalPoint {
                latitude,
                longitude,
            })
        }),
        abbreviation: record.abbreviation.clone(),
        default_dock: record.default_dock.clone(),
        name: record.name.clone(),
        terminal_id: record.terminal_id.clone(),
        updated_at: row.and_then(|row| row.get::<_, Option<String>>(5)),
    }
}

/// find or create the ticket singleton on one checked-out lease
async fn ticket_control(
    lease: &super::postgres::Lease,
    deadline: Instant,
) -> Result<
    ferry_application::persistence::admin_ticket_settings_sql::TicketLookupControlRow,
    DatabaseError,
> {
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "TicketLookupControls" ("key","userAgentProfile","createdAt","updatedAt") VALUES ($1,'identified-contact',NOW(),NOW()) ON CONFLICT ("key") DO NOTHING"#,
                &[&TICKET_LOOKUP_CONTROL_KEY],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    let row = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT "key","userAgentProfile" FROM "TicketLookupControls" WHERE "key"=$1"#,
                &[&TICKET_LOOKUP_CONTROL_KEY],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    Ok(
        ferry_application::persistence::admin_ticket_settings_sql::TicketLookupControlRow {
            key: row.get(0),
            user_agent_profile: row.get(1),
        },
    )
}

/// project one generated ticket settings response
fn ticket_settings(profile: TicketLookupUserAgentProfileId) -> AdminTicketLookupSettings {
    use ferry_application::api::admin_ticket_settings::{
        TICKET_LOOKUP_USER_AGENT_PROFILES, TicketLookupUserAgentProfile,
    };
    AdminTicketLookupSettings::new(
        TICKET_LOOKUP_CACHE_TTL_SECONDS,
        profile,
        TICKET_LOOKUP_USER_AGENT_PROFILES
            .iter()
            .map(|record| TicketLookupUserAgentProfile {
                id: record.id,
                label: record.label.into(),
                user_agent: record.user_agent.into(),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// preserve ECMAScript trimming and UTF-16 ordering for persisted subjects
    #[test]
    fn subjects_use_javascript_normalization() {
        assert_eq!(
            normalize_subjects(vec![
                "\u{feff}z\u{00a0}".into(),
                " a ".into(),
                "a".into(),
                "\u{0085}kept\u{0085}".into(),
            ]),
            vec!["a", "z", "\u{0085}kept\u{0085}"]
        );
    }
}
