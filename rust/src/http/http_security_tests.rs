use super::*;
use crate::http::{
    buffered_response_writer::tests::{Event, Sink},
    coordinated_readiness::ReadinessCoordinator,
    early_policy::PeerTransport,
    http_ingress_root_application::{
        HttpIngressResponseContext, HttpIngressRootOutcome, execute_http_ingress_root,
    },
    ingress_dispatch::IngressRequest,
};
use std::time::Instant;

/// Decode the two distinct fixture states for optional headers and projections.
fn field(value: &str) -> Option<&str> {
    match value {
        "-" => None,
        "<empty>" => Some(""),
        _ => Some(value),
    }
}

/// Compare the final staged field rather than counting later owner overrides as duplicates.
fn header(events: &[Event], wanted: Name) -> Option<&str> {
    events
        .iter()
        .rev()
        .find_map(|event| match event {
            Event::Set(found, value) if *found == wanted => Some(Some(value.as_str())),
            Event::Remove(found) if *found == wanted => Some(None),
            _ => None,
        })
        .flatten()
}

/// Exercise production and development headers before a real early probe response.
#[test]
fn global_http_security_matches_node_config_and_transport_projection() {
    let readiness = ReadinessCoordinator::new();
    let mut seen = 0;
    // compare every captured security field, consuming normalized urls only
    for row in include_str!("http_security_node_oracle.tsv").lines() {
        let columns: Vec<_> = row.split('\t').collect();
        let [
            id,
            environment,
            _raw_uri,
            projected,
            protocol,
            forwarded,
            permissions,
            referrer,
            nosniff,
            csp,
            report_only,
            frames,
            hsts,
            next,
        ] = columns.as_slice()
        else {
            panic!("global http security oracle schema changed")
        };
        let tls = *protocol == "https";
        let transport = match field(forwarded) {
            Some(forwarded_proto) => PeerTransport::TrustedProxy {
                tls,
                forwarded_proto: Some(forwarded_proto),
            },
            None => PeerTransport::Direct { tls },
        };
        let policy = HttpSecurityPolicy::from_report_uri_projection(field(projected))
            .unwrap_or_else(|_| panic!("invalid normalized oracle projection: {id}"));
        let mut sink = Sink::default();
        let result = execute_http_ingress_root(
            IngressRequest {
                production: *environment == "production",
                transport,
                method: "GET",
                target: "/healthz",
                authority: Some("ferry.fyi"),
                hostname: Some("ferry.fyi"),
            },
            HttpIngressResponseContext::default(),
            &policy,
            &readiness,
            Instant::now(),
            &mut sink,
        )
        .expect("global policy should reach the existing probe");
        assert_eq!(*next, "1", "{id}");
        assert!(matches!(result, HttpIngressRootOutcome::Written), "{id}");
        let first_status = sink
            .events
            .iter()
            .position(|event| matches!(event, Event::Status(200)))
            .expect("health terminal");
        // compare before the terminal writer can touch a shared field
        for (name, expected) in [
            (Name::PermissionsPolicy, permissions),
            (Name::ReferrerPolicy, referrer),
            (Name::XContentTypeOptions, nosniff),
            (Name::ContentSecurityPolicy, csp),
            (Name::ContentSecurityPolicyReportOnly, report_only),
            (Name::XFrameOptions, frames),
            (Name::StrictTransportSecurity, hsts),
        ] {
            assert_eq!(
                header(&sink.events[..first_status], name),
                field(expected),
                "{id} {name:?}"
            );
            assert_eq!(header(&sink.events, name), field(expected), "{id} {name:?}");
        }
        seen += 1;
    }
    assert_eq!(seen, 28);
}

/// Preserve private report overrides without erasing unrelated early security fields.
#[test]
fn global_http_security_allows_private_report_override() {
    let mut sink = Sink::default();
    let result = execute_http_ingress_root(
        IngressRequest {
            production: true,
            transport: PeerTransport::Direct { tls: true },
            method: "GET",
            target: "/ad-reports/report.css",
            authority: Some("ferry.fyi"),
            hostname: Some("ferry.fyi"),
        },
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::from_report_uri_projection(Some("https://report.example/csp"))
            .expect("valid projection"),
        &ReadinessCoordinator::new(),
        Instant::now(),
        &mut sink,
    )
    .expect("private report remains selected");
    assert!(matches!(result, HttpIngressRootOutcome::Written));
    assert_eq!(
        header(&sink.events, Name::ReferrerPolicy),
        Some("no-referrer")
    );
    assert!(
        header(&sink.events, Name::ContentSecurityPolicy)
            .is_some_and(|value| value.starts_with("default-src 'none';"))
    );
    assert!(
        header(&sink.events, Name::ContentSecurityPolicyReportOnly)
            .is_some_and(|value| value.ends_with("; report-uri https://report.example/csp"))
    );
    assert_eq!(header(&sink.events, Name::XFrameOptions), Some("DENY"));
    assert_eq!(
        header(&sink.events, Name::XContentTypeOptions),
        Some("nosniff")
    );
    assert_eq!(
        header(&sink.events, Name::PermissionsPolicy),
        Some("camera=(self), geolocation=(self), microphone=()")
    );
}

/// Do not let invalid data from a configuration adapter reach header storage.
#[test]
fn global_http_security_rejects_invalid_projection_at_staging_boundary() {
    // distinguish rejected projections from legacy missing config without leaking text
    for href in [
        "",
        "http://report.example/",
        "https:///path",
        "https://user:password@report.example/",
        "https://report.example/?secret",
        "https://report.example/#secret",
        "https://report.example/path\n",
        "https://report.example/no spaces",
    ] {
        assert!(
            matches!(
                HttpSecurityPolicy::from_report_uri_projection(Some(href)),
                Err(InvalidReportUriProjection)
            ),
            "{href:?}"
        );
    }
}
