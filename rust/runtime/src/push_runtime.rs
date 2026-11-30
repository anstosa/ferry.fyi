//! Own the serial final push policy and fixed Firebase HTTP v1 provider boundary.

use super::{
    admin_notification_sql::{AdminNotificationDatabase, PushStatusTransition},
    fixture_https::{Authority, HttpsClient},
    postgres::ReadinessDatabase,
};
use base64::{Engine as _, engine::general_purpose};
use ferry_application::{
    api::admin_notification_service::AdminNotificationPushMessage,
    jobs::{
        push_queue_submit::{
            PUSH_INITIAL_RETRY_TIME_MS, PUSH_MAX_RETRY_TIME_MS, PushNotSubmittedReason,
            PushProviderFailure, PushSendResult,
        },
        wsf_notification_sql_recipients_port::WsfNotificationQueueMessage,
    },
};
use ring::{rand::SystemRandom, signature};
use rustls::RootCertStore;
use serde::Deserialize;
use serde_json::{Value as JsonValue, json};
use std::{
    env, io,
    net::SocketAddr,
    sync::Arc,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex, time::Instant};

const OPERATION_BUDGET: Duration = Duration::from_secs(10);
const TOKEN_CACHE_MARGIN: Duration = Duration::from_secs(60);
const FIREBASE_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const GOOGLE_TOKEN_AUDIENCE: &str = "https://oauth2.googleapis.com/token";

/// Closed physical push failures that never expose credentials, tokens, or payloads.
#[derive(Clone, Copy, Debug)]
pub(super) enum Error {
    Database,
    Provider,
}

/// One process-local serial queue and optional explicitly enabled Firebase provider.
pub(super) struct Runtime {
    database: AdminNotificationDatabase,
    provider: Option<Provider>,
    serial: Mutex<()>,
    base_url: Option<String>,
}

struct Provider {
    config: ProviderConfig,
    fcm: HttpsClient,
    oauth: HttpsClient,
    token: Mutex<Option<CachedToken>>,
}

struct ProviderConfig {
    client_email: String,
    key: Arc<signature::RsaKeyPair>,
    project: String,
}

struct CachedToken {
    access: Arc<str>,
    expires: Instant,
}

#[derive(Deserialize)]
struct ServiceAccountWire {
    client_email: String,
    private_key: String,
    project_id: String,
    token_uri: String,
}

#[derive(Deserialize)]
struct OAuthTokenWire {
    access_token: String,
    expires_in: u32,
}

impl Runtime {
    /// Construct a disabled-by-default production queue and admit Firebase only behind its gate.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> io::Result<Arc<Self>> {
        let enabled = env::var("FERRY_RUST_ENABLE_FIREBASE_SEND").ok().as_deref() == Some("1");
        let provider = if enabled {
            Some(Provider::production(roots)?)
        } else {
            None
        };
        Ok(Arc::new(Self::new(database, provider)))
    }

    /// open only a distinct Firebase development project on the marked dev database
    pub(super) async fn development(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> io::Result<Arc<Self>> {
        database.verify_development_database().await?;
        let provider = Provider::production(roots)?;
        // never let a production service account power dev notifications
        if !provider.config.project.ends_with("-dev") {
            return Err(failure("development project"));
        }
        Ok(Arc::new(Self {
            base_url: Some(super::CAMERA_DEVELOPMENT_ORIGIN.to_owned()),
            ..Self::new(database, Some(provider))
        }))
    }

    /// Exercise the same provider protocol against fixed loopback TLS fixtures only.
    pub(super) async fn fixture(
        database: &ReadinessDatabase,
        roots: RootCertStore,
        endpoint: SocketAddr,
    ) -> io::Result<Arc<Self>> {
        database.verify_fixture().await?;
        let provider = Provider::fixture(roots, endpoint)?;
        Ok(Arc::new(Self::new(database, Some(provider))))
    }

    /// Retain independent bounded SQL capacity and a validated public base URL.
    fn new(database: &ReadinessDatabase, provider: Option<Provider>) -> Self {
        Self {
            database: AdminNotificationDatabase::new(database),
            provider,
            serial: Mutex::new(()),
            base_url: configured("BASE_URL").filter(|value| valid_base_url(value)),
        }
    }

    /// Return the public base URL used by the existing admin message composer.
    pub(super) fn base_url(&self) -> Option<String> {
        self.base_url.clone()
    }

    /// Report whether production or fixture construction installed a real Firebase provider.
    pub(super) const fn provider_enabled(&self) -> bool {
        self.provider.is_some()
    }

    /// Resolve an absolute or root-relative browser link without accepting another scheme.
    pub(super) fn resolve_web_link(&self, value: &str, base_url: Option<&str>) -> Option<String> {
        if valid_web_url(value) {
            return Some(value.to_owned());
        }
        let base = base_url.filter(|base| valid_base_url(base))?;
        let path = value.strip_prefix('/')?;
        if path.contains(['\r', '\n', '\\']) || path.starts_with('/') {
            return None;
        }
        Some(format!("{base}/{path}"))
    }

    /// Submit one admin-composed message through the sole serial final-policy boundary.
    pub(super) async fn submit_admin(
        &self,
        message: AdminNotificationPushMessage,
    ) -> Result<PushSendResult, Error> {
        self.submit(PushMessage::from_admin(message), None).await
    }

    /// Submit one WSF or bulletin message under the scheduler's current ownership fence.
    pub(super) async fn submit_wsf(
        &self,
        message: WsfNotificationQueueMessage,
        fence: Arc<AtomicBool>,
    ) -> Result<PushSendResult, Error> {
        self.submit(PushMessage::from_wsf(message), Some(fence))
            .await
    }

    /// Close the push database only after HTTP and scheduler admission has stopped.
    pub(super) async fn close(&self) {
        self.database.close().await;
    }

    /// Preserve queued/dequeued/finished ordering around one cancellation-safe serial lock.
    async fn submit(
        &self,
        message: PushMessage,
        fence: Option<Arc<AtomicBool>>,
    ) -> Result<PushSendResult, Error> {
        still_owned(fence.as_deref())?;
        let _ = self
            .database
            .record_push_status(PushStatusTransition::Queued)
            .await;
        let _serial = self.serial.lock().await;
        still_owned(fence.as_deref())?;
        let _ = self
            .database
            .record_push_status(PushStatusTransition::Dequeued)
            .await;
        let result = self.submit_attempts(&message, fence.as_deref()).await?;
        let _ = self
            .database
            .record_push_status(PushStatusTransition::Finished(result.finished_status()))
            .await;
        Ok(result)
    }

    /// Recheck physical policy before every provider attempt and retain exact retry thresholds.
    async fn submit_attempts(
        &self,
        message: &PushMessage,
        fence: Option<&AtomicBool>,
    ) -> Result<PushSendResult, Error> {
        let mut retry_time_ms = PUSH_INITIAL_RETRY_TIME_MS;
        // every iteration performs one uncached policy read before any provider effect
        loop {
            still_owned(fence)?;
            let paused = self
                .database
                .push_paused()
                .await
                .map_err(|_| Error::Database);
            let paused = match paused {
                Ok(paused) => paused,
                Err(_) => {
                    return Ok(PushSendResult::NotSubmitted(
                        PushNotSubmittedReason::Unavailable,
                    ));
                }
            };
            if paused {
                return Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused));
            }
            let Some(provider) = &self.provider else {
                return Ok(PushSendResult::NotSubmitted(
                    PushNotSubmittedReason::Unavailable,
                ));
            };
            let failure = match provider.send(message).await {
                Ok(()) => return Ok(PushSendResult::AcceptedByProvider),
                Err(failure) => failure,
            };
            if failure == PushProviderFailure::ProviderUnavailable {
                return Ok(PushSendResult::NotSubmitted(
                    PushNotSubmittedReason::Unavailable,
                ));
            }
            if failure.is_permanent_token() {
                self.database
                    .clear_rejected_token(&message.user_id)
                    .await
                    .map_err(|_| Error::Database)?;
                return Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed));
            }
            if retry_time_ms > PUSH_MAX_RETRY_TIME_MS {
                return Ok(PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed));
            }
            retry_time_ms *= 2;
            tokio::time::sleep(Duration::from_millis(retry_time_ms)).await;
        }
    }
}

impl Provider {
    /// Bind configured service-account credentials to fixed production Google origins.
    fn production(roots: RootCertStore) -> io::Result<Self> {
        let config = ProviderConfig::environment()?;
        let oauth = HttpsClient::production_firebase(roots.clone(), Authority::GoogleOauth)
            .map_err(|_| failure("OAuth trust"))?;
        let fcm = HttpsClient::production_firebase(roots, Authority::FirebaseFcm)
            .map_err(|_| failure("FCM trust"))?;
        Ok(Self::new(config, oauth, fcm))
    }

    /// Bind the configured synthetic service account to loopback fixture sockets.
    fn fixture(roots: RootCertStore, endpoint: SocketAddr) -> io::Result<Self> {
        let config = ProviderConfig::environment()?;
        let oauth = HttpsClient::new(endpoint, roots.clone(), Authority::GoogleOauth)
            .map_err(|_| failure("fixture OAuth trust"))?;
        let fcm = HttpsClient::new(endpoint, roots, Authority::FirebaseFcm)
            .map_err(|_| failure("fixture FCM trust"))?;
        Ok(Self::new(config, oauth, fcm))
    }

    /// Construct one empty memory-only OAuth token cache.
    fn new(config: ProviderConfig, oauth: HttpsClient, fcm: HttpsClient) -> Self {
        Self {
            config,
            fcm,
            oauth,
            token: Mutex::new(None),
        }
    }

    /// Send one bounded message, refreshing an explicitly rejected OAuth token at most once.
    async fn send(&self, message: &PushMessage) -> Result<(), PushProviderFailure> {
        let body = serde_json::to_vec(&message.payload())
            .map_err(|_| PushProviderFailure::ProviderUnavailable)?;
        // one 401 may represent a stale cached token and receives one fresh-token attempt
        for authorization_attempt in 0..=1 {
            let token = self
                .access_token()
                .await
                .map_err(|_| PushProviderFailure::ProviderUnavailable)?;
            let deadline = Instant::now() + OPERATION_BUDGET;
            let response = self
                .fcm
                .post_firebase_message(&self.config.project, &token, body.clone(), deadline)
                .await
                .map_err(|_| PushProviderFailure::Temporary)?;
            let status = response.status();
            if status.is_success() {
                return Ok(());
            }
            let response_body = response.body(16 * 1024, deadline).await.ok();
            if status.as_u16() == 401 && authorization_attempt == 0 {
                self.invalidate_token().await;
                continue;
            }
            return Err(classify_fcm_failure(
                status.as_u16(),
                response_body.as_deref(),
            ));
        }
        Err(PushProviderFailure::ProviderUnavailable)
    }

    /// Return one cached access token with at least one minute of remaining validity.
    async fn access_token(&self) -> Result<Arc<str>, Error> {
        let mut cache = self.token.lock().await;
        let now = Instant::now();
        if let Some(token) = cache
            .as_ref()
            .filter(|token| token.expires > now + TOKEN_CACHE_MARGIN)
        {
            return Ok(Arc::clone(&token.access));
        }
        let assertion = self.config.assertion().map_err(|_| Error::Provider)?;
        let body = format!(
            "grant_type={}&assertion={}",
            form_encode("urn:ietf:params:oauth:grant-type:jwt-bearer"),
            form_encode(&assertion),
        )
        .into_bytes();
        let deadline = Instant::now() + OPERATION_BUDGET;
        let response = self
            .oauth
            .post_google_oauth(body, deadline)
            .await
            .map_err(|_| Error::Provider)?;
        if !response.status().is_success() {
            return Err(Error::Provider);
        }
        let body = response
            .body(16 * 1024, deadline)
            .await
            .map_err(|_| Error::Provider)?;
        let token: OAuthTokenWire = serde_json::from_slice(&body).map_err(|_| Error::Provider)?;
        if token.access_token.is_empty()
            || token.access_token.len() > 4 * 1024
            || token.access_token.contains(['\r', '\n'])
            || !(1..=86_400).contains(&token.expires_in)
        {
            return Err(Error::Provider);
        }
        let access = Arc::<str>::from(token.access_token);
        *cache = Some(CachedToken {
            access: Arc::clone(&access),
            expires: now + Duration::from_secs(u64::from(token.expires_in)),
        });
        Ok(access)
    }

    /// Drop only the memory token rejected by the fixed FCM authority.
    async fn invalidate_token(&self) {
        *self.token.lock().await = None;
    }
}

impl ProviderConfig {
    /// Parse the deployed base64 service account without retaining its JSON representation.
    fn environment() -> io::Result<Self> {
        let project = configured("FIREBASE_PROJECT_ID").ok_or_else(|| failure("project"))?;
        let encoded =
            configured("FIREBASE_SERVICE_ACCOUNT").ok_or_else(|| failure("service account"))?;
        let bytes = general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| failure("service account encoding"))?;
        let wire: ServiceAccountWire =
            serde_json::from_slice(&bytes).map_err(|_| failure("service account document"))?;
        if wire.project_id != project
            || !valid_project(&project)
            || !valid_client_email(&wire.client_email)
            || wire.token_uri != GOOGLE_TOKEN_AUDIENCE
        {
            return Err(failure("service account identity"));
        }
        let key_der = private_key_der(&wire.private_key)?;
        let key = signature::RsaKeyPair::from_pkcs8(&key_der)
            .map_err(|_| failure("service account private key"))?;
        Ok(Self {
            client_email: wire.client_email,
            key: Arc::new(key),
            project,
        })
    }

    /// Sign one short-lived OAuth assertion with the installed ring RSA implementation.
    fn assertion(&self) -> io::Result<String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| failure("OAuth clock"))?
            .as_secs();
        let expires = now
            .checked_add(3_600)
            .ok_or_else(|| failure("OAuth clock"))?;
        let header = json!({"alg":"RS256","typ":"JWT"});
        let claims = json!({
            "aud": GOOGLE_TOKEN_AUDIENCE,
            "exp": expires,
            "iat": now,
            "iss": self.client_email,
            "scope": FIREBASE_SCOPE,
        });
        let header = serde_json::to_vec(&header).map_err(|_| failure("OAuth assertion"))?;
        let claims = serde_json::to_vec(&claims).map_err(|_| failure("OAuth assertion"))?;
        let signed = format!(
            "{}.{}",
            general_purpose::URL_SAFE_NO_PAD.encode(header),
            general_purpose::URL_SAFE_NO_PAD.encode(claims),
        );
        let mut signature_bytes = vec![0_u8; self.key.public().modulus_len()];
        self.key
            .sign(
                &signature::RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signed.as_bytes(),
                &mut signature_bytes,
            )
            .map_err(|_| failure("OAuth assertion"))?;
        Ok(format!(
            "{signed}.{}",
            general_purpose::URL_SAFE_NO_PAD.encode(signature_bytes),
        ))
    }
}

struct PushMessage {
    android_high_priority: bool,
    body: String,
    notification: Option<(String, String)>,
    date: Option<String>,
    terminal_id: Option<String>,
    token: String,
    title: String,
    type_name: Option<String>,
    url: Option<String>,
    user_id: String,
    webpush_link: Option<String>,
}

impl PushMessage {
    /// Convert the typed admin service message without exposing its token to debug output.
    fn from_admin(message: AdminNotificationPushMessage) -> Self {
        Self {
            android_high_priority: message.android_priority.is_some(),
            body: message.data.body,
            date: None,
            notification: message
                .notification
                .map(|notification| (notification.title, notification.body)),
            token: message.token,
            title: message.data.title,
            terminal_id: None,
            type_name: Some(message.data.notification_type.into()),
            url: Some(message.data.url),
            user_id: message.data.user_id,
            webpush_link: message.webpush_link,
        }
    }

    /// Convert either typed WSF queue variant without exposing recipient secrets.
    fn from_wsf(message: WsfNotificationQueueMessage) -> Self {
        match message {
            WsfNotificationQueueMessage::Wsf(message) => Self {
                android_high_priority: message.android_high_priority(),
                body: message.data().body.clone(),
                date: Some(message.data().date.clone()),
                notification: message
                    .notification()
                    .map(|notification| (notification.title.clone(), notification.body.clone())),
                terminal_id: Some(message.data().terminal_id.clone()),
                token: message.token().to_owned(),
                title: message.data().title.clone(),
                type_name: None,
                url: Some(message.data().url.clone()),
                user_id: message.data().user_id.clone(),
                webpush_link: message.webpush_link().map(str::to_owned),
            },
            WsfNotificationQueueMessage::Bulletin(message) => Self {
                android_high_priority: message.android_high_priority(),
                body: message.data().body.clone(),
                date: Some(message.data().date.clone()),
                notification: message
                    .notification()
                    .map(|notification| (notification.title.clone(), notification.body.clone())),
                terminal_id: Some(message.data().terminal_id.clone()),
                token: message.token().to_owned(),
                title: message.data().title.clone(),
                type_name: None,
                url: message.data().url.clone(),
                user_id: message.data().user_id.clone(),
                webpush_link: message.webpush_link().map(str::to_owned),
            },
        }
    }

    /// Build only the closed Firebase message fields emitted by existing composers.
    fn payload(&self) -> JsonValue {
        let mut data = serde_json::Map::from_iter([
            ("body".into(), JsonValue::String(self.body.clone())),
            ("title".into(), JsonValue::String(self.title.clone())),
            ("userId".into(), JsonValue::String(self.user_id.clone())),
        ]);
        // preserve omitted bulletin URL and admin-only type independently
        if let Some(date) = &self.date {
            data.insert("date".into(), JsonValue::String(date.clone()));
        }
        if let Some(terminal_id) = &self.terminal_id {
            data.insert("terminalId".into(), JsonValue::String(terminal_id.clone()));
        }
        if let Some(type_name) = &self.type_name {
            data.insert("type".into(), JsonValue::String(type_name.clone()));
        }
        if let Some(url) = &self.url {
            data.insert("url".into(), JsonValue::String(url.clone()));
        }
        let mut message = serde_json::Map::from_iter([
            ("token".into(), JsonValue::String(self.token.clone())),
            ("data".into(), JsonValue::Object(data)),
        ]);
        // display fields remain absent for intentionally data-only messages
        if let Some((title, body)) = &self.notification {
            message.insert("notification".into(), json!({"body": body, "title": title}));
        }
        if self.android_high_priority {
            message.insert("android".into(), json!({"priority":"high"}));
        }
        if let Some(link) = &self.webpush_link {
            message.insert("webpush".into(), json!({"fcm_options":{"link":link}}));
        }
        json!({"message":message})
    }
}

/// Require a still-live scheduler owner before every WSF queue or provider stage.
fn still_owned(fence: Option<&AtomicBool>) -> Result<(), Error> {
    if fence.is_some_and(|fence| !fence.load(Ordering::Acquire)) {
        return Err(Error::Provider);
    }
    Ok(())
}

/// Classify only provider states that alter retry or token-cleanup behavior.
fn classify_fcm_failure(status: u16, body: Option<&[u8]>) -> PushProviderFailure {
    let code = body
        .and_then(|body| serde_json::from_slice::<JsonValue>(body).ok())
        .and_then(|value| {
            value
                .get("error")?
                .get("details")?
                .as_array()?
                .iter()
                .find_map(|detail| detail.get("errorCode")?.as_str().map(str::to_owned))
        });
    match code.as_deref() {
        Some("UNREGISTERED") => PushProviderFailure::RegistrationTokenNotRegistered,
        Some("SENDER_ID_MISMATCH") => PushProviderFailure::MismatchedCredential,
        Some("INVALID_ARGUMENT") => PushProviderFailure::InvalidRegistrationToken,
        _ if matches!(status, 429 | 500 | 502 | 503 | 504) => PushProviderFailure::Temporary,
        _ if matches!(status, 401 | 403) => PushProviderFailure::ProviderUnavailable,
        _ => PushProviderFailure::Temporary,
    }
}

/// Decode one unencrypted PKCS#8 PEM block and reject all surrounding material.
fn private_key_der(pem: &str) -> io::Result<Vec<u8>> {
    const BEGIN: &str = "-----BEGIN PRIVATE KEY-----";
    const END: &str = "-----END PRIVATE KEY-----";
    let body = pem
        .trim()
        .strip_prefix(BEGIN)
        .and_then(|value| value.strip_suffix(END))
        .ok_or_else(|| failure("service account private key"))?;
    let compact: String = body
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    if compact.is_empty() || compact.len() > 16 * 1024 {
        return Err(failure("service account private key"));
    }
    general_purpose::STANDARD
        .decode(compact)
        .map_err(|_| failure("service account private key"))
}

/// Percent-encode one form value without accepting a caller-controlled key.
fn form_encode(value: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(value.len());
    // encode every byte outside the application/x-www-form-urlencoded unreserved set
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'*') {
            encoded.push(char::from(byte));
        } else if byte == b' ' {
            encoded.push('+');
        } else {
            write!(encoded, "%{byte:02X}").expect("writing to string");
        }
    }
    encoded
}

/// Return one nonempty environment value without truthy aliases.
fn configured(key: &str) -> Option<String> {
    env::var(key).ok().filter(|value| !value.is_empty())
}

/// Admit Firebase project identifiers accepted by the fixed v1 resource path.
fn valid_project(value: &str) -> bool {
    (6..=30).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Admit only a bounded service-account email without header-control characters.
fn valid_client_email(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 320
        && value.ends_with(".gserviceaccount.com")
        && !value.contains(['\r', '\n', ' ', '/'])
}

/// Accept one origin-only HTTPS base URL used for message data and link resolution.
fn valid_base_url(value: &str) -> bool {
    value.strip_prefix("https://").is_some_and(|authority| {
        !authority.is_empty()
            && !authority.contains(['/', '?', '#', '\r', '\n', '\\', '@'])
            && !authority.starts_with('.')
            && !authority.ends_with('.')
    })
}

/// Accept only absolute HTTP(S) URLs without credentials or control characters.
fn valid_web_url(value: &str) -> bool {
    ["https://", "http://"].into_iter().any(|scheme| {
        value.strip_prefix(scheme).is_some_and(|rest| {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            !authority.is_empty()
                && !authority.contains(['@', '\r', '\n', '\\'])
                && !value.contains(['\r', '\n', '\\'])
        })
    })
}

/// Build one sanitized configuration error without credential or payload details.
fn failure(phase: &str) -> io::Error {
    io::Error::other(format!("Firebase push: {phase} unavailable"))
}
