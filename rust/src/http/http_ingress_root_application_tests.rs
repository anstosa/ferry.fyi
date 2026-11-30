use super::*;
use crate::http::{
    ad_report_ingress::{AdReportIngressRouteKind, AdReportPostPreparation},
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink, production_security_suffix},
    },
    early_policy::PeerTransport,
    framed_request_body::{BodyErrorOutput, BodyOutputReadiness},
    freshness::Freshness,
    http_security::HttpSecurityPolicy,
};

/// Bind one normal fixture head to a direct trusted transport without a listener.
fn request(
    method: &'static str,
    target: &'static str,
    tls: bool,
    authority: Option<&'static str>,
) -> IngressRequest<'static> {
    IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls },
        method,
        target,
        authority,
        hostname: authority,
    }
}

/// Immediate probe, global redirect and legacy report routes terminate in original precedence.
#[test]
fn writes_immediate_source_terminals_once() {
    let ready = ReadinessCoordinator::new();
    // the health probe wins even on HTTP, while ordinary HTTP receives the global redirect
    for (head, status) in [
        (request("GET", "/healthz", false, Some("ferry.fyi")), 200),
        (
            request("GET", "/api/terminals", false, Some("ferry.fyi")),
            301,
        ),
        (
            request(
                "GET",
                "/legacy-ad-report-redirect.js",
                true,
                Some("reports.santosa.family"),
            ),
            200,
        ),
        (
            request("GET", "/ad-reports/report.css", true, Some("ferry.fyi")),
            200,
        ),
    ] {
        let mut sink = Sink::default();
        let hsts = head.transport.effective_protocol() == "https";
        let outcome = execute_http_ingress_root(
            head,
            HttpIngressResponseContext::default(),
            &HttpSecurityPolicy::default(),
            &ready,
            Instant::now(),
            &mut sink,
        )
        .unwrap();
        assert!(matches!(outcome, HttpIngressRootOutcome::Written));
        let route = production_security_suffix(&sink.events, hsts);
        assert_eq!(route.first(), Some(&Event::Status(status)));
        assert_eq!(
            sink.events
                .iter()
                .filter(|event| matches!(event, Event::End(_)))
                .count(),
            1
        );
    }
}

/// The readiness query and deadline remain jointly held with the original probe owner.
#[test]
fn readiness_await_retains_original_probe_until_settlement() {
    let ready = ReadinessCoordinator::new();
    ready.mark_initialized();
    let mut sink = Sink::default();
    let outcome = execute_http_ingress_root(
        request("GET", "/readyz", true, Some("ferry.fyi")),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::ProbeAwait(probe) = outcome else {
        panic!("readiness must retain its pending source owner")
    };
    assert_eq!(probe.ingress().request().target, "/readyz");
    assert!(matches!(
        probe.handoff(),
        IngressProbeHandoff::Await {
            initiate: Some(_),
            ..
        }
    ));
    assert!(production_security_suffix(&sink.events, true).is_empty());
}

/// Later application groups retain exact request fields and never write early output.
#[test]
fn selects_each_remaining_application_owner_without_output() {
    use HttpIngressHandoffOwner as Owner;
    let ready = ReadinessCoordinator::new();
    let cases = [
        (
            "POST",
            "/api/supporter/revenuecat/webhook/production",
            true,
            Owner::RevenueCatWebhook,
        ),
        (
            "GET",
            "/api/leaderboards/native/config",
            false,
            Owner::Native,
        ),
        (
            "POST",
            "/api/sailing-recommendations/address-suggestions",
            true,
            Owner::Paid,
        ),
        ("GET", "/api/user", true, Owner::Ordinary),
    ];
    // all typed handoffs retain the actual sealed head and validator context
    for (method, target, tls, owner) in cases {
        let mut sink = Sink::default();
        let context = HttpIngressResponseContext {
            accept: Some("application/json"),
            freshness: Freshness {
                if_none_match: Some("\"fixture\""),
                ..Freshness::default()
            },
        };
        let outcome = execute_http_ingress_root(
            request(method, target, tls, Some("ferry.fyi")),
            context,
            &HttpSecurityPolicy::default(),
            &ready,
            Instant::now(),
            &mut sink,
        )
        .unwrap();
        let HttpIngressRootOutcome::Selected(selected) = outcome else {
            panic!("expected selected application for {target}")
        };
        assert_eq!(selected.owner(), owner, "{target}");
        assert_eq!(selected.ingress().request().target, target);
        let Ok((ingress, retained)) = selected.into_selected(owner) else {
            panic!("selected owner lost its head")
        };
        assert_eq!(ingress.request().method, method);
        assert_eq!(retained.accept, context.accept);
        assert_eq!(
            retained.freshness.if_none_match,
            context.freshness.if_none_match
        );
        assert!(production_security_suffix(&sink.events, tls).is_empty());
    }
}

/// A normal browser request stays with the established body/static/SSR owner.
#[test]
fn web_fallback_remains_bound_and_invalid_redirect_is_explicit() {
    let ready = ReadinessCoordinator::new();
    let mut sink = Sink::default();
    let context = HttpIngressResponseContext {
        accept: Some("application/fixture+html"),
        freshness: Freshness {
            if_none_match: Some("\"sealed-root\""),
            ..Freshness::default()
        },
    };
    let web = execute_http_ingress_root(
        request("GET", "/", true, Some("ferry.fyi")),
        context,
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::Web(body) = web else {
        panic!("browser request must retain web ownership")
    };
    assert_eq!(body.context().accept, context.accept);
    assert_eq!(
        body.context().freshness.if_none_match,
        context.freshness.if_none_match
    );
    assert!(production_security_suffix(&sink.events, true).is_empty());
    sink.events.clear();
    let invalid = execute_http_ingress_root(
        request("GET", "/api/terminals", false, None),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::Selected(invalid) = invalid else {
        panic!("missing authority must retain explicit refusal owner")
    };
    assert_eq!(
        invalid.owner(),
        HttpIngressHandoffOwner::InvalidRedirectInput
    );
    assert!(production_security_suffix(&sink.events, false).is_empty());
}

struct NoCodec;
impl BodyDecoder for NoCodec {
    /// Body-free report fixtures must not instantiate a codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("body-free report selected a codec")
    }
    /// Body-free report fixtures bypass codec completion.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("body-free report selected a codec")
    }
}

/// a report parser refusal retains root ownership through transport drain
#[test]
fn selected_report_body_refusal_writes_only_after_drain() {
    const TARGET: &str = "/ad-reports/report-export?fixture=private-canary";
    let mut sink = Sink::default();
    let result = execute_http_ingress_root(
        request("POST", TARGET, true, Some("ferry.fyi")),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ReadinessCoordinator::new(),
        Instant::now(),
        &mut sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::AdReportPost { mut route, .. } = result else {
        panic!("report export did not retain root custody");
    };
    assert!(production_security_suffix(&sink.events, true).is_empty());
    sink.events.clear();
    let Some(Err(failure)) = route.prepare_body(
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(4_097),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("oversized report opened codec") },
    ) else {
        panic!("oversized report did not select parser failure");
    };
    let BodyErrorOutput::AwaitDrain(failure) = failure
        .settle(BodyOutputReadiness::WritableBeforeDrain, &mut sink)
        .unwrap()
    else {
        panic!("outer report failure must await a drained input");
    };
    assert!(sink.events.is_empty());
    assert_eq!(failure.ingress().request().target, TARGET);
    assert!(matches!(
        failure.settle(BodyOutputReadiness::Drained, &mut sink),
        Ok(BodyErrorOutput::Written)
    ));
    assert!(route.kind().is_none());
    assert_eq!(sink.events.first(), Some(&Event::Status(413)));
    let Some(Event::End(Some(body))) = sink.events.last() else {
        panic!("production parser failure did not send outer html");
    };
    let body = std::str::from_utf8(body).unwrap();
    assert!(body.contains("<pre>Payload Too Large</pre>"));
    assert!(!body.contains("private-canary"));
}

/// The root preserves the exact selected POST and automatic OPTIONS capabilities.
#[test]
fn selected_report_capabilities_are_consumable_without_redispatch() {
    let ready = ReadinessCoordinator::new();
    let mut sink = Sink::default();
    let post = execute_http_ingress_root(
        request("POST", "/ad-reports/report-data", true, Some("ferry.fyi")),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::AdReportPost { mut route, .. } = post else {
        panic!("report POST must retain its selected route")
    };
    assert!(production_security_suffix(&sink.events, true).is_empty());
    sink.events.clear();
    assert_eq!(route.kind(), Some(AdReportIngressRouteKind::ReportData));
    assert_eq!(route.ingress().request().target, "/ad-reports/report-data");
    let meta = BodyMeta {
        has_body: false,
        application_json: false,
        charset: None,
        declared: DeclaredLength::Absent,
        coding: ContentCoding::Identity,
    };
    {
        let Some(Ok(AdReportPostPreparation::Complete(body))) = route
            .prepare_body(meta, |_| -> Result<NoCodec, DecodeFailure> {
                panic!("unselected report needs no codec")
            })
        else {
            panic!("retained POST capability must admit its own fallthrough")
        };
        assert_eq!(body.ingress().request().target, "/ad-reports/report-data");
    }
    assert_eq!(route.kind(), None);
    assert!(
        route
            .prepare_body(meta, |_| -> Result<NoCodec, DecodeFailure> {
                panic!("settled route needs no codec")
            })
            .is_none()
    );
    let options = execute_http_ingress_root(
        request(
            "OPTIONS",
            "/ad-reports/report-data",
            true,
            Some("ferry.fyi"),
        ),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::AdReportAutomaticOptions { options, .. } = options else {
        panic!("OPTIONS must retain router ownership")
    };
    assert_eq!(options.ingress().request().method, "OPTIONS");
    assert!(production_security_suffix(&sink.events, true).is_empty());
}

/// read one sole typed header from a nested options response
fn output_header(events: &[Event], name: Name) -> Option<&str> {
    let values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Set(found, value) | Event::Append(found, value) if *found == name => {
                Some(value.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(values.len() <= 1, "duplicate {name:?}");
    values.first().copied()
}

/// render fixture response bytes in the oracle's lowercase hex spelling
fn lower_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // retain every response byte without utf-8 normalization
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

/// compare one selected automatic reply with its installed node oracle row
fn assert_options_wire_row(id: &str, sink: &Sink) {
    let row = include_str!("router_options_wire_rows.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(found, _)| found == id))
        .unwrap_or_else(|| panic!("missing router options oracle row {id}"));
    let columns: Vec<_> = row.split('\t').collect();
    let [
        _,
        status,
        allow,
        body_hex,
        content_type,
        content_length,
        nosniff,
        etag,
        cors,
        robots,
        cache,
        cdn,
        surrogate,
        hsts,
    ] = columns.as_slice()
    else {
        panic!("router options oracle schema changed")
    };
    assert_eq!(
        sink.events
            .iter()
            .filter_map(|event| match event {
                Event::Status(value) => Some(*value),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status.parse::<u16>().expect("oracle status")]
    );
    let bodies: Vec<_> = sink
        .events
        .iter()
        .filter_map(|event| match event {
            Event::End(Some(value)) => Some(lower_hex(value)),
            Event::End(None) => Some("-".into()),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [(*body_hex).to_owned()]);
    // compare every reviewed header with its sole typed operation
    for (name, expected) in [
        (Name::Allow, allow),
        (Name::ContentType, content_type),
        (Name::ContentLength, content_length),
        (Name::XContentTypeOptions, nosniff),
        (Name::Etag, etag),
        (Name::AccessControlAllowOrigin, cors),
        (Name::XRobotsTag, robots),
        (Name::CacheControl, cache),
        (Name::CdnCacheControl, cdn),
        (Name::SurrogateControl, surrogate),
        (Name::StrictTransportSecurity, hsts),
    ] {
        assert_eq!(output_header(&sink.events, name).unwrap_or("-"), *expected);
    }
    // status and end are the only permitted non-header operations
    let header_count = [
        *allow,
        *content_type,
        *content_length,
        *nosniff,
        *etag,
        *cors,
        *robots,
        *cache,
        *cdn,
        *surrogate,
        *hsts,
    ]
    .into_iter()
    .filter(|value| *value != "-")
    .count();
    assert_eq!(sink.events.len(), header_count + 2);
}

/// nested router aliases match every selected installed node wire row
#[test]
fn nested_options_wire_matches_installed_node() {
    let ready = ReadinessCoordinator::new();
    let cases = [
        ("legacy-root", "/", Some("reports.santosa.family"), false),
        (
            "legacy-script-case-query-slash",
            "/LEGACY-AD-REPORT-REDIRECT.JS/?fixture=1",
            Some("REPORTS.SANTOSA.FAMILY"),
            false,
        ),
        (
            "legacy-root-double-slash",
            "//",
            Some("reports.santosa.family"),
            false,
        ),
        (
            "modern-root-single-slash",
            "/ad-reports",
            Some("ferry.fyi"),
            false,
        ),
        (
            "modern-root-case-query-slash",
            "/AD-REPORTS/?fixture=1",
            Some("ferry.fyi"),
            false,
        ),
        (
            "modern-css",
            "/ad-reports/report.css",
            Some("ferry.fyi"),
            false,
        ),
        (
            "modern-script-case-slash",
            "/AD-REPORTS/REPORT.JS/",
            Some("ferry.fyi"),
            false,
        ),
        (
            "modern-data-case-query-slash",
            "/AD-REPORTS/REPORT-DATA/?fixture=1",
            Some("ferry.fyi"),
            false,
        ),
        (
            "modern-export-legacy-host",
            "/ad-reports/report-export",
            Some("reports.santosa.family"),
            false,
        ),
        (
            "modern-double-slash",
            "/ad-reports//",
            Some("ferry.fyi"),
            false,
        ),
        (
            "webhook-production",
            "/api/supporter/revenuecat/webhook/production",
            Some("ferry.fyi"),
            true,
        ),
        (
            "webhook-sandbox-case-query-slash",
            "/API/SUPPORTER/REVENUECAT/WEBHOOK/SANDBOX/?fixture=1",
            Some("ferry.fyi"),
            true,
        ),
    ];
    // every successful oracle row must be exercised by one root selection
    let selected_rows = include_str!("router_options_wire_rows.tsv")
        .lines()
        .filter(|row| row.split('\t').nth(1) == Some("200"))
        .count();
    assert_eq!(cases.len(), selected_rows);
    // each actual alias must yield the same sealed body-free capability
    for (id, target, authority, revenuecat) in cases {
        let context = HttpIngressResponseContext {
            accept: Some("application/fixture+options"),
            freshness: Freshness {
                if_none_match: Some("\"must-not-control-options\""),
                ..Freshness::default()
            },
        };
        let mut sink = Sink::default();
        let outcome = execute_http_ingress_root(
            request("OPTIONS", target, true, authority),
            context,
            &HttpSecurityPolicy::default(),
            &ready,
            Instant::now(),
            &mut sink,
        )
        .unwrap();
        let (options, retained) = match (revenuecat, outcome) {
            (false, HttpIngressRootOutcome::AdReportAutomaticOptions { options, context }) => {
                (options, context)
            }
            (true, HttpIngressRootOutcome::RevenueCatAutomaticOptions { options, context }) => {
                (options, context)
            }
            _ => panic!("nested OPTIONS selected the wrong owner for {target}"),
        };
        assert_eq!(options.ingress().request().target, target);
        assert_eq!(retained.accept, context.accept);
        assert_eq!(
            retained.freshness.if_none_match,
            context.freshness.if_none_match
        );
        assert!(production_security_suffix(&sink.events, true).is_empty());
        sink.events.clear();
        assert!(matches!(
            options.settle(BodyOutputReadiness::WritableBeforeDrain, &mut sink),
            Ok(BodyErrorOutput::Written)
        ));
        assert_options_wire_row(id, &sink);
    }
}

/// nested options preserve fallthrough precedence and every transport custody gate
#[test]
fn nested_options_preserve_fallthrough_and_transport_gates() {
    let ready = ReadinessCoordinator::new();
    let fallthroughs = [
        ("/", Some("ferry.fyi"), "web"),
        ("/private-missing", Some("reports.santosa.family"), "web"),
        ("/ad-reports/missing", Some("ferry.fyi"), "web"),
        ("/ad-reports///", Some("ferry.fyi"), "web"),
        (
            "/api/supporter/revenuecat/webhook/",
            Some("ferry.fyi"),
            "ordinary",
        ),
        (
            "/api/supporter/revenuecat/webhook/production//",
            Some("ferry.fyi"),
            "ordinary",
        ),
        (
            "/api/supporter/revenuecat/webhook/staging",
            Some("ferry.fyi"),
            "ordinary",
        ),
        ("/not-registered", Some("ferry.fyi"), "web"),
    ];
    // every oracle fallback must retain an existing outer owner without output
    let fallback_rows = include_str!("router_options_wire_rows.tsv")
        .lines()
        .filter(|row| row.split('\t').nth(1) == Some("404"))
        .count();
    assert_eq!(fallthroughs.len(), fallback_rows);
    // oracle fallthroughs must never acquire the selected options writer
    for (target, authority, expected) in fallthroughs {
        let mut sink = Sink::default();
        let outcome = execute_http_ingress_root(
            request("OPTIONS", target, true, authority),
            HttpIngressResponseContext::default(),
            &HttpSecurityPolicy::default(),
            &ready,
            Instant::now(),
            &mut sink,
        )
        .unwrap();
        match (expected, outcome) {
            ("web", HttpIngressRootOutcome::Web(_)) => {}
            ("ordinary", HttpIngressRootOutcome::Selected(selected)) => {
                assert_eq!(selected.owner(), HttpIngressHandoffOwner::Ordinary);
            }
            _ => panic!("nested OPTIONS fallthrough changed owner for {target}"),
        }
        assert!(production_security_suffix(&sink.events, true).is_empty());
    }
    // the second legacy registration is independently host-gated
    let mut legacy_script_sink = Sink::default();
    let legacy_script = execute_http_ingress_root(
        request(
            "OPTIONS",
            "/legacy-ad-report-redirect.js",
            true,
            Some("ferry.fyi"),
        ),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut legacy_script_sink,
    )
    .unwrap();
    assert!(matches!(legacy_script, HttpIngressRootOutcome::Web(_)));
    assert!(production_security_suffix(&legacy_script_sink.events, true).is_empty());

    let mut pending_sink = Sink::default();
    let pending = execute_http_ingress_root(
        request(
            "OPTIONS",
            "/api/supporter/revenuecat/webhook/production",
            true,
            Some("ferry.fyi"),
        ),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut pending_sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::RevenueCatAutomaticOptions {
        options: pending, ..
    } = pending
    else {
        panic!("raw webhook OPTIONS lost its selected owner")
    };
    assert!(production_security_suffix(&pending_sink.events, true).is_empty());
    pending_sink.events.clear();
    let BodyErrorOutput::AwaitDrain(pending) = pending
        .settle(BodyOutputReadiness::DrainRequired, &mut pending_sink)
        .unwrap()
    else {
        panic!("nested OPTIONS wrote before required drain")
    };
    assert!(pending_sink.events.is_empty());
    assert!(matches!(
        pending.settle(BodyOutputReadiness::Drained, &mut pending_sink),
        Ok(BodyErrorOutput::Written)
    ));
    assert_options_wire_row("webhook-production", &pending_sink);

    let mut lost_sink = Sink::default();
    let lost = execute_http_ingress_root(
        request(
            "OPTIONS",
            "/ad-reports/report-data",
            true,
            Some("ferry.fyi"),
        ),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut lost_sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::AdReportAutomaticOptions { options: lost, .. } = lost else {
        panic!("report OPTIONS lost its selected owner")
    };
    assert!(matches!(
        lost.settle(BodyOutputReadiness::TransportUnowned, &mut lost_sink),
        Ok(BodyErrorOutput::TransportUnowned)
    ));
    assert!(production_security_suffix(&lost_sink.events, true).is_empty());

    let mut ordinary_sink = Sink::default();
    let ordinary = execute_http_ingress_root(
        request("OPTIONS", "/api/terminals", true, Some("ferry.fyi")),
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ready,
        Instant::now(),
        &mut ordinary_sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::Selected(ordinary) = ordinary else {
        panic!("ordinary CORS OPTIONS changed ownership")
    };
    assert_eq!(ordinary.owner(), HttpIngressHandoffOwner::Ordinary);
    assert!(production_security_suffix(&ordinary_sink.events, true).is_empty());
}
