//! direct private ad report surface tests with inert limiter and report ports

#![forbid(unsafe_code)]

pub mod ad_report_surface;

use ad_report_surface::{
    AD_REPORT_JSON_LIMIT_BYTES, AD_REPORT_RATE_IDENTIFIER, AD_REPORT_RATE_LIMIT,
    AD_REPORT_RATE_WINDOW_MS, AD_REPORT_SOURCE_SHA256, AdReportDispatch, AdReportJsonParserFailure,
    AdReportJsonStage, AdReportParsedJsonBody, AdReportRateLimitResult, AdReportRequest,
    AdReportResponseBody, AdReportSurfaceEffects, AdReportTokenInput, LEGACY_AD_REPORT_HOST,
    LEGACY_REDIRECT_HTML_SHA256, LEGACY_REDIRECT_SCRIPT_SHA256, REPORT_CSS_SHA256,
    REPORT_HTML_SHA256, REPORT_SCRIPT_SHA256, dispatch_ad_report_post, dispatch_ad_report_static,
    dispatch_legacy_ad_report,
};
use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

/// build one mounted request fixture
const fn request<'request>(
    hostname: &'request str,
    method: &'request str,
    path: &'request str,
) -> AdReportRequest<'request> {
    AdReportRequest {
        hostname,
        method,
        path,
    }
}

/// build one allowed draft-8 quota fixture
fn allowed_quota() -> AdReportRateLimitResult {
    AdReportRateLimitResult {
        blocked: false,
        rate_limit: "\"ad-report-access\"; r=29; t=60".into(),
        rate_limit_policy: "\"ad-report-access\"; q=30; w=60; pk=:fixture:".into(),
        retry_after_seconds: None,
    }
}

/// build one parsed object with a string token
const fn parsed_token<'token>(token: &'token str) -> AdReportJsonStage<'token> {
    AdReportJsonStage::Parsed(AdReportParsedJsonBody::ObjectLike {
        token: AdReportTokenInput::String(token),
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FixtureReport {
    name: &'static str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    RateLimit,
    Lookup(Option<String>),
    Csv,
}

struct FixtureEffects {
    quota: AdReportRateLimitResult,
    report: Result<Option<FixtureReport>, &'static str>,
    csv: Result<String, &'static str>,
    calls: Vec<Call>,
}

impl FixtureEffects {
    /// build one allowed inert report fixture
    fn new() -> Self {
        Self {
            quota: allowed_quota(),
            report: Ok(Some(FixtureReport { name: "fixture" })),
            csv: Ok("date,clicks".into()),
            calls: Vec::new(),
        }
    }
}

impl AdReportSurfaceEffects for FixtureEffects {
    type Error = &'static str;
    type Report = FixtureReport;

    /// consume only the inert report quota
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult {
        self.calls.push(Call::RateLimit);
        self.quota.clone()
    }

    /// record only whether the parsed token was a string
    fn get_shared_ad_campaign_report<'effect>(
        &'effect mut self,
        token: AdReportTokenInput<'effect>,
    ) -> impl Future<Output = Result<Option<Self::Report>, Self::Error>> + Send + 'effect {
        self.calls.push(Call::Lookup(match token {
            AdReportTokenInput::String(token) => Some(token.into()),
            AdReportTokenInput::Other => None,
        }));
        ready(self.report.clone())
    }

    /// return the inert canonical CSV fixture
    fn campaign_report_csv(&mut self, report: &Self::Report) -> Result<String, Self::Error> {
        assert_eq!(report.name, "fixture");
        self.calls.push(Call::Csv);
        self.csv.clone()
    }
}

/// extract one response from a selected dispatch
fn response<Report, Error>(
    dispatch: AdReportDispatch<Report, Error>,
) -> ad_report_surface::AdReportHttpResponse<Report> {
    match dispatch {
        AdReportDispatch::Respond(response) => response,
        _ => panic!("expected ad report response"),
    }
}

#[test]
/// binds generated assets to the canonical controller hash
fn generated_assets_have_stable_source_and_content_hashes() {
    assert_eq!(
        AD_REPORT_SOURCE_SHA256,
        "1ff3c7a9c893dc6e7821f2c365d042b7e4f1d7789e3db7f3a369320d068ff46d"
    );
    assert_eq!(
        LEGACY_REDIRECT_HTML_SHA256,
        "d05aa369bb00de0bf1c0c3e7bccb5bf7c9a787ea2dd853d3d3ab41c81b92cf74"
    );
    assert_eq!(
        LEGACY_REDIRECT_SCRIPT_SHA256,
        "beff15d556e13ea8cea47f65bc1dcad7b491b7f3dd19975b855b8d8ca68cddbe"
    );
    assert_eq!(
        REPORT_HTML_SHA256,
        "cb1ac96a22be0498a07c68f83ff25164235639d340e495fff67ac6099b6356bf"
    );
    assert_eq!(
        REPORT_CSS_SHA256,
        "5bb590e13e62444e0bef7346e731d7514779cfab9b5f45228c2efb46af4a9a33"
    );
    assert_eq!(
        REPORT_SCRIPT_SHA256,
        "37b4f707e5fd59eaf542994647ccffe0bce3e7f89b371c439c4fc6b661b40bab"
    );
}

#[test]
/// serves legacy assets only on the exact case-insensitive host
fn legacy_surface_is_host_only_and_falls_through_every_other_request() {
    let shell = response(dispatch_legacy_ad_report(request(
        "REPORTS.SANTOSA.FAMILY",
        "GET",
        "/",
    )));
    assert_eq!(shell.metadata.status, 200);
    assert_eq!(shell.metadata.content_type, "text/html; charset=utf-8");
    let legacy_text = shell
        .body
        .as_ref()
        .and_then(AdReportResponseBody::static_text)
        .expect("legacy text");
    assert!(legacy_text.contains("/legacy-ad-report-redirect.js"));
    assert_eq!(shell.metadata.content_length, Some(legacy_text.len()));
    assert!(matches!(
        dispatch_legacy_ad_report(request("ferry.fyi", "GET", "/")),
        AdReportDispatch::Continue
    ));
    assert!(matches!(
        dispatch_legacy_ad_report(request(LEGACY_AD_REPORT_HOST, "POST", "/")),
        AdReportDispatch::Continue
    ));
}

#[test]
/// serves exact modern assets and implicit head without a body
fn modern_static_surface_preserves_assets_headers_and_head_length() {
    let css = response(dispatch_ad_report_static(request(
        "ferry.fyi",
        "GET",
        "/report.css",
    )));
    assert_eq!(css.metadata.content_type, "text/css; charset=utf-8");
    assert!(
        css.body
            .as_ref()
            .and_then(AdReportResponseBody::static_text)
            .expect("css")
            .contains("linear-gradient(135deg, #016f52")
    );
    let script = response(dispatch_ad_report_static(request(
        "ferry.fyi",
        "HEAD",
        "/report.js",
    )));
    assert!(script.body.is_none());
    assert!(
        script
            .metadata
            .content_length
            .is_some_and(|length| length > 6_000)
    );
    let private = script.metadata.private.expect("private headers");
    assert_eq!(private.cache_control, "no-store");
    assert_eq!(private.cdn_cache_control, "no-store");
    assert_eq!(private.surrogate_control, "no-store");
    assert_eq!(private.referrer_policy, "no-referrer");
    assert!(
        private
            .content_security_policy
            .contains("form-action 'none'")
    );
    assert_eq!(private.x_robots_tag, "noindex, noarchive, nofollow");
}

#[test]
/// fixes the parser and independent limiter policies
fn parser_and_limiter_constants_match_the_source() {
    assert_eq!(AD_REPORT_JSON_LIMIT_BYTES, 4_096);
    assert_eq!(AD_REPORT_RATE_IDENTIFIER, "ad-report-access");
    assert_eq!(AD_REPORT_RATE_LIMIT, 30);
    assert_eq!(AD_REPORT_RATE_WINDOW_MS, 60_000);
    assert_eq!(AdReportJsonParserFailure::InvalidJson.status(), 400);
    assert_eq!(AdReportJsonParserFailure::PayloadTooLarge.status(), 413);
}

#[test]
/// stops parser failures before limiter accounting and private headers
fn parser_failure_forwards_before_every_effect() {
    let mut effects = FixtureEffects::new();
    let dispatch = settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-data"),
        AdReportJsonStage::Rejected(AdReportJsonParserFailure::PayloadTooLarge),
        &mut effects,
    ));

    assert_eq!(
        dispatch,
        AdReportDispatch::ForwardParser(AdReportJsonParserFailure::PayloadTooLarge)
    );
    assert!(effects.calls.is_empty());
}

#[test]
/// rate refusal precedes private headers and report lookup
fn limiter_refusal_returns_429_before_lookup() {
    let mut effects = FixtureEffects::new();
    effects.quota.blocked = true;
    effects.quota.retry_after_seconds = Some(60);
    let response = response(settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-data"),
        parsed_token("fixture-token"),
        &mut effects,
    )));

    assert_eq!(response.metadata.status, 429);
    assert_eq!(response.metadata.private, None);
    assert_eq!(response.metadata.retry_after_seconds, Some(60));
    assert_eq!(
        response
            .body
            .as_ref()
            .and_then(AdReportResponseBody::static_text),
        Some("Too many requests, please try again later.")
    );
    assert_eq!(effects.calls, [Call::RateLimit]);
}

#[test]
/// report data rejects nonobjects only after the limiter and headers
fn report_data_nonobject_returns_private_json_404_without_lookup() {
    let mut effects = FixtureEffects::new();
    let response = response(settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-data"),
        AdReportJsonStage::Parsed(AdReportParsedJsonBody::Other),
        &mut effects,
    )));

    assert_eq!(response.metadata.status, 404);
    assert_eq!(
        response.metadata.content_type,
        "application/json; charset=utf-8"
    );
    assert!(response.metadata.private.is_some());
    assert_eq!(
        response
            .body
            .as_ref()
            .and_then(AdReportResponseBody::static_text),
        Some(r#"{"error":"resource_not_found"}"#)
    );
    assert_eq!(effects.calls, [Call::RateLimit]);
}

#[test]
/// report data exchanges only the parsed token for one report
fn report_data_orders_limiter_lookup_and_success() {
    let mut effects = FixtureEffects::new();
    let response = response(settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-data"),
        parsed_token("fixture-token"),
        &mut effects,
    )));

    assert_eq!(response.metadata.status, 200);
    assert!(matches!(
        response.body,
        Some(AdReportResponseBody::Report(FixtureReport {
            name: "fixture"
        }))
    ));
    assert!(response.metadata.private.is_some());
    assert_eq!(
        response.metadata.rate_limit.as_deref(),
        Some("\"ad-report-access\"; r=29; t=60")
    );
    assert_eq!(
        effects.calls,
        [Call::RateLimit, Call::Lookup(Some("fixture-token".into()))]
    );
}

#[test]
/// passes an object-like non-string token through the hidden lookup boundary
fn report_data_non_string_token_still_calls_lookup() {
    let mut effects = FixtureEffects::new();
    effects.report = Ok(None);
    let response = response(settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-data"),
        AdReportJsonStage::Parsed(AdReportParsedJsonBody::ObjectLike {
            token: AdReportTokenInput::Other,
        }),
        &mut effects,
    )));

    assert_eq!(response.metadata.status, 404);
    assert_eq!(effects.calls, [Call::RateLimit, Call::Lookup(None)]);
}

#[test]
/// export keeps its distinct plain-text not-found body
fn report_export_nonobject_returns_private_text_404() {
    let mut effects = FixtureEffects::new();
    let response = response(settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-export"),
        AdReportJsonStage::Parsed(AdReportParsedJsonBody::Other),
        &mut effects,
    )));

    assert_eq!(response.metadata.status, 404);
    assert_eq!(response.metadata.content_type, "text/plain; charset=utf-8");
    assert_eq!(
        response
            .body
            .as_ref()
            .and_then(AdReportResponseBody::static_text),
        Some("Not found")
    );
    assert_eq!(effects.calls, [Call::RateLimit]);
}

#[test]
/// export resolves the report before canonical CSV conversion
fn report_export_orders_limiter_lookup_and_csv() {
    let mut effects = FixtureEffects::new();
    let response = response(settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-export"),
        parsed_token("fixture-token"),
        &mut effects,
    )));

    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.content_type, "text/csv; charset=utf-8");
    assert_eq!(
        response.metadata.content_disposition,
        Some("attachment; filename=ferry-fyi-campaign-report.csv")
    );
    assert_eq!(
        response
            .body
            .as_ref()
            .and_then(AdReportResponseBody::static_text),
        Some("date,clicks")
    );
    assert_eq!(
        effects.calls,
        [
            Call::RateLimit,
            Call::Lookup(Some("fixture-token".into())),
            Call::Csv,
        ]
    );
}

#[test]
/// forwards lookup failure only after private headers are applied
fn lookup_failure_preserves_applied_private_and_rate_headers() {
    let mut effects = FixtureEffects::new();
    effects.report = Err("private store failure");
    let dispatch = settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-data"),
        parsed_token("fixture-token"),
        &mut effects,
    ));

    let AdReportDispatch::ForwardEffect {
        error,
        private,
        rate_limit,
    } = dispatch
    else {
        panic!("expected forwarded report failure");
    };
    assert_eq!(error, "private store failure");
    assert_eq!(private.cache_control, "no-store");
    assert!(!rate_limit.blocked);
}

#[test]
/// forwards CSV conversion failure after lookup with private headers intact
fn csv_failure_preserves_effect_order_and_private_headers() {
    let mut effects = FixtureEffects::new();
    effects.csv = Err("csv failure");
    let dispatch = settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/report-export"),
        parsed_token("fixture-token"),
        &mut effects,
    ));

    let AdReportDispatch::ForwardEffect {
        error,
        private,
        rate_limit,
    } = dispatch
    else {
        panic!("expected forwarded CSV failure");
    };
    assert_eq!(error, "csv failure");
    assert_eq!(private.cache_control, "no-store");
    assert!(!rate_limit.blocked);
    assert_eq!(
        effects.calls,
        [
            Call::RateLimit,
            Call::Lookup(Some("fixture-token".into())),
            Call::Csv,
        ]
    );
}

#[test]
/// unknown routes stop before parser and limiter ownership
fn unmatched_post_falls_through_without_effects() {
    let mut effects = FixtureEffects::new();
    let dispatch = settle(dispatch_ad_report_post(
        request("ferry.fyi", "POST", "/unknown"),
        AdReportJsonStage::Rejected(AdReportJsonParserFailure::InvalidJson),
        &mut effects,
    ));

    assert!(matches!(dispatch, AdReportDispatch::Continue));
    assert!(effects.calls.is_empty());
}
