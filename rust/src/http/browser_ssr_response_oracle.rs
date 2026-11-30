//! Observe the isolated Rust browser response using only inert renderer results.

#![forbid(unsafe_code)]

pub mod browser_navigation_wait;
pub mod browser_ssr_response;
pub mod buffered_response;
pub mod cache;
#[path = "../contract/source_graph.rs"]
pub mod contract;
#[path = "../ssr/document_cache.rs"]
pub mod document_cache;
pub mod freshness;
pub mod http_entity_digest;
#[path = "../ssr/marker_document.rs"]
pub mod marker_document;
#[path = "../ssr/protocol.rs"]
pub mod protocol;
#[path = "../ssr/query_policy.rs"]
pub mod query_policy;
pub mod response_location;
#[path = "../ssr/route_match.rs"]
pub mod route_match;
#[path = "../ssr/snapshot_identity.rs"]
pub mod snapshot_identity;
#[path = "../ssr/snapshot_json.rs"]
pub mod snapshot_json;
pub mod static_index_redirect;

use browser_navigation_wait::browser_navigation_wait;
use browser_ssr_response::{
    BrowserDocumentRace, BrowserRuntimeReply, BrowserSsrFailure, BrowserSsrOutcome,
    BrowserSsrRequest, MarkerSources, PreparedSsrHtml, PreparedSsrMarkers, plan_browser_document,
};
use marker_document::{PublicSsrMarkerMode, compile_public_ssr_marker_documents};
use std::{
    fmt::Write as _,
    future::Future as _,
    io::{self, BufRead, BufWriter, Write},
    pin::Pin,
    task::{Context, Poll, Waker},
};

/// Read UTF-8 fixture bytes from the pinned source oracle's inert transport.
fn unhex(value: &str) -> String {
    assert!(value.is_ascii() && value.len().is_multiple_of(2));
    let bytes = (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
        .collect();
    String::from_utf8(bytes).unwrap()
}

/// Preserve no representation separately from a defined empty byte string.
fn hex(value: &[u8]) -> String {
    let mut text = String::with_capacity(value.len() * 2);
    // keep literal tabs and other response bytes outside the fixture grammar
    for byte in value {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

/// Keep absent header values separate from present empty values.
fn value(field: &str) -> Option<&str> {
    (field != "-").then_some(field)
}

/// Compare browser cache, terminal header values, and exact uncompressed bytes.
fn observe(
    row: &str,
    markers: &PreparedSsrMarkers<'_>,
    rendered: &PreparedSsrHtml<'_>,
    missing: &PreparedSsrHtml<'_>,
) -> String {
    let fields: Vec<_> = row.split('\t').collect();
    let &[id, method, state, accept, none, cache, location] = fields.as_slice() else {
        panic!("unexpected browser fixture shape");
    };
    let location = unhex(location);
    let resolved = match state {
        "timeout" => BrowserDocumentRace::Deadline,
        "rejected" => BrowserDocumentRace::Rejected,
        _ => BrowserDocumentRace::Ready(match state {
            "snapshot" => BrowserRuntimeReply::Snapshot(rendered),
            "missing-snapshot" => BrowserRuntimeReply::NotFoundSnapshot(missing),
            "unknown" | "unsupported" => BrowserRuntimeReply::UnknownRoute,
            "callback" => BrowserRuntimeReply::Callback,
            "private" => BrowserRuntimeReply::Private,
            "disabled" => BrowserRuntimeReply::Disabled,
            "unavailable" => BrowserRuntimeReply::Unavailable,
            "redirect" => BrowserRuntimeReply::CanonicalRedirect(&location),
            _ => panic!("unexpected renderer result"),
        }),
    };
    let request = BrowserSsrRequest {
        method,
        accept: value(accept),
        freshness: freshness::Freshness {
            if_none_match: value(none),
            cache_control: value(cache),
            ..Default::default()
        },
    };
    let (mut wait, signals) = browser_navigation_wait();
    assert!(signals.settle(resolved));
    let Poll::Ready(settled) = Pin::new(&mut wait).poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("inert browser event did not settle");
    };
    match plan_browser_document(request, settled, markers) {
        BrowserSsrOutcome::Send(plan) => [
            id.into(),
            "send".into(),
            plan.status.to_string(),
            plan.headers.cache.cache_control.unwrap_or("-").into(),
            plan.headers.cache.cdn_cache_control.unwrap_or("-").into(),
            plan.headers.cache.surrogate_control.unwrap_or("-").into(),
            plan.headers.vary.into(),
            plan.headers.robots.unwrap_or("-").into(),
            plan.headers
                .retry_after_seconds
                .map_or_else(|| "-".into(), |time| time.to_string()),
            plan.content_type.unwrap_or("-").into(),
            plan.content_length
                .map_or_else(|| "-".into(), |length| length.to_string()),
            plan.etag.unwrap_or("-").into(),
            plan.location
                .as_deref()
                .map_or_else(|| "-".into(), |location| hex(location.as_bytes())),
            plan.body.as_deref().map_or_else(|| "-".into(), hex),
        ]
        .join("\t"),
        BrowserSsrOutcome::Forward { failure, headers } => {
            let reason = match failure {
                BrowserSsrFailure::RuntimeRejected => "runtime",
                BrowserSsrFailure::InvalidCanonicalRedirect => "redirect",
            };
            [
                id,
                "forward",
                reason,
                headers.cache.cache_control.unwrap_or("-"),
                headers.cache.cdn_cache_control.unwrap_or("-"),
                headers.cache.surrogate_control.unwrap_or("-"),
                headers.vary,
                headers.robots.unwrap_or("-"),
            ]
            .join("\t")
        }
    }
}

/// Keep the canonical owned-snapshot identity boundary linked in this standalone root.
fn verify_snapshot_identity_source() {
    let fixture = std::str::from_utf8(include_bytes!("../ssr/snapshot_json_fixture.json"))
        .expect("canonical snapshot fixture");
    let (_, snapshot_and_template) = fixture
        .split_once(",\"snapshot\":")
        .expect("snapshot fixture field");
    let (snapshot, _) = snapshot_and_template
        .rsplit_once(",\"template\":")
        .expect("template fixture field");
    let validated = snapshot_json::OwnedValidatedSnapshot::from_json(snapshot.as_bytes().to_vec())
        .expect("canonical owned snapshot");
    assert_eq!(
        validated.identity().as_snapshot_identity().canonical_path,
        "/404"
    );
}

/// Mount neither an HTTP listener nor a real renderer while verifying this projection.
fn main() -> io::Result<()> {
    verify_snapshot_identity_source();
    let mut rows = io::stdin().lock().lines();
    let sources = rows.next().expect("missing source markers")?;
    let markers: Vec<_> = sources.split('\t').map(unhex).collect();
    let [template, rendered, missing] = markers.as_slice() else {
        panic!("unexpected source template row");
    };
    let markers = compile_public_ssr_marker_documents(template).expect("canonical client template");
    let prepared = PreparedSsrMarkers::prepare(MarkerSources {
        callback: markers.document(PublicSsrMarkerMode::Callback),
        disabled: markers.document(PublicSsrMarkerMode::Disabled),
        failure: markers.document(PublicSsrMarkerMode::Failure),
        private: markers.document(PublicSsrMarkerMode::Private),
    });
    let rendered = PreparedSsrHtml::prepare(
        snapshot_json::decode_render_output(rendered.as_bytes())
            .expect("canonical renderer result"),
    );
    let missing = PreparedSsrHtml::prepare(
        snapshot_json::decode_render_output(missing.as_bytes()).expect("canonical renderer result"),
    );
    let mut output = BufWriter::new(io::stdout().lock());
    // use one warmed set for all requests to verify reuse without per-request tags
    for row in rows {
        writeln!(output, "{}", observe(&row?, &prepared, &rendered, &missing))?;
    }
    output.flush()
}
