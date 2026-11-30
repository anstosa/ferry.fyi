use std::{
    fmt::Write as _,
    future::{Future, ready},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        ad_report_application::AdReportTerminal,
        ad_report_service::{AdReportTokenHash, StoredAdCampaign, StoredAdDailyMetrics},
        ad_report_surface::{AdReportParsedJsonBody, AdReportTokenInput},
    },
    contract::generated_ads::AdCampaignReport,
    http::{
        ad_report_ingress::{
            AdReportIngressBodyBindError, AdReportIngressDecodedJson, AdReportJsonInput,
            AdReportPostPreparation,
        },
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{
            BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink,
            tests::{Event as SinkEvent, Sink},
        },
        early_policy::PeerTransport,
        framed_request_body::{BodyErrorOutput, BodyOutputReadiness, RequestBodyFrame},
        ingress_dispatch::{IngressRequest, dispatch_bound},
    },
};

const TOKEN: &str = "adr_terminal-fixture";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Trace {
    Parser,
    Limit,
    Hash,
    Share,
    Campaign,
    Terminal,
}

#[derive(Clone, Copy)]
enum SourceMode {
    Error,
    StaleCampaign,
    Never,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SourceError;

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
    failure: Option<AdReportJsonParserFailure>,
    trace: Arc<Mutex<Vec<Trace>>>,
}

impl AdReportIngressJsonParser for Parser {
    type Decoded<'body> = Decoded;

    /// decode only the one complete inert fixture representation.
    fn decode<'body>(
        &'body mut self,
        input: AdReportJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, AdReportJsonParserFailure> {
        assert_eq!(input.bytes, b"fixture-json");
        assert_eq!(input.charset, "utf-8");
        self.trace.lock().unwrap().push(Trace::Parser);
        match self.failure {
            Some(failure) => Err(failure),
            None => Ok(Decoded),
        }
    }
}

struct Source {
    mode: SourceMode,
    trace: Arc<Mutex<Vec<Trace>>>,
}

impl AdReportServiceEffects for Source {
    type Error = SourceError;

    /// hash only the inert prefixed token after parser and limiter admission.
    fn hash_report_token(&mut self, token: &str) -> AdReportTokenHash {
        assert_eq!(token, TOKEN);
        self.trace.lock().unwrap().push(Trace::Hash);
        AdReportTokenHash::from_sha256([7; 32])
    }

    /// return the configured source failure without physical storage.
    fn find_active_share_campaign_id<'effect>(
        &'effect mut self,
        token_hash: AdReportTokenHash,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        assert_eq!(token_hash.as_bytes(), &[7; 32]);
        self.trace.lock().unwrap().push(Trace::Share);
        match self.mode {
            SourceMode::Error => ready(Err(SourceError)),
            SourceMode::StaleCampaign => ready(Ok(Some("campaign-fixture".into()))),
            SourceMode::Never => panic!("blocked fixture reached report storage"),
        }
    }

    /// reject campaign reads because the source failure settles first.
    fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdCampaign>, Self::Error>> + Send + 'effect {
        match self.mode {
            SourceMode::StaleCampaign => {
                assert_eq!(campaign_id, "campaign-fixture");
                self.trace.lock().unwrap().push(Trace::Campaign);
                ready(Ok(None))
            }
            SourceMode::Error | SourceMode::Never => ready(Err(SourceError)),
        }
    }

    /// reject aggregate reads because the source failure settles first.
    fn list_campaign_daily_metrics_ascending<'effect>(
        &'effect mut self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Vec<StoredAdDailyMetrics>, Self::Error>> + Send + 'effect {
        ready(Err(SourceError))
    }
}

struct Terminal {
    trace: Arc<Mutex<Vec<Trace>>>,
}

impl AdReportTerminal<SourceError> for Terminal {
    /// retain only the terminal result class after the held source settles.
    fn retain_terminal(
        &mut self,
        _: &Result<Option<AdCampaignReport>, AdReportServiceError<SourceError>>,
    ) {
        self.trace.lock().unwrap().push(Trace::Terminal);
    }
}

struct Owner {
    mode: SourceMode,
    trace: Arc<Mutex<Vec<Trace>>>,
}

impl AdReportTaskOwner for Owner {
    type Source = Source;
    type Terminal = Terminal;
    type Receipt = Pin<
        Box<
            dyn Future<Output = Result<Option<AdCampaignReport>, AdReportServiceError<SourceError>>>
                + Send,
        >,
    >;

    /// return one inert source carrying only aggregate event evidence.
    fn source(&self) -> Self::Source {
        Source {
            mode: self.mode,
            trace: Arc::clone(&self.trace),
        }
    }

    /// reserve token-free terminal evidence.
    fn terminal(&self) -> Self::Terminal {
        Terminal {
            trace: Arc::clone(&self.trace),
        }
    }

    /// retain one immediately settling source-only operation.
    fn issue(
        &self,
        operation: impl Future<
            Output = Result<Option<AdCampaignReport>, AdReportServiceError<SourceError>>,
        > + Send
        + 'static,
    ) -> Self::Receipt {
        Box::pin(operation)
    }
}

struct Limiter {
    blocked: bool,
    trace: Arc<Mutex<Vec<Trace>>>,
}

impl AdReportRateLimitOwner for Limiter {
    /// return one inert draft-8 limiter observation.
    fn take_ad_report_rate_limit(&mut self) -> AdReportRateLimitResult {
        self.trace.lock().unwrap().push(Trace::Limit);
        AdReportRateLimitResult {
            blocked: self.blocked,
            rate_limit: format!(
                "\"ad-report-access\"; r={}; t=60",
                // blocked fixtures retain no remaining slot
                if self.blocked { 0 } else { 29 }
            ),
            rate_limit_policy: "\"ad-report-access\"; q=30; w=60; pk=:fixture:".into(),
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

/// Read one optional typed field from the inert report sink.
fn output_header(events: &[SinkEvent], name: BufferedHeaderName) -> Option<&str> {
    let values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            SinkEvent::Set(found, value) | SinkEvent::Append(found, value) if *found == name => {
                Some(value.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(values.len() <= 1, "duplicate {name:?}");
    values.first().copied()
}

/// Compare one production report error with the installed Node finalhandler row.
fn assert_report_error_wire_row(id: &str, sink: &Sink) {
    let row = include_str!("ad_report_error_wire_rows.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(found, _)| found == id))
        .unwrap_or_else(|| panic!("missing ad report oracle row {id}"));
    let columns: Vec<_> = row.split('\t').collect();
    let [
        _,
        status,
        body_hex,
        cache,
        cdn_cache,
        surrogate,
        robots,
        referrer,
        csp,
        nosniff,
        rate,
        policy,
        retry,
        content_type,
        content_length,
    ] = columns.as_slice()
    else {
        panic!("ad report oracle row schema changed")
    };
    assert_eq!(
        sink.events
            .iter()
            .filter_map(|event| match event {
                SinkEvent::Status(value) => Some(*value),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status.parse::<u16>().expect("oracle status")]
    );
    let bodies: Vec<_> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            SinkEvent::End(Some(value)) => {
                let mut encoded = String::with_capacity(value.len() * 2);
                // preserve every response byte without UTF-8 normalization
                for byte in value {
                    write!(&mut encoded, "{byte:02x}").expect("string writes cannot fail");
                }
                Some(encoded)
            }
            SinkEvent::End(None) => Some("-".into()),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [body_hex.to_string()]);
    // compare all reviewed prior middleware and finalhandler fields
    for (name, expected) in [
        (BufferedHeaderName::CacheControl, cache),
        (BufferedHeaderName::CdnCacheControl, cdn_cache),
        (BufferedHeaderName::SurrogateControl, surrogate),
        (BufferedHeaderName::XRobotsTag, robots),
        (BufferedHeaderName::ReferrerPolicy, referrer),
        (BufferedHeaderName::ContentSecurityPolicy, csp),
        (BufferedHeaderName::XContentTypeOptions, nosniff),
        (BufferedHeaderName::RateLimit, rate),
        (BufferedHeaderName::RateLimitPolicy, policy),
        (BufferedHeaderName::RetryAfter, retry),
        (BufferedHeaderName::ContentType, content_type),
        (BufferedHeaderName::ContentLength, content_length),
    ] {
        assert_eq!(output_header(&sink.events, name).unwrap_or("-"), *expected);
    }
}

/// seal one request through the actual top-level dispatcher.
fn ingress<'request>(
    method: &'request str,
    target: &'request str,
    hostname: Option<&'request str>,
) -> BoundIngress<'request> {
    ingress_with_production(false, method, target, hostname)
}

/// Seal one request with an explicit development or production error boundary.
fn ingress_with_production<'request>(
    production: bool,
    method: &'request str,
    target: &'request str,
    hostname: Option<&'request str>,
) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production,
        transport: PeerTransport::Direct { tls: production },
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

/// Complete one exact report representation with retained parser metadata.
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
    trace: Arc<Mutex<Vec<Trace>>>,
    blocked: bool,
    mode: SourceMode,
) -> AdReportApplicationEffects<Owner, Limiter> {
    AdReportApplicationEffects::new(
        Owner {
            mode,
            trace: Arc::clone(&trace),
        },
        Limiter { blocked, trace },
    )
}

#[derive(Default)]
struct RefuseSink {
    status_calls: usize,
}

impl BufferedResponseSink for RefuseSink {
    type Error = &'static str;

    /// fail at the first physical output operation.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        self.status_calls += 1;
        Err("output-refused")
    }

    /// reject unreachable header writes after the status refusal.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("refused sink received a header")
    }

    /// reject unreachable append writes after the status refusal.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("refused sink received an appended header")
    }

    /// reject unreachable vary writes after the status refusal.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("refused sink received vary")
    }

    /// reject unreachable removals after the status refusal.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("refused sink removed a header")
    }

    /// reject unreachable completion after the status refusal.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("refused sink ended a response")
    }
}

/// selected legacy and modern static routes write their source response exactly once.
#[test]
fn body_free_selection_writes_legacy_and_static_responses() {
    // exercise both body-free source routers through the same terminal
    for (method, target, hostname) in [
        (
            "HEAD",
            "/legacy-ad-report-redirect.js",
            Some("reports.santosa.family"),
        ),
        ("GET", "/ad-reports/report.css", None),
    ] {
        let selected = ingress(method, target, hostname);
        let mut sink = Sink::default();
        let result =
            execute_ad_report_ingress_terminal(&selected, Freshness::default(), &mut sink).unwrap();
        assert!(matches!(result, AdReportIngressTerminal::Responded));
        assert!(matches!(sink.events.first(), Some(SinkEvent::Status(200))));
        assert_eq!(
            sink.events
                .iter()
                .filter(|event| matches!(event, SinkEvent::End(_)))
                .count(),
            1
        );
    }
}

/// nonselected, automatic, and POST ownership remain held without physical output.
#[test]
fn ingress_terminal_preserves_every_unowned_selection() {
    let cases = [
        ("GET", "/healthz", Some("ferry.fyi"), "not-selected"),
        // a GET on the POST-only route falls through before the report mount
        ("GET", "/ad-reports/report-data", None, "not-selected"),
        ("OPTIONS", "/ad-reports/report-export", None, "automatic"),
        ("POST", "/ad-reports/report-data", None, "post"),
    ];
    // each held selection must remain distinguishable to its next owner
    for (method, target, hostname, expected) in cases {
        let selected = ingress(method, target, hostname);
        let mut sink = Sink::default();
        let result =
            execute_ad_report_ingress_terminal(&selected, Freshness::default(), &mut sink).unwrap();
        match (expected, result) {
            ("not-selected", AdReportIngressTerminal::NotSelected)
            | ("automatic", AdReportIngressTerminal::AutomaticOptions(_))
            | ("post", AdReportIngressTerminal::Post(_)) => {}
            _ => panic!("report selection changed custody for {method} {target}"),
        }
        assert!(sink.events.is_empty());
    }
}

/// the selected reader retains the same original ingress through clean EOF.
#[test]
fn post_terminal_retains_original_ingress_and_parser_custody() {
    let selected = ingress("POST", "/ad-reports/report-export", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report export must resolve")
    };
    let body = accepted(route);
    assert!(std::ptr::eq(body.ingress(), &selected));
}

/// transport interruption retains the selected ingress without opening the JSON owner.
#[test]
fn interrupted_report_reader_retains_selected_ingress() {
    let selected = ingress("POST", "/ad-reports/report-export", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report export must resolve")
    };
    let AdReportPostPreparation::Read(reader) = route
        .prepare_body(
            BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::Decimal(12),
                coding: ContentCoding::Identity,
            },
            |_| -> Result<IdentityFixture, DecodeFailure> {
                panic!("identity body needs no codec")
            },
        )
        .unwrap()
    else {
        panic!("report input must retain its reader")
    };
    let failure = reader.interrupted();
    assert!(std::ptr::eq(failure.ingress(), &selected));
    assert!(matches!(
        failure.error(),
        AdReportIngressBodyBindError::Read(_)
    ));
}

/// Production parser refusals await drain while framing and development stay held.
#[test]
fn production_body_failure_waits_for_drain_and_retains_other_owners() {
    let selected =
        ingress_with_production(true, "POST", "/ad-reports/report-export", Some("ferry.fyi"));
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("production report export must resolve")
    };
    let AdReportPostPreparation::Read(reader) = route
        .prepare_body(
            BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::Absent,
                coding: ContentCoding::Identity,
            },
            |_| -> Result<IdentityFixture, DecodeFailure> {
                panic!("identity overflow constructed codec")
            },
        )
        .unwrap()
    else {
        panic!("chunked report input must retain its reader")
    };
    let bytes = vec![b' '; 4_097];
    let failure = match reader.frame(RequestBodyFrame::Data(&bytes)) {
        Err(failure) => failure,
        Ok(_) => panic!("report overflow retained a live reader"),
    };
    let mut sink = Sink::default();
    let BodyErrorOutput::AwaitDrain(failure) = failure
        .settle(BodyOutputReadiness::DrainRequired, &mut sink)
        .unwrap()
    else {
        panic!("production parser refusal did not wait for drain")
    };
    assert!(sink.events.is_empty());
    assert!(matches!(
        failure
            .settle(BodyOutputReadiness::Drained, &mut sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert!(matches!(sink.events.first(), Some(SinkEvent::Status(413))));
    assert_report_error_wire_row("chunked-over-limit", &sink);

    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("production report export must remain selected")
    };
    let AdReportPostPreparation::Read(reader) = route
        .prepare_body(
            BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::Decimal(1),
                coding: ContentCoding::Identity,
            },
            |_| -> Result<IdentityFixture, DecodeFailure> {
                panic!("identity framing fixture constructed codec")
            },
        )
        .unwrap()
    else {
        panic!("fixed report input must retain its reader")
    };
    let failure = match reader.frame(RequestBodyFrame::Data(b"{}")) {
        Err(failure) => failure,
        Ok(_) => panic!("malformed frame retained a live reader"),
    };
    let mut framing_sink = Sink::default();
    assert!(matches!(
        failure
            .settle(BodyOutputReadiness::Drained, &mut framing_sink)
            .unwrap(),
        BodyErrorOutput::Handoff(_)
    ));
    assert!(framing_sink.events.is_empty());

    let development = ingress("POST", "/ad-reports/report-export", Some("ferry.fyi"));
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&development) else {
        panic!("development report export must resolve")
    };
    let failure = match route.prepare_body::<IdentityFixture>(
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(4_097),
            coding: ContentCoding::Identity,
        },
        |_| panic!("declared refusal constructed codec"),
    ) {
        Err(failure) => failure,
        Ok(_) => panic!("declared overflow did not refuse"),
    };
    let mut development_sink = Sink::default();
    assert!(matches!(
        failure
            .settle(BodyOutputReadiness::Drained, &mut development_sink)
            .unwrap(),
        BodyErrorOutput::Handoff(_)
    ));
    assert!(development_sink.events.is_empty());

    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("production report export must remain selected")
    };
    let failure = match route.prepare_body::<IdentityFixture>(
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(4_097),
            coding: ContentCoding::Identity,
        },
        |_| panic!("declared refusal constructed codec"),
    ) {
        Err(failure) => failure,
        Ok(_) => panic!("declared overflow did not refuse"),
    };
    let mut declared_sink = Sink::default();
    assert!(matches!(
        failure
            .settle(BodyOutputReadiness::Drained, &mut declared_sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_report_error_wire_row("declared-over-limit", &declared_sink);

    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("production report export must remain selected")
    };
    let failure = match route.prepare_body::<IdentityFixture>(
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: Some("us-ascii"),
            declared: DeclaredLength::Decimal(2),
            coding: ContentCoding::Identity,
        },
        |_| panic!("charset refusal constructed codec"),
    ) {
        Err(failure) => failure,
        Ok(_) => panic!("unsupported charset did not refuse"),
    };
    let mut charset_sink = Sink::default();
    assert!(matches!(
        failure
            .settle(BodyOutputReadiness::Drained, &mut charset_sink)
            .unwrap(),
        BodyErrorOutput::Written
    ));
    assert_report_error_wire_row("unsupported-charset", &charset_sink);

    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("production report export must remain selected")
    };
    let failure = match route.prepare_body::<IdentityFixture>(
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(4_097),
            coding: ContentCoding::Identity,
        },
        |_| panic!("declared refusal constructed codec"),
    ) {
        Err(failure) => failure,
        Ok(_) => panic!("declared overflow did not refuse"),
    };
    let mut unavailable_sink = Sink::default();
    assert!(matches!(
        failure
            .settle(BodyOutputReadiness::TransportUnowned, &mut unavailable_sink)
            .unwrap(),
        BodyErrorOutput::TransportUnowned
    ));
    assert!(unavailable_sink.events.is_empty());
}

/// parser rejection remains typed and stops before limiter, source, or output effects.
#[test]
fn post_terminal_forwards_parser_custody_without_replay() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-export", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report export must resolve")
    };
    let body = accepted(route);
    let mut parser = Parser {
        failure: Some(AdReportJsonParserFailure::InvalidJson),
        trace: Arc::clone(&trace),
    };
    let mut effects = application(Arc::clone(&trace), false, SourceMode::Never);
    let mut sink = Sink::default();
    let terminal = settle(execute_ad_report_post_terminal(
        body,
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut effects,
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        terminal,
        AdReportWireTerminal::ForwardParser(AdReportJsonParserFailure::InvalidJson)
    ));
    assert_eq!(&*trace.lock().unwrap(), &[Trace::Parser]);
    assert!(sink.events.is_empty());
}

/// Production parser failures use outer HTML without report-private fields.
#[test]
fn production_parser_failure_writes_outer_html_without_private_rate() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let selected =
        ingress_with_production(true, "POST", "/ad-reports/report-export", Some("ferry.fyi"));
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("production report export must resolve")
    };
    let body = accepted(route);
    let mut parser = Parser {
        failure: Some(AdReportJsonParserFailure::InvalidJson),
        trace: Arc::clone(&trace),
    };
    let mut effects = application(Arc::clone(&trace), false, SourceMode::Never);
    let mut sink = Sink::default();
    let terminal = settle(execute_ad_report_post_terminal(
        body,
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut effects,
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(terminal, AdReportWireTerminal::Responded));
    assert_eq!(&*trace.lock().unwrap(), &[Trace::Parser]);
    assert!(matches!(sink.events.first(), Some(SinkEvent::Status(400))));
    assert!(sink.events.iter().all(|event| !matches!(
        event,
        SinkEvent::Set(
            BufferedHeaderName::CacheControl
                | BufferedHeaderName::CdnCacheControl
                | BufferedHeaderName::SurrogateControl
                | BufferedHeaderName::XRobotsTag,
            _
        ) | SinkEvent::Append(
            BufferedHeaderName::RateLimit | BufferedHeaderName::RateLimitPolicy,
            _
        )
    )));
    assert!(sink.events.contains(&SinkEvent::Set(
        BufferedHeaderName::ContentType,
        "text/html; charset=utf-8".into(),
    )));
    assert_report_error_wire_row("malformed-syntax", &sink);
}

/// source failure retains the exact effect error and settled route policy without output.
#[test]
fn post_terminal_forwards_effect_custody_without_replay() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-data", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report data must resolve")
    };
    let body = accepted(route);
    let mut parser = Parser {
        failure: None,
        trace: Arc::clone(&trace),
    };
    let mut effects = application(Arc::clone(&trace), false, SourceMode::Error);
    let mut sink = Sink::default();
    let terminal = settle(execute_ad_report_post_terminal(
        body,
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut effects,
        &mut sink,
    ))
    .unwrap();
    let AdReportWireTerminal::ForwardEffect {
        error,
        private,
        rate_limit,
    } = terminal
    else {
        panic!("source failure lost effect custody")
    };
    assert!(matches!(error, AdReportServiceError::Effect(SourceError)));
    assert_eq!(private.cache_control, "no-store");
    assert!(!rate_limit.blocked);
    assert_eq!(
        &*trace.lock().unwrap(),
        &[
            Trace::Parser,
            Trace::Limit,
            Trace::Hash,
            Trace::Share,
            Trace::Terminal,
        ]
    );
    assert!(sink.events.is_empty());
}

/// A known production campaign miss preserves private and limiter headers on 404.
#[test]
fn production_campaign_not_found_keeps_private_rate_on_outer_404() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let selected =
        ingress_with_production(true, "POST", "/ad-reports/report-data", Some("ferry.fyi"));
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("production report data must resolve")
    };
    let body = accepted(route);
    let mut parser = Parser {
        failure: None,
        trace: Arc::clone(&trace),
    };
    let mut effects = application(Arc::clone(&trace), false, SourceMode::StaleCampaign);
    let mut sink = Sink::default();
    let terminal = settle(execute_ad_report_post_terminal(
        body,
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut effects,
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(terminal, AdReportWireTerminal::Responded));
    assert_eq!(
        &*trace.lock().unwrap(),
        &[
            Trace::Parser,
            Trace::Limit,
            Trace::Hash,
            Trace::Share,
            Trace::Campaign,
            Trace::Terminal,
        ]
    );
    assert!(matches!(sink.events.first(), Some(SinkEvent::Status(404))));
    for name in [
        BufferedHeaderName::CacheControl,
        BufferedHeaderName::CdnCacheControl,
        BufferedHeaderName::SurrogateControl,
    ] {
        assert!(
            sink.events
                .contains(&SinkEvent::Set(name, "no-store".into()))
        );
    }
    assert!(sink.events.contains(&SinkEvent::Set(
        BufferedHeaderName::XRobotsTag,
        "noindex, noarchive, nofollow".into(),
    )));
    assert!(sink.events.contains(&SinkEvent::Append(
        BufferedHeaderName::RateLimit,
        "\"ad-report-access\"; r=29; t=60".into(),
    )));
    assert!(sink.events.contains(&SinkEvent::Append(
        BufferedHeaderName::RateLimitPolicy,
        "\"ad-report-access\"; q=30; w=60; pk=:fixture:".into(),
    )));
    assert_report_error_wire_row("campaign-not-found", &sink);
}

/// output refusal occurs after one limiter refusal and never replays parser or limiter effects.
#[test]
fn post_terminal_reports_output_failure_once() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let selected = ingress("POST", "/ad-reports/report-data", None);
    let AdReportIngressResolution::Post(route) = resolve_ad_report_ingress(&selected) else {
        panic!("report data must resolve")
    };
    let body = accepted(route);
    let mut parser = Parser {
        failure: None,
        trace: Arc::clone(&trace),
    };
    let mut effects = application(Arc::clone(&trace), true, SourceMode::Never);
    let mut sink = RefuseSink::default();
    let result = settle(execute_ad_report_post_terminal(
        body,
        BodyOutputReadiness::Drained.drained().unwrap(),
        &mut parser,
        &mut effects,
        &mut sink,
    ));
    assert!(matches!(
        result,
        Err(AdReportTerminalError::Output("output-refused"))
    ));
    assert_eq!(&*trace.lock().unwrap(), &[Trace::Parser, Trace::Limit]);
    assert_eq!(sink.status_calls, 1);
}

/// explicit wire fallthrough remains held and performs no physical output.
#[test]
fn wire_continue_remains_held_without_output() {
    let selected = ingress("GET", "/ad-reports/report.js", None);
    let mut sink = Sink::default();
    let terminal = write_ad_report_wire_terminal::<SourceError, _>(
        &selected,
        AdReportWireDispatch::Continue,
        Freshness::default(),
        &mut sink,
    )
    .unwrap();
    assert!(matches!(terminal, AdReportWireTerminal::Continue));
    assert!(sink.events.is_empty());
}
