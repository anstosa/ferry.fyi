use super::*;
use crate::{
    api::{
        ad_report_application::{
            AdReportApplicationEffects, AdReportRateLimitOwner, AdReportTaskOwner, AdReportTerminal,
        },
        ad_report_service::{
            AD_REPORT_METHODOLOGY, AdReportServiceEffects, AdReportServiceError, AdReportTokenHash,
            StoredAdCampaign, StoredAdDailyMetrics, campaign_report_csv,
        },
        ad_report_surface::{AdReportParsedJsonBody, AdReportTokenInput},
    },
    contract::generated_ads::{AdCampaignReportTotals, AdSlotId},
    http::buffered_response::ContentLengthPlan,
};
use core::future::Future;
use std::{
    future::ready,
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const TOKEN: &str = "adr_fixture-private";
const POLICY: &str = "\"ad-report-access\"; q=30; w=60; pk=:Zml4dHVyZXBhcnQ=:";

/// build the exact canonical aggregate report fixture.
fn report() -> AdCampaignReport {
    AdCampaignReport {
        campaign: AdCampaign {
            advertiser_name: "Island Coffee".into(),
            arrival_terminal_id: Some("7".into()),
            body: "Open early".into(),
            departure_terminal_id: Some("3".into()),
            ended_early_at: None,
            ends_at: "2026-09-01T07:00:00.000Z".into(),
            headline: "Coffee near the terminal".into(),
            id: "campaign-fixture".into(),
            placement_key: "schedule--3--7".into(),
            report_name: "September sponsor".into(),
            slot: AdSlotId::Schedule,
            starts_at: "2026-08-05T07:00:00.000Z".into(),
            target_url: "https://example.invalid/menu".into(),
        },
        daily: vec![AdDailyMetrics {
            business_date: "2026-08-05".into(),
            click_count: "7".into(),
            opportunity_count: "123".into(),
            served_count: "229".into(),
            viewable_count: "183".into(),
        }],
        methodology: AD_REPORT_METHODOLOGY.into(),
        totals: AdCampaignReportTotals {
            click_count: "7".into(),
            opportunity_count: "123".into(),
            served_count: "229".into(),
            viewable_count: "183".into(),
            click_through_rate: Some("3.06%".into()),
            viewable_click_through_rate: Some("3.83%".into()),
            viewability_rate: Some("79.91%".into()),
        },
    }
}

/// build one allowed or blocked draft-8 limiter observation.
fn quota(blocked: bool) -> AdReportRateLimitResult {
    AdReportRateLimitResult {
        blocked,
        rate_limit: format!(
            "\"ad-report-access\"; r={}; t=60",
            // blocked observations have no remaining request.
            if blocked { 0 } else { 29 }
        ),
        rate_limit_policy: POLICY.into(),
        retry_after_seconds: blocked.then_some(60),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Call {
    Limit,
    Lookup,
    Csv,
}

struct Effects {
    calls: Vec<Call>,
    quota: AdReportRateLimitResult,
    report: Option<AdCampaignReport>,
}

impl Effects {
    /// build one successful inert surface fixture.
    fn new() -> Self {
        Self {
            calls: Vec::new(),
            quota: quota(false),
            report: Some(report()),
        }
    }
}

impl AdReportSurfaceEffects for Effects {
    type Error = ();
    type Report = AdCampaignReport;

    /// consume one inert report limiter slot.
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult {
        self.calls.push(Call::Limit);
        self.quota.clone()
    }

    /// resolve without retaining or recording the opaque token.
    fn get_shared_ad_campaign_report<'effect>(
        &'effect mut self,
        token: AdReportTokenInput<'effect>,
    ) -> impl Future<Output = Result<Option<Self::Report>, Self::Error>> + Send + 'effect {
        assert_eq!(token, AdReportTokenInput::String(TOKEN));
        self.calls.push(Call::Lookup);
        ready(Ok(self.report.clone()))
    }

    /// reuse the canonical report CSV serializer.
    fn campaign_report_csv(&mut self, report: &Self::Report) -> Result<String, Self::Error> {
        self.calls.push(Call::Csv);
        Ok(campaign_report_csv(report))
    }
}

/// extract one selected wire response.
fn selected<Error>(dispatch: AdReportWireDispatch<Error>) -> AdReportWireResponse {
    match dispatch {
        AdReportWireDispatch::Respond(response) => response,
        AdReportWireDispatch::Continue
        | AdReportWireDispatch::ForwardEffect { .. }
        | AdReportWireDispatch::ForwardParser(_) => panic!("expected report response"),
    }
}

/// poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("ad report fixture remained pending"),
    }
}

/// build one parsed object with the private fixture token.
const fn parsed_token() -> AdReportJsonStage<'static> {
    AdReportJsonStage::Parsed(AdReportParsedJsonBody::ObjectLike {
        token: AdReportTokenInput::String(TOKEN),
    })
}

/// select one source-shaped exact wire fixture.
fn fixture(name: &str) -> AdReportWireResponse {
    match name {
        "legacy-html" | "legacy-head" | "legacy-script" | "legacy-script-head" => {
            let (method, path) = match name {
                "legacy-head" => ("HEAD", "/"),
                "legacy-script" => ("GET", "/legacy-ad-report-redirect.js"),
                "legacy-script-head" => ("HEAD", "/legacy-ad-report-redirect.js"),
                _ => ("GET", "/"),
            };
            selected(
                dispatch_legacy_ad_report_wire(AdReportRequest {
                    hostname: "reports.santosa.family",
                    method,
                    path,
                })
                .unwrap(),
            )
        }
        "html" | "head" | "css" | "script" => {
            let (method, path) = match name {
                "head" => ("HEAD", "/"),
                "css" => ("GET", "/report.css"),
                "script" => ("GET", "/report.js"),
                _ => ("GET", "/"),
            };
            selected(
                dispatch_ad_report_static_wire(AdReportRequest {
                    hostname: "ferry.fyi",
                    method,
                    path,
                })
                .unwrap(),
            )
        }
        "data" | "data-missing" | "export" | "export-missing" | "rate" => {
            let mut effects = Effects::new();
            // missing fixtures conceal the share behind the same public response.
            if name.contains("missing") {
                effects.report = None;
            }
            // the limiter refusal stops before private headers and lookup.
            if name == "rate" {
                effects.quota = quota(true);
            }
            // export fixtures select the distinct plain-text or CSV route.
            let path = if name.starts_with("export") {
                "/report-export"
            } else {
                "/report-data"
            };
            selected(
                settle(dispatch_ad_report_post_wire(
                    AdReportRequest {
                        hostname: "ferry.fyi",
                        method: "POST",
                        path,
                    },
                    parsed_token(),
                    &mut effects,
                ))
                .unwrap(),
            )
        }
        _ => panic!("unknown ad report fixture"),
    }
}

/// hex-encode exact response bytes without an external dependency.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // preserve every response byte in transmission order.
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// project one buffered response into the differential protocol.
fn row(name: &str, method: &str, response: &AdReportWireResponse) -> String {
    let plan = response.plan(method, Freshness::default());
    let content_length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => "-".into(),
    };
    let private = response.metadata.private;
    [
        name.into(),
        plan.status.to_string(),
        private.map_or("-", |value| value.cache_control).into(),
        private.map_or("-", |value| value.cdn_cache_control).into(),
        private.map_or("-", |value| value.surrogate_control).into(),
        private
            .map_or("-", |value| value.content_security_policy)
            .into(),
        private.map_or("-", |value| value.referrer_policy).into(),
        private.map_or("-", |value| value.x_robots_tag).into(),
        response
            .metadata
            .rate_limit
            .as_deref()
            .unwrap_or("-")
            .into(),
        response
            .metadata
            .rate_limit_policy
            .as_deref()
            .unwrap_or("-")
            .into(),
        response
            .metadata
            .retry_after_seconds
            .map_or_else(|| "-".into(), |value| value.to_string()),
        response.metadata.content_disposition.unwrap_or("-").into(),
        response.metadata.content_type.into(),
        content_length,
        plan.etag.as_deref().unwrap_or("-").into(),
        plan.body.map_or_else(String::new, hex),
    ]
    .join("\t")
}

#[test]
fn actual_controller_rows_preserve_bytes_order_and_metadata() {
    println!("ad report route oracle begin");
    // emit each controller state in stable source order.
    for (name, method) in [
        ("legacy-html", "GET"),
        ("legacy-head", "HEAD"),
        ("legacy-script", "GET"),
        ("legacy-script-head", "HEAD"),
        ("html", "GET"),
        ("head", "HEAD"),
        ("css", "GET"),
        ("script", "GET"),
        ("data", "POST"),
        ("data-missing", "POST"),
        ("export", "POST"),
        ("export-missing", "POST"),
        ("rate", "POST"),
    ] {
        let response = fixture(name);
        println!("{}", row(name, method, &response));
    }
    println!("ad report route oracle end");
}

#[test]
fn post_effect_order_stops_at_the_selected_boundary() {
    let mut data = Effects::new();
    settle(dispatch_ad_report_post_wire(
        AdReportRequest {
            hostname: "ferry.fyi",
            method: "POST",
            path: "/report-data",
        },
        parsed_token(),
        &mut data,
    ))
    .unwrap();
    assert_eq!(data.calls, [Call::Limit, Call::Lookup]);

    let mut export = Effects::new();
    settle(dispatch_ad_report_post_wire(
        AdReportRequest {
            hostname: "ferry.fyi",
            method: "POST",
            path: "/report-export",
        },
        parsed_token(),
        &mut export,
    ))
    .unwrap();
    assert_eq!(export.calls, [Call::Limit, Call::Lookup, Call::Csv]);

    let mut limited = Effects::new();
    limited.quota = quota(true);
    settle(dispatch_ad_report_post_wire(
        AdReportRequest {
            hostname: "ferry.fyi",
            method: "POST",
            path: "/report-data",
        },
        parsed_token(),
        &mut limited,
    ))
    .unwrap();
    assert_eq!(limited.calls, [Call::Limit]);
}

#[test]
fn head_suppresses_only_transmission_bytes() {
    let response = fixture("html");
    let get = response.plan("GET", Freshness::default());
    let head = response.plan("HEAD", Freshness::default());
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);
}

struct RetainedSource;

impl AdReportServiceEffects for RetainedSource {
    type Error = ();

    /// hash without retaining or exposing the raw token.
    fn hash_report_token(&mut self, token: &str) -> AdReportTokenHash {
        assert_eq!(token, TOKEN);
        AdReportTokenHash::from_sha256([7; 32])
    }

    /// conceal an inactive share after one digest-only lookup.
    fn find_active_share_campaign_id<'effect>(
        &'effect mut self,
        token_hash: AdReportTokenHash,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        assert_eq!(token_hash.as_bytes(), &[7; 32]);
        ready(Ok(None))
    }

    /// reject an unreachable campaign lookup.
    fn find_campaign<'effect>(
        &'effect mut self,
        _campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdCampaign>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// reject an unreachable daily aggregate lookup.
    fn list_campaign_daily_metrics_ascending<'effect>(
        &'effect mut self,
        _campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<StoredAdDailyMetrics>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

struct RetainedTerminal {
    observed: Arc<Mutex<bool>>,
}

impl AdReportTerminal<()> for RetainedTerminal {
    /// retain only completion class without a token field.
    fn retain_terminal(
        &mut self,
        result: &Result<Option<AdCampaignReport>, AdReportServiceError<()>>,
    ) {
        assert_eq!(result, &Ok(None));
        *self.observed.lock().unwrap() = true;
    }
}

struct RetainedOwner {
    observed: Arc<Mutex<bool>>,
}

impl AdReportTaskOwner for RetainedOwner {
    type Source = RetainedSource;
    type Terminal = RetainedTerminal;
    type Receipt = Pin<
        Box<dyn Future<Output = Result<Option<AdCampaignReport>, AdReportServiceError<()>>> + Send>,
    >;

    /// return one inert digest-only source.
    fn source(&self) -> Self::Source {
        RetainedSource
    }

    /// reserve token-free terminal evidence.
    fn terminal(&self) -> Self::Terminal {
        RetainedTerminal {
            observed: Arc::clone(&self.observed),
        }
    }

    /// retain the admitted operation independently of the response observer.
    fn issue(
        &self,
        operation: impl Future<Output = Result<Option<AdCampaignReport>, AdReportServiceError<()>>>
        + Send
        + 'static,
    ) -> Self::Receipt {
        Box::pin(operation)
    }
}

struct RetainedLimiter;

impl AdReportRateLimitOwner for RetainedLimiter {
    /// return one inert allowed observation.
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult {
        quota(false)
    }
}

#[test]
fn application_retains_resolution_without_terminal_token_access() {
    let observed = Arc::new(Mutex::new(false));
    let owner = RetainedOwner {
        observed: Arc::clone(&observed),
    };
    let mut application = AdReportApplicationEffects::new(owner, RetainedLimiter);
    let response = selected(
        settle(dispatch_ad_report_post_wire(
            AdReportRequest {
                hostname: "ferry.fyi",
                method: "POST",
                path: "/report-data",
            },
            parsed_token(),
            &mut application,
        ))
        .unwrap(),
    );
    assert_eq!(response.metadata.status, 404);
    assert!(*observed.lock().unwrap());
}
