use std::fmt::Write as _;

use crate::http::buffered_response::ContentLengthPlan;

use super::*;
use crate::api::admin_terminal_locations::AdminTerminalLocationsErrorBody;
use crate::contract::AdminTerminalLocationsResponse;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// construct one canonical editable terminal record.
fn location() -> AdminTerminalLocation {
    AdminTerminalLocation {
        booth: Some(TerminalPoint {
            latitude: 47.6,
            longitude: -122.33,
        }),
        dock: None,
        abbreviation: "SEA".into(),
        default_dock: Some(TerminalPoint {
            latitude: 47.601,
            longitude: -122.331,
        }),
        name: "Seattle".into(),
        terminal_id: "7".into(),
        updated_at: Some("2026-11-23T00:00:00.000Z".into()),
    }
}

/// build one already-selected typed handler response.
fn response(name: &str) -> AdminTerminalLocationsHttpResponse {
    let (status, body) = match name {
        "terminal-get" | "terminal-head" => (
            200,
            AdminTerminalLocationsResponseBody::List(AdminTerminalLocationsResponse {
                terminals: vec![location()],
            }),
        ),
        "terminal-put" => (200, AdminTerminalLocationsResponseBody::Saved(location())),
        "terminal-get-failure" => (
            503,
            AdminTerminalLocationsResponseBody::Error(
                AdminTerminalLocationsErrorBody::TerminalLocationsUnavailable,
            ),
        ),
        "terminal-put-invalid" => (
            400,
            AdminTerminalLocationsResponseBody::Error(AdminTerminalLocationsErrorBody::Validation(
                "Invalid terminal locations".into(),
            )),
        ),
        _ => unreachable!(),
    };
    AdminTerminalLocationsHttpResponse {
        envelope: AdminTerminalLocationsApiEnvelope::Route {
            body,
            wsf_status: STATUS,
        },
        metadata: AdminTerminalLocationsResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// print exact metadata and transmitted bytes for TypeScript comparison.
fn row(name: &str, response: &AdminTerminalLocationsWireResponse) {
    let plan = match name {
        "terminal-head" => {
            response.plan_read(AdminTerminalLocationsReadMethod::Head, Freshness::default())
        }
        "terminal-get" | "terminal-get-failure" => {
            response.plan_read(AdminTerminalLocationsReadMethod::Get, Freshness::default())
        }
        _ => response.plan_put(Freshness::default()),
    };
    let ContentLengthPlan::Set(length) = plan.content_length else {
        panic!("missing complete representation length");
    };
    let mut bytes = String::new();
    // include transmitted bytes only.
    for byte in plan.body.unwrap_or_default() {
        write!(&mut bytes, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{bytes}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

/// compare list, implicit HEAD, saved record, and bounded controller errors.
#[test]
fn emits_admin_terminal_locations_wire() {
    println!("admin terminal locations wire begin");
    // preserve fixture order for stable source comparison.
    for name in [
        "terminal-get",
        "terminal-head",
        "terminal-put",
        "terminal-get-failure",
        "terminal-put-invalid",
    ] {
        let response = encode_admin_terminal_locations_response(response(name)).unwrap();
        row(name, &response);
    }
    println!("admin terminal locations wire end");
}
