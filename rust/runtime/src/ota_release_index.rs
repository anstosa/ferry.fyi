//! Bind the typed OTA manifest owner to one verified, signed S3 release-index read.

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use bytes::Bytes;
use ferry_application::api::ota_manifest::{
    OtaChannel, OtaManifestEffects, OtaManifestJson, OtaManifestRouteBody,
    handle_post_ota_manifest, parse_ota_release_index,
};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::{Request, body::Body, client::conn::http1};
use hyper_util::rt::TokioIo;
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    env,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpStream, sync::Mutex, time::Instant};
use tokio_rustls::TlsConnector;

const RELEASE_INDEX_PATH: &str = "/releases.json";
const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_CREDENTIAL_BYTES: usize = 4_096;
const MAX_CREDENTIAL_RESPONSE_BYTES: usize = 16 * 1024;
const CREDENTIAL_REFRESH_MARGIN: Duration = Duration::from_secs(5 * 60);
const ECS_CREDENTIAL_HOST: &str = "169.254.170.2";
const ECS_CREDENTIAL_PORT: u16 = 80;

/// Hold the exact private S3 object and fallback-channel configuration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct OtaReleaseIndexConfiguration {
    pub bucket: String,
    pub default_channel: Option<OtaChannel>,
    pub region: String,
}

/// Hold one temporary AWS credential set without reading ambient process credentials.
#[derive(Clone, Eq, PartialEq)]
pub(super) struct OtaS3Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: String,
}

/// Hold one parsed ECS credential response until its safe refresh instant.
#[derive(Clone)]
struct CachedCredentials {
    credentials: OtaS3Credentials,
    refresh_at: SystemTime,
}

/// Supply one explicit signing instant to the isolated S3 boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct OtaS3Clock {
    pub amz_date: String,
}

/// Collapse private provider and validation failures before they reach the manifest response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OtaReleaseIndexError {
    Configuration,
    Network,
    HeaderTimeout,
    BodyTimeout,
    BodyLimit,
    ResponseFailed,
    ResponseInvalid,
    Verification,
}

#[derive(Clone)]
struct CachedIndex {
    expires_at: Instant,
    value: OtaManifestJson,
}

/// Own one exact S3 TLS peer, signer, validated release index, and five-minute cache.
pub(super) struct OtaReleaseIndexAdapter {
    cache: Mutex<Option<CachedIndex>>,
    cache_ttl: Duration,
    default_channel: Option<OtaChannel>,
    max_response_bytes: usize,
    source: ReleaseIndexSource,
    timeout: Duration,
}

/// keep the manifest available even when no index source is installed
pub(super) struct ManifestIndex<'a>(pub Option<&'a OtaReleaseIndexAdapter>);

impl OtaManifestEffects for ManifestIndex<'_> {
    type Error = OtaReleaseIndexError;

    /// choose the installed source's fallback channel, if any
    fn configured_default_channel(&self) -> Option<OtaChannel> {
        self.0
            .and_then(OtaManifestEffects::configured_default_channel)
    }

    /// present a missing source as normal no-update without reading the network
    async fn load_release_index(&self) -> Result<OtaManifestJson, Self::Error> {
        // missing configuration must not fall back to another environment
        let source = self.0.ok_or(OtaReleaseIndexError::Configuration)?;
        source.load_release_index().await
    }

    /// apply the installed provider's immutable bundle check
    fn is_immutable_bundle_url(&self, value: &str) -> bool {
        self.0
            .is_some_and(|source| source.is_immutable_bundle_url(value))
    }
}

/// Select the installed private S3 source or the existing public HTTPS fallback.
enum ReleaseIndexSource {
    PrivateS3 {
        client: HttpsClient,
        credentials: CredentialSource,
        region: String,
    },
    PublicHttps {
        client: HttpsClient,
    },
}

/// Supply fixed synthetic credentials or rotating task-role credentials.
enum CredentialSource {
    Fixed {
        clock: OtaS3Clock,
        credentials: OtaS3Credentials,
    },
    Ecs(EcsCredentialProvider),
}

impl OtaReleaseIndexAdapter {
    /// Construct the one synthetic fixture identity used by local HTTP and transport smokes.
    pub(super) fn fixture(
        endpoint: SocketAddr,
        roots: RootCertStore,
    ) -> Result<Self, OtaReleaseIndexError> {
        Self::local_s3(
            endpoint,
            roots,
            fixture_configuration(),
            fixture_credentials(),
            fixture_clock(),
        )
    }

    /// Construct a fixture-confined S3 adapter without implying production task-role support.
    pub(super) fn local_s3(
        endpoint: SocketAddr,
        roots: RootCertStore,
        configuration: OtaReleaseIndexConfiguration,
        credentials: OtaS3Credentials,
        signing_clock: OtaS3Clock,
    ) -> Result<Self, OtaReleaseIndexError> {
        Self::local_s3_with_policy(
            endpoint,
            roots,
            configuration,
            credentials,
            signing_clock,
            DEFAULT_CACHE_TTL,
            DEFAULT_TIMEOUT,
            DEFAULT_MAX_RESPONSE_BYTES,
        )
    }

    /// Construct the same adapter with bounded fixture timings for isolated verification.
    #[allow(clippy::too_many_arguments)]
    fn local_s3_with_policy(
        endpoint: SocketAddr,
        roots: RootCertStore,
        configuration: OtaReleaseIndexConfiguration,
        credentials: OtaS3Credentials,
        signing_clock: OtaS3Clock,
        cache_ttl: Duration,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Self, OtaReleaseIndexError> {
        validate_configuration(
            &configuration,
            &credentials,
            &signing_clock,
            cache_ttl,
            timeout,
            max_response_bytes,
        )?;
        let host = format!(
            "{}.s3.{}.amazonaws.com",
            configuration.bucket, configuration.region
        );
        let client = HttpsClient::local(endpoint, roots, host, RELEASE_INDEX_PATH.to_owned())?;
        Ok(Self {
            cache: Mutex::new(None),
            cache_ttl,
            default_channel: configuration.default_channel,
            max_response_bytes,
            source: ReleaseIndexSource::PrivateS3 {
                client,
                credentials: CredentialSource::Fixed {
                    clock: signing_clock,
                    credentials,
                },
                region: configuration.region,
            },
            timeout,
        })
    }

    /// Build the production adapter from the environment already used by the Node owner.
    pub(super) fn production_from_environment(
        roots: RootCertStore,
    ) -> Result<Option<Self>, OtaReleaseIndexError> {
        let bucket = optional_environment("OTA_RELEASES_BUCKET")?;
        let default_channel = optional_environment("OTA_DEFAULT_CHANNEL")?
            .as_deref()
            .and_then(parse_channel);
        // preserve the installed private-bucket precedence
        if let Some(bucket) = bucket {
            let region = required_environment("AWS_REGION")?;
            let relative_uri = required_environment("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI")?;
            return Self::production_private_s3(
                roots,
                OtaReleaseIndexConfiguration {
                    bucket,
                    default_channel,
                    region,
                },
                &relative_uri,
            )
            .map(Some);
        }
        // retain the existing non-AWS public index source without redirect handling
        optional_environment("OTA_RELEASES_URL")?
            .map(|url| Self::production_public_https(roots, &url, default_channel))
            .transpose()
    }

    /// Bind the private index to AWS S3 and the task-scoped ECS credential origin.
    pub(super) fn production_private_s3(
        roots: RootCertStore,
        configuration: OtaReleaseIndexConfiguration,
        credential_relative_uri: &str,
    ) -> Result<Self, OtaReleaseIndexError> {
        Self::private_s3_with_policy(
            HttpsDestination::Dns443,
            roots,
            configuration,
            EcsCredentialProvider::production(credential_relative_uri)?,
            DEFAULT_CACHE_TTL,
            DEFAULT_TIMEOUT,
            DEFAULT_MAX_RESPONSE_BYTES,
        )
    }

    /// Bind the existing public index URL to one verified direct HTTPS request.
    pub(super) fn production_public_https(
        roots: RootCertStore,
        releases_url: &str,
        default_channel: Option<OtaChannel>,
    ) -> Result<Self, OtaReleaseIndexError> {
        let (host, path) = parse_public_index_url(releases_url)?;
        let client = HttpsClient::new(HttpsDestination::Dns443, roots, host, path)?;
        Ok(Self {
            cache: Mutex::new(None),
            cache_ttl: DEFAULT_CACHE_TTL,
            default_channel,
            max_response_bytes: DEFAULT_MAX_RESPONSE_BYTES,
            source: ReleaseIndexSource::PublicHttps { client },
            timeout: DEFAULT_TIMEOUT,
        })
    }

    /// read the explicitly configured dev index without private credentials
    pub(super) fn development_public_https(
        roots: RootCertStore,
        releases_url: &str,
    ) -> Result<Self, OtaReleaseIndexError> {
        Self::production_public_https(roots, releases_url, Some(OtaChannel::Development))
    }

    /// Construct the production path with loopback-only transports for disposable verification.
    #[allow(clippy::too_many_arguments)]
    fn local_production_s3_with_policy(
        s3_endpoint: SocketAddr,
        credential_endpoint: SocketAddr,
        roots: RootCertStore,
        configuration: OtaReleaseIndexConfiguration,
        credential_relative_uri: &str,
        cache_ttl: Duration,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Self, OtaReleaseIndexError> {
        // confine every injected production transport to loopback
        if !s3_endpoint.ip().is_loopback() || !credential_endpoint.ip().is_loopback() {
            return Err(OtaReleaseIndexError::Configuration);
        }
        Self::private_s3_with_policy(
            HttpsDestination::Local(s3_endpoint),
            roots,
            configuration,
            EcsCredentialProvider::local(credential_endpoint, credential_relative_uri)?,
            cache_ttl,
            timeout,
            max_response_bytes,
        )
    }

    /// Construct one private S3 source from an explicit credential provider policy.
    #[allow(clippy::too_many_arguments)]
    fn private_s3_with_policy(
        destination: HttpsDestination,
        roots: RootCertStore,
        configuration: OtaReleaseIndexConfiguration,
        credentials: EcsCredentialProvider,
        cache_ttl: Duration,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Self, OtaReleaseIndexError> {
        validate_source_configuration(&configuration, cache_ttl, timeout, max_response_bytes)?;
        let host = format!(
            "{}.s3.{}.amazonaws.com",
            configuration.bucket, configuration.region
        );
        let client = HttpsClient::new(destination, roots, host, RELEASE_INDEX_PATH.to_owned())?;
        Ok(Self {
            cache: Mutex::new(None),
            cache_ttl,
            default_channel: configuration.default_channel,
            max_response_bytes,
            source: ReleaseIndexSource::PrivateS3 {
                client,
                credentials: CredentialSource::Ecs(credentials),
                region: configuration.region,
            },
            timeout,
        })
    }

    /// Construct the public source with a loopback destination for isolated verification.
    fn local_public_https_with_policy(
        endpoint: SocketAddr,
        roots: RootCertStore,
        releases_url: &str,
        default_channel: Option<OtaChannel>,
        cache_ttl: Duration,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Self, OtaReleaseIndexError> {
        // keep public verification bounded and fixture confined
        if !endpoint.ip().is_loopback()
            || cache_ttl.is_zero()
            || cache_ttl > DEFAULT_CACHE_TTL
            || timeout.is_zero()
            || timeout > DEFAULT_TIMEOUT
            || max_response_bytes == 0
            || max_response_bytes > DEFAULT_MAX_RESPONSE_BYTES
        {
            return Err(OtaReleaseIndexError::Configuration);
        }
        let (host, path) = parse_public_index_url(releases_url)?;
        let client = HttpsClient::local(endpoint, roots, host, path)?;
        Ok(Self {
            cache: Mutex::new(None),
            cache_ttl,
            default_channel,
            max_response_bytes,
            source: ReleaseIndexSource::PublicHttps { client },
            timeout,
        })
    }

    /// Fetch, decode, and validate one index before it becomes cache eligible.
    async fn fetch_release_index(&self) -> Result<OtaManifestJson, OtaReleaseIndexError> {
        let response = match &self.source {
            ReleaseIndexSource::PrivateS3 {
                client,
                credentials,
                region,
            } => {
                let (credentials, clock) = credentials.resolve().await?;
                client
                    .get_release_index(
                        region,
                        &credentials,
                        &clock,
                        self.timeout,
                        self.max_response_bytes,
                    )
                    .await?
            }
            ReleaseIndexSource::PublicHttps { client } => {
                client
                    .get_public_index(self.timeout, self.max_response_bytes)
                    .await?
            }
        };
        let parsed: Value =
            serde_json::from_slice(&response).map_err(|_| OtaReleaseIndexError::ResponseInvalid)?;
        let document = project_manifest_json(parsed);
        // cache only complete indexes accepted by the existing typed owner
        if parse_ota_release_index(&document, self).is_none() {
            return Err(OtaReleaseIndexError::ResponseInvalid);
        }
        Ok(document)
    }
}

impl OtaManifestEffects for OtaReleaseIndexAdapter {
    type Error = OtaReleaseIndexError;

    /// Return only the already typed configured fallback channel.
    fn configured_default_channel(&self) -> Option<OtaChannel> {
        self.default_channel
    }

    /// Reuse one valid index for five minutes and never cache an upstream failure.
    async fn load_release_index(&self) -> Result<OtaManifestJson, Self::Error> {
        let started_at = Instant::now();
        let mut cache = self.cache.lock().await;
        // reuse the exact validated document only while its source-started TTL is fresh
        if let Some(cached) = cache
            .as_ref()
            .filter(|cached| cached.expires_at > started_at)
        {
            return Ok(cached.value.clone());
        }
        let value = self.fetch_release_index().await?;
        *cache = Some(CachedIndex {
            expires_at: started_at + self.cache_ttl,
            value: value.clone(),
        });
        Ok(value)
    }

    /// Accept only absolute HTTPS bundle URLs without credentials, queries, or fragments.
    fn is_immutable_bundle_url(&self, value: &str) -> bool {
        immutable_https_url(value)
    }
}

/// Own the verified fixture TLS connection and fixed S3 virtual-host authority.
#[derive(Clone)]
struct HttpsClient {
    destination: HttpsDestination,
    host: Arc<str>,
    path: Arc<str>,
    tls: TlsConnector,
}

/// Select public DNS in production or one numeric loopback fixture destination.
#[derive(Clone, Copy)]
enum HttpsDestination {
    Dns443,
    Local(SocketAddr),
}

impl HttpsClient {
    /// Bind a dynamic S3 TLS identity to one numeric loopback fixture destination.
    fn local(
        endpoint: SocketAddr,
        roots: RootCertStore,
        host: String,
        path: String,
    ) -> Result<Self, OtaReleaseIndexError> {
        // never let the verification-only constructor reach an external socket
        if !endpoint.ip().is_loopback() || endpoint.port() == 0 {
            return Err(OtaReleaseIndexError::Configuration);
        }
        Self::new(HttpsDestination::Local(endpoint), roots, host, path)
    }

    /// Build one certificate-verifying HTTP/1.1 client for a fixed HTTPS origin and path.
    fn new(
        destination: HttpsDestination,
        roots: RootCertStore,
        host: String,
        path: String,
    ) -> Result<Self, OtaReleaseIndexError> {
        // reject empty trust or ambiguous request identities before dialing
        if roots.is_empty()
            || !valid_dns_host(&host)
            || !valid_request_path(&path)
            || matches!(destination, HttpsDestination::Local(endpoint) if endpoint.port() == 0)
        {
            return Err(OtaReleaseIndexError::Configuration);
        }
        let mut client =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| OtaReleaseIndexError::Configuration)?
                .with_root_certificates(roots)
                .with_no_client_auth();
        client.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            destination,
            host: host.into(),
            path: path.into(),
            tls: TlsConnector::from(Arc::new(client)),
        })
    }

    /// Sign and execute one checksum-enabled S3 GetObject request without redirects or retries.
    async fn get_release_index(
        &self,
        region: &str,
        credentials: &OtaS3Credentials,
        signing_clock: &OtaS3Clock,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Bytes, OtaReleaseIndexError> {
        let signed = signed_headers(&self.host, &self.path, region, credentials, signing_clock)?;
        let request = Request::get(self.path.as_ref())
            .header("host", self.host.as_ref())
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .header("x-amz-checksum-mode", "ENABLED")
            .header(
                "x-amz-content-sha256",
                signed
                    .payload_hash
                    .ok_or(OtaReleaseIndexError::Configuration)?,
            )
            .header("x-amz-date", signed.date)
            .header("x-amz-security-token", signed.session_token)
            .header("authorization", signed.authorization)
            .body(Full::new(Bytes::new()))
            .map_err(|_| OtaReleaseIndexError::Configuration)?;
        let (status, headers, body) = self.execute(request, timeout, max_response_bytes).await?;
        // consume the bounded response before hiding a private non-success status
        if !status.is_success() {
            return Err(OtaReleaseIndexError::ResponseFailed);
        }
        validate_response_checksum(&headers, &body)?;
        Ok(body)
    }

    /// Execute the configured public release-index GET without redirects or retries.
    async fn get_public_index(
        &self,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<Bytes, OtaReleaseIndexError> {
        let request = Request::get(self.path.as_ref())
            .header("host", self.host.as_ref())
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| OtaReleaseIndexError::Configuration)?;
        let (status, _headers, body) = self.execute(request, timeout, max_response_bytes).await?;
        // reject redirects and errors after consuming their bounded bodies
        if !status.is_success() {
            return Err(OtaReleaseIndexError::ResponseFailed);
        }
        Ok(body)
    }

    /// Open one bounded verified TLS exchange to the already fixed origin.
    async fn execute(
        &self,
        request: Request<Full<Bytes>>,
        timeout: Duration,
        max_response_bytes: usize,
    ) -> Result<(hyper::StatusCode, hyper::HeaderMap, Bytes), OtaReleaseIndexError> {
        let deadline = Instant::now() + timeout;
        let socket = match self.destination {
            HttpsDestination::Dns443 => {
                tokio::time::timeout_at(deadline, TcpStream::connect((self.host.as_ref(), 443)))
                    .await
                    .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
                    .map_err(|_| OtaReleaseIndexError::Network)?
            }
            HttpsDestination::Local(endpoint) => {
                tokio::time::timeout_at(deadline, TcpStream::connect(endpoint))
                    .await
                    .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
                    .map_err(|_| OtaReleaseIndexError::Network)?
            }
        };
        let server_name = ServerName::try_from(self.host.to_string())
            .map_err(|_| OtaReleaseIndexError::Configuration)?;
        let tls = tokio::time::timeout_at(deadline, self.tls.connect(server_name, socket))
            .await
            .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
            .map_err(|_| OtaReleaseIndexError::Network)?;
        let (mut sender, connection) =
            tokio::time::timeout_at(deadline, http1::handshake(TokioIo::new(tls)))
                .await
                .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
                .map_err(|_| OtaReleaseIndexError::Network)?;
        let driver = tokio::spawn(async move {
            // the request owns no diagnostic response or retry path
            let _ = connection.await;
        });
        let response = tokio::time::timeout_at(deadline, sender.send_request(request))
            .await
            .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
            .map_err(|_| OtaReleaseIndexError::Network)?;
        let status = response.status();
        let headers = response.headers().clone();
        validate_content_encoding(&headers)?;
        let body = read_body(response.into_body(), max_response_bytes, deadline).await;
        driver.abort();
        let body = body?;
        Ok((status, headers, body))
    }
}

/// Own the fixed task-role credential origin and refresh temporary credentials before expiry.
pub(super) struct EcsCredentialProvider {
    cache: Mutex<Option<CachedCredentials>>,
    endpoint: SocketAddr,
    host: Arc<str>,
    path: Arc<str>,
    timeout: Duration,
}

impl EcsCredentialProvider {
    /// Bind production credentials to the ECS task metadata link-local origin only.
    pub(super) fn production(relative_uri: &str) -> Result<Self, OtaReleaseIndexError> {
        Self::new(
            SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(169, 254, 170, 2)),
                ECS_CREDENTIAL_PORT,
            ),
            ECS_CREDENTIAL_HOST,
            relative_uri,
            DEFAULT_TIMEOUT,
        )
    }

    /// Bind the same provider protocol to one loopback fixture without widening production trust.
    pub(super) fn local(
        endpoint: SocketAddr,
        relative_uri: &str,
    ) -> Result<Self, OtaReleaseIndexError> {
        // keep credential fixtures on numeric loopback only
        if !endpoint.ip().is_loopback() || endpoint.port() == 0 {
            return Err(OtaReleaseIndexError::Configuration);
        }
        Self::new(endpoint, ECS_CREDENTIAL_HOST, relative_uri, DEFAULT_TIMEOUT)
    }

    /// Validate one relative metadata path before retaining the credential destination.
    fn new(
        endpoint: SocketAddr,
        host: &str,
        relative_uri: &str,
        timeout: Duration,
    ) -> Result<Self, OtaReleaseIndexError> {
        // retain only one safe origin-form metadata route
        if !valid_credential_relative_uri(relative_uri)
            || !valid_dns_or_ipv4_host(host)
            || timeout.is_zero()
            || timeout > DEFAULT_TIMEOUT
        {
            return Err(OtaReleaseIndexError::Configuration);
        }
        Ok(Self {
            cache: Mutex::new(None),
            endpoint,
            host: host.into(),
            path: relative_uri.to_owned().into(),
            timeout,
        })
    }

    /// Return a fresh task credential set and coalesce concurrent refreshes under one lock.
    pub(super) async fn credentials(&self) -> Result<OtaS3Credentials, OtaReleaseIndexError> {
        let now = SystemTime::now();
        let mut cache = self.cache.lock().await;
        // reuse credentials only before their conservative refresh instant
        if let Some(cached) = cache.as_ref().filter(|cached| cached.refresh_at > now) {
            return Ok(cached.credentials.clone());
        }
        let refreshed = self.fetch(now).await?;
        let credentials = refreshed.credentials.clone();
        *cache = Some(refreshed);
        Ok(credentials)
    }

    /// Fetch and validate one bounded ECS credential document without redirects or retries.
    async fn fetch(
        &self,
        requested_at: SystemTime,
    ) -> Result<CachedCredentials, OtaReleaseIndexError> {
        let request = Request::get(self.path.as_ref())
            .header("host", self.host.as_ref())
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| OtaReleaseIndexError::Configuration)?;
        let deadline = Instant::now() + self.timeout;
        let socket = tokio::time::timeout_at(deadline, TcpStream::connect(self.endpoint))
            .await
            .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
            .map_err(|_| OtaReleaseIndexError::Network)?;
        let (mut sender, connection) =
            tokio::time::timeout_at(deadline, http1::handshake(TokioIo::new(socket)))
                .await
                .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
                .map_err(|_| OtaReleaseIndexError::Network)?;
        let driver = tokio::spawn(async move {
            // the provider request owns no diagnostic response or retry path
            let _ = connection.await;
        });
        let response = tokio::time::timeout_at(deadline, sender.send_request(request))
            .await
            .map_err(|_| OtaReleaseIndexError::HeaderTimeout)?
            .map_err(|_| OtaReleaseIndexError::Network)?;
        let status = response.status();
        let headers = response.headers().clone();
        validate_content_encoding(&headers)?;
        let body = read_body(
            response.into_body(),
            MAX_CREDENTIAL_RESPONSE_BYTES,
            deadline,
        )
        .await;
        driver.abort();
        let body = body?;
        // consume the bounded metadata response before collapsing its status
        if !status.is_success() {
            return Err(OtaReleaseIndexError::ResponseFailed);
        }
        let response: EcsCredentialResponse =
            serde_json::from_slice(&body).map_err(|_| OtaReleaseIndexError::ResponseInvalid)?;
        let credentials = OtaS3Credentials {
            access_key_id: response.access_key_id,
            secret_access_key: response.secret_access_key,
            session_token: response.token,
        };
        let expires_at = parse_rfc3339_utc(&response.expiration)?;
        // never sign with credentials already expired when the response was requested
        if expires_at <= requested_at
            || !valid_credential(&credentials.access_key_id)
            || !valid_credential(&credentials.secret_access_key)
            || !valid_credential(&credentials.session_token)
        {
            return Err(OtaReleaseIndexError::ResponseInvalid);
        }
        let refresh_at = expires_at
            .checked_sub(CREDENTIAL_REFRESH_MARGIN)
            .unwrap_or(UNIX_EPOCH);
        Ok(CachedCredentials {
            credentials,
            refresh_at,
        })
    }
}

impl CredentialSource {
    /// Resolve the credentials and signing instant immediately before the S3 request.
    async fn resolve(&self) -> Result<(OtaS3Credentials, OtaS3Clock), OtaReleaseIndexError> {
        match self {
            Self::Fixed { clock, credentials } => Ok((credentials.clone(), clock.clone())),
            Self::Ecs(provider) => Ok((
                provider.credentials().await?,
                signing_clock(SystemTime::now())?,
            )),
        }
    }
}

/// Decode only the ECS task-role fields required by SigV4.
#[derive(Deserialize)]
struct EcsCredentialResponse {
    #[serde(rename = "AccessKeyId")]
    access_key_id: String,
    #[serde(rename = "SecretAccessKey")]
    secret_access_key: String,
    #[serde(rename = "Token")]
    token: String,
    #[serde(rename = "Expiration")]
    expiration: String,
}

/// Consume an identity-coded response within the original request deadline and byte limit.
async fn read_body(
    body: hyper::body::Incoming,
    limit: usize,
    deadline: Instant,
) -> Result<Bytes, OtaReleaseIndexError> {
    // reject a declared oversized representation without buffering provider bytes
    if body.size_hint().lower() > limit as u64 {
        return Err(OtaReleaseIndexError::BodyLimit);
    }
    match tokio::time::timeout_at(deadline, Limited::new(body, limit).collect()).await {
        Ok(Ok(collected)) => Ok(collected.to_bytes()),
        Ok(Err(error)) if error.is::<LengthLimitError>() => Err(OtaReleaseIndexError::BodyLimit),
        Ok(Err(_)) => Err(OtaReleaseIndexError::Network),
        Err(_) => Err(OtaReleaseIndexError::BodyTimeout),
    }
}

/// Validate configuration before credentials can enter a wire request.
fn validate_configuration(
    configuration: &OtaReleaseIndexConfiguration,
    credentials: &OtaS3Credentials,
    signing_clock: &OtaS3Clock,
    cache_ttl: Duration,
    timeout: Duration,
    max_response_bytes: usize,
) -> Result<(), OtaReleaseIndexError> {
    validate_source_configuration(configuration, cache_ttl, timeout, max_response_bytes)?;
    // require one canonical DNS bucket and region for virtual-hosted S3 TLS
    if !valid_credential(&credentials.access_key_id)
        || !valid_credential(&credentials.secret_access_key)
        || !valid_credential(&credentials.session_token)
        || !valid_amz_date(&signing_clock.amz_date)
    {
        return Err(OtaReleaseIndexError::Configuration);
    }
    Ok(())
}

/// Validate the fixed private object and bounded source policy before network access.
fn validate_source_configuration(
    configuration: &OtaReleaseIndexConfiguration,
    cache_ttl: Duration,
    timeout: Duration,
    max_response_bytes: usize,
) -> Result<(), OtaReleaseIndexError> {
    // require one canonical private object and bounded policy
    if !valid_bucket(&configuration.bucket)
        || !valid_region(&configuration.region)
        || cache_ttl.is_zero()
        || cache_ttl > DEFAULT_CACHE_TTL
        || timeout.is_zero()
        || timeout > DEFAULT_TIMEOUT
        || max_response_bytes == 0
        || max_response_bytes > DEFAULT_MAX_RESPONSE_BYTES
    {
        return Err(OtaReleaseIndexError::Configuration);
    }
    Ok(())
}

/// Read one nonempty Unicode environment value while treating empty values as absent.
fn optional_environment(name: &'static str) -> Result<Option<String>, OtaReleaseIndexError> {
    match env::var(name) {
        Ok(value) if value.is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(OtaReleaseIndexError::Configuration),
    }
}

/// Require one nonempty Unicode environment value.
fn required_environment(name: &'static str) -> Result<String, OtaReleaseIndexError> {
    optional_environment(name)?.ok_or(OtaReleaseIndexError::Configuration)
}

/// Parse only the three generated OTA channel literals.
fn parse_channel(value: &str) -> Option<OtaChannel> {
    match value {
        "development" => Some(OtaChannel::Development),
        "staging" => Some(OtaChannel::Staging),
        "production" => Some(OtaChannel::Production),
        _ => None,
    }
}

/// Parse and constrain the existing public release-index URL to direct HTTPS.
fn parse_public_index_url(value: &str) -> Result<(String, String), OtaReleaseIndexError> {
    // fragments never participate in the transmitted request target
    if value.contains('#') {
        return Err(OtaReleaseIndexError::Configuration);
    }
    let uri = value
        .parse::<hyper::Uri>()
        .map_err(|_| OtaReleaseIndexError::Configuration)?;
    let authority = uri.authority().ok_or(OtaReleaseIndexError::Configuration)?;
    let path = uri.path();
    // accept only the deployed fixed path and default TLS port
    if uri.scheme_str() != Some("https")
        || authority.as_str().contains('@')
        || authority.port_u16().is_some()
        || uri.query().is_some()
        || path != RELEASE_INDEX_PATH
        || !valid_dns_host(authority.host())
    {
        return Err(OtaReleaseIndexError::Configuration);
    }
    Ok((authority.host().to_owned(), path.to_owned()))
}

/// Accept a conservative public DNS hostname without IP or local-host ambiguity.
fn valid_dns_host(value: &str) -> bool {
    // reject local and numeric authorities before validating DNS labels
    if value.len() > 253
        || value.is_empty()
        || value.eq_ignore_ascii_case("localhost")
        || !value.contains('.')
        || value.parse::<IpAddr>().is_ok()
    {
        return false;
    }
    value.split('.').all(|label| {
        let bytes = label.as_bytes();
        !bytes.is_empty()
            && bytes.len() <= 63
            && bytes
                .first()
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
            && bytes
                .last()
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
            && bytes
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
    })
}

/// Accept the fixed ECS IPv4 host or a valid DNS host for internal construction.
fn valid_dns_or_ipv4_host(value: &str) -> bool {
    value.parse::<Ipv4Addr>().is_ok() || valid_dns_host(value)
}

/// Accept one origin-form request path without query, fragment, or control bytes.
fn valid_request_path(value: &str) -> bool {
    value.starts_with('/')
        && value.len() <= 2048
        && !value.contains(['?', '#', '\r', '\n', '\\'])
        && !value.starts_with("//")
}

/// Accept only the task-agent relative credential route issued by ECS.
fn valid_credential_relative_uri(value: &str) -> bool {
    valid_request_path(value)
        && value.starts_with("/v2/credentials/")
        && value.len() > "/v2/credentials/".len()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.'))
}

/// Accept a conservative virtual-host TLS-compatible S3 bucket name.
fn valid_bucket(value: &str) -> bool {
    let bytes = value.as_bytes();
    // require valid edge characters, length, and no IP-shaped ambiguity
    if !(3..=63).contains(&bytes.len())
        || !bytes
            .first()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        || !bytes
            .last()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        || value.contains('.')
        || value.parse::<std::net::Ipv4Addr>().is_ok()
    {
        return false;
    }
    bytes
        .iter()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// Accept one lowercase AWS region label without header or authority punctuation.
fn valid_region(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 32
        && bytes.first().is_some_and(u8::is_ascii_lowercase)
        && bytes.last().is_some_and(u8::is_ascii_digit)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// Reject empty, oversized, or header-injecting synthetic credential fields.
fn valid_credential(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_CREDENTIAL_BYTES
        && !value.contains(['\r', '\n'])
        && !value.trim().is_empty()
}

/// Require the exact basic ISO-8601 spelling consumed by AWS SigV4.
fn valid_amz_date(value: &str) -> bool {
    value.len() == 16
        && value.as_bytes()[8] == b'T'
        && value.as_bytes()[15] == b'Z'
        && value
            .bytes()
            .enumerate()
            .all(|(index, byte)| matches!(index, 8 | 15) || byte.is_ascii_digit())
}

/// Format one real system instant with the exact UTC spelling required by SigV4.
pub(super) fn signing_clock(now: SystemTime) -> Result<OtaS3Clock, OtaReleaseIndexError> {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| OtaReleaseIndexError::Configuration)?
        .as_secs();
    let days = i64::try_from(seconds / 86_400).map_err(|_| OtaReleaseIndexError::Configuration)?;
    let second_of_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    // constrain the sigv4 calendar year
    if !(0..=9_999).contains(&year) {
        return Err(OtaReleaseIndexError::Configuration);
    }
    let hour = second_of_day / 3_600;
    let minute = second_of_day % 3_600 / 60;
    let second = second_of_day % 60;
    Ok(OtaS3Clock {
        amz_date: format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z"),
    })
}

/// Parse the strict whole-second UTC expiration spelling returned by ECS.
fn parse_rfc3339_utc(value: &str) -> Result<SystemTime, OtaReleaseIndexError> {
    let bytes = value.as_bytes();
    // accept only whole seconds in the UTC form emitted by ECS
    if bytes.len() != 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
        || bytes[19] != b'Z'
        || bytes.iter().enumerate().any(|(index, byte)| {
            !matches!(index, 4 | 7 | 10 | 13 | 16 | 19) && !byte.is_ascii_digit()
        })
    {
        return Err(OtaReleaseIndexError::ResponseInvalid);
    }
    let number = |start: usize, end: usize| {
        value[start..end]
            .parse::<u32>()
            .map_err(|_| OtaReleaseIndexError::ResponseInvalid)
    };
    let year = i64::from(number(0, 4)?);
    let month = number(5, 7)?;
    let day = number(8, 10)?;
    let hour = number(11, 13)?;
    let minute = number(14, 16)?;
    let second = number(17, 19)?;
    // reject field overflow before calendar conversion
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(OtaReleaseIndexError::ResponseInvalid);
    }
    let days = days_from_civil(year, month, day);
    let (roundtrip_year, roundtrip_month, roundtrip_day) = civil_from_days(days);
    // reject normalized dates such as February 31
    if (roundtrip_year, roundtrip_month, roundtrip_day) != (year, month, day) || days < 0 {
        return Err(OtaReleaseIndexError::ResponseInvalid);
    }
    let seconds = u64::try_from(days)
        .ok()
        .and_then(|days| days.checked_mul(86_400))
        .and_then(|seconds| seconds.checked_add(u64::from(hour) * 3_600))
        .and_then(|seconds| seconds.checked_add(u64::from(minute) * 60))
        .and_then(|seconds| seconds.checked_add(u64::from(second)))
        .ok_or(OtaReleaseIndexError::ResponseInvalid)?;
    UNIX_EPOCH
        .checked_add(Duration::from_secs(seconds))
        .ok_or(OtaReleaseIndexError::ResponseInvalid)
}

/// Convert Unix epoch days to one proleptic Gregorian calendar date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    // floor division keeps negative proleptic years in the correct era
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
    // map March-based months back to January-based months
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Convert one proleptic Gregorian date to Unix epoch days.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    // floor division keeps negative proleptic years in the correct era
    let era = if adjusted_year >= 0 {
        adjusted_year
    } else {
        adjusted_year - 399
    } / 400;
    let year_of_era = adjusted_year - era * 400;
    // shift January and February to the end of the prior year
    let month_prime = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Convert the audited basic clock and apply the SDK's official S3 signing policy.
fn signed_headers(
    host: &str,
    path: &str,
    region: &str,
    credentials: &OtaS3Credentials,
    clock: &OtaS3Clock,
) -> Result<super::aws_request_signing::SignedHeaders, OtaReleaseIndexError> {
    let value = &clock.amz_date;
    if !valid_amz_date(value) {
        return Err(OtaReleaseIndexError::Configuration);
    }
    let timestamp = format!(
        "{}-{}-{}T{}:{}:{}Z",
        &value[..4],
        &value[4..6],
        &value[6..8],
        &value[9..11],
        &value[11..13],
        &value[13..15],
    );
    let at = parse_rfc3339_utc(&timestamp)?;
    super::aws_request_signing::release_index(host, path, region, credentials, at)
        .map_err(|_| OtaReleaseIndexError::Configuration)
}

#[cfg(test)]
/// Encode digest bytes with lowercase hexadecimal spelling.
fn hex(value: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(value.len() * 2);
    // emit two canonical digits for every digest byte
    for byte in value {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

/// Validate the response checksum selected by the installed Node S3 boundary.
fn validate_response_checksum(
    headers: &hyper::HeaderMap,
    body: &[u8],
) -> Result<(), OtaReleaseIndexError> {
    let checksum_type = optional_header(headers, "x-amz-checksum-type")?;
    // match the installed SDK by refusing its modeled but unsupported SHA-512 algorithm
    if optional_header(headers, "x-amz-checksum-sha512")?.is_some() {
        return Err(OtaReleaseIndexError::Verification);
    }
    let candidates = [
        ("x-amz-checksum-crc32", ChecksumAlgorithm::Crc32),
        ("x-amz-checksum-crc32c", ChecksumAlgorithm::Crc32c),
        ("x-amz-checksum-crc64nvme", ChecksumAlgorithm::Crc64Nvme),
        ("x-amz-checksum-sha1", ChecksumAlgorithm::Sha1),
        ("x-amz-checksum-sha256", ChecksumAlgorithm::Sha256),
    ];
    let mut selected = None;
    // accept only one unambiguous flexible-checksum header
    for (name, algorithm) in candidates {
        // reject a second checksum rather than guessing SDK selection priority
        if let Some(value) = optional_header(headers, name)? {
            if selected.replace((algorithm, value)).is_some() {
                return Err(OtaReleaseIndexError::Verification);
            }
        }
    }
    let Some((algorithm, expected)) = selected else {
        return match checksum_type {
            None => Ok(()),
            Some(_) => Err(OtaReleaseIndexError::Verification),
        };
    };
    match checksum_type {
        None | Some("FULL_OBJECT") => {
            let expected = decode_checksum(expected, algorithm.output_bytes())?;
            let actual = algorithm.digest(body);
            // compare complete digests only after consuming the full object
            if actual != expected {
                return Err(OtaReleaseIndexError::Verification);
            }
        }
        Some("COMPOSITE") => validate_composite_checksum(expected, algorithm.output_bytes())?,
        Some(_) => return Err(OtaReleaseIndexError::Verification),
    }
    Ok(())
}

/// Read one non-repeated ASCII response header.
fn optional_header<'headers>(
    headers: &'headers hyper::HeaderMap,
    name: &'static str,
) -> Result<Option<&'headers str>, OtaReleaseIndexError> {
    let mut values = headers.get_all(name).iter();
    let value = values.next();
    // repeated checksum metadata is ambiguous and therefore unusable
    if values.next().is_some() {
        return Err(OtaReleaseIndexError::Verification);
    }
    value
        .map(|value| {
            value
                .to_str()
                .map_err(|_| OtaReleaseIndexError::Verification)
        })
        .transpose()
}

/// Accept no content coding or one explicit identity coding from the S3 response.
fn validate_content_encoding(headers: &hyper::HeaderMap) -> Result<(), OtaReleaseIndexError> {
    let mut values = headers.get_all("content-encoding").iter();
    let first = values.next();
    // encoded or repeated bodies cannot be checksummed as the represented object
    if first.is_some_and(|value| value != "identity") || values.next().is_some() {
        return Err(OtaReleaseIndexError::Verification);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum ChecksumAlgorithm {
    Crc32,
    Crc32c,
    Crc64Nvme,
    Sha1,
    Sha256,
}

impl ChecksumAlgorithm {
    /// Return the fixed digest width for one response algorithm.
    const fn output_bytes(self) -> usize {
        match self {
            Self::Crc32 | Self::Crc32c => 4,
            Self::Crc64Nvme => 8,
            Self::Sha1 => 20,
            Self::Sha256 => 32,
        }
    }

    /// Digest the full object with the algorithm named by its S3 response header.
    fn digest(self, body: &[u8]) -> Vec<u8> {
        match self {
            Self::Crc32 => crc32(body, 0xedb8_8320).to_be_bytes().to_vec(),
            Self::Crc32c => crc32(body, 0x82f6_3b78).to_be_bytes().to_vec(),
            Self::Crc64Nvme => crc64_nvme(body).to_be_bytes().to_vec(),
            Self::Sha1 => sha1(body).to_vec(),
            Self::Sha256 => Sha256::digest(body).to_vec(),
        }
    }
}

/// Decode one canonical base64 checksum with the required digest width.
fn decode_checksum(value: &str, size: usize) -> Result<Vec<u8>, OtaReleaseIndexError> {
    let decoded = BASE64
        .decode(value)
        .map_err(|_| OtaReleaseIndexError::Verification)?;
    // require canonical text and exact algorithm width
    if decoded.len() != size || BASE64.encode(&decoded) != value {
        return Err(OtaReleaseIndexError::Verification);
    }
    Ok(decoded)
}

/// Validate composite checksum metadata without comparing it to a full-object digest.
fn validate_composite_checksum(value: &str, size: usize) -> Result<(), OtaReleaseIndexError> {
    let (digest, parts) = value
        .rsplit_once('-')
        .ok_or(OtaReleaseIndexError::Verification)?;
    let _parts = parts
        .parse::<u64>()
        .ok()
        .filter(|parts| *parts > 0)
        .ok_or(OtaReleaseIndexError::Verification)?;
    decode_checksum(digest, size).map(|_| ())
}

/// Compute a reflected 32-bit CRC with all-ones initialization and final xor.
fn crc32(body: &[u8], polynomial: u32) -> u32 {
    let mut crc = u32::MAX;
    // fold every byte through the reflected polynomial
    for byte in body {
        crc ^= u32::from(*byte);
        // process the eight reflected bits in this byte
        for _ in 0..8 {
            crc = (crc >> 1) ^ (polynomial & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// Compute AWS CRC64/NVME using its reflected polynomial and xor convention.
fn crc64_nvme(body: &[u8]) -> u64 {
    const POLYNOMIAL: u64 = 0x9a6c_9329_ac4b_c9b5;
    let mut crc = u64::MAX;
    // fold every byte through the reflected NVME polynomial
    for byte in body {
        crc ^= u64::from(*byte);
        // process the eight reflected bits in this byte
        for _ in 0..8 {
            crc = (crc >> 1) ^ (POLYNOMIAL & 0u64.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// Compute SHA-1 solely for compatibility with validated S3 response checksums.
fn sha1(body: &[u8]) -> [u8; 20] {
    let bit_len = (body.len() as u64).wrapping_mul(8);
    let mut padded = body.to_vec();
    padded.push(0x80);
    // pad until the final eight-byte length occupies the end of a block
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    let mut state = [
        0x6745_2301u32,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    // process complete padded blocks without retaining provider bytes afterward
    for chunk in padded.chunks_exact(64) {
        let mut words = [0u32; 80];
        // decode the first sixteen big-endian message words
        for (index, word) in words.iter_mut().take(16).enumerate() {
            let start = index * 4;
            *word = u32::from_be_bytes(chunk[start..start + 4].try_into().expect("SHA-1 word"));
        }
        // expand the remaining schedule through the SHA-1 recurrence
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        // apply all eighty compression rounds
        for (index, word) in words.iter().enumerate() {
            let (function, constant) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(function)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut output = [0u8; 20];
    // serialize the five state words in network order
    for (index, word) in state.iter().enumerate() {
        output[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    output
}

/// Project serde JSON into the ordered raw value accepted by the typed OTA owner.
pub(super) fn project_manifest_json(value: Value) -> OtaManifestJson {
    match value {
        Value::Null => OtaManifestJson::Null,
        Value::Bool(value) => OtaManifestJson::Boolean(value),
        Value::Number(value) => OtaManifestJson::Number(
            value
                .as_f64()
                .expect("serde_json accepted only a representable JSON number"),
        ),
        Value::String(value) => OtaManifestJson::String(value),
        Value::Array(values) => {
            OtaManifestJson::Array(values.into_iter().map(project_manifest_json).collect())
        }
        Value::Object(values) => OtaManifestJson::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, project_manifest_json(value)))
                .collect(),
        ),
    }
}

/// Apply the immutable public bundle URL constraints without accepting relative references.
fn immutable_https_url(value: &str) -> bool {
    let Ok(uri) = value.parse::<hyper::Uri>() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    uri.scheme_str() == Some("https")
        && !authority.as_str().contains('@')
        && !authority.host().is_empty()
        && uri.query().is_none()
        && !value.contains('#')
}

/// Exercise the signed physical adapter and typed manifest owner against one disposable fixture.
pub(super) async fn verify_disposable_ota_release_index(
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> Result<(), OtaReleaseIndexError> {
    let production_roots = roots.clone();
    let public_roots = roots.clone();
    let adapter = OtaReleaseIndexAdapter::local_s3_with_policy(
        endpoint,
        roots,
        fixture_configuration(),
        fixture_credentials(),
        fixture_clock(),
        Duration::from_millis(40),
        Duration::from_millis(500),
        8 * 1024,
    )?;
    let request = fixture_request("1.0.0");
    let first = handle_post_ota_manifest(&request, &adapter).await;
    require_available(first.body, "2.0.0")?;
    let cached = handle_post_ota_manifest(&fixture_request("2.0.0"), &adapter).await;
    require_no_update(cached.body)?;
    tokio::time::sleep(Duration::from_millis(60)).await;
    let invalid = handle_post_ota_manifest(&request, &adapter).await;
    require_no_update(invalid.body)?;
    let mismatched = handle_post_ota_manifest(&request, &adapter).await;
    require_no_update(mismatched.body)?;
    let recovered = handle_post_ota_manifest(&request, &adapter).await;
    require_available(recovered.body, "2.1.0")?;
    let recovered_cached = handle_post_ota_manifest(&request, &adapter).await;
    require_available(recovered_cached.body, "2.1.0")?;
    let credential_endpoint = required_environment("FERRY_LOCAL_OTA_CREDENTIAL_FIXTURE_ENDPOINT")?
        .parse::<SocketAddr>()
        .map_err(|_| OtaReleaseIndexError::Configuration)?;
    let production = OtaReleaseIndexAdapter::local_production_s3_with_policy(
        endpoint,
        credential_endpoint,
        production_roots,
        fixture_configuration(),
        "/v2/credentials/disposable-ota",
        Duration::from_millis(20),
        Duration::from_millis(500),
        8 * 1024,
    )?;
    let rotating_first = handle_post_ota_manifest(&request, &production).await;
    require_available(rotating_first.body, "2.2.0")?;
    tokio::time::sleep(Duration::from_millis(30)).await;
    let rotating_second = handle_post_ota_manifest(&request, &production).await;
    require_available(rotating_second.body, "2.3.0")?;
    let public = OtaReleaseIndexAdapter::local_public_https_with_policy(
        endpoint,
        public_roots,
        "https://fixture-ota-releases.s3.us-west-2.amazonaws.com/releases.json",
        Some(OtaChannel::Production),
        Duration::from_millis(20),
        Duration::from_millis(500),
        8 * 1024,
    )?;
    let public_release = handle_post_ota_manifest(&request, &public).await;
    require_available(public_release.body, "2.4.0")?;
    // reject every URL feature excluded by the Node immutable bundle guard
    if !adapter.is_immutable_bundle_url("https://updates.example.invalid/bundles/ferry.zip")
        || adapter.is_immutable_bundle_url("http://updates.example.invalid/ferry.zip")
        || adapter.is_immutable_bundle_url("https://user@updates.example.invalid/ferry.zip")
        || adapter.is_immutable_bundle_url("https://updates.example.invalid/ferry.zip?mutable=1")
        || adapter.is_immutable_bundle_url("https://updates.example.invalid/ferry.zip#mutable")
    {
        return Err(OtaReleaseIndexError::Verification);
    }
    // keep production constructors reachable from the listener integration lane
    let _ = (
        OtaReleaseIndexAdapter::local_s3,
        OtaReleaseIndexAdapter::production_from_environment,
        OtaReleaseIndexAdapter::production_private_s3,
        OtaReleaseIndexAdapter::production_public_https,
    );
    Ok(())
}

/// Return the fixed nonproduction bucket, region, and source fallback channel.
fn fixture_configuration() -> OtaReleaseIndexConfiguration {
    OtaReleaseIndexConfiguration {
        bucket: "fixture-ota-releases".to_owned(),
        default_channel: Some(OtaChannel::Production),
        region: "us-west-2".to_owned(),
    }
}

/// Return synthetic credentials that are invalid outside the disposable fixture.
fn fixture_credentials() -> OtaS3Credentials {
    OtaS3Credentials {
        access_key_id: "ASIADISPOSABLEOTA".to_owned(),
        secret_access_key: "disposable-ota-secret".to_owned(),
        session_token: "disposable-ota-session".to_owned(),
    }
}

/// Return the fixed fixture signing time used by the independent request oracle.
fn fixture_clock() -> OtaS3Clock {
    OtaS3Clock {
        amz_date: "20261129T120000Z".to_owned(),
    }
}

/// Build one complete updater request for the isolated owner composition.
fn fixture_request(version: &str) -> OtaManifestJson {
    let string = |value: &str| OtaManifestJson::String(value.to_owned());
    OtaManifestJson::Object(vec![
        ("app_id".to_owned(), string("fyi.ferry")),
        ("device_id".to_owned(), string("fixture-device")),
        ("is_emulator".to_owned(), OtaManifestJson::Boolean(false)),
        ("is_prod".to_owned(), OtaManifestJson::Boolean(true)),
        ("platform".to_owned(), string("android")),
        ("plugin_version".to_owned(), string("8.50.2")),
        ("version_build".to_owned(), string("200")),
        ("version_code".to_owned(), string("200")),
        ("version_name".to_owned(), string(version)),
        ("version_os".to_owned(), string("15")),
    ])
}

/// Require one exact available release without exposing the fixture URL or checksum.
fn require_available(
    body: OtaManifestRouteBody,
    expected_version: &str,
) -> Result<(), OtaReleaseIndexError> {
    match body {
        OtaManifestRouteBody::Available(release)
            if release.channel == OtaChannel::Production
                && release.version.as_str() == expected_version =>
        {
            Ok(())
        }
        _ => Err(OtaReleaseIndexError::Verification),
    }
}

/// Require the generic no-update branch used for every private adapter failure.
fn require_no_update(body: OtaManifestRouteBody) -> Result<(), OtaReleaseIndexError> {
    match body {
        OtaManifestRouteBody::NoUpdate(_) => Ok(()),
        OtaManifestRouteBody::Available(_) => Err(OtaReleaseIndexError::Verification),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// match the client-visible no-update response when no source is configured
    #[test]
    fn absent_index_returns_no_update_even_with_explicit_channel() {
        // require a real selected channel so the missing index branch runs
        let OtaManifestJson::Object(mut fields) = fixture_request("1.0.0") else {
            unreachable!()
        };
        fields.push((
            "defaultChannel".to_owned(),
            OtaManifestJson::String("development".to_owned()),
        ));
        let request = OtaManifestJson::Object(fields);
        let response = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(handle_post_ota_manifest(&request, &ManifestIndex(None)));
        assert_eq!(response.metadata.status, 200);
        require_no_update(response.body).unwrap();
    }

    /// make the dev index use verified HTTPS and default only to development
    #[test]
    fn development_index_uses_its_own_channel() {
        use rustls::pki_types::{CertificateDer, pem::PemObject};

        // use the checked-in test certificate without loading host trust
        let pem = include_bytes!("../../../tests/e2e/certs/ferry-fyi.crt");
        let certificate = CertificateDer::from_pem_slice(pem).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(certificate).unwrap();
        let index = OtaReleaseIndexAdapter::development_public_https(
            roots.clone(),
            "https://ota.example.invalid/releases.json",
        )
        .unwrap();
        assert_eq!(
            ManifestIndex(Some(&index)).configured_default_channel(),
            Some(OtaChannel::Development)
        );
        assert!(
            OtaReleaseIndexAdapter::development_public_https(
                roots,
                "http://ota.example.invalid/releases.json",
            )
            .is_err()
        );
    }

    /// Verify the standalone checksum implementations against published standard vectors.
    #[test]
    fn checksum_vectors_are_exact() {
        assert_eq!(crc32(b"123456789", 0xedb8_8320), 0xcbf4_3926);
        assert_eq!(crc32(b"123456789", 0x82f6_3b78), 0xe306_9283);
        assert_eq!(crc64_nvme(b"123456789"), 0xae8b_1486_0a79_9888);
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }

    /// Lock the exact SigV4 request identity independently of the network fixture.
    #[test]
    fn signature_is_stable() {
        let credentials = OtaS3Credentials {
            access_key_id: "ASIADISPOSABLEOTA".to_owned(),
            secret_access_key: "disposable-ota-secret".to_owned(),
            session_token: "disposable-ota-session".to_owned(),
        };
        let authorization = signed_headers(
            "fixture-ota-releases.s3.us-west-2.amazonaws.com",
            RELEASE_INDEX_PATH,
            "us-west-2",
            &credentials,
            &OtaS3Clock {
                amz_date: "20261129T120000Z".to_owned(),
            },
        )
        .expect("fixture signature")
        .authorization;
        assert_eq!(
            authorization,
            "AWS4-HMAC-SHA256 Credential=ASIADISPOSABLEOTA/20261129/us-west-2/s3/aws4_request, SignedHeaders=host;x-amz-checksum-mode;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature=cb947f32b5c674bf0b1586d5526cff975f26a3ecf2e14bb0072cadf79479e0c1"
        );
    }

    /// Lock UTC formatting and ECS expiration parsing across epoch and leap-day boundaries.
    #[test]
    fn production_time_formats_are_exact() {
        assert_eq!(
            signing_clock(UNIX_EPOCH).expect("epoch clock").amz_date,
            "19700101T000000Z"
        );
        let leap = parse_rfc3339_utc("2024-02-29T23:59:58Z").expect("leap expiration");
        assert_eq!(
            signing_clock(leap).expect("leap clock").amz_date,
            "20240229T235958Z"
        );
        assert_eq!(
            parse_rfc3339_utc("2023-02-29T00:00:00Z"),
            Err(OtaReleaseIndexError::ResponseInvalid)
        );
        assert_eq!(
            parse_rfc3339_utc("2024-02-29T00:00:00+00:00"),
            Err(OtaReleaseIndexError::ResponseInvalid)
        );
    }

    /// Refuse alternate credential origins and mutable public release-index URLs.
    #[test]
    fn production_origins_are_fixed() {
        assert!(valid_credential_relative_uri(
            "/v2/credentials/01234567-89ab-cdef"
        ));
        // reject every alternate credential target form
        for invalid in [
            "http://169.254.170.2/v2/credentials/id",
            "//attacker.invalid/v2/credentials/id",
            "/v2/credentials/id?redirect=1",
            "/latest/meta-data/iam/security-credentials/role",
        ] {
            assert!(!valid_credential_relative_uri(invalid));
        }
        assert_eq!(
            parse_public_index_url("https://updates.example.invalid/releases.json"),
            Ok((
                "updates.example.invalid".to_owned(),
                "/releases.json".to_owned()
            ))
        );
        // reject every mutable or ambiguous public source
        for invalid in [
            "http://updates.example.invalid/releases.json",
            "https://127.0.0.1/releases.json",
            "https://updates.example.invalid:443/releases.json",
            "https://updates.example.invalid/other.json",
            "https://updates.example.invalid/releases.json?mutable=1",
            "https://user@updates.example.invalid/releases.json",
        ] {
            assert_eq!(
                parse_public_index_url(invalid),
                Err(OtaReleaseIndexError::Configuration)
            );
        }
        assert!(!valid_bucket("dotted.bucket-name"));
    }
}
