//! Export privacy-bounded monthly Google usage through fixed AWS WIF and Monitoring owners.

use super::{
    aws_request_signing::{GOOGLE_STS_QUERY, google_identity},
    fixture_https::{Authority, HttpsClient},
    google_usage_sql::Database,
    ota_release_index::{EcsCredentialProvider, OtaS3Credentials},
    postgres::ReadinessDatabase,
};
use ferry_application::{
    jobs::{
        forecast_pacific_calendar::ForecastPacificCalendar,
        google_routes_usage_export::{
            GOOGLE_ROUTES_USAGE_METRIC, GoogleRoutesUsageSnapshot,
            current_google_routes_usage_snapshots,
        },
    },
    persistence::google_routes_usage::list_google_routes_usage,
    ssr::snapshot_scalars::ecmascript_iso,
};
use hyper::Uri;
use rustls::RootCertStore;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex, time::Instant};

const BUDGET: Duration = Duration::from_secs(10);
const CACHE_MARGIN: Duration = Duration::from_secs(60);
const STS_PATH: &str = "/v1/token";
const FIXTURE_RELATIVE_URI: &str = "/v2/credentials/marked-google-wif";

#[derive(Clone)]
struct Config {
    region: String,
    project: String,
    provider: String,
}

pub(super) struct Runtime {
    sql: Database,
    config: Config,
    credentials: EcsCredentialProvider,
    sts: HttpsClient,
    monitoring: HttpsClient,
    token: Mutex<Option<Token>>,
}

struct Token {
    access: Arc<str>,
    expires: Instant,
}

#[derive(Deserialize)]
struct TokenWire {
    access_token: String,
    expires_in: u32,
}

impl Runtime {
    /// Leave the network effects unconfigured unless the exact production values exist.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> io::Result<Option<Arc<Self>>> {
        let Some(region) = configured("AWS_REGION") else {
            return Ok(None);
        };
        let Some(project) = configured("GOOGLE_MONITORING_PROJECT_ID") else {
            return Ok(None);
        };
        let Some(provider) = configured("GOOGLE_WORKLOAD_IDENTITY_PROVIDER") else {
            return Ok(None);
        };
        let relative = configured("AWS_CONTAINER_CREDENTIALS_RELATIVE_URI")
            .ok_or(failure("task credential configuration"))?;
        let credentials = EcsCredentialProvider::production(&relative)
            .map_err(|_| failure("task credential configuration"))?;
        let sts = HttpsClient::production_monitoring(roots.clone(), Authority::GoogleSts)
            .map_err(|_| failure("STS trust"))?;
        let monitoring = HttpsClient::production_monitoring(roots, Authority::GoogleMonitoring)
            .map_err(|_| failure("Monitoring trust"))?;
        Self::new(
            Database::production(database),
            Config {
                region,
                project,
                provider,
            },
            credentials,
            sts,
            monitoring,
        )
        .map(Some)
    }

    /// Exercise the same configuration, exactly pinned Google identities and synthetic credentials.
    pub(super) async fn fixture(
        database: &ReadinessDatabase,
        roots: RootCertStore,
        google: SocketAddr,
        ecs: SocketAddr,
    ) -> io::Result<Arc<Self>> {
        database.verify_fixture().await?;
        let config = Config {
            region: "us-west-2".into(),
            project: "ferry-disposable".into(),
            provider: "//iam.googleapis.com/projects/123456/locations/global/workloadIdentityPools/fixture-pool/providers/fixture-provider".into(),
        };
        let credentials = EcsCredentialProvider::local(ecs, FIXTURE_RELATIVE_URI)
            .map_err(|_| failure("fixture task credentials"))?;
        let sts = HttpsClient::new(google, roots.clone(), Authority::GoogleSts)
            .map_err(|_| failure("fixture STS trust"))?;
        let monitoring = HttpsClient::new(google, roots, Authority::GoogleMonitoring)
            .map_err(|_| failure("fixture Monitoring trust"))?;
        Self::new(
            Database::new(database),
            config,
            credentials,
            sts,
            monitoring,
        )
    }

    /// Validate deployment strings before admitting a credential or origin construction.
    fn new(
        sql: Database,
        config: Config,
        credentials: EcsCredentialProvider,
        sts: HttpsClient,
        monitoring: HttpsClient,
    ) -> io::Result<Arc<Self>> {
        if !valid_region(&config.region)
            || !valid_project(&config.project)
            || !valid_provider(&config.provider)
        {
            return Err(failure("Google Monitoring configuration"));
        }
        Ok(Arc::new(Self {
            sql,
            config,
            credentials,
            sts,
            monitoring,
            token: Mutex::new(None),
        }))
    }

    /// Retire the private datastore before closing its shared PostgreSQL transport.
    pub(super) async fn close(&self) {
        self.sql.close().await;
    }

    /// Read one Pacific month, then write exactly three origin-free gauges behind the active fence.
    pub(super) async fn run(&self, fence: Arc<AtomicBool>) -> io::Result<()> {
        let at = SystemTime::now();
        let millis = i64::try_from(
            at.duration_since(UNIX_EPOCH)
                .map_err(|_| failure("system clock"))?
                .as_millis(),
        )
        .map_err(|_| failure("system clock"))?;
        let iso = ecmascript_iso(millis).ok_or(failure("system clock"))?;
        let date = ForecastPacificCalendar::project_service_date(millis as f64 / 1000.0)
            .map_err(|_| failure("Pacific billing month"))?
            .ok_or(failure("Pacific billing month"))?;
        let month = date.get(..7).ok_or(failure("Pacific billing month"))?;
        still_owned(&fence)?;
        let found = list_google_routes_usage(&mut self.sql.clone(), month)
            .await
            .map_err(|_| failure("usage aggregate read"))?;
        let snapshots = current_google_routes_usage_snapshots(month, &found);
        let token = self.token(at, &fence).await?;
        let path = format!("/v3/projects/{}/timeSeries", self.config.project)
            .parse::<Uri>()
            .map_err(|_| failure("metric path"))?;
        let body = serde_json::to_vec(&metric_payload(&self.config.project, &iso, &snapshots))
            .map_err(|_| failure("metric projection"))?;
        still_owned(&fence)?;
        let response = self
            .monitoring
            .post_google_monitoring(path, Some(&token), body, Instant::now() + BUDGET)
            .await
            .map_err(|_| failure("metric write"))?;
        // the write is not repeated on timeout or when the service rejects it
        if !response.status().is_success() {
            return Err(failure("metric write"));
        }
        Ok(())
    }

    /// Cache memory-only Google tokens, requiring one minute of remaining validity.
    async fn token(&self, at: SystemTime, fence: &AtomicBool) -> io::Result<Arc<str>> {
        let mut cache = self.token.lock().await;
        let now = Instant::now();
        if let Some(token) = cache
            .as_ref()
            .filter(|token| token.expires > now + CACHE_MARGIN)
        {
            return Ok(Arc::clone(&token.access));
        }
        still_owned(fence)?;
        let credentials = tokio::time::timeout(BUDGET, self.credentials.credentials())
            .await
            .map_err(|_| failure("task credential request"))?
            .map_err(|_| failure("task credential response"))?;
        let signed = subject_token(&self.config, &credentials, at)?;
        let deadline = Instant::now() + BUDGET;
        still_owned(fence)?;
        let response = self
            .sts
            .post_google_monitoring(
                Uri::from_static(STS_PATH),
                None,
                exchange_body(&self.config.provider, &signed),
                deadline,
            )
            .await
            .map_err(|_| failure("token request"))?;
        if !response.status().is_success() {
            return Err(failure("token exchange"));
        }
        let body = response
            .body(16 * 1024, deadline)
            .await
            .map_err(|_| failure("token response"))?;
        let token: TokenWire =
            serde_json::from_slice(&body).map_err(|_| failure("token response"))?;
        if token.access_token.is_empty()
            || token.access_token.len() > 4096
            || token.access_token.contains(['\r', '\n'])
            || !(1..=86_400).contains(&token.expires_in)
        {
            return Err(failure("token response"));
        }
        let access = Arc::<str>::from(token.access_token);
        *cache = Some(Token {
            access: Arc::clone(&access),
            expires: now + Duration::from_secs(u64::from(token.expires_in)),
        });
        Ok(access)
    }
}

/// Sign the existing AWS STS identity token without contacting or forwarding to an AWS STS URL.
fn subject_token(
    config: &Config,
    credentials: &OtaS3Credentials,
    at: SystemTime,
) -> io::Result<String> {
    let host = format!("sts.{}.amazonaws.com", config.region);
    let signed = google_identity(&host, &config.provider, &config.region, credentials, at)
        .map_err(|_| failure("identity signing"))?;
    // emit the documented subject-token shape and exact insertion order
    let header = |key, value: &str| {
        format!(
            "{{\"key\":{},\"value\":{}}}",
            Value::String(key),
            Value::String(value.to_owned())
        )
    };
    let headers = [
        header("Authorization".to_owned(), &signed.authorization),
        header("host".to_owned(), &host),
        header("x-amz-date".to_owned(), &signed.date),
        header("x-amz-security-token".to_owned(), &signed.session_token),
        header("x-goog-cloud-target-resource".to_owned(), &config.provider),
    ]
    .join(",");
    Ok(format!(
        "{{\"headers\":[{headers}],\"method\":\"POST\",\"url\":{}}}",
        Value::String(format!("https://{host}?{GOOGLE_STS_QUERY}"))
    ))
}

/// Preserve URLSearchParams' extra encoding layer over the serialized AWS request.
fn exchange_body(provider: &str, subject: &str) -> Vec<u8> {
    let encoded_subject = encode(subject, false);
    [
        ("audience", provider),
        (
            "grant_type",
            "urn:ietf:params:oauth:grant-type:token-exchange",
        ),
        (
            "requested_token_type",
            "urn:ietf:params:oauth:token-type:access_token",
        ),
        ("scope", "https://www.googleapis.com/auth/monitoring.write"),
        ("subject_token", &encoded_subject),
        (
            "subject_token_type",
            "urn:ietf:params:aws:token-type:aws4_request",
        ),
    ]
    .iter()
    .map(|(key, value)| format!("{key}={}", encode(value, true)))
    .collect::<Vec<_>>()
    .join("&")
    .into_bytes()
}

/// Percent-encode UTF-8 using the installed URI-component or form profile.
fn encode(text: &str, form: bool) -> String {
    use std::fmt::Write as _;
    let mut result = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'_' | b'.' | b'*')
            || !form && matches!(byte, b'~' | b'!' | b'\'' | b'(' | b')')
        {
            result.push(char::from(byte));
        } else if form && byte == b' ' {
            result.push('+');
        } else {
            write!(result, "%{byte:02X}").expect("writing to string");
        }
    }
    result
}

/// Include only SKU and project labels plus the single estimated attempt count.
fn metric_payload(project: &str, iso: &str, snapshots: &[GoogleRoutesUsageSnapshot]) -> Value {
    json!({"timeSeries":snapshots.iter().map(|snapshot| json!({
        "metric":{"labels":{"sku":snapshot.sku.as_str()},"type":GOOGLE_ROUTES_USAGE_METRIC},
        "points":[{"interval":{"endTime":iso},"value":{"int64Value":snapshot.estimated_billable.to_string()}}],
        "resource":{"labels":{"project_id":project},"type":"global"}
    })).collect::<Vec<_>>()})
}

/// Keep only the recognized nonempty deployment environment values.
fn configured(key: &str) -> Option<String> {
    env::var(key).ok().filter(|value| !value.is_empty())
}

/// Verify the region grammar used by the source signing owner.
fn valid_region(region: &str) -> bool {
    let components: Vec<&str> = region.split('-').collect();
    let (country, zone, instance) = match components.as_slice() {
        [country, zone, instance] | [country, "gov", zone, instance] => {
            (*country, *zone, *instance)
        }
        _ => return false,
    };
    country.len() == 2
        && country.bytes().all(|byte| byte.is_ascii_lowercase())
        && !zone.is_empty()
        && zone.bytes().all(|byte| byte.is_ascii_lowercase())
        && instance.len() == 1
        && instance.bytes().all(|byte| byte.is_ascii_digit())
}

/// Admit only the installed project identifier grammar.
fn valid_project(project: &str) -> bool {
    (6..=30).contains(&project.len())
        && project.as_bytes()[0].is_ascii_lowercase()
        && project
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && valid_label(project)
}

/// Prove one fixed issuer resource path without arbitrary or encoded path segments.
fn valid_provider(value: &str) -> bool {
    let components: Vec<&str> = value.split('/').collect();
    matches!(components.as_slice(),
        ["", "", "iam.googleapis.com", "projects", number, "locations", "global", "workloadIdentityPools", pool, "providers", provider]
        if !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            && valid_label(pool) && valid_label(provider) && value.len() <= 512)
}

/// Limit projected identifiers to ASCII lowercase alphanumeric plus hyphen.
fn valid_label(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Keep every provider or SQL start behind the same physical owner admission.
fn still_owned(fence: &AtomicBool) -> io::Result<()> {
    fence
        .load(Ordering::Acquire)
        .then_some(())
        .ok_or(failure("export ownership"))
}

/// Do not retain provider response bodies, credentials or provider audience in errors.
fn failure(phase: &str) -> io::Error {
    io::Error::other(format!("Google usage export: {phase} unavailable"))
}
