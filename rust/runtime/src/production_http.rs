//! Keep production Auth0 discovery and key retrieval inside one fixed verified TLS origin.

use super::{
    jwt_claims::{
        ClaimValidationError, ClaimsClock, InstalledClaimPolicy, validate_verified_claims,
    },
    jwt_signature::{
        JwsVerificationError, TrustedRs256Key, untrusted_rs256_key_id, verify_compact_rs256,
    },
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::Bytes;
use ferry_application::http::application_owner::OwnerIdentity;
use ferry_application::http::oauth_verification::VerifiedAccessToken;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::{Request, StatusCode, Uri, body::Body, client::conn::http1};
use hyper_util::rt::TokioIo;
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Read,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::TcpStream,
    sync::Mutex,
    task::JoinHandle,
    time::{Instant, timeout_at},
};
use tokio_rustls::TlsConnector;

const DISCOVERY_PATH: &str = "/.well-known/openid-configuration";
const JWKS_PATH: &str = "/.well-known/jwks.json";
const MAX_CA_BYTES: u64 = 512 * 1024;
const MAX_DISCOVERY_BODY: usize = 32 * 1024;
const MAX_JWKS_BODY: usize = 256 * 1024;
const MAX_USER_INFO_BODY: usize = 16 * 1024;
const MAX_MANAGEMENT_BODY: usize = 16 * 1024;
const MAX_MANAGEMENT_CREDENTIAL_BYTES: usize = 4 * 1024;
const MAX_MANAGEMENT_TOKEN_BYTES: usize = 16 * 1024;
const MAX_MANAGEMENT_TOKEN_RESPONSE_BYTES: usize = 32 * 1024;
const MAX_MANAGEMENT_SUBJECT_BYTES: usize = 4 * 1024;
const MAX_MANAGEMENT_REVOCATION_ITEMS: usize = 128;
const MAX_JWKS_KEYS: usize = 32;
const MAX_JWK_COMPONENT_ENCODED_BYTES: usize = 1_368;
const MAX_DOMAIN_BYTES: usize = 253;
const MAX_AUDIENCE_BYTES: usize = 4 * 1024;
const REQUEST_BUDGET: Duration = Duration::from_millis(1_500);
const MANAGEMENT_REQUEST_BUDGET: Duration = Duration::from_millis(3_000);
const JWKS_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const JWKS_REFRESH_COOLDOWN: Duration = Duration::from_secs(30);
const SYSTEM_CA_BUNDLE: &str = "/etc/ssl/certs/ca-certificates.crt";

/// Retain only stable failure phases without provider response or credential data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProductionAuthError {
    Configuration,
    Network,
    HeaderTimeout,
    BodyTimeout,
    EncodedBody,
    BodyLimit,
    Body,
    HttpStatus(u16),
    Discovery,
    Jwks,
    Key,
    Signature(JwsVerificationError),
    Claims(ClaimValidationError),
    Clock,
}

#[derive(Clone)]
pub(super) struct Auth0Verifier {
    audience: Arc<str>,
    cache: Arc<Mutex<JwksCache>>,
    client: ProductionHttpsClient,
    issuer: Arc<str>,
    jwks_url: Arc<str>,
}

#[derive(Clone)]
pub(super) struct Auth0ManagementClient {
    audience: Arc<str>,
    cache: Arc<Mutex<ManagementTokenCache>>,
    client: ProductionHttpsClient,
    domain: Arc<str>,
}

/// One privacy-minimized Auth0 directory identity.
#[derive(Clone, Debug)]
pub(super) struct Auth0DirectoryUser {
    pub(super) email: Option<String>,
    pub(super) subject: String,
}

/// One bounded Auth0 directory page.
#[derive(Clone, Debug)]
pub(super) struct Auth0DirectoryPage {
    pub(super) items: Vec<Auth0DirectoryUser>,
    pub(super) total: f64,
}

/// Capability-only result for the two bounded Auth0 credential collections.
#[derive(Clone, Copy, Debug)]
pub(super) struct Auth0CredentialRevocation {
    pub(super) device_credentials: bool,
    pub(super) sessions: bool,
}

struct ManagementTokenCache {
    expires_at: Option<Instant>,
    token: Option<String>,
}

impl ManagementTokenCache {
    /// start without trusting credentials from another process lifetime
    fn empty() -> Self {
        Self {
            expires_at: None,
            token: None,
        }
    }
}

struct JwksCache {
    fetched_at: Option<Instant>,
    json: Vec<u8>,
    refresh_attempted_at: Option<Instant>,
}

impl JwksCache {
    /// Start without trusting provider metadata from another process lifetime.
    fn empty() -> Self {
        Self {
            fetched_at: None,
            json: Vec::new(),
            refresh_attempted_at: None,
        }
    }

    /// Reuse keys only inside the bounded rotation interval.
    fn fresh(&self, now: Instant) -> bool {
        self.fetched_at
            .is_some_and(|fetched| now.duration_since(fetched) <= JWKS_CACHE_TTL)
    }

    /// Permit at most one provider refresh during the installed cooldown window.
    fn refresh_allowed(&self, now: Instant) -> bool {
        self.refresh_attempted_at
            .is_none_or(|attempted| now.duration_since(attempted) >= JWKS_REFRESH_COOLDOWN)
    }
}

impl Auth0Verifier {
    /// Bind discovery, JWKS, issuer, and TLS identity to one configured Auth0 domain.
    pub(super) fn new(
        domain: &str,
        audience: &str,
        roots: RootCertStore,
    ) -> Result<Self, ProductionAuthError> {
        let client = ProductionHttpsClient::new(domain, roots)?;
        Self::configured(domain, audience, client)
    }

    /// Exercise the production verifier against one isolated loopback TLS fixture.
    pub(super) fn local_fixture(
        domain: &str,
        audience: &str,
        endpoint: SocketAddr,
        roots: RootCertStore,
    ) -> Result<Self, ProductionAuthError> {
        let client = ProductionHttpsClient::local_fixture(domain, endpoint, roots)?;
        Self::configured(domain, audience, client)
    }

    /// Build canonical metadata identities after validating public configuration.
    fn configured(
        domain: &str,
        audience: &str,
        client: ProductionHttpsClient,
    ) -> Result<Self, ProductionAuthError> {
        // reject ambiguous hosts and unbounded public audience configuration
        if !valid_domain(domain)
            || audience.is_empty()
            || audience.len() > MAX_AUDIENCE_BYTES
            || audience.contains(['\r', '\n'])
        {
            return Err(ProductionAuthError::Configuration);
        }
        let issuer: Arc<str> = format!("https://{domain}/").into();
        let jwks_url: Arc<str> = format!("https://{domain}{JWKS_PATH}").into();
        Ok(Self {
            audience: Arc::from(audience),
            cache: Arc::new(Mutex::new(JwksCache::empty())),
            client,
            issuer,
            jwks_url,
        })
    }

    /// Verify one RS256 token using bounded discovery, cached keys, and caller-owned time.
    pub(super) async fn verify_access_token(
        &self,
        compact: &str,
        now_milliseconds: i64,
    ) -> Result<VerifiedAccessToken, ProductionAuthError> {
        let key_id = untrusted_rs256_key_id(compact).map_err(ProductionAuthError::Signature)?;
        let deadline = Instant::now() + REQUEST_BUDGET;
        let key = self.key(&key_id, deadline).await?;
        let trusted = TrustedRs256Key::from_components(&key.key_id, &key.modulus, &key.exponent)
            .ok_or(ProductionAuthError::Key)?;
        let payload =
            verify_compact_rs256(compact, trusted).map_err(ProductionAuthError::Signature)?;
        let policy = InstalledClaimPolicy::new(&self.issuer, &self.audience)
            .ok_or(ProductionAuthError::Configuration)?;
        validate_verified_claims(&payload, &policy, &mut FixedClock(now_milliseconds))
            .map_err(ProductionAuthError::Claims)
    }

    /// select this verifier only when the untrusted issuer names its exact origin
    pub(super) fn accepts_untrusted_token(&self, compact: &str) -> bool {
        untrusted_token_issuer(compact).as_deref() == Some(self.issuer.as_ref())
    }

    /// resolve the identity attached to one already-validated access token
    pub(super) async fn user_info(
        &self,
        access_token: &str,
    ) -> Result<OwnerIdentity, ProductionAuthError> {
        let deadline = Instant::now() + REQUEST_BUDGET;
        let response = self.client.get_user_info(access_token, deadline).await?;
        // reject redirects and every non-success provider result
        if !response.status().is_success() {
            return Err(ProductionAuthError::HttpStatus(response.status().as_u16()));
        }
        let bytes = response.body(MAX_USER_INFO_BODY, deadline).await?;
        let identity: UserInfoDocument = serde_json::from_slice(&bytes)
            .map_err(|_| ProductionAuthError::Claims(ClaimValidationError::PayloadMalformed))?;
        // require the subject used by downstream owner authorization
        if identity.subject.is_empty() {
            return Err(ProductionAuthError::Discovery);
        }
        Ok(OwnerIdentity {
            email: identity
                .email
                .and_then(|value| value.as_str().map(str::to_owned)),
            subject: identity.subject,
        })
    }

    /// Read the bounded user-info JSON needed by iOS identity migration.
    pub(super) async fn migration_user_info(
        &self,
        access_token: &str,
    ) -> Result<serde_json::Value, ProductionAuthError> {
        let deadline = Instant::now() + REQUEST_BUDGET;
        let response = self.client.get_user_info(access_token, deadline).await?;
        // migration accepts only one successful fixed-origin user-info response
        if response.status() != StatusCode::OK {
            return Err(ProductionAuthError::HttpStatus(response.status().as_u16()));
        }
        let bytes = response.body(MAX_USER_INFO_BODY, deadline).await?;
        serde_json::from_slice(&bytes)
            .map_err(|_| ProductionAuthError::Claims(ClaimValidationError::PayloadMalformed))
    }

    /// Select a cached signing key or refresh exact-origin metadata once.
    async fn key(
        &self,
        key_id: &str,
        deadline: Instant,
    ) -> Result<SelectedKey, ProductionAuthError> {
        let mut cache = timeout_at(deadline, self.cache.lock())
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?;
        let now = Instant::now();
        let cache_was_fresh = cache.fresh(now);
        // a known key remains trusted only while the cache interval is fresh
        if cache_was_fresh && let Ok(key) = select_key(&cache.json, key_id) {
            return Ok(key);
        }
        // an arbitrary unknown kid cannot force provider traffic inside the cooldown
        if !cache.refresh_allowed(now) {
            return Err(ProductionAuthError::Key);
        }
        cache.refresh_attempted_at = Some(now);
        let json = self.refresh(deadline).await?;
        cache.json = json;
        cache.fetched_at = Some(Instant::now());
        let key = select_key(&cache.json, key_id)?;
        // a successful routine refresh does not consume the later rotation cooldown
        if !cache_was_fresh {
            cache.refresh_attempted_at = None;
        }
        Ok(key)
    }

    /// Fetch and bind discovery before accepting the advertised key document.
    async fn refresh(&self, deadline: Instant) -> Result<Vec<u8>, ProductionAuthError> {
        let discovery_target = origin_uri(DISCOVERY_PATH)?;
        let discovery_bytes =
            fetch_json(&self.client, discovery_target, MAX_DISCOVERY_BODY, deadline).await?;
        let discovery: DiscoveryDocument =
            serde_json::from_slice(&discovery_bytes).map_err(|_| ProductionAuthError::Discovery)?;
        // metadata cannot redirect either identity or the second network request
        if discovery.issuer != self.issuer.as_ref() || discovery.jwks_uri != self.jwks_url.as_ref()
        {
            return Err(ProductionAuthError::Discovery);
        }
        fetch_json(
            &self.client,
            origin_uri(JWKS_PATH)?,
            MAX_JWKS_BODY,
            deadline,
        )
        .await
    }
}

impl Auth0ManagementClient {
    /// bind the management audience and TLS peer to its canonical tenant origin
    pub(super) fn new(audience: &str, roots: RootCertStore) -> Result<Self, ProductionAuthError> {
        let uri: Uri = audience
            .parse()
            .map_err(|_| ProductionAuthError::Configuration)?;
        let domain = uri.host().ok_or(ProductionAuthError::Configuration)?;
        // require the exact absolute tenant management URL used by the installed helper
        if uri.scheme_str() != Some("https")
            || uri
                .authority()
                .and_then(|authority| authority.port_u16())
                .is_some()
            || uri.path() != "/api/v2/"
            || uri.query().is_some()
            || !valid_domain(domain)
            || audience.len() > MAX_AUDIENCE_BYTES
        {
            return Err(ProductionAuthError::Configuration);
        }
        Ok(Self {
            audience: Arc::from(audience),
            cache: Arc::new(Mutex::new(ManagementTokenCache::empty())),
            client: ProductionHttpsClient::new(domain, roots)?,
            domain: Arc::from(domain),
        })
    }

    /// expose only the DNS identity needed for the second allowed user-token issuer
    pub(super) fn domain(&self) -> &str {
        &self.domain
    }

    /// List one bounded privacy-minimized owner directory page.
    pub(super) async fn list_users(
        &self,
        client_id: &str,
        client_secret: &str,
        page: u64,
        query: Option<&str>,
    ) -> Result<Auth0DirectoryPage, ProductionAuthError> {
        if !valid_management_credential(client_id)
            || !valid_management_credential(client_secret)
            || query.is_some_and(|value| value.len() > 400)
        {
            return Err(ProductionAuthError::Configuration);
        }
        let target = admin_directory_target(page, query)?;
        let (status, bytes) = self
            .admin_directory_get(client_id, client_secret, target)
            .await?;
        if status != StatusCode::OK {
            return Err(ProductionAuthError::HttpStatus(status.as_u16()));
        }
        parse_directory_page(&bytes)
    }

    /// Resolve the first exact normalized email identity from a bounded provider response.
    pub(super) async fn find_user_by_exact_email(
        &self,
        client_id: &str,
        client_secret: &str,
        email: &str,
    ) -> Result<Option<Auth0DirectoryUser>, ProductionAuthError> {
        let normalized = email.trim().to_ascii_lowercase();
        if normalized.is_empty() || normalized.len() > 320 {
            return Ok(None);
        }
        let target: Uri = format!(
            "/api/v2/users-by-email?email={}",
            encode_query_component(email.trim())
        )
        .parse()
        .map_err(|_| ProductionAuthError::Configuration)?;
        let (status, bytes) = self
            .admin_directory_get(client_id, client_secret, target)
            .await?;
        if status != StatusCode::OK {
            return Err(ProductionAuthError::HttpStatus(status.as_u16()));
        }
        let users: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|_| ProductionAuthError::Discovery)?;
        let Some(users) = users.as_array() else {
            return Ok(None);
        };
        Ok(users.iter().find_map(|user| {
            let subject = user.get("user_id")?.as_str()?;
            let email = user.get("email")?.as_str()?;
            (email.trim().to_ascii_lowercase() == normalized).then(|| Auth0DirectoryUser {
                email: Some(email.to_owned()),
                subject: subject.to_owned(),
            })
        }))
    }

    /// Execute one closed-list admin directory GET with cached credentials.
    async fn admin_directory_get(
        &self,
        client_id: &str,
        client_secret: &str,
        target: Uri,
    ) -> Result<(StatusCode, Bytes), ProductionAuthError> {
        if !valid_management_credential(client_id) || !valid_management_credential(client_secret) {
            return Err(ProductionAuthError::Configuration);
        }
        let deadline = Instant::now() + MANAGEMENT_REQUEST_BUDGET;
        let mut token = self
            .management_token(client_id, client_secret, deadline)
            .await?;
        let response = self
            .client
            .get_admin_directory(target.clone(), &token, deadline)
            .await?;
        let response = if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            self.invalidate_management_token(&token).await;
            token = self
                .management_token(client_id, client_secret, deadline)
                .await?;
            self.client
                .get_admin_directory(target, &token, deadline)
                .await?
        } else {
            response
        };
        let status = response.status();
        let body = response.body(MAX_MANAGEMENT_BODY, deadline).await?;
        Ok((status, body))
    }

    /// resolve an older-token owner email through fixed-origin management calls
    pub(super) async fn user_email(
        &self,
        client_id: &str,
        client_secret: &str,
        subject: &str,
    ) -> Result<Option<String>, ProductionAuthError> {
        // reject unbounded credentials and ambiguous subject input before egress
        if !valid_management_credential(client_id)
            || !valid_management_credential(client_secret)
            || subject.is_empty()
            || subject.len() > MAX_MANAGEMENT_SUBJECT_BYTES
        {
            return Err(ProductionAuthError::Configuration);
        }
        let deadline = Instant::now() + MANAGEMENT_REQUEST_BUDGET;
        let mut token = self
            .management_token(client_id, client_secret, deadline)
            .await?;
        let target: Uri = format!(
            "/api/v2/users/{}?fields=email&include_fields=true",
            encode_uri_component(subject)
        )
        .parse()
        .map_err(|_| ProductionAuthError::Configuration)?;
        let response = self
            .client
            .get_management_user(target.clone(), &token, deadline)
            .await?;
        let response = if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            // invalidate only the credential that produced this rejection
            self.invalidate_management_token(&token).await;
            token = self
                .management_token(client_id, client_secret, deadline)
                .await?;
            self.client
                .get_management_user(target, &token, deadline)
                .await?
        } else {
            response
        };
        // match the source compatibility lookup's successful-only contract
        if response.status() != StatusCode::OK {
            return Err(ProductionAuthError::HttpStatus(response.status().as_u16()));
        }
        let bytes = response.body(MAX_MANAGEMENT_BODY, deadline).await?;
        let user: ManagementUserDocument =
            serde_json::from_slice(&bytes).map_err(|_| ProductionAuthError::Discovery)?;
        Ok(user
            .email
            .and_then(|value| value.as_str().map(str::to_owned)))
    }

    /// Delete one verified Auth0 subject through the configured management tenant.
    pub(super) async fn delete_user(
        &self,
        client_id: &str,
        client_secret: &str,
        subject: &str,
    ) -> Result<(), ProductionAuthError> {
        // reject unbounded credentials and ambiguous subject input before destructive egress
        if !valid_management_credential(client_id)
            || !valid_management_credential(client_secret)
            || subject.is_empty()
            || subject.len() > MAX_MANAGEMENT_SUBJECT_BYTES
        {
            return Err(ProductionAuthError::Configuration);
        }
        let deadline = Instant::now() + MANAGEMENT_REQUEST_BUDGET;
        let mut token = self
            .management_token(client_id, client_secret, deadline)
            .await?;
        let target: Uri = format!("/api/v2/users/{}", encode_uri_component(subject))
            .parse()
            .map_err(|_| ProductionAuthError::Configuration)?;
        let response = self
            .client
            .delete_management_user(target.clone(), &token, deadline)
            .await?;
        let response = if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            // invalidate only the credential that produced this rejection
            self.invalidate_management_token(&token).await;
            token = self
                .management_token(client_id, client_secret, deadline)
                .await?;
            self.client
                .delete_management_user(target, &token, deadline)
                .await?
        } else {
            response
        };
        // Auth0 deletion is idempotently complete for success or an already-absent identity
        if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
            return Err(ProductionAuthError::HttpStatus(response.status().as_u16()));
        }
        Ok(())
    }

    /// Best-effort revoke refresh-token credentials and tenant-supported sessions.
    pub(super) async fn revoke_user_credentials(
        &self,
        client_id: &str,
        client_secret: &str,
        subject: &str,
    ) -> Auth0CredentialRevocation {
        // reject ambiguous provider credentials and subjects before egress
        if !valid_management_credential(client_id)
            || !valid_management_credential(client_secret)
            || subject.is_empty()
            || subject.len() > MAX_MANAGEMENT_SUBJECT_BYTES
        {
            return Auth0CredentialRevocation {
                device_credentials: false,
                sessions: false,
            };
        }
        let subject = encode_uri_component(subject);
        let device_credentials = self
            .revoke_management_collection(
                client_id,
                client_secret,
                format!("/api/v2/device-credentials?user_id={subject}"),
                "/api/v2/device-credentials/",
            )
            .await;
        let sessions = self
            .revoke_management_collection(
                client_id,
                client_secret,
                format!("/api/v2/users/{subject}/sessions"),
                "/api/v2/sessions/",
            )
            .await;
        Auth0CredentialRevocation {
            device_credentials,
            sessions,
        }
    }

    /// List and delete one closed Auth0 credential collection under bounded requests.
    async fn revoke_management_collection(
        &self,
        client_id: &str,
        client_secret: &str,
        list_target: String,
        delete_prefix: &'static str,
    ) -> bool {
        let deadline = Instant::now() + MANAGEMENT_REQUEST_BUDGET;
        let Ok(target) = list_target.parse() else {
            return false;
        };
        let Ok((status, bytes)) = self
            .management_revocation_get(client_id, client_secret, target, deadline)
            .await
        else {
            return false;
        };
        // unsupported collections remain truthfully unavailable
        if !status.is_success() {
            return false;
        }
        let Ok(items) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        let Some(items) = items.as_array() else {
            return false;
        };
        // bound provider fan-out independently of response byte limits
        if items.len() > MAX_MANAGEMENT_REVOCATION_ITEMS {
            return false;
        }
        let mut complete = true;
        // attempt every bounded item before reporting collection capability
        for id in items
            .iter()
            .filter_map(|item| item.get("id").and_then(serde_json::Value::as_str))
        {
            let Ok(target) = format!("{delete_prefix}{}", encode_uri_component(id)).parse() else {
                complete = false;
                continue;
            };
            let status = self
                .management_revocation_delete(client_id, client_secret, target, deadline)
                .await;
            complete &= status.is_ok_and(|status| status.is_success());
        }
        complete
    }

    /// Execute one retried closed-list credential collection read.
    async fn management_revocation_get(
        &self,
        client_id: &str,
        client_secret: &str,
        target: Uri,
        deadline: Instant,
    ) -> Result<(StatusCode, Bytes), ProductionAuthError> {
        let mut token = self
            .management_token(client_id, client_secret, deadline)
            .await?;
        let response = self
            .client
            .get_management_revocation_collection(target.clone(), &token, deadline)
            .await?;
        // retry once only after rejecting the exact cached credential
        let response = if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            self.invalidate_management_token(&token).await;
            token = self
                .management_token(client_id, client_secret, deadline)
                .await?;
            self.client
                .get_management_revocation_collection(target, &token, deadline)
                .await?
        } else {
            response
        };
        let status = response.status();
        let body = response.body(MAX_MANAGEMENT_BODY, deadline).await?;
        Ok((status, body))
    }

    /// Execute one retried closed-list credential item deletion.
    async fn management_revocation_delete(
        &self,
        client_id: &str,
        client_secret: &str,
        target: Uri,
        deadline: Instant,
    ) -> Result<StatusCode, ProductionAuthError> {
        let mut token = self
            .management_token(client_id, client_secret, deadline)
            .await?;
        let response = self
            .client
            .delete_management_revocation_resource(target.clone(), &token, deadline)
            .await?;
        // retry once only after rejecting the exact cached credential
        let response = if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            self.invalidate_management_token(&token).await;
            token = self
                .management_token(client_id, client_secret, deadline)
                .await?;
            self.client
                .delete_management_revocation_resource(target, &token, deadline)
                .await?
        } else {
            response
        };
        Ok(response.status())
    }

    /// Read one closed-list iOS migration management resource with cached credentials.
    pub(super) async fn migration_get(
        &self,
        client_id: &str,
        client_secret: &str,
        target: Uri,
    ) -> Result<(StatusCode, Bytes), ProductionAuthError> {
        // credential validation precedes construction of an authenticated request
        if !valid_management_credential(client_id) || !valid_management_credential(client_secret) {
            return Err(ProductionAuthError::Configuration);
        }
        let deadline = Instant::now() + MANAGEMENT_REQUEST_BUDGET;
        let mut token = self
            .management_token(client_id, client_secret, deadline)
            .await?;
        let response = self
            .client
            .get_migration_management(target.clone(), &token, deadline)
            .await?;
        let response = if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            // retry only after invalidating the exact rejected cached token
            self.invalidate_management_token(&token).await;
            token = self
                .management_token(client_id, client_secret, deadline)
                .await?;
            self.client
                .get_migration_management(target, &token, deadline)
                .await?
        } else {
            response
        };
        let status = response.status();
        let body = response.body(MAX_MANAGEMENT_BODY, deadline).await?;
        Ok((status, body))
    }

    /// Write one closed-list iOS migration management resource with cached credentials.
    pub(super) async fn migration_post(
        &self,
        client_id: &str,
        client_secret: &str,
        target: Uri,
        body: Vec<u8>,
    ) -> Result<StatusCode, ProductionAuthError> {
        // credential and JSON bounds precede construction of an authenticated request
        if !valid_management_credential(client_id)
            || !valid_management_credential(client_secret)
            || body.is_empty()
            || body.len() > MAX_MANAGEMENT_BODY
        {
            return Err(ProductionAuthError::Configuration);
        }
        let deadline = Instant::now() + MANAGEMENT_REQUEST_BUDGET;
        let mut token = self
            .management_token(client_id, client_secret, deadline)
            .await?;
        let response = self
            .client
            .post_migration_management(target.clone(), &token, body.clone(), deadline)
            .await?;
        let response = if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            // retry only after invalidating the exact rejected cached token
            self.invalidate_management_token(&token).await;
            token = self
                .management_token(client_id, client_secret, deadline)
                .await?;
            self.client
                .post_migration_management(target, &token, body, deadline)
                .await?
        } else {
            response
        };
        Ok(response.status())
    }

    /// coalesce and cache one provider token until its safety-adjusted expiry
    async fn management_token(
        &self,
        client_id: &str,
        client_secret: &str,
        deadline: Instant,
    ) -> Result<String, ProductionAuthError> {
        let mut cache = timeout_at(deadline, self.cache.lock())
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?;
        let now = Instant::now();
        // reuse only a token whose adjusted expiry remains in the future
        if cache.expires_at.is_some_and(|expires_at| expires_at > now)
            && let Some(token) = &cache.token
        {
            return Ok(token.clone());
        }
        cache.token = None;
        cache.expires_at = None;
        let token_body = serde_json::to_vec(&ManagementTokenRequest {
            audience: self.audience.to_string(),
            client_id,
            client_secret,
            grant_type: "client_credentials",
        })
        .map_err(|_| ProductionAuthError::Configuration)?;
        let response = self
            .client
            .post_management_token(token_body, deadline)
            .await?;
        // accept only one successful token response without redirects
        if response.status() != StatusCode::OK {
            return Err(ProductionAuthError::HttpStatus(response.status().as_u16()));
        }
        let bytes = response.body(MAX_MANAGEMENT_TOKEN_RESPONSE_BYTES, deadline).await?;
        let document = decode_management_token(&bytes)?;
        let ttl = document
            .expires_in
            .as_ref()
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(300)
            .saturating_sub(30);
        cache.expires_at = Some(now + Duration::from_secs(ttl));
        cache.token = Some(document.access_token.clone());
        Ok(document.access_token)
    }

    /// clear one rejected cached token without disturbing a replacement
    async fn invalidate_management_token(&self, rejected: &str) {
        let mut cache = self.cache.lock().await;
        // retain a token already replaced by a concurrent request
        if cache.token.as_deref() == Some(rejected) {
            cache.token = None;
            cache.expires_at = None;
        }
    }
}

struct FixedClock(i64);

impl ClaimsClock for FixedClock {
    /// Return the request owner's single wall-clock sample.
    fn now_ms(&mut self) -> i64 {
        self.0
    }
}

#[derive(Clone)]
struct ProductionHttpsClient {
    fixture_tcp: Option<SocketAddr>,
    host: Arc<str>,
    tls: TlsConnector,
}

impl ProductionHttpsClient {
    /// Create a verified client that resolves only its fixed configured authority.
    fn new(host: &str, roots: RootCertStore) -> Result<Self, ProductionAuthError> {
        Self::configured(host, None, roots)
    }

    /// Replace DNS only for an explicitly loopback fixture while retaining TLS host checks.
    fn local_fixture(
        host: &str,
        endpoint: SocketAddr,
        roots: RootCertStore,
    ) -> Result<Self, ProductionAuthError> {
        // the test seam cannot become an alternate external egress selector
        if !endpoint.ip().is_loopback() || endpoint.port() == 0 {
            return Err(ProductionAuthError::Configuration);
        }
        Self::configured(host, Some(endpoint), roots)
    }

    /// Build one HTTP/1 TLS connector without redirects or alternate authority input.
    fn configured(
        host: &str,
        fixture_tcp: Option<SocketAddr>,
        roots: RootCertStore,
    ) -> Result<Self, ProductionAuthError> {
        // TLS requires both one canonical DNS identity and explicit trust anchors
        if !valid_domain(host) || roots.is_empty() {
            return Err(ProductionAuthError::Configuration);
        }
        let mut config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| ProductionAuthError::Configuration)?
                .with_root_certificates(roots)
                .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            fixture_tcp,
            host: Arc::from(host),
            tls: TlsConnector::from(Arc::new(config)),
        })
    }

    /// Send one origin-form GET and return headers under the shared deadline.
    async fn get(
        &self,
        target: Uri,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        // callers cannot use a URI to select another origin or scheme
        if target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with('/')
            || target.path().starts_with("//")
        {
            return Err(ProductionAuthError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host.as_ref())
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// send one bounded token-bound user-info request
    async fn get_user_info(
        &self,
        access_token: &str,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        // keep the validated token inside the configured Auth0 origin
        if access_token.is_empty()
            || access_token.len() > 16 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(ProductionAuthError::Configuration);
        }
        let authorization = format!("Bearer {access_token}");
        let request = Request::get("/userinfo")
            .header("host", self.host.as_ref())
            .header("authorization", authorization)
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// request one management token from the configured Auth0 origin
    async fn post_management_token(
        &self,
        body: Vec<u8>,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        // retain a small JSON-only request body
        if body.is_empty() || body.len() > MAX_MANAGEMENT_BODY {
            return Err(ProductionAuthError::Configuration);
        }
        let request = Request::post("/oauth/token")
            .header("host", self.host.as_ref())
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// read one encoded user from the configured Auth0 management origin
    async fn get_management_user(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        // constrain both path and authorization to the fixed management endpoint
        if target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with("/api/v2/users/")
            || target.query() != Some("fields=email&include_fields=true")
            || !valid_management_token(access_token)
        {
            return Err(ProductionAuthError::Configuration);
        }
        let authorization = format!("Bearer {access_token}");
        let request = Request::get(target)
            .header("host", self.host.as_ref())
            .header("authorization", authorization)
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// Read one closed-list owner directory resource from the management origin.
    async fn get_admin_directory(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        let listing = target.path() == "/api/v2/users"
            && target.query().is_some_and(valid_directory_list_query);
        let exact_email = target.path() == "/api/v2/users-by-email"
            && target
                .query()
                .is_some_and(|query| query.starts_with("email=") && !query[6..].contains('&'));
        if target.authority().is_some()
            || target.scheme().is_some()
            || (!listing && !exact_email)
            || !valid_management_token(access_token)
        {
            return Err(ProductionAuthError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host.as_ref())
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// Delete one encoded user from the configured Auth0 management origin.
    async fn delete_management_user(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        // constrain both path and authorization to the fixed management endpoint
        if target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with("/api/v2/users/")
            || target.path().len() == "/api/v2/users/".len()
            || target.query().is_some()
            || !valid_management_token(access_token)
        {
            return Err(ProductionAuthError::Configuration);
        }
        let authorization = format!("Bearer {access_token}");
        let request = Request::delete(target)
            .header("host", self.host.as_ref())
            .header("authorization", authorization)
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// Read one fixed Auth0 credential collection without authority substitution.
    async fn get_management_revocation_collection(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        let device_credentials = target.path() == "/api/v2/device-credentials"
            && target.query().is_some_and(|query| {
                query.starts_with("user_id=")
                    && query.len() > "user_id=".len()
                    && !query[8..].contains('&')
            });
        let sessions = target
            .path()
            .strip_prefix("/api/v2/users/")
            .and_then(|path| path.strip_suffix("/sessions"))
            .is_some_and(|subject| !subject.is_empty() && !subject.contains('/'))
            && target.query().is_none();
        // constrain bearer egress to the two exact collection families
        if target.authority().is_some()
            || target.scheme().is_some()
            || (!device_credentials && !sessions)
            || !valid_management_token(access_token)
        {
            return Err(ProductionAuthError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host.as_ref())
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// Delete one fixed Auth0 credential item without authority substitution.
    async fn delete_management_revocation_resource(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        let path = target.path();
        let device_credential = path
            .strip_prefix("/api/v2/device-credentials/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'));
        let session = path
            .strip_prefix("/api/v2/sessions/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'));
        // constrain destructive egress to one encoded collection item
        if target.authority().is_some()
            || target.scheme().is_some()
            || target.query().is_some()
            || (!device_credential && !session)
            || !valid_management_token(access_token)
        {
            return Err(ProductionAuthError::Configuration);
        }
        let request = Request::delete(target)
            .header("host", self.host.as_ref())
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// Read one closed-list Auth0 iOS migration management resource.
    async fn get_migration_management(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        let profile = target.path().starts_with("/api/v2/users/")
            && matches!(
                target.query(),
                Some(
                    "fields=user_id%2Cemail%2Cemail_verified%2Cidentities&include_fields=true"
                        | "fields=user_id%2Cemail%2Cemail_verified&include_fields=true"
                )
            );
        let email_lookup = target.path() == "/api/v2/users-by-email"
            && target
                .query()
                .is_some_and(|query| query.starts_with("email=") && !query[6..].contains('&'));
        // constrain bearer egress to the two exact migration read families
        if target.authority().is_some()
            || target.scheme().is_some()
            || (!profile && !email_lookup)
            || !valid_management_token(access_token)
        {
            return Err(ProductionAuthError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host.as_ref())
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// Write one closed-list Auth0 iOS migration management resource.
    async fn post_migration_management(
        &self,
        target: Uri,
        access_token: &str,
        body: Vec<u8>,
        deadline: Instant,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        let verification = target.path() == "/api/v2/jobs/verification-email";
        let link = target.path().starts_with("/api/v2/users/")
            && target.path().ends_with("/identities")
            && target.path().len() > "/api/v2/users//identities".len();
        // constrain bearer egress and JSON bytes to the two exact migration write families
        if target.authority().is_some()
            || target.scheme().is_some()
            || target.query().is_some()
            || (!verification && !link)
            || !valid_management_token(access_token)
            || body.is_empty()
            || body.len() > MAX_MANAGEMENT_BODY
        {
            return Err(ProductionAuthError::Configuration);
        }
        let request = Request::post(target)
            .header("host", self.host.as_ref())
            .header("authorization", format!("Bearer {access_token}"))
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| ProductionAuthError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| ProductionAuthError::HeaderTimeout)?
    }

    /// Negotiate exactly one TCP, TLS, and HTTP exchange without redirect handling.
    async fn start(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<ProductionHttpsResponse, ProductionAuthError> {
        let socket = match self.fixture_tcp {
            Some(endpoint) => TcpStream::connect(endpoint).await,
            None => TcpStream::connect((self.host.as_ref(), 443)).await,
        }
        .map_err(|_| ProductionAuthError::Network)?;
        let name = ServerName::try_from(self.host.to_string())
            .map_err(|_| ProductionAuthError::Configuration)?;
        let tls = self
            .tls
            .connect(name, socket)
            .await
            .map_err(|_| ProductionAuthError::Network)?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(tls))
            .await
            .map_err(|_| ProductionAuthError::Network)?;
        let driver = Driver(tokio::spawn(async move {
            // keep wire diagnostics and provider bytes out of task output
            let _ = connection.await;
        }));
        let response = sender
            .send_request(request)
            .await
            .map_err(|_| ProductionAuthError::Network)?;
        Ok(ProductionHttpsResponse(response, driver))
    }
}

struct Driver(JoinHandle<()>);

impl Drop for Driver {
    /// Retire the exact socket driver when either response stage is cancelled.
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct ProductionHttpsResponse(hyper::Response<hyper::body::Incoming>, Driver);

impl ProductionHttpsResponse {
    /// Expose the status without reading an error representation.
    fn status(&self) -> StatusCode {
        self.0.status()
    }

    /// Consume one bounded identity-coded body under the original deadline.
    async fn body(self, limit: usize, deadline: Instant) -> Result<Bytes, ProductionAuthError> {
        let Self(response, _driver) = self;
        let header = response.headers().get_all("content-encoding");
        let mut encodings = header.iter();
        // metadata accepts no transformation besides an explicit identity marker
        if encodings.next().is_some_and(|value| value != "identity") || encodings.next().is_some() {
            return Err(ProductionAuthError::EncodedBody);
        }
        // reject a declared oversized response before reading provider bytes
        if response.body().size_hint().lower() > limit as u64 {
            return Err(ProductionAuthError::BodyLimit);
        }
        match timeout_at(
            deadline,
            Limited::new(response.into_body(), limit).collect(),
        )
        .await
        {
            Ok(Ok(body)) => Ok(body.to_bytes()),
            Ok(Err(error)) if error.is::<LengthLimitError>() => Err(ProductionAuthError::BodyLimit),
            Ok(Err(_)) => Err(ProductionAuthError::Body),
            Err(_) => Err(ProductionAuthError::BodyTimeout),
        }
    }
}

#[derive(Deserialize)]
struct DiscoveryDocument {
    issuer: String,
    jwks_uri: String,
}

#[derive(Deserialize)]
struct UserInfoDocument {
    email: Option<serde_json::Value>,
    #[serde(rename = "sub")]
    subject: String,
}

#[derive(Serialize)]
struct ManagementTokenRequest<'request> {
    audience: String,
    client_id: &'request str,
    client_secret: &'request str,
    grant_type: &'static str,
}

#[derive(Deserialize)]
struct ManagementTokenDocument {
    access_token: String,
    expires_in: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct ManagementUserDocument {
    email: Option<serde_json::Value>,
}

/// Build the exact bounded list query accepted by the fixed-origin transport.
fn admin_directory_target(page: u64, query: Option<&str>) -> Result<Uri, ProductionAuthError> {
    let mut target = format!(
        "/api/v2/users?fields=user_id%2Cemail&include_fields=true&include_totals=true&page={page}&per_page=25"
    );
    if let Some(query) = query.map(str::trim).filter(|value| !value.is_empty()) {
        let escaped = escape_auth0_search_term(query);
        let expression = format!("email:*{escaped}* OR user_id:*{escaped}*");
        target.push_str("&q=");
        target.push_str(&encode_query_component(&expression));
        target.push_str("&search_engine=v3");
    }
    target
        .parse()
        .map_err(|_| ProductionAuthError::Configuration)
}

/// Validate the exact generated directory query without accepting arbitrary bearer egress.
fn valid_directory_list_query(query: &str) -> bool {
    let mut fields = query.split('&');
    if fields.next() != Some("fields=user_id%2Cemail")
        || fields.next() != Some("include_fields=true")
        || fields.next() != Some("include_totals=true")
    {
        return false;
    }
    let Some(page) = fields.next().and_then(|value| value.strip_prefix("page=")) else {
        return false;
    };
    if page.is_empty() || !page.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    if fields.next() != Some("per_page=25") {
        return false;
    }
    match (fields.next(), fields.next(), fields.next()) {
        (None, None, None) => true,
        (Some(search), Some("search_engine=v3"), None) => {
            search.starts_with("q=") && search.len() <= 2_048
        }
        _ => false,
    }
}

/// Parse only user identifiers, optional emails, and the numeric total.
fn parse_directory_page(bytes: &[u8]) -> Result<Auth0DirectoryPage, ProductionAuthError> {
    let body: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| ProductionAuthError::Discovery)?;
    let users = body
        .get("users")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if users.len() > 25 {
        return Err(ProductionAuthError::Discovery);
    }
    let items = users
        .iter()
        .filter_map(|user| {
            let subject = user.get("user_id")?.as_str()?;
            Some(Auth0DirectoryUser {
                email: user
                    .get("email")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                subject: subject.to_owned(),
            })
        })
        .collect::<Vec<_>>();
    let total = body
        .get("total")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(items.len() as f64);
    Ok(Auth0DirectoryPage { items, total })
}

/// Escape Auth0 v3 query operators before URL encoding.
fn escape_auth0_search_term(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        let pair_operator = matches!(
            (character, chars.peek()),
            ('&', Some('&')) | ('|', Some('|'))
        );
        let operator = matches!(
            character,
            '+' | '-'
                | '!'
                | '('
                | ')'
                | '{'
                | '}'
                | '['
                | ']'
                | '^'
                | '"'
                | '~'
                | '*'
                | '?'
                | ':'
                | '\\'
                | '/'
        );
        if pair_operator || operator {
            output.push('\\');
        }
        output.push(character);
        if pair_operator {
            output.push(chars.next().expect("peeked Auth0 query operator"));
        }
    }
    output
}

/// Percent-encode one query value without allowing separators to escape its field.
fn encode_query_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[(byte >> 4) as usize]));
            encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    encoded
}

#[derive(Deserialize)]
struct JwkSet {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    alg: Option<String>,
    e: Option<String>,
    kid: Option<String>,
    kty: String,
    n: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
}

struct SelectedKey {
    exponent: Vec<u8>,
    key_id: String,
    modulus: Vec<u8>,
}

/// Fetch one successful JSON representation without following redirects.
async fn fetch_json(
    client: &ProductionHttpsClient,
    target: Uri,
    limit: usize,
    deadline: Instant,
) -> Result<Vec<u8>, ProductionAuthError> {
    let response = client.get(target, deadline).await?;
    // redirects and every other non-success status fail before body parsing
    if response.status() != StatusCode::OK {
        return Err(ProductionAuthError::HttpStatus(response.status().as_u16()));
    }
    response
        .body(limit, deadline)
        .await
        .map(|body| body.to_vec())
}

/// Parse one fixed origin-form path owned by this adapter.
fn origin_uri(path: &'static str) -> Result<Uri, ProductionAuthError> {
    path.parse().map_err(|_| ProductionAuthError::Configuration)
}

/// Select one unambiguous RS256 signing key while tolerating unrelated rotation entries.
fn select_key(bytes: &[u8], key_id: &str) -> Result<SelectedKey, ProductionAuthError> {
    let set: JwkSet = serde_json::from_slice(bytes).map_err(|_| ProductionAuthError::Jwks)?;
    // bound both iteration cost and key-identifier ambiguity
    if set.keys.len() > MAX_JWKS_KEYS {
        return Err(ProductionAuthError::Jwks);
    }
    let mut selected = set
        .keys
        .into_iter()
        .filter(|key| key.kid.as_deref() == Some(key_id));
    let key = selected.next().ok_or(ProductionAuthError::Key)?;
    // duplicate identifiers cannot produce one trusted verification key
    if selected.next().is_some() {
        return Err(ProductionAuthError::Key);
    }
    // require the algorithm and signing purpose used by the access-token verifier
    if key.kty != "RSA"
        || key.alg.as_deref() != Some("RS256")
        || key.usage.as_deref() != Some("sig")
    {
        return Err(ProductionAuthError::Key);
    }
    let modulus = decode_component(key.n.as_deref().ok_or(ProductionAuthError::Key)?)?;
    let exponent = decode_component(key.e.as_deref().ok_or(ProductionAuthError::Key)?)?;
    Ok(SelectedKey {
        exponent,
        key_id: key.kid.ok_or(ProductionAuthError::Key)?,
        modulus,
    })
}

/// Decode one canonical base64url UInt within the RSA allocation budget.
fn decode_component(value: &str) -> Result<Vec<u8>, ProductionAuthError> {
    // reject empty and oversized encodings before allocating decoded bytes
    if value.is_empty() || value.len() > MAX_JWK_COMPONENT_ENCODED_BYTES {
        return Err(ProductionAuthError::Key);
    }
    let decoded = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| ProductionAuthError::Key)?;
    // JWK UInt values use one minimal unsigned representation
    if decoded.first() == Some(&0) || URL_SAFE_NO_PAD.encode(&decoded) != value {
        return Err(ProductionAuthError::Key);
    }
    Ok(decoded)
}

/// decode only the untrusted issuer needed to choose one exact verifier
fn untrusted_token_issuer(compact: &str) -> Option<String> {
    let mut segments = compact.split('.');
    let _header = segments.next()?;
    let payload = segments.next()?;
    let _signature = segments.next()?;
    // malformed or oversized payloads cannot select any provider
    if segments.next().is_some() || payload.is_empty() || payload.len() > 16 * 1024 {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(payload).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    claims.get("iss")?.as_str().map(str::to_owned)
}

/// Bound retained client credentials separately from server-issued bearer tokens.
fn valid_management_credential(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_MANAGEMENT_CREDENTIAL_BYTES
        && !value.contains(['\r', '\n'])
}

/// Admit one printable management bearer that fits the outbound header budget.
fn valid_management_token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_MANAGEMENT_TOKEN_BYTES
        && value.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Keep malformed token responses out of both cache and authenticated requests.
fn decode_management_token(bytes: &[u8]) -> Result<ManagementTokenDocument, ProductionAuthError> {
    let document: ManagementTokenDocument =
        serde_json::from_slice(bytes).map_err(|_| ProductionAuthError::Discovery)?;
    // the same bearer check also guards all management Authorization headers
    if !valid_management_token(&document.access_token) {
        return Err(ProductionAuthError::Discovery);
    }
    Ok(document)
}

/// apply JavaScript encodeURIComponent semantics to one Auth0 subject
fn encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    // retain only encodeURIComponent's unescaped ASCII set
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[(byte >> 4) as usize]));
            encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    encoded
}

/// Accept only a lowercase-or-uppercase canonical DNS hostname without port or URL syntax.
fn valid_domain(domain: &str) -> bool {
    // keep every later URL and host-header construction unambiguous
    if domain.is_empty()
        || domain.len() > MAX_DOMAIN_BYTES
        || domain.starts_with('.')
        || domain.ends_with('.')
        || domain.contains([':', '/', '\\', '@', '\r', '\n'])
    {
        return false;
    }
    let mut labels = domain.split('.');
    // every label must be a bounded DNS label without edge hyphens
    if !labels.clone().all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) {
        return false;
    }
    // reject a single-label host and numeric IP spelling as production issuer identities
    labels.next().is_some()
        && labels.next().is_some()
        && domain.bytes().any(|byte| byte.is_ascii_alphabetic())
}

/// Load the bounded Debian trust bundle installed in the production image.
pub(super) fn load_system_roots() -> Result<RootCertStore, ProductionAuthError> {
    load_roots(Path::new(SYSTEM_CA_BUNDLE))
}

/// Read one bounded regular PEM bundle without reflecting its path or contents.
fn load_roots(path: &Path) -> Result<RootCertStore, ProductionAuthError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| ProductionAuthError::Configuration)?;
    // production trust must come from one bounded regular image file
    if !metadata.is_file() || metadata.len() > MAX_CA_BYTES {
        return Err(ProductionAuthError::Configuration);
    }
    let mut pem = Vec::new();
    fs::File::open(path)
        .map_err(|_| ProductionAuthError::Configuration)?
        .take(MAX_CA_BYTES + 1)
        .read_to_end(&mut pem)
        .map_err(|_| ProductionAuthError::Configuration)?;
    // a growing or malformed bundle fails startup rather than reducing trust checks
    if pem.len() as u64 > MAX_CA_BYTES {
        return Err(ProductionAuthError::Configuration);
    }
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(&pem) {
        roots
            .add(certificate.map_err(|_| ProductionAuthError::Configuration)?)
            .map_err(|_| ProductionAuthError::Configuration)?;
    }
    // an empty bundle cannot authenticate any production issuer
    if roots.is_empty() {
        return Err(ProductionAuthError::Configuration);
    }
    Ok(roots)
}

/// Sample signed Unix epoch milliseconds for one authorization attempt.
pub(super) fn unix_time_milliseconds() -> Result<i64, ProductionAuthError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ProductionAuthError::Clock)?;
    i64::try_from(now.as_millis()).map_err(|_| ProductionAuthError::Clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reject URL syntax, IPs, edge hyphens, and single-label issuer names.
    #[test]
    fn validates_fixed_dns_authority() {
        assert!(valid_domain("auth.ferry.fyi"));
        assert!(valid_domain("TENANT.us.auth0.com"));
        // each spelling could otherwise change URL or socket interpretation
        for invalid in [
            "",
            "localhost",
            "127.0.0.1",
            "auth.ferry.fyi:443",
            "https://auth.ferry.fyi",
            ".auth.ferry.fyi",
            "auth.ferry.fyi.",
            "-auth.ferry.fyi",
            "auth-.ferry.fyi",
            "auth_ferry.fyi",
        ] {
            assert!(!valid_domain(invalid), "accepted {invalid}");
        }
    }

    #[test]
    /// Large scope-bearing tokens are allowed without relaxing the credential limit.
    fn bounds_management_tokens_separately_from_credentials() {
        let token = format!("eyJhbGciOiJSUzI1NiJ9.{}.c2lnbmF0dXJl", "A".repeat(5_000));
        let body = serde_json::json!({"access_token": token, "expires_in": 300}).to_string();
        let parsed = decode_management_token(body.as_bytes()).expect("bounded bearer response");
        assert_eq!(parsed.access_token, token);
        assert!(!valid_management_credential(&token));
        assert!(valid_management_token(&"B".repeat(MAX_MANAGEMENT_TOKEN_BYTES)));
        // reject every unsafe token before it enters the cache or HTTP header
        for invalid in [
            String::new(),
            "B".repeat(MAX_MANAGEMENT_TOKEN_BYTES + 1),
            "bearer\r\nother-header".to_owned(),
            "bearer\tvalue".to_owned(),
            "bearer value".to_owned(),
            "bearer\u{007f}value".to_owned(),
            "bearer-ø".to_owned(),
        ] {
            assert!(!valid_management_token(&invalid));
            let body = serde_json::json!({"access_token": invalid}).to_string();
            assert_eq!(
                decode_management_token(body.as_bytes()).err(),
                Some(ProductionAuthError::Discovery)
            );
        }
    }

    /// Select one exact rotation entry and reject malformed or duplicate identifiers.
    #[test]
    fn selects_one_bounded_key() {
        let rotating = br#"{"keys":[{"kty":"EC","kid":"old"},{"kty":"RSA","kid":"current","use":"sig","alg":"RS256","n":"AQ","e":"Aw"}]}"#;
        let key = select_key(rotating, "current").expect("current key");
        assert_eq!(key.key_id, "current");
        assert_eq!(key.modulus, [1]);
        assert_eq!(key.exponent, [3]);
        let duplicate =
            br#"{"keys":[{"kty":"RSA","kid":"current"},{"kty":"RSA","kid":"current"}]}"#;
        assert_eq!(
            select_key(duplicate, "current").err(),
            Some(ProductionAuthError::Key)
        );
    }

    /// Rate-limit repeated unknown identifiers at both cooldown boundaries.
    #[test]
    fn bounds_unknown_key_refreshes() {
        let now = Instant::now();
        let mut cache = JwksCache::empty();
        assert!(cache.refresh_allowed(now));
        cache.refresh_attempted_at = Some(now);
        assert!(!cache.refresh_allowed(now + JWKS_REFRESH_COOLDOWN - Duration::from_millis(1)));
        assert!(cache.refresh_allowed(now + JWKS_REFRESH_COOLDOWN));
    }

    /// Load the real image trust bundle and sample a positive runtime clock.
    #[test]
    fn loads_runtime_trust_and_clock() {
        assert!(!load_system_roots().expect("system roots").is_empty());
        assert!(unix_time_milliseconds().expect("runtime clock") > 0);
    }

    /// keep branded user tokens separate from canonical management egress
    #[test]
    fn separates_custom_issuer_and_management_tenant() {
        let roots = load_system_roots().expect("system roots");
        let verifier =
            Auth0Verifier::new("login.ferry.fyi", "https://ferry.fyi/api", roots.clone())
                .expect("custom issuer");
        let management = Auth0ManagementClient::new("https://ferryfyi.us.auth0.com/api/v2/", roots)
            .expect("management tenant");
        assert_eq!(verifier.client.host.as_ref(), "login.ferry.fyi");
        assert_eq!(management.client.host.as_ref(), "ferryfyi.us.auth0.com");
        assert_eq!(management.domain(), "ferryfyi.us.auth0.com");
        assert_eq!(
            management.audience.as_ref(),
            "https://ferryfyi.us.auth0.com/api/v2/"
        );
        let claims = URL_SAFE_NO_PAD.encode(br#"{"iss":"https://login.ferry.fyi/"}"#);
        assert!(verifier.accepts_untrusted_token(&format!("e30.{claims}.c2ln")));
        let alien = URL_SAFE_NO_PAD.encode(br#"{"iss":"https://alien.invalid/"}"#);
        assert!(!verifier.accepts_untrusted_token(&format!("e30.{alien}.c2ln")));
    }

    /// reject management audiences that can change path or transport identity
    #[test]
    fn rejects_noncanonical_management_audiences() {
        // each invalid spelling diverges from the installed canonical api root
        for audience in [
            "http://tenant.auth0.com/api/v2/",
            "https://tenant.auth0.com:443/api/v2/",
            "https://tenant.auth0.com/api/v2",
            "https://tenant.auth0.com/api/v2/?next=other",
            "https://127.0.0.1/api/v2/",
        ] {
            assert!(
                Auth0ManagementClient::new(audience, load_system_roots().expect("system roots"))
                    .is_err(),
                "accepted {audience}"
            );
        }
    }
}
