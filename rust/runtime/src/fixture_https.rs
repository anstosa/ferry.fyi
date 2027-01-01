//! Keep verified TLS and bounded response custody shared by the fixed provider adapters.

use bytes::Bytes;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::{Request, StatusCode, Uri, body::Body, client::conn::http1};
use hyper_util::rt::TokioIo;
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use std::{future::{Future, ready}, net::SocketAddr, sync::Arc};
use tokio::{
    net::TcpStream,
    task::JoinHandle,
    time::{Instant, timeout_at},
};
use tokio_rustls::TlsConnector;

pub(super) const FIREBASE_BODY_LIMIT: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(super) enum Authority {
    Auth0Fixture,
    GooglePlaces,
    GoogleRoutes,
    GoogleSts,
    GoogleMonitoring,
    GoogleOauth,
    FirebaseFcm,
    OpenAi,
    Wsf,
    WsfCameraFeed,
    Wave2Go,
    RevenueCat,
    OpenMeteoForecast,
    NwsAlerts,
    NoaaCoops,
    NagerHolidays,
    MlbStats,
    EspnSite,
    Ospi,
    WsdotCameraImages,
    SeattleCameraImages,
}

impl Authority {
    /// Map typed provider selection to a fixed authority rather than a request header.
    const fn host(self) -> &'static str {
        match self {
            Self::Auth0Fixture => "fixture-auth0.invalid",
            Self::GooglePlaces => "places.googleapis.com",
            Self::GoogleRoutes => "routes.googleapis.com",
            Self::GoogleSts => "sts.googleapis.com",
            Self::GoogleMonitoring => "monitoring.googleapis.com",
            Self::GoogleOauth => "oauth2.googleapis.com",
            Self::FirebaseFcm => "fcm.googleapis.com",
            Self::OpenAi => "api.openai.com",
            Self::Wsf => "www.wsdot.wa.gov",
            Self::WsfCameraFeed => "wsdot.com",
            Self::Wave2Go => "wave2go.wsdot.com",
            Self::RevenueCat => "api.revenuecat.com",
            Self::OpenMeteoForecast => "api.open-meteo.com",
            Self::NwsAlerts => "api.weather.gov",
            Self::NoaaCoops => "api.tidesandcurrents.noaa.gov",
            Self::NagerHolidays => "date.nager.at",
            Self::MlbStats => "statsapi.mlb.com",
            Self::EspnSite => "site.api.espn.com",
            Self::Ospi => "ospi.k12.wa.us",
            Self::WsdotCameraImages => "images.wsdot.wa.gov",
            Self::SeattleCameraImages => "www.seattle.gov",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FixtureHttpsError {
    Configuration,
    Network,
    HeaderTimeout,
    BodyTimeout,
    EncodedBody,
    BodyLimit,
    Body,
}

#[derive(Clone)]
pub(super) struct HttpsClient {
    fixture_tcp: Option<SocketAddr>,
    host: &'static str,
    tls: TlsConnector,
}

impl HttpsClient {
    /// Bind only verified public-holiday HTTPS for the installed forecasting owner.
    pub(super) fn production_holidays(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        Self::configure(None, roots, Authority::NagerHolidays)
    }

    /// Restrict WIF and metric writes to the two configured Google Cloud TLS identities.
    pub(super) fn production_monitoring(
        roots: RootCertStore,
        provider: Authority,
    ) -> Result<Self, FixtureHttpsError> {
        if roots.is_empty()
            || !matches!(provider, Authority::GoogleSts | Authority::GoogleMonitoring)
        {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, provider)
    }

    /// Restrict Firebase OAuth and message sends to their two fixed Google TLS identities.
    pub(super) fn production_firebase(
        roots: RootCertStore,
        provider: Authority,
    ) -> Result<Self, FixtureHttpsError> {
        if roots.is_empty() || !matches!(provider, Authority::GoogleOauth | Authority::FirebaseFcm)
        {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, provider)
    }

    /// Exchange one signed service-account assertion at the fixed Google OAuth endpoint.
    pub(super) async fn post_google_oauth(
        &self,
        body: Vec<u8>,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        if self.host != Authority::GoogleOauth.host() || body.is_empty() || body.len() > 16 * 1024 {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::post("/token")
            .header("host", self.host)
            .header("content-type", "application/x-www-form-urlencoded")
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Submit one bounded FCM v1 message to the configured project and no other resource.
    pub(super) async fn post_firebase_message(
        &self,
        project: &str,
        access_token: &str,
        deadline: Instant,
        admitted_body: impl Future<Output = Option<Vec<u8>>>
    ) -> Result<Option<HttpsResponse>, FixtureHttpsError> {
        if self.host != Authority::FirebaseFcm.host()
            || !valid_google_project(project)
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let target = format!("/v1/projects/{project}/messages:send");
        let request = Request::post(target)
            .header("host", self.host)
            .header("authorization", format!("Bearer {access_token}"))
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(())
            .map_err(|_| FixtureHttpsError::Configuration)?;
        // construct the physical body only after the owner admits this request
        let admitted_request = async {
            let Some(body) = admitted_body.await else { return Ok(None) };
            // preserve the fixed provider body limit
            if body.is_empty() || body.len() > FIREBASE_BODY_LIMIT {
                return Err(FixtureHttpsError::Configuration);
            }
            Ok(Some(request.map(|()| Full::new(Bytes::from(body)))))
        };
        timeout_at(deadline, self.start_with_admission(admitted_request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Send only a fixed Google token exchange or one bounded metric write.
    pub(super) async fn post_google_monitoring(
        &self,
        target: Uri,
        token: Option<&str>,
        body: Vec<u8>,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        let established = match (self.host, token) {
            ("sts.googleapis.com", None) => target.path() == "/v1/token",
            ("monitoring.googleapis.com", Some(token)) => {
                target
                    .path()
                    .strip_prefix("/v3/projects/")
                    .and_then(|path| path.strip_suffix("/timeSeries"))
                    .is_some_and(|project| {
                        !project.is_empty()
                            && project.bytes().all(|byte| {
                                byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                            })
                    })
                    && !token.is_empty()
                    && token.len() <= 4096
                    && !token.contains(['\r', '\n'])
            }
            _ => false,
        };
        if !established
            || target.authority().is_some()
            || target.scheme().is_some()
            || target.query().is_some()
            || body.is_empty()
            || body.len() > 64 * 1024
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let mut request = Request::post(target)
            .header("host", self.host)
            .header("accept-encoding", "identity")
            .header("connection", "close");
        // the signed AWS subject token may only cross the STS form boundary
        request = if let Some(token) = token {
            request
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
        } else {
            request.header("content-type", "application/x-www-form-urlencoded")
        };
        let request = request
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Accept only a supplied fixture CA and fixed provider TLS identity over loopback.
    pub(super) fn new(
        tcp: SocketAddr,
        roots: RootCertStore,
        provider: Authority,
    ) -> Result<Self, FixtureHttpsError> {
        // this client cannot select a real external TCP destination
        if !tcp.ip().is_loopback() || tcp.port() == 0 || roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(Some(tcp), roots, provider)
    }

    /// Enable DNS solely for the two existing read-only camera frame authorities.
    pub(super) fn production_camera(
        roots: RootCertStore,
        provider: Authority,
    ) -> Result<Self, FixtureHttpsError> {
        // production camera commands carry only an origin-form target and cannot change the peer
        if roots.is_empty()
            || !matches!(
                provider,
                Authority::WsdotCameraImages | Authority::SeattleCameraImages
            )
        {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, provider)
    }

    /// Connect only to the fixed production tide and weather provider authorities.
    pub(super) fn production_provider(
        roots: RootCertStore,
        provider: Authority,
    ) -> Result<Self, FixtureHttpsError> {
        // keep other provider capabilities out of the live forecast transport
        if roots.is_empty()
            || !matches!(
                provider,
                Authority::OpenMeteoForecast | Authority::NoaaCoops
            )
        {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, provider)
    }

    /// build the alerts client with system trust
    pub(super) fn production_nws(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        // require a configured trust store
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::NwsAlerts)
    }

    /// Connect only to the three installed public demand-calendar origins.
    pub(super) fn production_demand(
        roots: RootCertStore,
        provider: Authority,
    ) -> Result<Self, FixtureHttpsError> {
        // no generic provider selector may widen the closed sports and school host list
        if roots.is_empty()
            || !matches!(
                provider,
                Authority::MlbStats | Authority::EspnSite | Authority::Ospi
            )
        {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, provider)
    }

    /// Connect to the existing paid Places origin without a caller-controlled authority.
    pub(super) fn production_places(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        // never substitute a fixture or accept an empty trust store
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::GooglePlaces)
    }

    /// Fix the paid routing hostname before accepting an API-keyed request.
    pub(super) fn production_routes(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::GoogleRoutes)
    }

    /// Send only one bounded computeRoutes request without retry or redirection.
    pub(super) async fn post_google_routes(
        &self,
        api_key: &str,
        field_mask: &'static str,
        body: Bytes,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // never lend the Routes key to another transport or unbounded body
        if self.host != Authority::GoogleRoutes.host()
            || api_key.is_empty()
            || api_key.len() > 512
            || api_key.contains(['\r', '\n'])
            || body.len() > 16 * 1024
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::post("/directions/v2:computeRoutes")
            .header("host", self.host)
            .header("x-goog-api-key", api_key)
            .header("x-goog-fieldmask", field_mask)
            .header("content-type", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(body))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// connect only to the fixed official WSF data API authority
    pub(super) fn production_wsf(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        // refuse connections without configured certificate trust
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::Wsf)
    }

    /// Bind the public camera metadata feed to its canonical WSDOT TLS identity.
    pub(super) fn production_wsf_camera_feed(
        roots: RootCertStore,
    ) -> Result<Self, FixtureHttpsError> {
        // require verified trust before admitting the fixed public feed
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::WsfCameraFeed)
    }

    /// Bind Wave2Go reads to its fixed public TLS authority without credentials or redirects.
    pub(super) fn production_wave2go(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        // production ticket reads cannot substitute another peer or an empty trust store
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::Wave2Go)
    }

    /// bind a production RevenueCat adapter to its only provider authority
    pub(super) fn production_revenuecat(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        // refuse connections without configured certificate trust
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::RevenueCat)
    }

    /// Use only the fixed Responses API hostname for the dedicated camera credential.
    pub(super) fn production_openai(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        // a production connection must never replace certificate verification
        if roots.is_empty() {
            return Err(FixtureHttpsError::Configuration);
        }
        Self::configure(None, roots, Authority::OpenAi)
    }

    /// deliver one closed RevenueCat v2 GET without following redirects
    pub(super) async fn get_revenuecat_json(
        &self,
        target: Uri,
        api_key: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // never lend credentials to a caller-selected authority or unrelated path
        if self.host != Authority::RevenueCat.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with("/v2/projects/")
            || api_key.is_empty()
            || api_key.len() > 4096
            || api_key.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host)
            .header("authorization", format!("Bearer {api_key}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Construct the same TLS verifier for either explicitly selected transport profile.
    fn configure(
        fixture_tcp: Option<SocketAddr>,
        roots: RootCertStore,
        provider: Authority,
    ) -> Result<Self, FixtureHttpsError> {
        let mut config =
            ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| FixtureHttpsError::Configuration)?
                .with_root_certificates(roots)
                .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            fixture_tcp,
            host: provider.host(),
            tls: TlsConnector::from(Arc::new(config)),
        })
    }

    /// Deliver headers before reading the body under the caller's original deadline.
    pub(super) async fn get(
        &self,
        target: Uri,
        accept: &'static str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // typed provider owners pass only origin-form without an alternate authority
        if target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with('/')
            || target.path().starts_with("//")
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host)
            .header("accept", accept)
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// fetch one fixed regional collection
    pub(super) async fn get_nws_alerts(
        &self,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // keep the alerts authority fixed
        if self.host != Authority::NwsAlerts.host() {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::get("/alerts/active?area=WA,PZ&status=actual")
            .header("host", self.host)
            .header("accept", "application/geo+json")
            .header("accept-encoding", "identity")
            .header("user-agent", "Ferry FYI (https://ferry.fyi)")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Send one closed Wave2Go request without granting redirect authority.
    pub(super) async fn get_wave2go(
        &self,
        target: Uri,
        accept: &str,
        accept_language: &str,
        user_agent: &str,
        cookie: Option<&str>,
        referer: Option<&str>,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        let landing = target.path() == "/webstore/landingPage"
            && target.query() == Some("cg=21&c=76")
            && cookie.is_none()
            && referer.is_none();
        let ticket = target.path() == "/webstore/account/ticketLookup.aspx"
            && target
                .query()
                .is_some_and(|query| query.starts_with("VisualID=") && query.len() > 9)
            && cookie.is_some_and(|value| !value.is_empty())
            && referer == Some("https://wave2go.wsdot.com/webstore/landingPage?cg=21&c=76");
        // keep all provider-controlled header values bounded and free from header injection
        if self.host != Authority::Wave2Go.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || (!landing && !ticket)
            || accept.is_empty()
            || accept.len() > 1_024
            || accept_language.is_empty()
            || accept_language.len() > 256
            || user_agent.is_empty()
            || user_agent.len() > 1_024
            || [accept, accept_language, user_agent]
                .into_iter()
                .any(|value| value.contains(['\r', '\n']))
            || cookie.is_some_and(|value| value.len() > 64 * 1_024 || value.contains(['\r', '\n']))
        {
            return Err(FixtureHttpsError::Configuration);
        }
        self.send_wave2go(
            target,
            accept,
            accept_language,
            user_agent,
            cookie,
            referer,
            deadline,
        )
        .await
    }

    /// Follow one provider-selected redirect only within Wave2Go's bounded webstore namespace.
    pub(super) async fn get_wave2go_redirect(
        &self,
        target: Uri,
        accept: &str,
        accept_language: &str,
        user_agent: &str,
        cookie: Option<&str>,
        referer: Option<&str>,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // only a validated same-origin resolver may reach this broader follow-up path
        if self.host != Authority::Wave2Go.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with("/webstore/")
            || target.path().starts_with("//")
            || target
                .path_and_query()
                .is_none_or(|value| value.as_str().len() > 8 * 1024)
        {
            return Err(FixtureHttpsError::Configuration);
        }
        self.send_wave2go(
            target,
            accept,
            accept_language,
            user_agent,
            cookie,
            referer,
            deadline,
        )
        .await
    }

    /// Build one header-bounded Wave2Go GET after the caller has validated its target class.
    async fn send_wave2go(
        &self,
        target: Uri,
        accept: &str,
        accept_language: &str,
        user_agent: &str,
        cookie: Option<&str>,
        referer: Option<&str>,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // recheck every caller-controlled header at the final network boundary
        if self.host != Authority::Wave2Go.host()
            || accept.is_empty()
            || accept.len() > 1_024
            || accept_language.is_empty()
            || accept_language.len() > 256
            || user_agent.is_empty()
            || user_agent.len() > 1_024
            || [accept, accept_language, user_agent]
                .into_iter()
                .any(|value| value.contains(['\r', '\n']))
            || cookie.is_some_and(|value| value.len() > 64 * 1_024 || value.contains(['\r', '\n']))
            || referer.is_some_and(|value| value.len() > 8 * 1024 || value.contains(['\r', '\n']))
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let mut request = Request::get(target)
            .header("host", self.host)
            .header("accept", accept)
            .header("accept-language", accept_language)
            .header("user-agent", user_agent)
            .header("accept-encoding", "identity")
            .header("connection", "close");
        // attach the retained session only to a typed ticket lookup
        if let Some(cookie) = cookie {
            request = request.header("cookie", cookie);
        }
        // attach only the fixed landing referer selected above
        if let Some(referer) = referer {
            request = request.header("referer", referer);
        }
        let request = request
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// send one token-bound Auth0 user-info read
    pub(super) async fn get_auth0_user_info(
        &self,
        access_token: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // keep the validated token inside the fixed synthetic Auth0 origin
        if self.host != Authority::Auth0Fixture.host()
            || access_token.is_empty()
            || access_token.len() > 16 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let authorization = format!("Bearer {access_token}");
        let request = Request::get("/userinfo")
            .header("host", self.host)
            .header("authorization", authorization)
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// request one synthetic Auth0 management token
    pub(super) async fn post_auth0_management_token(
        &self,
        body: Vec<u8>,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // keep credentials inside the fixed synthetic Auth0 origin
        if self.host != Authority::Auth0Fixture.host() || body.is_empty() || body.len() > 16 * 1024
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::post("/oauth/token")
            .header("host", self.host)
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// read one synthetic Auth0 management user record
    pub(super) async fn get_auth0_management_user(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // constrain both path and token to the fixed fixture authority
        if self.host != Authority::Auth0Fixture.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with("/api/v2/users/")
            || target.query() != Some("fields=email&include_fields=true")
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let authorization = format!("Bearer {access_token}");
        let request = Request::get(target)
            .header("host", self.host)
            .header("authorization", authorization)
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Read one closed-list synthetic owner directory resource.
    pub(super) async fn get_auth0_admin_directory(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        let listing = target.path() == "/api/v2/users"
            && target.query().is_some_and(|query| {
                query.starts_with(
                    "fields=user_id%2Cemail&include_fields=true&include_totals=true&page=",
                ) && query.contains("&per_page=25")
                    && query.len() <= 2_048
            });
        let exact_email = target.path() == "/api/v2/users-by-email"
            && target
                .query()
                .is_some_and(|query| query.starts_with("email=") && !query[6..].contains('&'));
        if self.host != Authority::Auth0Fixture.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || (!listing && !exact_email)
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host)
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Delete one synthetic Auth0 management user through the fixed fixture origin.
    pub(super) async fn delete_auth0_management_user(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // constrain destructive authority, path and token before opening the fixture socket
        if self.host != Authority::Auth0Fixture.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with("/api/v2/users/")
            || target.path().len() == "/api/v2/users/".len()
            || target.query().is_some()
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let authorization = format!("Bearer {access_token}");
        let request = Request::delete(target)
            .header("host", self.host)
            .header("authorization", authorization)
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Read one fixed synthetic credential collection through the Auth0 fixture.
    pub(super) async fn get_auth0_revocation_collection(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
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
        // constrain bearer egress to the two exact fixture collection families
        if self.host != Authority::Auth0Fixture.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || (!device_credentials && !sessions)
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host)
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Delete one fixed synthetic credential item through the Auth0 fixture.
    pub(super) async fn delete_auth0_revocation_resource(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        let path = target.path();
        let device_credential = path
            .strip_prefix("/api/v2/device-credentials/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'));
        let session = path
            .strip_prefix("/api/v2/sessions/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'));
        // constrain destructive egress to one encoded fixture collection item
        if self.host != Authority::Auth0Fixture.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || target.query().is_some()
            || (!device_credential && !session)
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::delete(target)
            .header("host", self.host)
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Read one closed-list synthetic Auth0 migration management resource.
    pub(super) async fn get_auth0_migration_management(
        &self,
        target: Uri,
        access_token: &str,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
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
        // keep the management token inside the two exact migration read families
        if self.host != Authority::Auth0Fixture.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || (!profile && !email_lookup)
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::get(target)
            .header("host", self.host)
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Write one closed-list synthetic Auth0 migration management resource.
    pub(super) async fn post_auth0_migration_management(
        &self,
        target: Uri,
        access_token: &str,
        body: Vec<u8>,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        let verification = target.path() == "/api/v2/jobs/verification-email";
        let link = target.path().starts_with("/api/v2/users/")
            && target.path().ends_with("/identities")
            && target.path().len() > "/api/v2/users//identities".len();
        // constrain destructive writes to fixed migration endpoints and bounded JSON
        if self.host != Authority::Auth0Fixture.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || target.query().is_some()
            || (!verification && !link)
            || access_token.is_empty()
            || access_token.len() > 4 * 1024
            || access_token.contains(['\r', '\n'])
            || body.is_empty()
            || body.len() > 16 * 1024
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::post(target)
            .header("host", self.host)
            .header("authorization", format!("Bearer {access_token}"))
            .header("content-type", "application/json")
            .header("accept", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Send one bounded JSON document to a fixed provider authority without redirects.
    pub(super) async fn post_google_json(
        &self,
        target: Uri,
        api_key: &str,
        field_mask: &'static str,
        body: Bytes,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // prevent an untrusted value from selecting another origin or injecting a header
        if self.host != Authority::GooglePlaces.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || !target.path().starts_with('/')
            || target.path().starts_with("//")
            || api_key.is_empty()
            || api_key.len() > 4_096
            || body.len() > 4_096
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let request = Request::post(target)
            .header("host", self.host)
            .header("content-type", "application/json")
            .header("x-goog-api-key", api_key)
            .header("x-goog-fieldmask", field_mask)
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(body))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Read only camera validators, never the image representation or another origin.
    pub(super) async fn head_camera(
        &self,
        url: &Uri,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // require the exact configured HTTPS authority and a non-ambiguous origin-form path
        if !matches!(self.host, "images.wsdot.wa.gov" | "www.seattle.gov")
            || url.scheme_str() != Some("https")
            || url.authority().map(|authority| authority.as_str()) != Some(self.host)
            || url.path().starts_with("//")
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let target = url
            .path_and_query()
            .ok_or(FixtureHttpsError::Configuration)?;
        let request = Request::head(target.as_str())
            .header("host", self.host)
            .header("connection", "close")
            .body(Full::new(Bytes::new()))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Send one bounded Responses API document with only its dedicated bearer credential.
    pub(super) async fn post_openai_json(
        &self,
        target: Uri,
        api_key: &str,
        body: Bytes,
        deadline: Instant,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        // keep credentials and request bytes inside the fixed OpenAI origin
        if self.host != Authority::OpenAi.host()
            || target.authority().is_some()
            || target.scheme().is_some()
            || target.path() != "/v1/responses"
            || target.query().is_some()
            || api_key.is_empty()
            || api_key.len() > 512
            || api_key.contains(['\r', '\n'])
            || body.len() > 48 * 1024 * 1024
        {
            return Err(FixtureHttpsError::Configuration);
        }
        let authorization = format!("Bearer {api_key}");
        let request = Request::post(target)
            .header("host", self.host)
            .header("authorization", authorization)
            .header("content-type", "application/json")
            .header("accept-encoding", "identity")
            .header("connection", "close")
            .body(Full::new(body))
            .map_err(|_| FixtureHttpsError::Configuration)?;
        timeout_at(deadline, self.start(request))
            .await
            .map_err(|_| FixtureHttpsError::HeaderTimeout)?
    }

    /// Negotiate one fixed TCP/TLS origin without redirect or retry authority.
    async fn start(
        &self,
        request: Request<Full<Bytes>>,
    ) -> Result<HttpsResponse, FixtureHttpsError> {
        self.start_with_admission(ready(Ok(Some(request))))
            .await?
            .ok_or(FixtureHttpsError::Configuration)
    }

    /// allow the firebase owner to recheck custody after the handshake and before http admission
    async fn start_with_admission(
        &self,
        admitted_request: impl Future<Output = Result<Option<Request<Full<Bytes>>>, FixtureHttpsError>>
    ) -> Result<Option<HttpsResponse>, FixtureHttpsError> {
        let socket = match self.fixture_tcp {
            Some(tcp) => TcpStream::connect(tcp).await,
            None => TcpStream::connect((self.host, 443)).await,
        }
        .map_err(|_| FixtureHttpsError::Network)?;
        let name = ServerName::try_from(self.host).map_err(|_| FixtureHttpsError::Configuration)?;
        let tls = self
            .tls
            .connect(name, socket)
            .await
            .map_err(|_| FixtureHttpsError::Network)?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(tls))
            .await
            .map_err(|_| FixtureHttpsError::Network)?;
        // an owner lost during connection setup never admits the request
        let Some(request) = admitted_request.await? else {
            return Ok(None);
        };
        let driver = Driver(tokio::spawn(async move {
            // do not expose wire or URL diagnostics
            let _ = connection.await;
        }));
        let response = sender
            .send_request(request)
            .await
            .map_err(|_| FixtureHttpsError::Network)?;
        Ok(Some(HttpsResponse(response, driver)))
    }
}

/// Admit only Firebase project identifiers accepted by the fixed resource path.
fn valid_google_project(project: &str) -> bool {
    (6..=30).contains(&project.len())
        && project.as_bytes()[0].is_ascii_lowercase()
        && project
            .bytes()
            .last()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && project
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

struct Driver(JoinHandle<()>);

impl Drop for Driver {
    /// Retire the exact socket driver on either stage's cancellation.
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(super) struct HttpsResponse(hyper::Response<hyper::body::Incoming>, Driver);

impl HttpsResponse {
    /// Expose the real status without touching the wire body.
    pub(super) fn status(&self) -> StatusCode {
        self.0.status()
    }

    /// Borrow the header block before retiring the connection.
    pub(super) fn headers(&self) -> &hyper::HeaderMap {
        self.0.headers()
    }

    /// Consume the body once and keep its driver alive only for this operation.
    pub(super) async fn body(
        self,
        limit: usize,
        deadline: Instant,
    ) -> Result<Bytes, FixtureHttpsError> {
        let Self(response, _driver) = self;
        let header = response.headers().get_all("content-encoding");
        let mut encodings = header.iter();
        // the fixture may send either no coding or one explicit identity
        if encodings.next().is_some_and(|value| value != "identity") || encodings.next().is_some() {
            return Err(FixtureHttpsError::EncodedBody);
        }
        // reject a declared oversized representation before reading from the peer
        if response.body().size_hint().lower() > limit as u64 {
            return Err(FixtureHttpsError::BodyLimit);
        }
        match timeout_at(
            deadline,
            Limited::new(response.into_body(), limit).collect(),
        )
        .await
        {
            Ok(Ok(body)) => Ok(body.to_bytes()),
            Ok(Err(error)) if error.is::<LengthLimitError>() => Err(FixtureHttpsError::BodyLimit),
            Ok(Err(_)) => Err(FixtureHttpsError::Body),
            Err(_) => Err(FixtureHttpsError::BodyTimeout),
        }
    }
}
