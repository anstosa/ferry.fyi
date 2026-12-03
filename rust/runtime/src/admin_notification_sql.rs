//! Bind the bounded owner notification dashboard and global pause policy to PostgreSQL.

use super::postgres::{Pool, ReadinessDatabase};
use ferry_application::api::admin_notification_policy::{
    AdminNotificationPreview, AdminNotificationPreviewInput, AdminNotificationPreviewMode,
    NotificationChannelDashboard, NotificationChannels, NotificationDashboard, NotificationPolicy,
    NotificationQueueState, NotificationRequestResult,
};
use ferry_application::{
    api::admin_notification_service::{
        AdminNotificationAlertRule, AdminNotificationAppMetadata, AdminNotificationRecipientQuery,
        AdminNotificationUserSettings,
    },
    jobs::push_queue_submit::PushNotificationFinishedStatus,
};
use serde_json::Value as JsonValue;
use std::{
    error::Error,
    time::{Duration, SystemTime},
};
use tokio::time::Instant;
use tokio_postgres::types::{FromSql, Type};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);

/// Closed physical notification persistence failure.
#[derive(Clone, Copy, Debug)]
pub(super) struct DatabaseError;

/// Retained bounded pool for owner notification policy and aggregate status.
pub(super) struct AdminNotificationDatabase {
    pool: Pool,
}

impl AdminNotificationDatabase {
    /// Construct isolated notification persistence capacity from the vetted database.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            pool: database.pool(2),
        }
    }

    /// Read current aggregates, clear an expired aggregate, and read the global policy.
    pub(super) async fn dashboard(&self) -> Result<NotificationDashboard, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "expiresAt","inFlightCount","queuedCount","requestResult" FROM "NotificationRuntimeStatuses" WHERE "channel"='push'"#,
                    &[],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let now = SystemTime::now();
        let expired = row.as_ref().is_some_and(|row| {
            row.try_get::<_, Option<SystemTime>>(0)
                .ok()
                .flatten()
                .is_some_and(|expires| expires <= now)
        });
        // Match the source dashboard reset before projecting an expired row.
        if expired {
            lease
                .bounded(deadline, lease.client().batch_execute("BEGIN"))
                .await
                .map_err(|_| DatabaseError)?;
            let reset = lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"UPDATE "NotificationRuntimeStatuses" SET "expiresAt"=NULL,"inFlightCount"=0,"queuedCount"=0,"requestResult"=NULL,"updatedAt"=NOW() WHERE "channel"='push'"#,
                        &[],
                    ),
                )
                .await;
            // Retire the session unless the entire reset transaction is observed.
            if reset.is_err()
                || lease
                    .bounded(deadline, lease.client().batch_execute("COMMIT"))
                    .await
                    .is_err()
            {
                return Err(DatabaseError);
            }
        }
        let policy = read_or_create_policy(&lease, deadline, false).await?;
        let push = if expired {
            empty_channel()
        } else {
            row.map(project_channel)
                .transpose()?
                .unwrap_or_else(empty_channel)
        };
        self.pool.release(lease);
        Ok(NotificationDashboard {
            channels: NotificationChannels { push: push.clone() },
            in_flight: push.in_flight,
            policy,
            queue_state: push.queue_state,
            queued: push.queued,
            request_result: push.request_result,
        })
    }

    /// Persist the fixed route-owned global pause state under one row lock.
    pub(super) async fn set_paused(
        &self,
        paused: bool,
    ) -> Result<NotificationPolicy, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError)?;
        let result = async {
            lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"INSERT INTO "NotificationControls" ("key","paused","createdAt","updatedAt") VALUES ('global',$1,NOW(),NOW()) ON CONFLICT ("key") DO NOTHING"#,
                        &[&paused],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            let row = lease
                .bounded(
                    deadline,
                    lease.client().query_one(
                        r#"SELECT "paused" FROM "NotificationControls" WHERE "key"='global' FOR UPDATE"#,
                        &[],
                    ),
                )
                .await
                .map_err(|_| DatabaseError)?;
            let current = row.try_get::<_, bool>(0).map_err(|_| DatabaseError)?;
            // Preserve Sequelize's no-op update when the singleton already matches.
            if current != paused {
                lease
                    .bounded(
                        deadline,
                        lease.client().execute(
                            r#"UPDATE "NotificationControls" SET "paused"=$1,"updatedAt"=NOW() WHERE "key"='global'"#,
                            &[&paused],
                        ),
                    )
                    .await
                    .map_err(|_| DatabaseError)?;
            }
            Ok::<(), DatabaseError>(())
        }
        .await;
        // Publish only a complete policy transaction.
        if result.is_err()
            || lease
                .bounded(deadline, lease.client().batch_execute("COMMIT"))
                .await
                .is_err()
        {
            return Err(DatabaseError);
        }
        self.pool.release(lease);
        Ok(NotificationPolicy { paused })
    }

    /// Count current token-and-consent eligible users without retaining identities or tokens.
    pub(super) async fn preview(
        &self,
        input: AdminNotificationPreviewInput,
    ) -> Result<AdminNotificationPreview, DatabaseError> {
        let subject = match input.mode {
            AdminNotificationPreviewMode::Broadcast => None,
            AdminNotificationPreviewMode::Targeted | AdminNotificationPreviewMode::Test => {
                let Some(subject) = input.subject else {
                    return Ok(AdminNotificationPreview {
                        recipient_count: 0.0,
                    });
                };
                Some(subject)
            }
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        let rows = match subject.as_deref() {
            Some(subject) => {
                lease
                    .bounded(
                        deadline,
                        lease.client().query(
                            r#"SELECT "appMetadata" FROM "UserSettings" WHERE "subject"=$1"#,
                            &[&subject],
                        ),
                    )
                    .await
            }
            None => {
                lease
                    .bounded(
                        deadline,
                        lease
                            .client()
                            .query(r#"SELECT "appMetadata" FROM "UserSettings""#, &[]),
                    )
                    .await
            }
        }
        .map_err(|_| DatabaseError)?;
        let mut recipient_count = 0_u64;
        // inspect only bounded metadata rows without retaining identity fields
        for row in rows {
            let metadata = row
                .try_get::<_, StoredJson>(0)
                .map_err(|_| DatabaseError)?
                .0;
            // count one recipient only after token and consent validation
            if eligible_notification_metadata(&metadata) {
                recipient_count = recipient_count.checked_add(1).ok_or(DatabaseError)?;
            }
        }
        self.pool.release(lease);
        Ok(AdminNotificationPreview {
            recipient_count: recipient_count as f64,
        })
    }

    /// Load complete notification recipients for the typed send service only.
    pub(super) async fn recipients(
        &self,
        query: AdminNotificationRecipientQuery,
    ) -> Result<Vec<AdminNotificationUserSettings>, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        let rows = match query {
            AdminNotificationRecipientQuery::All => {
                lease
                    .bounded(
                        deadline,
                        lease.client().query(
                            r#"SELECT "subject","appMetadata" FROM "UserSettings" ORDER BY "subject" ASC"#,
                            &[],
                        ),
                    )
                    .await
            }
            AdminNotificationRecipientQuery::Subject(subject) => {
                lease
                    .bounded(
                        deadline,
                        lease.client().query(
                            r#"SELECT "subject","appMetadata" FROM "UserSettings" WHERE "subject"=$1 ORDER BY "subject" ASC"#,
                            &[&subject],
                        ),
                    )
                    .await
            }
        }
        .map_err(|_| DatabaseError)?;
        let mut recipients = Vec::with_capacity(rows.len());
        // decode only the fields consumed by the typed eligibility service
        for row in rows {
            let subject = row.try_get::<_, String>(0).map_err(|_| DatabaseError)?;
            let metadata = row
                .try_get::<_, Option<StoredJson>>(1)
                .map_err(|_| DatabaseError)?
                .and_then(|value| app_metadata(&value.0));
            recipients.push(AdminNotificationUserSettings {
                app_metadata: metadata,
                subject,
            });
        }
        self.pool.release(lease);
        Ok(recipients)
    }

    /// Read the uncached final global policy immediately before a provider attempt.
    pub(super) async fn push_paused(&self) -> Result<bool, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        let policy = read_or_create_policy(&lease, deadline, false).await?;
        self.pool.release(lease);
        Ok(policy.paused)
    }

    /// Record one queue lifecycle transition without payload or recipient details.
    pub(super) async fn record_push_status(
        &self,
        transition: PushStatusTransition,
    ) -> Result<(), DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError)?;
        let result = update_push_status(&lease, deadline, transition).await;
        // publish only one complete locked aggregate mutation
        if result.is_err()
            || lease
                .bounded(deadline, lease.client().batch_execute("COMMIT"))
                .await
                .is_err()
        {
            return Err(DatabaseError);
        }
        self.pool.release(lease);
        Ok(())
    }

    /// Clear only the rejected FCM token for its internal authenticated subject.
    pub(super) async fn clear_rejected_token(&self, subject: &str) -> Result<(), DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "appMetadata" FROM "UserSettings" WHERE "subject"=$1"#,
                    &[&subject],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let Some(row) = row else {
            self.pool.release(lease);
            return Ok(());
        };
        let mut metadata = row
            .try_get::<_, Option<StoredJson>>(0)
            .map_err(|_| DatabaseError)?
            .map(|value| value.0)
            .unwrap_or_else(|| JsonValue::Object(Default::default()));
        // source object spread treats non-object stored values as an empty metadata object
        if !metadata.is_object() {
            metadata = JsonValue::Object(Default::default());
        }
        metadata
            .as_object_mut()
            .expect("metadata object established")
            .insert("fcmToken".into(), JsonValue::Null);
        let encoded = serde_json::to_string(&metadata).map_err(|_| DatabaseError)?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"UPDATE "UserSettings" SET "appMetadata"=$2::jsonb,"updatedAt"=NOW() WHERE "subject"=$1"#,
                    &[&subject, &encoded],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.pool.release(lease);
        Ok(())
    }

    /// Close every retained notification database session.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }
}

/// Closed queue lifecycle transitions accepted by the aggregate status store.
#[derive(Clone, Copy)]
pub(super) enum PushStatusTransition {
    Queued,
    Dequeued,
    Finished(PushNotificationFinishedStatus),
}

/// Find or create the exact global policy singleton and project its bounded state.
async fn read_or_create_policy(
    lease: &super::postgres::Lease,
    deadline: Instant,
    default_paused: bool,
) -> Result<NotificationPolicy, DatabaseError> {
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "NotificationControls" ("key","paused","createdAt","updatedAt") VALUES ('global',$1,NOW(),NOW()) ON CONFLICT ("key") DO NOTHING"#,
                &[&default_paused],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    let row = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT "paused" FROM "NotificationControls" WHERE "key"='global'"#,
                &[],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    Ok(NotificationPolicy {
        paused: row.try_get(0).map_err(|_| DatabaseError)?,
    })
}

/// Apply one locked source-equivalent queue aggregate transition.
async fn update_push_status(
    lease: &super::postgres::Lease,
    deadline: Instant,
    transition: PushStatusTransition,
) -> Result<(), DatabaseError> {
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"INSERT INTO "NotificationRuntimeStatuses" ("channel","expiresAt","inFlightCount","queuedCount","requestResult","createdAt","updatedAt") VALUES ('push',NULL,0,0,NULL,NOW(),NOW()) ON CONFLICT ("channel") DO NOTHING"#,
                &[],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    let row = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT "expiresAt","inFlightCount","queuedCount","requestResult" FROM "NotificationRuntimeStatuses" WHERE "channel"='push' FOR UPDATE"#,
                &[],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    let now = SystemTime::now();
    let expired = row
        .try_get::<_, Option<SystemTime>>(0)
        .map_err(|_| DatabaseError)?
        .is_some_and(|expires| expires <= now);
    let mut in_flight = if expired {
        0
    } else {
        row.try_get::<_, i32>(1).map_err(|_| DatabaseError)?
    };
    let mut queued = if expired {
        0
    } else {
        row.try_get::<_, i32>(2).map_err(|_| DatabaseError)?
    };
    let mut request_result = if expired {
        None
    } else {
        row.try_get::<_, Option<String>>(3)
            .map_err(|_| DatabaseError)?
    };
    // mutate only the bounded counts and last provider-boundary result
    match transition {
        PushStatusTransition::Queued => {
            queued = queued.max(0).checked_add(1).ok_or(DatabaseError)?;
        }
        PushStatusTransition::Dequeued => {
            queued = queued.saturating_sub(1).max(0);
            in_flight = in_flight.max(0).checked_add(1).ok_or(DatabaseError)?;
        }
        PushStatusTransition::Finished(status) => {
            in_flight = in_flight.saturating_sub(1).max(0);
            request_result = Some(
                match status {
                    PushNotificationFinishedStatus::Accepted => "accepted",
                    PushNotificationFinishedStatus::Failed => "failed",
                    PushNotificationFinishedStatus::Paused => "paused",
                    PushNotificationFinishedStatus::Unavailable => "unavailable",
                }
                .into(),
            );
        }
    }
    let expires = now
        .checked_add(Duration::from_secs(5 * 60))
        .ok_or(DatabaseError)?;
    lease
        .bounded(
            deadline,
            lease.client().execute(
                r#"UPDATE "NotificationRuntimeStatuses" SET "expiresAt"=$1,"inFlightCount"=$2,"queuedCount"=$3,"requestResult"=$4,"updatedAt"=NOW() WHERE "channel"='push'"#,
                &[&expires, &in_flight, &queued, &request_result],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    Ok(())
}

/// Project one bounded aggregate row while rejecting invalid stored vocabulary and counts.
fn project_channel(
    row: tokio_postgres::Row,
) -> Result<NotificationChannelDashboard, DatabaseError> {
    let queued = row.try_get::<_, i32>(2).map_err(|_| DatabaseError)?;
    let in_flight = row.try_get::<_, i32>(1).map_err(|_| DatabaseError)?;
    let request_result = match row
        .try_get::<_, Option<String>>(3)
        .map_err(|_| DatabaseError)?
        .as_deref()
    {
        None => None,
        Some("accepted") => Some(NotificationRequestResult::Accepted),
        Some("failed") => Some(NotificationRequestResult::Failed),
        Some("paused") => Some(NotificationRequestResult::Paused),
        Some("unavailable") => Some(NotificationRequestResult::Unavailable),
        Some(_) => return Err(DatabaseError),
    };
    let queued = f64::from(queued.max(0));
    let in_flight = f64::from(in_flight.max(0));
    Ok(NotificationChannelDashboard {
        in_flight,
        queue_state: if queued + in_flight > 0.0 {
            NotificationQueueState::Active
        } else {
            NotificationQueueState::NotQueued
        },
        queued,
        request_result,
    })
}

/// Build the exact absent or expired aggregate projection.
fn empty_channel() -> NotificationChannelDashboard {
    NotificationChannelDashboard {
        in_flight: 0.0,
        queue_state: NotificationQueueState::NotQueued,
        queued: 0.0,
        request_result: None,
    }
}

/// Match the source's current-token and alert-consent predicate over raw metadata.
fn eligible_notification_metadata(metadata: &JsonValue) -> bool {
    let Some(metadata) = metadata.as_object() else {
        return false;
    };
    let token = metadata.get("fcmToken").and_then(JsonValue::as_str);
    // require one current nonempty provider token before consent inspection
    if token.is_none_or(str::is_empty) {
        return false;
    }
    let alert_rule_consent = metadata
        .get("alertRules")
        .and_then(JsonValue::as_array)
        .is_some_and(|rules| {
            rules.iter().any(|rule| {
                let Some(rule) = rule.as_object() else {
                    return false;
                };
                rule.get("enabled").and_then(JsonValue::as_bool) != Some(false)
                    && rule
                        .get("channels")
                        .and_then(JsonValue::as_array)
                        .is_some_and(|channels| !channels.is_empty())
            })
        });
    let subscription_consent = metadata
        .get("alertSubscriptions")
        .and_then(JsonValue::as_object)
        .is_some_and(|subscriptions| {
            subscriptions.values().any(|channels| {
                channels
                    .as_array()
                    .is_some_and(|channels| !channels.is_empty())
            })
        });
    let terminal_consent = metadata
        .get("subscribedTerminals")
        .and_then(JsonValue::as_array)
        .is_some_and(|terminals| !terminals.is_empty());
    alert_rule_consent || subscription_consent || terminal_consent
}

/// Decode only notification service fields while ignoring unrelated metadata.
fn app_metadata(metadata: &JsonValue) -> Option<AdminNotificationAppMetadata> {
    let metadata = metadata.as_object()?;
    let alert_rules = metadata
        .get("alertRules")
        .and_then(JsonValue::as_array)
        .map(|rules| {
            rules
                .iter()
                .filter_map(|rule| {
                    let rule = rule.as_object()?;
                    Some(AdminNotificationAlertRule {
                        channels: string_array(rule.get("channels"))?,
                        enabled: rule.get("enabled").and_then(JsonValue::as_bool),
                    })
                })
                .collect()
        });
    let alert_subscriptions = metadata
        .get("alertSubscriptions")
        .and_then(JsonValue::as_object)
        .map(|subscriptions| {
            subscriptions
                .values()
                .filter_map(|channels| string_array(Some(channels)))
                .collect()
        });
    Some(AdminNotificationAppMetadata {
        alert_rules,
        alert_subscriptions,
        fcm_token: metadata
            .get("fcmToken")
            .and_then(JsonValue::as_str)
            .map(str::to_owned),
        subscribed_terminals: string_array(metadata.get("subscribedTerminals")),
    })
}

/// Decode one JSON string array without coercion.
fn string_array(value: Option<&JsonValue>) -> Option<Vec<String>> {
    value
        .and_then(JsonValue::as_array)
        .map(|values| {
            values
                .iter()
                .map(JsonValue::as_str)
                .map(|value| value.map(str::to_owned))
                .collect::<Option<Vec<_>>>()
        })
        .flatten()
}

/// Exact JSONB wire value used only for decoding stored notification metadata.
struct StoredJson(JsonValue);

impl<'a> FromSql<'a> for StoredJson {
    /// Decode only PostgreSQL JSONB version one.
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        if *ty != Type::JSONB || raw.first() != Some(&1) {
            return Err("invalid jsonb".into());
        }
        Ok(Self(serde_json::from_slice(&raw[1..])?))
    }

    /// Accept only JSONB storage.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSONB
    }
}
