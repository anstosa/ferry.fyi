//! Bind persistent WSF recipient matching to PostgreSQL and the shared final push queue.

use super::{
    postgres::{Pool, ReadinessDatabase},
    push_runtime,
};
use ferry_application::{
    jobs::{
        alert_metadata_normalization::{
            AlertMetadataJsonObject, AlertMetadataJsonValue, stringify_app_metadata,
        },
        alert_subscription_rules::{AlertRulePacificClock, AlertRuleSourceTime},
        wsf_bulletin_notification_task::WsfBulletinNotificationRecipientFactory,
        wsf_bulletin_notifications::{
            WsfBulletinDetachedPushCustody, WsfBulletinLevel, WsfBulletinNotification,
            WsfBulletinNotificationPort, WsfBulletinNotificationReport, send_wsf_bulletin_pushes,
        },
        wsf_notification_dispatch::{
            WsfNotificationData, WsfNotificationDispatchError, WsfNotificationDispatchRequest,
            WsfNotificationRoute, dispatch_wsf_notification,
        },
        wsf_notification_recipients::{
            NotificationRecipientPushMessage, WsfNotificationRecipients,
            WsfNotificationRecipientsError, WsfNotificationRecipientsPort,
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
        Arc, Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{task::JoinHandle, time::Instant};
use tokio_postgres::types::{IsNull, ToSql, Type, to_sql_checked};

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

/// Own recipient SQL, Pacific projection, detached tasks, and the shared final queue handle.
pub(super) struct WsfNotificationPort {
    detached: Arc<Mutex<Vec<JoinHandle<()>>>>,
    fence: Arc<RwLock<Arc<AtomicBool>>>,
    pool: Arc<Pool>,
    push: Arc<push_runtime::Runtime>,
    route_terminal_groups: Arc<Vec<Vec<String>>>,
}

impl Clone for WsfNotificationPort {
    /// Fork one actor-local port while retaining shared SQL, queue, fence, and task custody.
    fn clone(&self) -> Self {
        Self {
            detached: Arc::clone(&self.detached),
            fence: Arc::clone(&self.fence),
            pool: Arc::clone(&self.pool),
            push: Arc::clone(&self.push),
            route_terminal_groups: Arc::clone(&self.route_terminal_groups),
        }
    }
}

impl WsfNotificationPort {
    /// Construct one persistent actor port in a fail-closed unowned state.
    pub(super) fn new(database: &ReadinessDatabase, push: Arc<push_runtime::Runtime>) -> Self {
        Self {
            detached: Arc::new(Mutex::new(Vec::new())),
            fence: Arc::new(RwLock::new(Arc::new(AtomicBool::new(false)))),
            pool: Arc::new(database.pool(2)),
            push,
            route_terminal_groups: Arc::new(route_terminal_groups()),
        }
    }

    /// Replace the current cooperative fence for every actor-local clone.
    pub(super) fn set_fence(&self, fence: Arc<AtomicBool>) {
        *self.fence.write().expect("notification fence poisoned") = fence;
        self.detached
            .lock()
            .expect("notification task owner poisoned")
            .retain(|task| !task.is_finished());
    }

    /// Drain captured bulletin tasks and then retire private recipient SQL capacity.
    pub(super) async fn close(&self) {
        let tasks = std::mem::take(
            &mut *self
                .detached
                .lock()
                .expect("notification task owner poisoned"),
        );
        // every captured task owns its final queue result until scheduler shutdown
        for task in tasks {
            let _ = task.await;
        }
        self.pool.close().await;
    }

    /// Snapshot the exact current fence for one SQL or queue effect.
    fn fence(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.fence.read().expect("notification fence poisoned"))
    }

    /// Require the current physical-owner fence before starting an external effect.
    fn require_owner(&self) -> Result<(), Error> {
        self.fence()
            .load(Ordering::Acquire)
            .then_some(())
            .ok_or(Error::Ownership)
    }
}

/// Exercise both awaited WSF and detached bulletin messages through physical SQL and loopback FCM.
pub(super) async fn verify_disposable(
    database: &ReadinessDatabase,
    push: Arc<push_runtime::Runtime>,
) -> Result<(), Error> {
    database
        .verify_fixture()
        .await
        .map_err(|_| Error::Database)?;
    let root = WsfNotificationPort::new(database, push);
    let fence = Arc::new(AtomicBool::new(true));
    root.set_fence(Arc::clone(&fence));
    let mut recipients = WsfNotificationRecipients::new(root.clone());
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Projection)?
        .as_secs_f64();
    let cancellation = WsfNotificationDispatchRequest::Cancellation {
        data: WsfNotificationData {
            body: "Synthetic cancellation".to_owned(),
            date: now.trunc().to_string(),
            terminal_id: "7".to_owned(),
            title: "Synthetic route alert".to_owned(),
            url: "https://ferry.fyi/seattle/bainbridge/alerts".to_owned(),
        },
        route: WsfNotificationRoute {
            departure_terminal_id: "7".to_owned(),
            departure_times: vec![now + 3_600.0],
            terminal_ids: vec!["7".to_owned(), "3".to_owned()],
        },
    };
    let cancellation = dispatch_wsf_notification(&cancellation, &mut recipients)
        .await
        .map_err(|error| {
            let phase = match error {
                WsfNotificationDispatchError::Recipients(WsfNotificationRecipientsError::Load(
                    _,
                )) => "recipient-load",
                WsfNotificationDispatchError::Recipients(
                    WsfNotificationRecipientsError::Normalize(_),
                ) => "recipient-normalize",
                WsfNotificationDispatchError::Recipients(
                    WsfNotificationRecipientsError::NormalizeComparison(_),
                ) => "recipient-normalize-comparison",
                WsfNotificationDispatchError::Recipients(
                    WsfNotificationRecipientsError::NormalizeWrite(_),
                ) => "recipient-normalize-write",
                WsfNotificationDispatchError::Recipients(
                    WsfNotificationRecipientsError::Match(_),
                ) => "recipient-match",
                WsfNotificationDispatchError::Recipients(_) => "recipient-other",
                WsfNotificationDispatchError::Push { .. } => "push",
                WsfNotificationDispatchError::Cleanup(_) => "cleanup",
            };
            eprintln!("WSF notification fixture phase={phase}");
            Error::Push
        })?;
    // the fixture must prove one actual SQL-selected awaited recipient
    if cancellation.messages_awaited != 1 {
        eprintln!(
            "WSF notification fixture phase=awaited-recipient-count count={}",
            cancellation.messages_awaited
        );
        return Err(Error::Projection);
    }
    let bulletin = WsfBulletinNotification {
        body_html: "<p>Synthetic terminal alert</p>".to_owned(),
        body_text: "Synthetic terminal alert".to_owned(),
        date: now + 1.0,
        ignore_all: false,
        level: WsfBulletinLevel::High,
        route_prefix: "All".to_owned(),
        terminal_id: "7".to_owned(),
        title: "Synthetic bulletin".to_owned(),
        url: Some("https://ferry.fyi/seattle/alerts".to_owned()),
    };
    let bulletin = send_wsf_bulletin_pushes(&bulletin, now, &mut recipients)
        .await
        .map_err(|_| {
            eprintln!("WSF notification fixture phase=bulletin-dispatch-failed");
            Error::Push
        })?;
    // the constructor path must transfer exactly one message to detached queue custody
    if bulletin
        != (WsfBulletinNotificationReport::DetachedQueueCustody {
            messages_started: 1,
        })
    {
        return Err(Error::Projection);
    }
    drop(recipients);
    root.close().await;
    fence.store(false, Ordering::Release);
    Ok(())
}

impl WsfBulletinNotificationRecipientFactory for WsfNotificationPort {
    type Error = Error;
    type RuntimeError = Error;
    type Port = Self;

    /// Create one owned actor port sharing the same pool, queue, fence, and task owner.
    fn create_recipient_port(&mut self) -> Result<Self::Port, Self::Error> {
        self.require_owner()?;
        Ok(self.clone())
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

    /// Load every settings row in PostgreSQL's unchanged source order.
    async fn load_user_settings(
        &mut self,
    ) -> Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError> {
        self.require_owner()?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(Error::Database)?;
        let rows = lease
            .bounded(
                deadline,
                lease
                    .client()
                    .query(r#"SELECT "subject","appMetadata" FROM "UserSettings""#, &[]),
            )
            .await
            .map_err(|_| Error::Database)?;
        let mut settings = Vec::with_capacity(rows.len());
        // decode only the metadata object consumed by the shared normalizer
        for row in rows {
            let subject = row.try_get::<_, String>(0).map_err(|_| Error::Database)?;
            let metadata = row
                .try_get::<_, Option<StoredJson>>(1)
                .map_err(|_| Error::Database)?
                .map(|stored| ordered_object(stored.0))
                .transpose()?;
            settings.push(WsfNotificationUserSettings {
                subject,
                app_metadata: metadata,
            });
        }
        self.pool.release(lease);
        Ok(settings)
    }

    /// Persist one normalized metadata object before matching the current row.
    fn write_app_metadata(
        &mut self,
        subject: &str,
        app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        let ownership = self.require_owner();
        let encoded = stringify_app_metadata(app_metadata).map_err(|_| Error::Projection);
        let subject = subject.to_owned();
        async move {
            ownership?;
            let encoded = EncodedJson(encoded?);
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = self.pool.checkout().await.ok_or(Error::Database)?;
            lease
                .bounded(
                    deadline,
                    lease.client().execute(
                        r#"UPDATE "UserSettings" SET "appMetadata"=$1::jsonb,"updatedAt"=NOW() WHERE "subject"=$2"#,
                        &[&encoded, &subject],
                    ),
                )
                .await
                .map_err(|_| Error::Database)?;
            self.pool.release(lease);
            Ok(())
        }
    }

    /// Borrow the canonical route topology used by legacy metadata normalization.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        self.route_terminal_groups.as_ref()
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
            .submit_wsf(WsfNotificationQueueMessage::Wsf(message), self.fence())
            .await
            .map_err(|_| Error::Push)
    }
}

impl WsfBulletinNotificationPort for WsfNotificationPort {
    /// Transfer bulletin provider custody to the shared runtime task owner.
    fn enqueue_bulletin_push(
        &mut self,
        message: NotificationRecipientPushMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::RuntimeError> {
        self.require_owner()?;
        let push = Arc::clone(&self.push);
        let fence = self.fence();
        let task = tokio::spawn(async move {
            let _ = push
                .submit_wsf(WsfNotificationQueueMessage::Bulletin(message), fence)
                .await;
        });
        self.detached
            .lock()
            .expect("notification task owner poisoned")
            .push(task);
        Ok(WsfBulletinDetachedPushCustody::captured())
    }
}

/// Bind canonical metadata bytes through PostgreSQL's explicit JSONB wire type.
#[derive(Debug)]
struct EncodedJson(String);

impl ToSql for EncodedJson {
    /// Prefix the canonical JSON bytes with PostgreSQL's JSONB protocol version.
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut bytes::BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        if *ty != Type::JSONB {
            return Err("invalid JSONB bind type".into());
        }
        out.extend_from_slice(&[1]);
        out.extend_from_slice(self.0.as_bytes());
        Ok(IsNull::No)
    }

    /// Accept only the installed JSONB metadata column type.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSONB
    }

    to_sql_checked!();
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
fn route_terminal_groups() -> Vec<Vec<String>> {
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
fn project_pacific(epoch_seconds: f64) -> Option<AlertRuleSourceTime> {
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
