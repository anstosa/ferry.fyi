use std::{
    future::{Future, ready},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        ad_report_application::{AdReportRateLimitOwner, AdReportTerminal},
        ad_report_route_wire::AdReportWireResponse,
        ad_report_service::{
            AdReportServiceEffects, AdReportTokenHash, StoredAdCampaign, StoredAdDailyMetrics,
        },
        ad_report_surface::{AdReportParsedJsonBody, AdReportRateLimitResult, AdReportTokenInput},
    },
    contract::generated_ads::{AdCampaignReport, AdSlotId},
};

use super::super::{
    body_decode_stream::DecodedChunks,
    body_policy::DeclaredLength,
    early_policy::PeerTransport,
    ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
};
use super::*;

const TOKEN: &str = "adr_fixture-only";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Event {
    Parser,
    Limit,
    Hash,
    Share,
    Campaign,
    Daily,
    Terminal,
}

struct Decoded;

impl AdReportIngressDecodedJson for Decoded {
    /// project one inert token shape without exposing it to the limiter owner.
    fn parsed_body(&self) -> AdReportParsedJsonBody<'_> {
        AdReportParsedJsonBody::ObjectLike {
            token: AdReportTokenInput::String(TOKEN),
        }
    }
}

struct Parser {
    events: Arc<Mutex<Vec<Event>>>,
    failure: Option<AdReportJsonParserFailure>,
}

impl AdReportIngressJsonParser for Parser {
    type Decoded<'body> = Decoded;

    /// decode only the one complete inert fixture representation.
    fn decode<'body>(
        &'body mut self,
        input: AdReportJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, AdReportJsonParserFailure> {
        self.events.lock().unwrap().push(Event::Parser);
        assert_eq!(input.bytes, b"fixture-json");
        assert_eq!(input.charset, "utf-8");
        match self.failure {
            Some(failure) => Err(failure),
            None => Ok(Decoded),
        }
    }
}

struct CharsetParser {
    events: Arc<Mutex<Vec<Event>>>,
}

struct EmptyDecoded;

impl AdReportIngressDecodedJson for EmptyDecoded {
    /// project the actual empty utf-16 object without a report token
    fn parsed_body(&self) -> AdReportParsedJsonBody<'_> {
        AdReportParsedJsonBody::ObjectLike {
            token: AdReportTokenInput::Other,
        }
    }
}

impl AdReportIngressJsonParser for CharsetParser {
    type Decoded<'body> = EmptyDecoded;

    /// Observe the original UTF-16 label beside its undecoded fixture bytes.
    fn decode<'body>(
        &'body mut self,
        input: AdReportJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, AdReportJsonParserFailure> {
        self.events.lock().unwrap().push(Event::Parser);
        assert_eq!(input.bytes, b"{\0}\0");
        assert!(input.charset.eq_ignore_ascii_case("utf-16le"));
        Ok(EmptyDecoded)
    }
}

struct Source {
    active: bool,
    events: Arc<Mutex<Vec<Event>>>,
}

impl AdReportServiceEffects for Source {
    type Error = ();

    /// hash only the inert prefixed token after parser and limiter admission.
    fn hash_report_token(&mut self, token: &str) -> AdReportTokenHash {
        assert_eq!(token, TOKEN);
        self.events.lock().unwrap().push(Event::Hash);
        AdReportTokenHash::from_sha256([7; 32])
    }

    /// return one configured inert share result without physical storage.
    fn find_active_share_campaign_id<'effect>(
        &'effect mut self,
        token_hash: AdReportTokenHash,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        assert_eq!(token_hash.as_bytes(), &[7; 32]);
        self.events.lock().unwrap().push(Event::Share);
        ready(Ok(self.active.then(|| "campaign-fixture".to_owned())))
    }

    /// return one fixed campaign only for the active fixture.
    fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdCampaign>, Self::Error>> + Send + 'effect {
        assert!(self.active);
        assert_eq!(campaign_id, "campaign-fixture");
        self.events.lock().unwrap().push(Event::Campaign);
        ready(Ok(Some(StoredAdCampaign {
            advertiser_name: "fixture advertiser".into(),
            arrival_terminal_id: Some("7".into()),
            body: "fixture body".into(),
            departure_terminal_id: Some("3".into()),
            ended_early_at_iso: None,
            ends_at_iso: "2026-09-01T07:00:00.000Z".into(),
            headline: "fixture headline".into(),
            id: "campaign-fixture".into(),
            placement_key: "schedule--3--7".into(),
            report_name: "fixture report".into(),
            slot: AdSlotId::Schedule,
            starts_at_iso: "2026-08-05T07:00:00.000Z".into(),
            target_url: "https://example.invalid/fixture".into(),
        })))
    }

    /// return one fixed aggregate only for the active fixture.
    fn list_campaign_daily_metrics_ascending<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<StoredAdDailyMetrics>, Self::Error>> + Send + 'effect {
        assert!(self.active);
        assert_eq!(campaign_id, "campaign-fixture");
        self.events.lock().unwrap().push(Event::Daily);
        ready(Ok(vec![StoredAdDailyMetrics {
            business_date: "2026-08-05".into(),
            click_count: Some("7".into()),
            opportunity_count: Some("123".into()),
            served_count: Some("229".into()),
            viewable_count: Some("183".into()),
        }]))
    }
}

struct Terminal {
    events: Arc<Mutex<Vec<Event>>>,
}

impl AdReportTerminal<()> for Terminal {
    /// record only the completed not-found class.
    fn retain_terminal(
        &mut self,
        result: &Result<
            Option<AdCampaignReport>,
            crate::api::ad_report_service::AdReportServiceError<()>,
        >,
    ) {
        assert!(result.is_ok());
        self.events.lock().unwrap().push(Event::Terminal);
    }
}

struct Owner {
    active: bool,
    events: Arc<Mutex<Vec<Event>>>,
}

impl AdReportTaskOwner for Owner {
    type Source = Source;
    type Terminal = Terminal;
    type Receipt = Pin<
        Box<
            dyn Future<
                    Output = Result<
                        Option<AdCampaignReport>,
                        crate::api::ad_report_service::AdReportServiceError<()>,
                    >,
                > + Send,
        >,
    >;

    /// return one inert source carrying only aggregate event evidence.
    fn source(&self) -> Self::Source {
        Source {
            active: self.active,
            events: Arc::clone(&self.events),
        }
    }

    /// reserve one token-free terminal observer.
    fn terminal(&self) -> Self::Terminal {
        Terminal {
            events: Arc::clone(&self.events),
        }
    }

    /// retain one immediately settling source-only operation.
    fn issue(
        &self,
        operation: impl Future<
            Output = Result<
                Option<AdCampaignReport>,
                crate::api::ad_report_service::AdReportServiceError<()>,
            >,
        > + Send
        + 'static,
    ) -> Self::Receipt {
        Box::pin(operation)
    }
}

struct Limiter {
    events: Arc<Mutex<Vec<Event>>>,
    blocked: bool,
}

impl AdReportRateLimitOwner for Limiter {
    /// return one inert draft-8 limiter observation.
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult {
        self.events.lock().unwrap().push(Event::Limit);
        AdReportRateLimitResult {
            blocked: self.blocked,
            rate_limit: format!(
                "\"ad-report-access\"; r={}; t=60",
                // blocked fixtures retain no remaining slot
                if self.blocked { 0 } else { 29 }
            ),
            rate_limit_policy: "\"ad-report-access\"; q=30; w=60; pk=:Zml4dHVyZQ=:".into(),
            retry_after_seconds: self.blocked.then_some(60),
        }
    }
}

/// settle one immediately ready source-only future.
fn settle<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = Pin::from(Box::new(future));
    // no fixture performs physical or delayed work
    match future.as_mut().poll(&mut context) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("closed fixture future must settle immediately"),
    }
}

/// seal one request through the actual top-level dispatcher.
fn ingress<'request>(
    method: &'request str,
    target: &'request str,
    hostname: Option<&'request str>,
) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname,
    })
}

/// identity bodies must never instantiate a compression decoder.
struct IdentityFixture;

impl BodyDecoder for IdentityFixture {
    /// reject unexpected codec work in this identity fixture.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a codec")
    }

    /// identity bodies finish without a codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a codec")
    }
}

/// retain one complete representation through the route-owned framed reader.
fn accepted<'head, 'request>(
    route: AdReportPostIngressRoute<'head, 'request>,
) -> BoundAdReportPost<'head, 'request> {
    accepted_input(route, b"fixture-json", None, DeclaredLength::Decimal(12))
}

/// Retain one exact representation and its parser charset metadata.
fn accepted_input<'head, 'request>(
    route: AdReportPostIngressRoute<'head, 'request>,
    bytes: &[u8],
    charset: Option<&'request str>,
    declared: DeclaredLength,
) -> BoundAdReportPost<'head, 'request> {
    let AdReportPostPreparation::Read(reader) = route
        .prepare_body(
            BodyMeta {
                has_body: true,
                application_json: true,
                charset,
                declared,
                coding: ContentCoding::Identity,
            },
            |_| -> Result<IdentityFixture, DecodeFailure> {
                panic!("identity body needs no codec")
            },
        )
        .unwrap()
    else {
        panic!("report fixture body must be admitted")
    };
    let reader = reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
    reader.end().unwrap()
}

/// build one actual application owner with no physical effects.
fn application(
    events: Arc<Mutex<Vec<Event>>>,
    blocked: bool,
    active: bool,
) -> AdReportApplicationEffects<Owner, Limiter> {
    AdReportApplicationEffects::new(
        Owner {
            active,
            events: Arc::clone(&events),
        },
        Limiter { events, blocked },
    )
}

/// extract one selected wire response without accepting a nonterminal handoff.
fn response<E>(dispatch: AdReportWireDispatch<E>) -> AdReportWireResponse {
    match dispatch {
        AdReportWireDispatch::Respond(response) => response,
        AdReportWireDispatch::Continue
        | AdReportWireDispatch::ForwardEffect { .. }
        | AdReportWireDispatch::ForwardParser(_) => panic!("fixture expected a wire response"),
    }
}

/// earlier terminals and unrelated mounts remain completely untouched.
#[test]
fn declines_nonowned_mounts() {
    // inspect only requests owned by earlier or later top-level mounts
    for (method, target) in [
        ("GET", "/healthz"),
        ("POST", "/api/ads/exposures"),
        ("GET", "/missing"),
    ] {
        let selected = ingress(method, target, Some("ferry.fyi"));
        assert!(matches!(
            resolve_ad_report_ingress(&selected),
            AdReportIngressResolution::NotSelected
        ));
    }
}

/// legacy aliases execute the actual private static owner and require its hostname.
#[test]
fn legacy_routes_keep_hostname_and_static_wire_policy() {
    let selected = ingress(
        "HEAD",
        "/LEGACY-AD-REPORT-REDIRECT.JS/?source=old",
        Some("REPORTS.SANTOSA.FAMILY"),
    );
    let AdReportIngressResolution::Legacy(route) = resolve_ad_report_ingress(&selected) else {
        panic!("legacy report route must resolve")
    };
    let response = response(route.execute().unwrap());
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        response.metadata.content_type,
        "application/javascript; charset=utf-8"
    );
    assert!(!response.representation().is_empty());
    assert_eq!(response.plan("HEAD", Default::default()).body, None);

    let missing = ingress("GET", "/", None);
    assert!(!matches!(
        resolve_ad_report_ingress(&missing),
        AdReportIngressResolution::Legacy(_)
    ));
}

/// modern GET and HEAD aliases execute the actual static wire owner without JSON effects.
#[test]
fn modern_static_routes_preserve_get_and_head_representations() {
    // cover every modern static representation family and implicit head
    for (method, target, content_type) in [
        ("GET", "/AD-REPORTS/", "text/html; charset=utf-8"),
        (
            "HEAD",
            "/ad-reports/report.css?cache=1",
            "text/css; charset=utf-8",
        ),
        (
            "GET",
            "/ad-reports/report.js/",
            "application/javascript; charset=utf-8",
        ),
    ] {
        let selected = ingress(method, target, None);
        let AdReportIngressResolution::Static(route) = resolve_ad_report_ingress(&selected) else {
            panic!("modern static route must resolve")
        };
        let response = response(route.execute().unwrap());
        assert_eq!(response.metadata.content_type, content_type);
        assert!(!response.representation().is_empty());
        assert_eq!(
            response.plan(method, Default::default()).body.is_none(),
            method == "HEAD"
        );
    }
}

/// automatic OPTIONS remains a typed handoff and never invokes a report handler.
#[test]
fn automatic_options_stays_with_the_router_runtime() {
    // retain automatic options for both top-level report mount families
    for (target, hostname) in [
        ("/", Some("reports.santosa.family")),
        ("/ad-reports/report-export", None),
    ] {
        let selected = ingress("OPTIONS", target, hostname);
        let AdReportIngressResolution::AutomaticOptions(options) =
            resolve_ad_report_ingress(&selected)
        else {
            panic!("automatic options must stay held")
        };
        assert_eq!(options.ingress().request().target, target);
    }
}

/// accepted JSON flows parser, actual limiter, token-private lookup, and wire response in order.
#[test]
fn post_data_uses_retained_body_application_and_wire_owners() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/AD-REPORTS/REPORT-DATA/?source=fixture", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report data must resolve")
    };
    assert_eq!(route.kind(), AdReportIngressRouteKind::ReportData);
    let body = accepted(route);
    let mut parser = Parser {
        events: Arc::clone(&events),
        failure: None,
    };
    let mut effects = application(Arc::clone(&events), false, true);
    let dispatch = settle(body.execute(&mut parser, &mut effects)).unwrap();
    let response = response(dispatch);
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        response.metadata.content_type,
        "application/json; charset=utf-8"
    );
    assert_eq!(
        &*events.lock().unwrap(),
        &[
            Event::Parser,
            Event::Limit,
            Event::Hash,
            Event::Share,
            Event::Campaign,
            Event::Daily,
            Event::Terminal,
        ]
    );
}

/// successful export uses the same application owner and canonical csv response policy.
#[test]
fn post_export_uses_canonical_csv_wire_policy() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-export", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report export must resolve")
    };
    assert_eq!(route.kind(), AdReportIngressRouteKind::ReportExport);
    let body = accepted(route);
    let mut parser = Parser {
        events: Arc::clone(&events),
        failure: None,
    };
    let mut effects = application(Arc::clone(&events), false, true);
    let response = response(settle(body.execute(&mut parser, &mut effects)).unwrap());
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.content_type, "text/csv; charset=utf-8");
    assert_eq!(
        response.metadata.content_disposition,
        Some("attachment; filename=ferry-fyi-campaign-report.csv")
    );
    assert_eq!(
        response.representation(),
        b"\"date\",\"placement\",\"opportunities\",\"served\",\"viewable\",\"clicks\"\n\"2026-08-05\",\"schedule--3--7\",\"123\",\"229\",\"183\",\"7\""
    );
    assert_eq!(
        &*events.lock().unwrap(),
        &[
            Event::Parser,
            Event::Limit,
            Event::Hash,
            Event::Share,
            Event::Campaign,
            Event::Daily,
            Event::Terminal,
        ]
    );
}

/// parser rejection forwards before the limiter and private report application.
#[test]
fn parser_rejection_stops_before_limiter_and_lookup() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-export", Some("ferry.fyi"));
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report export must resolve")
    };
    let body = accepted(route);
    let mut parser = Parser {
        events: Arc::clone(&events),
        failure: Some(AdReportJsonParserFailure::InvalidJson),
    };
    let mut effects = application(Arc::clone(&events), false, false);
    let AdReportWireDispatch::ForwardParser(failure) =
        settle(body.execute(&mut parser, &mut effects)).unwrap()
    else {
        panic!("parser rejection must stay nonterminal")
    };
    assert_eq!(failure, AdReportJsonParserFailure::InvalidJson);
    assert_eq!(&*events.lock().unwrap(), &[Event::Parser]);
}

/// parser fallthrough remains route-bound and reaches the actual export 404 policy.
#[test]
fn parser_fallthrough_uses_actual_export_policy() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-export", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report export must resolve")
    };
    let AdReportPostPreparation::Complete(body) = route
        .prepare_body(
            BodyMeta {
                has_body: false,
                application_json: false,
                charset: None,
                declared: DeclaredLength::Absent,
                coding: ContentCoding::Identity,
            },
            |_| -> Result<IdentityFixture, DecodeFailure> {
                panic!("unselected body needs no codec")
            },
        )
        .unwrap()
    else {
        panic!("unselected parser remains bound")
    };
    let mut parser = Parser {
        events: Arc::clone(&events),
        failure: None,
    };
    let mut effects = application(Arc::clone(&events), false, false);
    let dispatch = settle(body.execute(&mut parser, &mut effects)).unwrap();
    let response = response(dispatch);
    assert_eq!(response.metadata.status, 404);
    assert_eq!(response.metadata.content_type, "text/plain; charset=utf-8");
    assert_eq!(response.representation(), b"Not found");
    assert_eq!(&*events.lock().unwrap(), &[Event::Limit]);
}

/// Empty UTF-8 skips decoding while UTF-16 keeps its sealed parser label.
#[test]
fn empty_utf8_skips_decoder_while_utf16_preserves_charset() {
    // implicit and explicit UTF-8 share Express's empty-object behavior
    for charset in [None, Some("UTF-8")] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let selected = ingress("POST", "/ad-reports/report-data", None);
        let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
            panic!("empty report data must resolve")
        };
        let body = accepted_input(route, b"", charset, DeclaredLength::Decimal(0));
        let mut parser = Parser {
            events: Arc::clone(&events),
            failure: None,
        };
        let mut effects = application(Arc::clone(&events), false, false);
        let response = response(settle(body.execute(&mut parser, &mut effects)).unwrap());
        assert_eq!(response.metadata.status, 404);
        // an empty object reaches the handler but never token hashing or database work
        assert_eq!(&*events.lock().unwrap(), &[Event::Limit, Event::Terminal]);
    }

    let events = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-data", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("UTF-16 report data must resolve")
    };
    let body = accepted_input(
        route,
        b"{\0}\0",
        Some("UTF-16LE"),
        DeclaredLength::Decimal(4),
    );
    let mut parser = CharsetParser {
        events: Arc::clone(&events),
    };
    let mut effects = application(Arc::clone(&events), false, false);
    let response = response(settle(body.execute(&mut parser, &mut effects)).unwrap());
    assert_eq!(response.metadata.status, 404);
    assert_eq!(
        &*events.lock().unwrap(),
        &[Event::Parser, Event::Limit, Event::Terminal]
    );
}

/// the actual limiter refusal stops before token resolution and omits private headers.
#[test]
fn limiter_refusal_stops_before_token_lookup() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-data", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report data must resolve")
    };
    let body = accepted(route);
    let mut parser = Parser {
        events: Arc::clone(&events),
        failure: None,
    };
    let mut effects = application(Arc::clone(&events), true, false);
    let dispatch = settle(body.execute(&mut parser, &mut effects)).unwrap();
    let response = response(dispatch);
    assert_eq!(response.metadata.status, 429);
    assert_eq!(response.metadata.private, None);
    assert_eq!(&*events.lock().unwrap(), &[Event::Parser, Event::Limit]);
}
