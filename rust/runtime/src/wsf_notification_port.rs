//! Page WSF recipient matching through PostgreSQL under the scheduler owner fence.

use super::{
    postgres::{Pool, ReadinessDatabase},
    push_runtime,
    wsf_notification_runner::{Candidate, Category},
};
use ferry_application::{
    jobs::{
        alert_metadata_normalization::{
            AlertMetadataJsonObject, AlertMetadataJsonValue, stringify_app_metadata,
        },
        alert_subscription_rules::{AlertRuleCurrentTime, AlertRulePacificClock, AlertRuleSourceTime},
        push_queue_submit::AccountDevice,
        wsf_notification_dispatch::WsfNotificationDispatchPort,
        wsf_notification_recipients::{
            NotificationRecipientQuery, WsfNotificationRecipients, WsfNotificationRecipientsPort,
            WsfNotificationUserSettings, WsfRecipientPushMessage,
        },
        wsf_notification_sql_recipients_port::WsfNotificationQueueMessage,
    },
    ssr::pacific_projection,
};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, SeqAccess, Visitor},
};
use serde_json::Value as JsonValue;
use std::{
    fmt,
    future::Future,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::Instant;

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
const ROUTE_DATA: &str = include_str!("../../../shared/data/wsf-core.json");

/// Closed recipient failures without token, metadata, or provider details.
#[derive(Clone, Copy, Debug)]
pub(super) enum Error {
    Database,
    Ownership,
    Projection,
    Push,
}

/// Own a single account page and compare-and-swap metadata snapshot.
pub(super) struct WsfNotificationPort {
    fence: Arc<AtomicBool>,
    pool: Arc<Pool>,
    push: Arc<push_runtime::Runtime>,
    route_terminal_groups: Vec<Vec<String>>,
    after: Option<String>,
    current: Option<(String, Option<String>)>,
}

impl WsfNotificationPort {
    /// Construct a fail-closed recipient reader for the dedicated scheduler job.
    pub(super) fn new(database: &ReadinessDatabase, push: Arc<push_runtime::Runtime>) -> Self {
        Self {
            fence: Arc::new(AtomicBool::new(false)),
            pool: Arc::new(database.pool(1)),
            push,
            route_terminal_groups: route_terminal_groups(),
            after: None,
            current: None,
        }
    }

    /// Capture the scheduler owner fence once for this runner's lifetime.
    pub(super) fn set_fence(&mut self, fence: Arc<AtomicBool>) {
        self.fence = fence;
    }

    /// Retire private recipient SQL connections after runner drain.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// Return no more than one account's verified destinations.
    pub(super) async fn recipient_page(
        recipients: &mut WsfNotificationRecipients<Self>,
        candidate: &Candidate,
        after: Option<&str>,
    ) -> Result<(Vec<WsfNotificationQueueMessage>, Option<String>), Error> {
        let port = recipients.port_mut();
        port.require_owner()?;
        port.after = after.map(str::to_owned);
        port.current = None;
        let results = match &candidate.category {
            Category::Legacy(request) => recipients.query_recipients(request.recipient_query())
                .await.map(|messages| messages.into_iter().map(WsfNotificationQueueMessage::Wsf).collect()),
            Category::Bulletin { channel, data } => {
                // carry the bulletin eligibility clock into final rule matching
                let sampled = port.current_local_time()?;
                let current_time = sampled.as_ref().map_or(
                    AlertRuleCurrentTime::SuppliedInvalid, AlertRuleCurrentTime::SuppliedValid
                );
                let terminal_ids = [data.terminal_id.clone()];
                recipients.query_notification_recipients(NotificationRecipientQuery {
                    channel: Some(*channel),
                    current_time,
                    data,
                    departure_terminal_id: None,
                    departure_times: None,
                    one_time_only: false,
                    terminal_ids: &terminal_ids,
                }).await.map(|messages| messages.into_iter().map(WsfNotificationQueueMessage::Bulletin).collect())
            }
        };
        let port = recipients.port_mut();
        let cursor = port.current.take().map(|(subject, _)| subject);
        Ok((results.map_err(|_| Error::Database)?, cursor))
    }

    /// Require the active physical owner before starting one more SQL or queue effect.
    fn require_owner(&self) -> Result<(), Error> {
        self.fence
            .load(Ordering::Acquire)
            .then_some(())
            .ok_or(Error::Ownership)
    }
}

impl AlertRulePacificClock for WsfNotificationPort {
    type Error = Error;

    /// Project one explicit instant entirely through the reviewed Pacific transition table.
    fn project_pacific_time(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        Ok(project_pacific(epoch_seconds))
    }

    /// Sample UTC server-local fields while projecting only the calendar date Pacific.
    fn current_local_time(&mut self) -> Result<Option<AlertRuleSourceTime>, Self::Error> {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Projection)?
            .as_secs();
        let seconds = i64::try_from(seconds).map_err(|_| Error::Projection)?;
        let millis = seconds.checked_mul(1_000).ok_or(Error::Projection)?;
        if !(pacific_projection::REVIEWED_START_MILLIS..pacific_projection::REVIEWED_END_MILLIS)
            .contains(&millis)
        {
            return Ok(None);
        }
        let pacific_seconds = seconds
            .checked_add(i64::from(pacific_projection::offset_at_utc(seconds)))
            .ok_or(Error::Projection)?;
        let (year, month, day) = civil_from_days(pacific_seconds.div_euclid(86_400));
        let local_days = seconds.div_euclid(86_400);
        let local_seconds = seconds.rem_euclid(86_400);
        // the production image has no TZ override, so Node server-local fields are UTC
        let weekday =
            u8::try_from((local_days + 3).rem_euclid(7) + 1).map_err(|_| Error::Projection)?;
        Ok(AlertRuleSourceTime::new(
            format!("{year:04}-{month:02}-{day:02}"),
            weekday,
            u8::try_from(local_seconds / 3_600).map_err(|_| Error::Projection)?,
            u8::try_from(local_seconds % 3_600 / 60).map_err(|_| Error::Projection)?,
            u8::try_from(local_seconds % 60).map_err(|_| Error::Projection)?,
        ))
    }
}

impl WsfNotificationRecipientsPort for WsfNotificationPort {
    type RuntimeError = Error;

    /// Load one keyset page in stable subject order.
    async fn load_user_settings(
        &mut self,
    ) -> Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError> {
        self.require_owner()?;
        let Some(project) = self.push.registration_project() else {
            return Ok(Vec::new());
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(Error::Database)?;
        let row = lease.bounded(deadline, lease.client().query_opt(
            r#"SELECT u.subject,u."appMetadata",u."appMetadata"::text FROM "UserSettings" u
                WHERE ($1::text IS NULL OR u.subject COLLATE "C">$1)
                  AND EXISTS (SELECT 1 FROM "NotificationInstallations" i
                    WHERE i.subject=u.subject AND i."providerProject"=$2 AND i."targetKind"='fcm-token'
                      AND i."expiresAt">clock_timestamp() AND i."targetRejectedAt" IS NULL)
                ORDER BY u.subject COLLATE "C" LIMIT 1"#,
            &[&self.after, &project],
        )).await.map_err(|_| Error::Database)?;
        self.pool.release(lease);
        let Some(row) = row else { return Ok(Vec::new()) };
        let subject = row.try_get::<_, String>(0).map_err(|_| Error::Database)?;
        let metadata = row.try_get::<_, Option<StoredJson>>(1).map_err(|_| Error::Database)?
            .map(|stored| ordered_object(stored.0)).transpose()?;
        let original = row.try_get::<_, Option<String>>(2).map_err(|_| Error::Database)?;
        self.current = Some((subject.clone(), original));
        Ok(vec![WsfNotificationUserSettings { subject, app_metadata: metadata }])
    }

    /// Normalize the observed row without overwriting a concurrent settings write.
    fn write_app_metadata(
        &mut self,
        subject: &str,
        app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        let subject = subject.to_owned();
        let encoded = stringify_app_metadata(app_metadata).map_err(|_| Error::Projection);
        async move {
            self.require_owner()?;
            let (subject, original) = self.current.as_ref()
                .filter(|(observed, _)| observed == &subject)
                .ok_or(Error::Projection)?;
            self.push.deliveries().write_normalized_account_metadata(
                subject, original.as_deref(), &encoded?, &self.fence,
            ).await.map_err(|_| Error::Database)
        }
    }

    /// Read only the verified, ready destinations for this account.
    async fn load_ready_devices<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> Result<Vec<AccountDevice>, Self::RuntimeError> {
        self.require_owner()?;
        self.push.deliveries().account_devices(subject).await.map_err(|_| Error::Database)
    }

    /// Borrow the canonical route topology used by legacy metadata normalization.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.route_terminal_groups
    }

    /// Project only an already absolute reviewed WSF browser link.
    fn project_web_link(&mut self, url: &str) -> Option<String> {
        self.push.resolve_web_link(url, None)
    }

    /// Preserve source behavior without logging recipient tokens or metadata.
    fn warn_missing_fcm_token(&mut self, _subject: &str) {}

    /// Await one WSF push through the shared serial final-policy owner.
    async fn submit_recipient_push(
        &mut self,
        message: WsfRecipientPushMessage,
    ) -> Result<ferry_application::jobs::PushSendResult, Self::RuntimeError> {
        self.require_owner()?;
        self.push
            .submit_wsf_until(
                WsfNotificationQueueMessage::Wsf(message),
                Arc::clone(&self.fence),
                SystemTime::now() + Duration::from_secs(5 * 60),
            )
            .await
            .map_err(|_| Error::Push)
    }
}

/// Decode one JSONB value without enabling a generic database JSON mapping feature.
struct StoredJson(OrderedJson);

impl<'a> tokio_postgres::types::FromSql<'a> for StoredJson {
    /// Accept only PostgreSQL JSONB version one.
    fn from_sql(
        ty: &tokio_postgres::types::Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        if *ty != tokio_postgres::types::Type::JSONB || raw.first() != Some(&1) {
            return Err("invalid jsonb".into());
        }
        Ok(Self(serde_json::from_slice(&raw[1..])?))
    }

    /// Reject every non-JSONB database type.
    fn accepts(ty: &tokio_postgres::types::Type) -> bool {
        *ty == tokio_postgres::types::Type::JSONB
    }
}

/// Preserve PostgreSQL JSONB field encounter order through the decoder.
enum OrderedJson {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<OrderedJson>),
    Object(Vec<(String, OrderedJson)>),
}

impl<'de> Deserialize<'de> for OrderedJson {
    /// Decode directly through the visitor without a sorting map container.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(OrderedJsonVisitor)
    }
}

struct OrderedJsonVisitor;

impl<'de> Visitor<'de> for OrderedJsonVisitor {
    type Value = OrderedJson;

    /// Name only the accepted JSON value class.
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    /// Preserve null without coercion.
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(OrderedJson::Null)
    }

    /// Preserve booleans without coercion.
    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(OrderedJson::Boolean(value))
    }

    /// Preserve signed integer values inside the application number carrier.
    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(OrderedJson::Number(value as f64))
    }

    /// Preserve unsigned integer values inside the application number carrier.
    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(OrderedJson::Number(value as f64))
    }

    /// Preserve finite floating values for the later invariant check.
    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
        Ok(OrderedJson::Number(value))
    }

    /// Own one borrowed string value.
    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(OrderedJson::String(value.to_owned()))
    }

    /// Preserve one already owned string value.
    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(OrderedJson::String(value))
    }

    /// Preserve dense array element order.
    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        // consume every element in decoder encounter order
        while let Some(value) = sequence.next_element()? {
            values.push(value);
        }
        Ok(OrderedJson::Array(values))
    }

    /// Preserve object field encounter order before JavaScript ordering normalization.
    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut fields = Vec::new();
        // consume every unique JSONB property in decoder encounter order
        while let Some(field) = map.next_entry()? {
            fields.push(field);
        }
        Ok(OrderedJson::Object(fields))
    }
}

/// Convert one stored metadata object to the application-owned ordered carrier.
fn ordered_object(value: OrderedJson) -> Result<AlertMetadataJsonObject, Error> {
    let OrderedJson::Object(fields) = value else {
        return Err(Error::Projection);
    };
    Ok(AlertMetadataJsonObject::new(
        fields
            .into_iter()
            .map(|(name, value)| Ok((name, ordered_value(value)?)))
            .collect::<Result<_, Error>>()?,
    ))
}

/// Convert one finite stored JSON value recursively.
fn ordered_value(value: OrderedJson) -> Result<AlertMetadataJsonValue, Error> {
    Ok(match value {
        OrderedJson::Null => AlertMetadataJsonValue::Null,
        OrderedJson::Boolean(value) => AlertMetadataJsonValue::Bool(value),
        OrderedJson::Number(value) if value.is_finite() => AlertMetadataJsonValue::Number(value),
        OrderedJson::Number(_) => return Err(Error::Projection),
        OrderedJson::String(value) => AlertMetadataJsonValue::String(value),
        OrderedJson::Array(values) => AlertMetadataJsonValue::Array(
            values
                .into_iter()
                .map(ordered_value)
                .collect::<Result<_, _>>()?,
        ),
        OrderedJson::Object(fields) => {
            AlertMetadataJsonValue::Object(AlertMetadataJsonObject::new(
                fields
                    .into_iter()
                    .map(|(name, value)| Ok((name, ordered_value(value)?)))
                    .collect::<Result<_, Error>>()?,
            ))
        }
    })
}

/// Read canonical route terminal groups from the checked-in WSF topology.
pub(super) fn route_terminal_groups() -> Vec<Vec<String>> {
    let value: JsonValue = serde_json::from_str(ROUTE_DATA).expect("wsf-core JSON");
    value
        .get("routes")
        .and_then(JsonValue::as_object)
        .expect("wsf-core routes")
        .values()
        .map(|route| {
            route
                .get("terminalIds")
                .and_then(JsonValue::as_array)
                .expect("route terminalIds")
                .iter()
                .map(|id| id.as_str().expect("terminal id").to_owned())
                .collect()
        })
        .collect()
}

/// Project one reviewed Unix instant to complete Pacific civil fields.
pub(super) fn project_pacific(epoch_seconds: f64) -> Option<AlertRuleSourceTime> {
    if !epoch_seconds.is_finite() {
        return None;
    }
    let seconds = epoch_seconds.floor();
    if seconds < i64::MIN as f64 || seconds > i64::MAX as f64 {
        return None;
    }
    let seconds = seconds as i64;
    let millis = seconds.checked_mul(1_000)?;
    if !(pacific_projection::REVIEWED_START_MILLIS..pacific_projection::REVIEWED_END_MILLIS)
        .contains(&millis)
    {
        return None;
    }
    let local = seconds.checked_add(i64::from(pacific_projection::offset_at_utc(seconds)))?;
    let days = local.div_euclid(86_400);
    let seconds_of_day = local.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let weekday = u8::try_from((days + 3).rem_euclid(7) + 1).ok()?;
    AlertRuleSourceTime::new(
        format!("{year:04}-{month:02}-{day:02}"),
        weekday,
        u8::try_from(seconds_of_day / 3_600).ok()?,
        u8::try_from(seconds_of_day % 3_600 / 60).ok()?,
        u8::try_from(seconds_of_day % 60).ok()?,
    )
}

/// Convert Unix-epoch days to one proleptic Gregorian civil date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += if month <= 2 { 1 } else { 0 };
    (year, month as u32, day as u32)
}
