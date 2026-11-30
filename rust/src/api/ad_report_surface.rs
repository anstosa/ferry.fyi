//! private advertiser report routing with source-derived immutable assets

extern crate alloc;

use alloc::string::String;
use core::{convert::Infallible, future::Future};

#[rustfmt::skip]
#[path = "ad_report_surface_assets.rs"]
mod assets;

pub use assets::{
    AD_REPORT_SOURCE_SHA256, LEGACY_REDIRECT_HTML_SHA256, LEGACY_REDIRECT_SCRIPT_SHA256,
    REPORT_CSS_SHA256, REPORT_HTML_SHA256, REPORT_SCRIPT_SHA256,
};

pub const AD_REPORT_JSON_LIMIT_BYTES: usize = 4 * 1024;
pub const AD_REPORT_RATE_LIMIT: u64 = 30;
pub const AD_REPORT_RATE_WINDOW_MS: u64 = 60_000;
pub const AD_REPORT_RATE_IDENTIFIER: &str = "ad-report-access";
pub const LEGACY_AD_REPORT_HOST: &str = "reports.santosa.family";

const RATE_REFUSAL: &str = "Too many requests, please try again later.";
const RESOURCE_NOT_FOUND_JSON: &str = r#"{"error":"resource_not_found"}"#;
const RESOURCE_NOT_FOUND_TEXT: &str = "Not found";
const REPORT_CSP: &str = "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self'; img-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

/// mounted router request fields after trusted hostname parsing
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdReportRequest<'request> {
    pub hostname: &'request str,
    pub method: &'request str,
    pub path: &'request str,
}

/// parser-owned rejection before the independent report limiter
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportJsonParserFailure {
    InvalidJson,
    PayloadTooLarge,
    UnsupportedCharset,
    UnsupportedEncoding,
}

impl AdReportJsonParserFailure {
    /// return the Express JSON parser status
    pub const fn status(self) -> u16 {
        match self {
            Self::InvalidJson => 400,
            Self::PayloadTooLarge => 413,
            Self::UnsupportedCharset | Self::UnsupportedEncoding => 415,
        }
    }
}

/// token field shape after the bounded JSON parser
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportTokenInput<'request> {
    String(&'request str),
    Other,
}

/// exact `isObject` distinction used by both POST handlers
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportParsedJsonBody<'request> {
    ObjectLike { token: AdReportTokenInput<'request> },
    Other,
}

/// completed or rejected 4 KiB JSON parser stage
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdReportJsonStage<'request> {
    Parsed(AdReportParsedJsonBody<'request>),
    Rejected(AdReportJsonParserFailure),
}

/// independent draft-8 rate-limit result supplied after parsing
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdReportRateLimitResult {
    pub blocked: bool,
    pub rate_limit: String,
    pub rate_limit_policy: String,
    pub retry_after_seconds: Option<u64>,
}

/// fixed private headers applied only inside selected report handlers
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdReportPrivateHeaders {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_security_policy: &'static str,
    pub referrer_policy: &'static str,
    pub surrogate_control: &'static str,
    pub x_robots_tag: &'static str,
}

/// response headers owned by the route and limiter
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdReportResponseMetadata {
    pub content_disposition: Option<&'static str>,
    pub content_length: Option<usize>,
    pub content_type: &'static str,
    pub private: Option<AdReportPrivateHeaders>,
    pub rate_limit: Option<String>,
    pub rate_limit_policy: Option<String>,
    pub retry_after_seconds: Option<u64>,
    pub status: u16,
}

/// exact static, failure, report, or export response body
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdReportResponseBody<Report> {
    Csv(String),
    JsonNotFound,
    Report(Report),
    Static(&'static str),
    TextNotFound,
    TooManyRequests,
}

impl<Report> AdReportResponseBody<Report> {
    /// expose only already-public static response text
    pub fn static_text(&self) -> Option<&str> {
        match self {
            Self::Csv(csv) => Some(csv),
            Self::JsonNotFound => Some(RESOURCE_NOT_FOUND_JSON),
            Self::Report(_) => None,
            Self::Static(asset) => Some(asset),
            Self::TextNotFound => Some(RESOURCE_NOT_FOUND_TEXT),
            Self::TooManyRequests => Some(RATE_REFUSAL),
        }
    }
}

/// one selected HTTP response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdReportHttpResponse<Report> {
    pub body: Option<AdReportResponseBody<Report>>,
    pub metadata: AdReportResponseMetadata,
}

/// route fallthrough, parser forwarding, effect forwarding, or response
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdReportDispatch<Report, Error> {
    Continue,
    ForwardEffect {
        error: Error,
        private: AdReportPrivateHeaders,
        rate_limit: AdReportRateLimitResult,
    },
    ForwardParser(AdReportJsonParserFailure),
    Respond(AdReportHttpResponse<Report>),
}

/// independent limiter, private report lookup, and CSV conversion ports
pub trait AdReportSurfaceEffects {
    type Error: Send;
    type Report;

    /// consume one slot from only the ad-report-access limiter
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult;

    /// resolve one opaque token input to one campaign-scoped aggregate report
    fn get_shared_ad_campaign_report<'effect>(
        &'effect mut self,
        token: AdReportTokenInput<'effect>,
    ) -> impl Future<Output = Result<Option<Self::Report>, Self::Error>> + Send + 'effect;

    /// serialize one already resolved report through the canonical CSV service
    fn campaign_report_csv(&mut self, report: &Self::Report) -> Result<String, Self::Error>;
}

/// route only the legacy-host root and redirect script
pub fn dispatch_legacy_ad_report(
    request: AdReportRequest<'_>,
) -> AdReportDispatch<Infallible, Infallible> {
    // nonlegacy hosts leave the entire router immediately
    if !request.hostname.eq_ignore_ascii_case(LEGACY_AD_REPORT_HOST) {
        return AdReportDispatch::Continue;
    }
    // Express GET routes also answer HEAD with the same representation length
    if !is_get_or_head(request.method) {
        return AdReportDispatch::Continue;
    }
    let asset = match request.path {
        "/" => (assets::LEGACY_REDIRECT_HTML, "text/html; charset=utf-8"),
        "/legacy-ad-report-redirect.js" => (
            assets::LEGACY_REDIRECT_SCRIPT,
            "application/javascript; charset=utf-8",
        ),
        _ => return AdReportDispatch::Continue,
    };
    AdReportDispatch::Respond(static_response(request.method, asset.0, asset.1))
}

/// route the mounted modern HTML, CSS, and JavaScript assets
pub fn dispatch_ad_report_static(
    request: AdReportRequest<'_>,
) -> AdReportDispatch<Infallible, Infallible> {
    // static routes accept only GET and implicit HEAD
    if !is_get_or_head(request.method) {
        return AdReportDispatch::Continue;
    }
    let asset = match request.path {
        "/" => (assets::REPORT_HTML, "text/html; charset=utf-8"),
        "/report.css" => (assets::REPORT_CSS, "text/css; charset=utf-8"),
        "/report.js" => (
            assets::REPORT_SCRIPT,
            "application/javascript; charset=utf-8",
        ),
        _ => return AdReportDispatch::Continue,
    };
    AdReportDispatch::Respond(static_response(request.method, asset.0, asset.1))
}

/// parse, rate-limit, and handle one selected modern POST route
pub async fn dispatch_ad_report_post<E: AdReportSurfaceEffects>(
    request: AdReportRequest<'_>,
    json: AdReportJsonStage<'_>,
    effects: &mut E,
) -> AdReportDispatch<E::Report, E::Error> {
    // route selection precedes the route-local parser
    if !request.method.eq_ignore_ascii_case("POST")
        || !matches!(request.path, "/report-data" | "/report-export")
    {
        return AdReportDispatch::Continue;
    }
    // parser failures stop before limiter accounting and private headers
    let body = match json {
        AdReportJsonStage::Parsed(body) => body,
        AdReportJsonStage::Rejected(failure) => {
            return AdReportDispatch::ForwardParser(failure);
        }
    };
    let rate_limit = effects.take_ad_report_rate_limit();
    // limiter refusal stops before private headers and report lookup
    if rate_limit.blocked {
        return AdReportDispatch::Respond(rate_refusal(rate_limit));
    }
    let private = private_headers();
    // preserve the two handlers' distinct invalid-body behavior
    match request.path {
        "/report-data" => report_data(body, rate_limit, private, effects).await,
        "/report-export" => report_export(body, rate_limit, private, effects).await,
        _ => AdReportDispatch::Continue,
    }
}

/// resolve and return one report object or the JSON not-found body
async fn report_data<E: AdReportSurfaceEffects>(
    body: AdReportParsedJsonBody<'_>,
    rate_limit: AdReportRateLimitResult,
    private: AdReportPrivateHeaders,
    effects: &mut E,
) -> AdReportDispatch<E::Report, E::Error> {
    let AdReportParsedJsonBody::ObjectLike { token } = body else {
        return AdReportDispatch::Respond(not_found_json(rate_limit, private));
    };
    let report = match effects.get_shared_ad_campaign_report(token).await {
        Ok(report) => report,
        Err(error) => {
            return AdReportDispatch::ForwardEffect {
                error,
                private,
                rate_limit,
            };
        }
    };
    // nonexistent and invalid tokens share the same bounded body
    let Some(report) = report else {
        return AdReportDispatch::Respond(not_found_json(rate_limit, private));
    };
    AdReportDispatch::Respond(AdReportHttpResponse {
        body: Some(AdReportResponseBody::Report(report)),
        metadata: metadata(
            200,
            "application/json; charset=utf-8",
            Some(private),
            rate_limit,
            None,
            None,
        ),
    })
}

/// resolve one report and return its canonical CSV export
async fn report_export<E: AdReportSurfaceEffects>(
    body: AdReportParsedJsonBody<'_>,
    rate_limit: AdReportRateLimitResult,
    private: AdReportPrivateHeaders,
    effects: &mut E,
) -> AdReportDispatch<E::Report, E::Error> {
    let AdReportParsedJsonBody::ObjectLike { token } = body else {
        return AdReportDispatch::Respond(not_found_text(rate_limit, private));
    };
    let report = match effects.get_shared_ad_campaign_report(token).await {
        Ok(report) => report,
        Err(error) => {
            return AdReportDispatch::ForwardEffect {
                error,
                private,
                rate_limit,
            };
        }
    };
    // nonexistent and invalid tokens share the plain-text export failure
    let Some(report) = report else {
        return AdReportDispatch::Respond(not_found_text(rate_limit, private));
    };
    let csv = match effects.campaign_report_csv(&report) {
        Ok(csv) => csv,
        Err(error) => {
            return AdReportDispatch::ForwardEffect {
                error,
                private,
                rate_limit,
            };
        }
    };
    let content_length = csv.len();
    AdReportDispatch::Respond(AdReportHttpResponse {
        body: Some(AdReportResponseBody::Csv(csv)),
        metadata: metadata(
            200,
            "text/csv; charset=utf-8",
            Some(private),
            rate_limit,
            Some("attachment; filename=ferry-fyi-campaign-report.csv"),
            Some(content_length),
        ),
    })
}

/// build one source-derived private static response
fn static_response<Report>(
    method: &str,
    body: &'static str,
    content_type: &'static str,
) -> AdReportHttpResponse<Report> {
    AdReportHttpResponse {
        body: (!method.eq_ignore_ascii_case("HEAD")).then_some(AdReportResponseBody::Static(body)),
        metadata: AdReportResponseMetadata {
            content_disposition: None,
            content_length: Some(body.len()),
            content_type,
            private: Some(private_headers()),
            rate_limit: None,
            rate_limit_policy: None,
            retry_after_seconds: None,
            status: 200,
        },
    }
}

/// build the limiter-owned 429 response before private headers
fn rate_refusal<Report>(rate_limit: AdReportRateLimitResult) -> AdReportHttpResponse<Report> {
    AdReportHttpResponse {
        body: Some(AdReportResponseBody::TooManyRequests),
        metadata: metadata(
            429,
            "text/html; charset=utf-8",
            None,
            rate_limit,
            None,
            Some(RATE_REFUSAL.len()),
        ),
    }
}

/// build the report-data JSON 404 response
fn not_found_json<Report>(
    rate_limit: AdReportRateLimitResult,
    private: AdReportPrivateHeaders,
) -> AdReportHttpResponse<Report> {
    AdReportHttpResponse {
        body: Some(AdReportResponseBody::JsonNotFound),
        metadata: metadata(
            404,
            "application/json; charset=utf-8",
            Some(private),
            rate_limit,
            None,
            Some(RESOURCE_NOT_FOUND_JSON.len()),
        ),
    }
}

/// build the report-export plain-text 404 response
fn not_found_text<Report>(
    rate_limit: AdReportRateLimitResult,
    private: AdReportPrivateHeaders,
) -> AdReportHttpResponse<Report> {
    AdReportHttpResponse {
        body: Some(AdReportResponseBody::TextNotFound),
        metadata: metadata(
            404,
            "text/plain; charset=utf-8",
            Some(private),
            rate_limit,
            None,
            Some(RESOURCE_NOT_FOUND_TEXT.len()),
        ),
    }
}

/// combine fixed response fields with the limiter's draft-8 fields
fn metadata(
    status: u16,
    content_type: &'static str,
    private: Option<AdReportPrivateHeaders>,
    rate_limit: AdReportRateLimitResult,
    content_disposition: Option<&'static str>,
    content_length: Option<usize>,
) -> AdReportResponseMetadata {
    AdReportResponseMetadata {
        content_disposition,
        content_length,
        content_type,
        private,
        rate_limit: Some(rate_limit.rate_limit),
        rate_limit_policy: Some(rate_limit.rate_limit_policy),
        retry_after_seconds: rate_limit.retry_after_seconds,
        status,
    }
}

/// return the exact private report protection headers
const fn private_headers() -> AdReportPrivateHeaders {
    AdReportPrivateHeaders {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_security_policy: REPORT_CSP,
        referrer_policy: "no-referrer",
        surrogate_control: "no-store",
        x_robots_tag: "noindex, noarchive, nofollow",
    }
}

/// match Express GET routes including implicit HEAD
fn is_get_or_head(method: &str) -> bool {
    method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD")
}
