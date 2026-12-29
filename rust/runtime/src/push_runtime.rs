//! Own the serial final push policy and fixed Firebase HTTP v1 provider boundary.

use super::{
    admin_notification_sql::{AdminNotificationDatabase, PushStatusTransition},
    fixture_https::{Authority, FIREBASE_BODY_LIMIT, HttpsClient},
    native_sql::Uuid,
    notification_delivery::{Admitted, Delivery, Outcome, PhaseCustody},
    notification_sql,
    postgres::ReadinessDatabase,
};
use base64::{Engine as _, engine::general_purpose};
use ferry_application::{
    api::admin_notification_service::AdminNotificationPushMessage,
    contract::generated_notifications::{
        NOTIFICATION_REGISTRATION_PROOF_TYPE, NotificationCrossingPhase,
    },
    jobs::{
        push_queue_submit::{
            AccountDevice, PUSH_INITIAL_RETRY_TIME_MS, PUSH_MAX_RETRY_TIME_MS,
            PushNotSubmittedReason, PushSendResult,
        },
        wsf_notification_recipients::SubscriptionScope,
        wsf_notification_sql_recipients_port::WsfNotificationQueueMessage,
    },
};
use ring::{rand::SystemRandom, signature};
use rustls::RootCertStore;
use serde::Deserialize;
use serde_json::{Value as JsonValue, json};
use std::{
    collections::VecDeque,
    env, io,
    future::Future,
    net::SocketAddr,
    sync::{Arc, Mutex as StateMutex},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::{Mutex, Notify}, time::{Instant, timeout_at}};

const OPERATION_BUDGET: Duration = Duration::from_secs(10);
const TOKEN_CACHE_MARGIN: Duration = Duration::from_secs(60);
const FIREBASE_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const GOOGLE_TOKEN_AUDIENCE: &str = "https://oauth2.googleapis.com/token";
const MAX_QUEUED_TURNS: usize = 128;
const MAX_URGENT_BURST: u8 = 4;

/// Closed physical push failures that never expose credentials, tokens, or payloads.
#[derive(Clone, Copy, Debug)]
pub(super) enum Error {
    Database,
    Provider,
}

/// One process-local serial queue and optional explicitly enabled Firebase provider.
pub(super) struct Runtime {
    database: AdminNotificationDatabase,
    delivery: Delivery,
    provider: Option<Provider>,
    serial: SenderTurns,
    base_url: Option<String>,
}

#[derive(Default)]
struct SenderTurns {
    state: StateMutex<TurnState>,
    changed: Notify
}

#[derive(Default)]
struct TurnState {
    running: bool,
    sequence: u64,
    burst: u8,
    ordinary: VecDeque<u64>,
    urgent: VecDeque<u64>
}

impl TurnState {
    /// keep each priority class in arrival order
    fn lane(&mut self, urgent: bool) -> &mut VecDeque<u64> {
        if urgent { &mut self.urgent } else { &mut self.ordinary }
    }
}

struct WaitingTurn<'a> {
    queue: &'a SenderTurns,
    urgent: bool,
    ticket: u64
}

struct ActiveTurn<'a>(&'a SenderTurns);

impl SenderTurns {
    /// grant one bounded physical turn without spawning a separate sender
    async fn acquire(
        &self, urgent: bool, expiry: SystemTime, fence: Option<&AtomicBool>
    ) -> Result<ActiveTurn<'_>, Outcome> {
        let remaining = expiry.duration_since(SystemTime::now()).map_err(|_| Outcome::Expired)?;
        let deadline = Instant::now() + remaining;
        let ticket = {
            let mut state = self.state.lock().expect("sender turns");
            // retain room for the independent phase producer when ordinary capacity fills
            if state.lane(urgent).len() >= MAX_QUEUED_TURNS {
                return Err(Outcome::Unavailable);
            }
            let ticket = state.sequence;
            state.sequence = state.sequence.wrapping_add(1);
            state.lane(urgent).push_back(ticket);
            ticket
        };
        let _waiting = WaitingTurn { queue: self, urgent, ticket };
        loop {
            still_owned(fence).map_err(|_| Outcome::Cancelled)?;
            let now = Instant::now();
            // an expired turn never enters device custody
            if now >= deadline {
                return Err(Outcome::Expired);
            }
            let mut changed = std::pin::pin!(self.changed.notified());
            changed.as_mut().enable();
            {
                let mut state = self.state.lock().expect("sender turns");
                let prefer_urgent = !state.urgent.is_empty()
                    && (state.ordinary.is_empty() || state.burst < MAX_URGENT_BURST);
                // admit one urgent turn ahead of ordinary backlog while both classes make progress
                if !state.running && urgent == prefer_urgent
                    && state.lane(urgent).front() == Some(&ticket)
                {
                    state.lane(urgent).pop_front();
                    state.running = true;
                    state.burst = if urgent { state.burst.saturating_add(1) } else { 0 };
                    return Ok(ActiveTurn(self));
                }
            }
            // owner loss is bounded even when another caller has a live connection
            let next = if fence.is_some() { deadline.min(now + Duration::from_millis(100)) } else { deadline };
            let _ = timeout_at(next, changed).await;
        }
    }
}

impl Drop for WaitingTurn<'_> {
    /// retire a cancelled or expired waiter without disturbing an active turn
    fn drop(&mut self) {
        self.queue.state.lock().expect("sender turns").lane(self.urgent).retain(|id| *id != self.ticket);
        self.queue.changed.notify_waiters();
    }
}

impl Drop for ActiveTurn<'_> {
    /// release physical ownership before another request can enter custody
    fn drop(&mut self) {
        self.0.state.lock().expect("sender turns").running = false;
        self.0.changed.notify_waiters();
    }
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

/// Only the notification registration owner can supply a fixed setup proof.
pub(super) struct RegistrationProof<'a> {
    pub(super) database: &'a notification_sql::Database,
    pub(super) id: &'a Uuid,
    pub(super) target: &'a str,
    pub(super) nonce: &'a str,
    pub(super) expires: SystemTime,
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
        let key = env::var("AUTH0_SERVER_SECRET").ok();
        Ok(Arc::new(Self::new(
            database,
            provider,
            key.as_deref().map(str::as_bytes),
        )))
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
        let key = env::var("AUTH0_SERVER_SECRET").ok();
        Ok(Arc::new(Self {
            base_url: Some(super::CAMERA_DEVELOPMENT_ORIGIN.to_owned()),
            ..Self::new(database, Some(provider), key.as_deref().map(str::as_bytes))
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
        Ok(Arc::new(Self::new(
            database,
            Some(provider),
            Some(super::feature_auth::FIXTURE_REVOCATION_SECRET),
        )))
    }

    /// Retain independent bounded SQL capacity and a validated public base URL.
    fn new(
        database: &ReadinessDatabase,
        provider: Option<Provider>,
        secret: Option<&[u8]>,
    ) -> Self {
        let project = provider
            .as_ref()
            .map(|provider| provider.config.project.clone())
            .or_else(|| configured("FIREBASE_PROJECT_ID").filter(|value| valid_project(value)));
        Self {
            database: AdminNotificationDatabase::new(database),
            delivery: Delivery::new(database, secret, project.as_deref()),
            provider,
            serial: SenderTurns::default(),
            base_url: configured("BASE_URL").filter(|value| valid_base_url(value)),
        }
    }

    /// share destination and phase persistence with the notifying scheduler
    pub(super) fn deliveries(&self) -> &Delivery {
        &self.delivery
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
        resolve_web_link(value, base_url)
    }

    /// submit an owner-composed notice to one revision-fenced installation
    pub(super) async fn submit_admin(
        &self,
        message: AdminNotificationPushMessage,
    ) -> Result<PushSendResult, Error> {
        let subject = message.data.user_id.clone();
        let device = message.destination.clone();
        let expires = SystemTime::now() + Duration::from_secs(300);
        self.submit_account(
            PushMessage::from_admin(message),
            &subject,
            &device,
            None,
            None,
            expires,
        )
        .await
    }

    /// submit one admitted bulletin or ordinary short-refresh device message
    pub(super) async fn submit_wsf_until(
        &self,
        message: WsfNotificationQueueMessage,
        fence: Arc<AtomicBool>,
        expires: SystemTime,
    ) -> Result<PushSendResult, Error> {
        let subject = message.user_id().to_owned();
        let device = message.destination().clone();
        let scope = message.scope().clone();
        self.submit_account(
            PushMessage::from_wsf(message, self.base_url.as_deref()),
            &subject,
            &device,
            Some(&scope),
            Some(&fence),
            expires,
        )
        .await
    }

    /// expose the server-owned firebase project associated with this sender
    pub(super) fn registration_project(&self) -> Option<&str> {
        self.provider
            .as_ref()
            .map(|provider| provider.config.project.as_str())
    }

    /// resolve the environment project independently of physical send enablement
    pub(super) fn configured_registration_project(
        sender: Option<&Self>,
        development: bool,
    ) -> Option<String> {
        let project = sender
            .and_then(Self::registration_project)
            .map(str::to_owned)
            .or_else(|| configured("FIREBASE_PROJECT_ID"))?;
        (valid_project(&project) && (!development || project.ends_with("-dev"))).then_some(project)
    }

    /// enqueue one fixed setup envelope through the same physical provider
    pub(super) async fn submit_registration_proof(
        &self,
        proof: RegistrationProof<'_>,
    ) -> Result<PushSendResult, Error> {
        let _ = self.database.record_push_status(PushStatusTransition::Queued).await;
        let mut started = false;
        let outcome = self
            .proof_attempts(&PushMessage::registration_proof(&proof), &proof, &mut started)
            .await;
        self.mark_started(&mut started).await;
        let result = self.finish(outcome).await;
        Ok(result)
    }

    /// close persistence after all admitted callers have retired
    pub(super) async fn close(&self) {
        self.delivery.close().await;
        self.database.close().await;
    }

    /// move one logical send to the in-flight aggregate once
    async fn mark_started(&self, started: &mut bool) {
        // an early refusal still consumes one queued receipt
        if !*started {
            *started = true;
            let _ = self.database.record_push_status(PushStatusTransition::Dequeued).await;
        }
    }

    /// retain the provider-boundary result without reporting device display
    async fn finish(&self, outcome: Outcome) -> PushSendResult {
        let result = push_result(outcome);
        let _ = self
            .database
            .record_push_status(PushStatusTransition::Finished(result.finished_status()))
            .await;
        result
    }

    /// check uncached pause first and owner again immediately before transport
    async fn admission_policy(&self, fence: Option<&AtomicBool>) -> Result<(), Outcome> {
        if still_owned(fence).is_err() {
            return Err(Outcome::Cancelled);
        }
        match self.database.push_paused().await {
            Ok(true) => Err(Outcome::Paused),
            Ok(false) if still_owned(fence).is_ok() => Ok(()),
            Ok(false) => Err(Outcome::Cancelled),
            Err(_) => Err(Outcome::Unavailable),
        }
    }

    /// repeat only a definite transient setup rejection while proof remains useful
    async fn proof_attempts(
        &self,
        message: &PushMessage,
        proof: &RegistrationProof<'_>,
        started: &mut bool
    ) -> Outcome {
        let mut retry_ms = PUSH_INITIAL_RETRY_TIME_MS;
        loop {
            if proof.expires <= SystemTime::now() {
                return Outcome::Expired;
            }
            let Some(provider) = &self.provider else {
                return Outcome::Unavailable;
            };
            // get oauth before taking any proof or device lock
            if let Err(refusal) = self.admission_policy(None).await {
                return refusal;
            }
            let Ok(token) = provider.access_token().await else {
                return Outcome::Unavailable;
            };
            // wait for the sender before taking any device or challenge lock
            let turn = match self.serial.acquire(false, proof.expires, None).await {
                Ok(turn) => turn,
                Err(error) => return error
            };
            self.mark_started(started).await;
            let digest = notification_sql::digest(proof.nonce);
            let Ok(Some(guard)) = proof
                .database
                .hold_current_proof(
                    proof.id,
                    &provider.config.project,
                    proof.target,
                    &digest,
                    proof.expires,
                )
                .await
            else {
                return Outcome::Unavailable;
            };
            let outcome = match self.admission_policy(None).await {
                Ok(()) => {
                    provider
                        .physical(message, proof.target, &token, proof.expires, None, async {
                            self.admission_policy(None).await?;
                            Ok(proof.expires)
                        })
                        .await
                        .outcome
                }
                Err(refusal) => refusal,
            };
            guard.release().await;
            // setup backoff must leave room for a due sailing notice
            drop(turn);
            if outcome != Outcome::Retry {
                return outcome;
            }
            if retry_ms > PUSH_MAX_RETRY_TIME_MS {
                return Outcome::Failed;
            }
            retry_ms *= 2;
            let delay = Duration::from_millis(retry_ms);
            if proof
                .expires
                .duration_since(SystemTime::now())
                .unwrap_or_default()
                <= delay
            {
                return Outcome::Expired;
            }
            tokio::time::sleep(delay).await;
        }
    }
}

impl Runtime {
    /// retain one account send receipt while releasing serial custody between retries
    async fn submit_account(
        &self,
        message: PushMessage,
        subject: &str,
        account: &AccountDevice,
        scope: Option<&SubscriptionScope>,
        fence: Option<&AtomicBool>,
        expires: SystemTime,
    ) -> Result<PushSendResult, Error> {
        let _ = self
            .database
            .record_push_status(PushStatusTransition::Queued)
            .await;
        let mut started = false;
        let outcome = self
            .account_attempts(&message, subject, account, scope, fence, expires, &mut started)
            .await;
        self.mark_started(&mut started).await;
        Ok(self.finish(outcome).await)
    }

    /// revalidate the exact ready installation and account consent on every attempt
    #[allow(clippy::too_many_arguments)]
    async fn account_attempts(
        &self,
        message: &PushMessage,
        subject: &str,
        account: &AccountDevice,
        scope: Option<&SubscriptionScope>,
        fence: Option<&AtomicBool>,
        expires: SystemTime,
        started: &mut bool
    ) -> Outcome {
        let mut refreshed = false;
        for attempt in 0..5 {
            if let Err(refusal) = self.admission_policy(fence).await {
                return refusal;
            }
            if expires <= SystemTime::now() {
                return Outcome::Expired;
            }
            let Some(provider) = &self.provider else {
                return Outcome::Unavailable;
            };
            let Ok(token) = provider.access_token().await else {
                return Outcome::Unavailable;
            };
            // wait for a turn without holding account or device custody
            let turn = match self.serial.acquire(false, expires, fence).await {
                Ok(turn) => turn,
                Err(error) => return error
            };
            self.mark_started(started).await;
            let custody = match self
                .delivery
                .account_custody(subject, account, scope, expires)
                .await
            {
                Ok(Some(custody)) => custody,
                Ok(None) => return Outcome::Cancelled,
                Err(_) => return Outcome::Unavailable,
            };
            let physical = match self.admission_policy(fence).await {
                Ok(()) => {
                    provider
                        .physical(message, &custody.target, &token, custody.expires, fence, async {
                            self.admission_policy(fence).await?;
                            custody.account_admission(subject, scope).await
                        })
                        .await
                }
                Err(refusal) => PhysicalResult::before_transport(refusal),
            };
            let retry_auth = physical.refresh_auth && !refreshed;
            let settled = custody.finish(physical.outcome).await;
            // release target and queue custody before backoff and oauth refresh
            drop(turn);
            if settled.is_err() {
                return match physical.outcome {
                    Outcome::Accepted | Outcome::Unknown => Outcome::Unknown,
                    _ => Outcome::Unavailable,
                };
            }
            if retry_auth {
                provider.invalidate_token().await;
                refreshed = true;
            } else if physical.outcome != Outcome::Retry {
                return physical.outcome;
            }
            if !retry_wait(fence, expires, attempt).await {
                return if still_owned(fence).is_err() {
                    Outcome::Cancelled
                } else {
                    Outcome::Expired
                };
            }
        }
        Outcome::Failed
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

    /// make exactly one physical request under caller-owned current custody
    async fn physical(
        &self,
        message: &PushMessage,
        target: &str,
        token: &str,
        expires: SystemTime,
        fence: Option<&AtomicBool>,
        authority: impl Future<Output = Result<SystemTime, Outcome>>
    ) -> PhysicalResult {
        let remaining = expires
            .duration_since(SystemTime::now())
            .unwrap_or_default();
        // avoid submitting work past its useful lifetime
        if remaining < Duration::from_secs(1) {
            return PhysicalResult::before_transport(Outcome::Expired);
        }
        let deadline = Instant::now() + remaining.min(Duration::from_secs(5));
        let mut possible_admission = false;
        let mut refusal = Outcome::Unavailable;
        // only the final handoff past tls can admit a request or make its outcome ambiguous
        let admitted_body = async {
            let expires = match authority.await {
                Ok(expires) => expires,
                Err(error) => {
                    refusal = error;
                    return None;
                }
            };
            // recheck scheduler ownership after the final database read
            if still_owned(fence).is_err() {
                refusal = Outcome::Cancelled;
                return None;
            }
            // a provider second must fit within the remaining deadline
            let now = SystemTime::now();
            if expires.duration_since(now).unwrap_or_default() < Duration::from_secs(1) {
                refusal = Outcome::Expired;
                return None;
            }
            let body = match serde_json::to_vec(&message.payload(target, expires, now)) {
                Ok(body) if !body.is_empty() && body.len() <= FIREBASE_BODY_LIMIT => body,
                _ => {
                    refusal = Outcome::Failed;
                    return None;
                }
            };
            possible_admission = true;
            Some(body)
        };
        // keep tls and the final database check off the owner's stack across awaits
        let result = Box::pin(self.fcm.post_firebase_message(&self.config.project, token, deadline, admitted_body)).await;
        let response = match result {
            Ok(Some(response)) => response,
            Err(_) if possible_admission => return PhysicalResult::new(Outcome::Unknown),
            Ok(None) | Err(_) => return PhysicalResult::before_transport(refusal)
        };
        let status = response.status().as_u16();
        match status {
            200..=299 => PhysicalResult::new(Outcome::Accepted),
            401 => PhysicalResult {
                outcome: Outcome::Failed,
                refresh_auth: true,
                attempted: true
            },
            429 | 503 => PhysicalResult::new(Outcome::Retry),
            403 | 404 => {
                let body = response.body(16 * 1024, deadline).await.ok();
                PhysicalResult::new(if exact_token_rejection(status, body.as_deref()) {
                    Outcome::Rejected
                } else {
                    Outcome::Failed
                })
            }
            500..=599 => PhysicalResult::new(Outcome::Unknown),
            _ => PhysicalResult::new(Outcome::Failed),
        }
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
    setup: Option<(String, String)>,
    phase: Option<(String, NotificationCrossingPhase)>,
    body: String,
    date: Option<String>,
    terminal_id: Option<String>,
    title: String,
    type_name: Option<String>,
    url: Option<String>,
    webpush_link: Option<String>,
}

impl PushMessage {
    /// Convert the typed admin service message without exposing its token to debug output.
    fn from_admin(message: AdminNotificationPushMessage) -> Self {
        Self {
            setup: None,
            phase: None,
            body: message.data.body,
            date: None,
            title: message.data.title,
            terminal_id: None,
            type_name: Some(message.data.notification_type.into()),
            url: Some(message.data.url),
            webpush_link: message.webpush_link,
        }
    }

    /// Convert either typed WSF queue variant without exposing recipient secrets.
    fn from_wsf(message: WsfNotificationQueueMessage, base_url: Option<&str>) -> Self {
        let (body, date, terminal_id, title, url) = match &message {
            WsfNotificationQueueMessage::Wsf(message) => {
                let data = message.data();
                (&data.body, &data.date, &data.terminal_id, &data.title, Some(data.url.as_str()))
            }
            WsfNotificationQueueMessage::Bulletin(message) => {
                let data = message.data();
                (&data.body, &data.date, &data.terminal_id, &data.title, data.url.as_deref())
            }
        };
        Self {
            setup: None,
            phase: None,
            body: body.clone(),
            date: Some(date.clone()),
            terminal_id: Some(terminal_id.clone()),
            title: title.clone(),
            type_name: None,
            url: url.map(str::to_owned),
            webpush_link: url.and_then(|url| resolve_web_link(url, base_url))
        }
    }

    /// compose a fixed visible confirmation that contains no account identifier
    fn registration_proof(proof: &RegistrationProof<'_>) -> Self {
        let title = "Set up Ferry FYI notifications".to_owned();
        let body = "Ferry FYI is verifying that this device can receive notifications.".to_owned();
        Self {
            setup: Some((proof.id.text(), proof.nonce.to_owned())),
            phase: None,
            body,
            date: None,
            terminal_id: None,
            title,
            type_name: Some(NOTIFICATION_REGISTRATION_PROOF_TYPE.into()),
            url: Some("/".into()),
            webpush_link: None,
        }
    }

    /// compose only fixed public crossing content for durable phases
    fn from_phase(phase: &PhaseCustody<'_>) -> Self {
        let (title, body) = match phase.phase {
            NotificationCrossingPhase::PrepareDisembark => (
                "Prepare to disembark",
                "Your ferry is approaching its destination. Follow crew instructions.",
            ),
            NotificationCrossingPhase::Arrived => (
                "Your ferry has arrived",
                "Your ferry has arrived. Follow crew instructions to disembark.",
            ),
        };
        Self {
            setup: None,
            phase: Some((phase.crossing_key.clone(), phase.phase)),
            body: body.to_owned(),
            date: None,
            terminal_id: None,
            title: title.to_owned(),
            type_name: Some("sailing-lifecycle".into()),
            url: Some("/".into()),
            webpush_link: None,
        }
    }

    /// Build only the closed Firebase message fields emitted by existing composers.
    fn payload(&self, target: &str, expires: SystemTime, now: SystemTime) -> JsonValue {
        let mut data = serde_json::Map::from_iter([
            ("body".into(), JsonValue::String(self.body.clone())),
            ("title".into(), JsonValue::String(self.title.clone())),
        ]);
        // installation verification and lifecycle data contain no account identity
        if let Some((id, nonce)) = &self.setup {
            data.insert("attemptId".into(), JsonValue::String(id.clone()));
            data.insert("nonce".into(), JsonValue::String(nonce.clone()));
        }
        if let Some((crossing, phase)) = &self.phase {
            data.insert("crossingKey".into(), JsonValue::String(crossing.clone()));
            data.insert("phase".into(), JsonValue::String(phase.as_str().into()));
        }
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
            ("token".into(), JsonValue::String(target.into())),
            ("data".into(), JsonValue::Object(data)),
        ]);
        // a visible notice can be delivered without a browser link
        if !self.title.is_empty() && !self.body.is_empty() {
            message.insert("notification".into(), json!({"body": self.body, "title": self.title}));
        }
        let ttl = expires.duration_since(now).unwrap_or_default().as_secs();
        let timestamp = expires.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        message.insert("android".into(), json!({"priority":"high","ttl":format!("{ttl}s")}));
        message.insert("apns".into(), json!({"headers":{"apns-expiration":timestamp.to_string()}}));
        let mut webpush = json!({"headers":{"TTL":ttl.to_string()}});
        // include a browser destination only when its url was safely resolved
        if let Some(link) = &self.webpush_link {
            webpush["fcm_options"] = json!({"link":link});
        }
        message.insert("webpush".into(), webpush);
        json!({"message":message})
    }
}

/// verify the current provider presentation with and without a safe browser link
#[test]
fn account_provider_payloads_use_visible_envelopes() {
    let now = UNIX_EPOCH + Duration::from_secs(1_795_550_400);
    let expires = now + Duration::from_secs(300);
    let payloads = [Some("/fixture/alerts"), None].map(|url| {
        let message = PushMessage {
            setup: None,
            phase: None,
            body: "Fixture sailing update.".to_owned(),
            date: Some("1795550400".to_owned()),
            terminal_id: Some("16".to_owned()),
            title: "Fixture title".to_owned(),
            type_name: None,
            url: url.map(str::to_owned),
            webpush_link: url.and_then(|url| resolve_web_link(url, Some("https://fixture.invalid")))
        };
        message.payload("synthetic-target", expires, now)["message"].clone()
    });
    // every profile renders visibly and carries the same useful delivery window
    for payload in &payloads {
        assert_eq!(payload["notification"], json!({"body":"Fixture sailing update.","title":"Fixture title"}));
        assert_eq!(payload["android"], json!({"priority":"high","ttl":"300s"}));
        assert_eq!(payload["apns"]["headers"]["apns-expiration"], "1795550700");
        assert_eq!(payload["webpush"]["headers"]["TTL"], "300");
    }
    assert_eq!(payloads[0]["webpush"]["fcm_options"]["link"], "https://fixture.invalid/fixture/alerts");
    assert!(payloads[1]["webpush"].get("fcm_options").is_none());
    assert!(payloads[1]["data"].get("url").is_none());
    println!("TRACE {}", json!(["provider-payloads", payloads]));
}

/// Require a still-live scheduler owner before every WSF queue or provider stage.
fn still_owned(fence: Option<&AtomicBool>) -> Result<(), Error> {
    if fence.is_some_and(|fence| !fence.load(Ordering::Acquire)) {
        return Err(Error::Provider);
    }
    Ok(())
}

struct PhysicalResult {
    outcome: Outcome,
    refresh_auth: bool,
    attempted: bool
}

impl PhysicalResult {
    /// carry a receipt and the optional definite authorization failure
    fn new(outcome: Outcome) -> Self {
        Self {
            outcome,
            refresh_auth: false,
            attempted: true
        }
    }

    /// distinguish an observed refusal before the request from an uncertain transport result
    fn before_transport(outcome: Outcome) -> Self {
        Self { outcome, refresh_auth: false, attempted: false }
    }
}

/// require matching FCM status and explicit permanent destination evidence
fn exact_token_rejection(status: u16, body: Option<&[u8]>) -> bool {
    let expected = match status {
        403 => "SENDER_ID_MISMATCH",
        404 => "UNREGISTERED",
        _ => return false,
    };
    body.and_then(|body| serde_json::from_slice::<JsonValue>(body).ok())
        .and_then(|value| {
            Some(
                value
                    .get("error")?
                    .get("details")?
                    .as_array()?
                    .iter()
                    .any(|detail| {
                        detail.get("@type").and_then(JsonValue::as_str)
                            == Some("type.googleapis.com/google.firebase.fcm.v1.FcmError")
                            && detail.get("errorCode").and_then(JsonValue::as_str) == Some(expected)
                    }),
            )
        })
        .unwrap_or(false)
}

/// map an attempt without presenting ambiguous receipt as provider acceptance
fn push_result(outcome: Outcome) -> PushSendResult {
    match outcome {
        Outcome::Accepted => PushSendResult::AcceptedByProvider,
        Outcome::Unknown => PushSendResult::Unknown,
        Outcome::Paused => PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused),
        Outcome::Expired => PushSendResult::NotSubmitted(PushNotSubmittedReason::Expired),
        Outcome::Cancelled | Outcome::NotSubmitted => PushSendResult::NotSubmitted(PushNotSubmittedReason::Cancelled),
        Outcome::Unavailable => PushSendResult::NotSubmitted(PushNotSubmittedReason::Unavailable),
        _ => PushSendResult::NotSubmitted(PushNotSubmittedReason::Failed),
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

/// resolve only an accepted absolute or same-origin root-relative url
fn resolve_web_link(value: &str, base_url: Option<&str>) -> Option<String> {
    // retain absolute links accepted by the existing web policy
    if valid_web_url(value) {
        return Some(value.to_owned());
    }
    let base = base_url.filter(|base| valid_base_url(base))?;
    let path = value.strip_prefix('/')?;
    // exclude authority changes and invalid separators
    if path.contains(['\r', '\n', '\\']) || path.starts_with('/') {
        return None;
    }
    Some(format!("{base}/{path}"))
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

/// observe a closed owner promptly during bounded legacy retry backoff
async fn retry_wait(fence: Option<&AtomicBool>, expires: SystemTime, attempt: u32) -> bool {
    let remaining = Duration::from_millis(250_u64 << attempt.min(3));
    let end = Instant::now() + remaining;
    // avoid spending a sleeping retry beyond the message deadline
    if expires
        .duration_since(SystemTime::now())
        .unwrap_or_default()
        < remaining
    {
        return false;
    }
    loop {
        if still_owned(fence).is_err() {
            return false;
        }
        let delay = end.saturating_duration_since(Instant::now());
        if delay.is_zero() {
            return true;
        }
        tokio::time::sleep(delay.min(Duration::from_millis(100))).await;
    }
}

impl Runtime {
    /// send at most one durable phase under the scheduler's current fence
    pub(super) async fn deliver_one(&self, fence: Arc<AtomicBool>) -> Result<bool, Error> {
        // recovered ambiguity updates the receipt without changing the queue gauges
        if self.delivery.take_recovered_unknown() {
            let _ = self
                .database
                .record_push_status(PushStatusTransition::RecoveredUnknown)
                .await;
        }
        if still_owned(Some(&fence)).is_err() {
            return Ok(false);
        }
        let Some(provider) = &self.provider else {
            return Ok(false);
        };
        // never occupy an expiring claim while waiting for oauth
        if self.admission_policy(Some(&fence)).await.is_err() {
            return Ok(false);
        }
        let Ok(token) = provider.access_token().await else {
            return Ok(false);
        };
        if still_owned(Some(&fence)).is_err() {
            return Ok(false);
        }
        let Some(claim) = self
            .delivery
            .claim(&fence)
            .await
            .map_err(|_| Error::Database)?
        else {
            return Ok(false);
        };
        // the priority turn never outlives the original phase or its recoverable claim
        let turn = match self.serial.acquire(true, claim.wait_until, Some(&fence)).await {
            Ok(turn) => turn,
            Err(_) => return Ok(false)
        };
        let Some(marker) = self
            .delivery
            .admit(claim, &fence)
            .await
            .map_err(|_| Error::Database)?
        else {
            return Ok(false);
        };
        let _ = self
            .database
            .record_push_status(PushStatusTransition::Queued)
            .await;
        let _ = self
            .database
            .record_push_status(PushStatusTransition::Dequeued)
            .await;
        let outcome = self.send_admitted(provider, &token, marker, &fence).await;
        drop(turn);
        self.finish(outcome).await;
        Ok(true)
    }
}

impl Runtime {
    /// verify the sender priority bound after the marked scheduler has drained
    pub(super) async fn verify_fixture_turns(&self) -> Result<(), Error> {
        use std::{pin::Pin, task::Poll};

        // register actual waiters before releasing the first physical slot
        async fn queued<F: Future>(mut waiter: Pin<&mut F>) -> Result<(), Error> {
            std::future::poll_fn(|context| match waiter.as_mut().poll(context) {
                Poll::Ready(_) => Poll::Ready(Err(Error::Provider)),
                Poll::Pending => Poll::Ready(Ok(()))
            }).await
        }

        let expiry = SystemTime::now() + Duration::from_secs(2);
        let held = self.serial.acquire(false, expiry, None).await.map_err(|_| Error::Provider)?;
        let mut ordinary = std::pin::pin!(self.serial.acquire(false, expiry, None));
        queued(ordinary.as_mut()).await?;
        let mut phases = (0..=MAX_URGENT_BURST).map(|_| Box::pin(self.serial.acquire(true, expiry, None))).collect::<Vec<_>>();
        // hold enough urgent waiters to prove an ordinary turn is forced between them
        for phase in &mut phases {
            queued(phase.as_mut()).await?;
        }
        drop(held);
        for phase in phases.iter_mut().take(MAX_URGENT_BURST as usize) {
            drop(phase.await.map_err(|_| Error::Provider)?);
        }
        drop(ordinary.await.map_err(|_| Error::Provider)?);
        drop(phases.pop().ok_or(Error::Provider)?.await.map_err(|_| Error::Provider)?);

        // owner loss removes a waiting phase without consuming a physical slot
        let held = self.serial.acquire(false, expiry, None).await.map_err(|_| Error::Provider)?;
        let fence = AtomicBool::new(true);
        let mut stopped = std::pin::pin!(self.serial.acquire(true, expiry, Some(&fence)));
        queued(stopped.as_mut()).await?;
        fence.store(false, Ordering::Release);
        if !matches!(stopped.await, Err(Outcome::Cancelled)) {
            return Err(Error::Provider);
        }
        drop(held);
        Ok(())
    }

    /// exercise the exact admitted phase with the fixture's pinned sender
    pub(super) async fn verify_fixture_phase(
        &self,
        marker: Admitted,
        fence: &AtomicBool,
        expected: Outcome
    ) -> Result<(), Error> {
        let provider = self.provider.as_ref()
            .filter(|provider| provider.config.project == "ferry-fixture")
            .ok_or(Error::Provider)?;
        let token = provider.access_token().await?;
        // use the real final gate and transport, including an already-lost fence
        if self.send_admitted(provider, &token, marker, fence).await != expected {
            return Err(Error::Provider);
        }
        Ok(())
    }

    /// settle one admitted phase without replaying an ambiguous request
    async fn send_admitted(
        &self,
        provider: &Provider,
        token: &str,
        marker: Admitted,
        fence: &AtomicBool,
    ) -> Outcome {
        let attempts = marker.attempts;
        let phase = match self.delivery.phase_custody(&marker).await {
            Ok(Some(phase)) => phase,
            Ok(None) => return Outcome::Cancelled,
            Err(_) => {
                // no provider request started, so this does not spend a physical attempt
                let _ = self
                    .delivery
                    .settle_before_send(&marker, Outcome::Deferred)
                    .await;
                return Outcome::Unavailable;
            }
        };
        let mut physical = match self.admission_policy(Some(fence)).await {
            Ok(()) => {
                provider
                    .physical(
                        &PushMessage::from_phase(&phase),
                        &phase.custody.target,
                        token,
                        phase.custody.expires,
                        Some(fence),
                        phase.final_admission(&marker)
                    )
                    .await
            }
            Err(refusal) => PhysicalResult::before_transport(refusal),
        };
        // refresh oauth only after a definite authorization rejection
        if physical.refresh_auth && attempts == 1 {
            provider.invalidate_token().await;
            physical.outcome = Outcome::Retry;
        }
        // temporary final-gate refusals retain the original claim window and attempt budget
        let settlement = if !physical.attempted {
            match physical.outcome {
                Outcome::Cancelled | Outcome::Paused | Outcome::Unavailable => Outcome::Deferred,
                Outcome::Expired => Outcome::Expired,
                _ => Outcome::NotSubmitted
            }
        } else {
            physical.outcome
        };
        match phase.custody.finish_phase(marker, settlement, physical.attempted).await {
            Ok(()) if physical.outcome == Outcome::Retry && attempts >= 5 => Outcome::Failed,
            Ok(()) => physical.outcome,
            Err(_) => Outcome::Unknown,
        }
    }
}
