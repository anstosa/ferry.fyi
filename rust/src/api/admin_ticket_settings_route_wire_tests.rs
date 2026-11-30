use std::fmt::Write as _;

use crate::http::buffered_response::ContentLengthPlan;

use super::*;
use crate::api::admin_ticket_settings::{
    AdminTicketSettingsErrorBody, TicketLookupUserAgentProfile, TicketLookupUserAgentProfileId,
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// construct one exact canonical ticket-settings projection.
fn settings(selected: TicketLookupUserAgentProfileId) -> AdminTicketLookupSettings {
    AdminTicketLookupSettings::new(
        1_800.0,
        selected,
        vec![
            TicketLookupUserAgentProfile {
                id: TicketLookupUserAgentProfileId::IdentifiedContact,
                label: "Ferry FYI with contact".into(),
                user_agent: "FerryFYI/1.0 (+https://ferry.fyi; dev@ferry.fyi)".into(),
            },
            TicketLookupUserAgentProfile {
                id: TicketLookupUserAgentProfileId::IdentifiedProduct,
                label: "Ferry FYI with product URL".into(),
                user_agent: "FerryFYI/1.0 (+https://ferry.fyi)".into(),
            },
            TicketLookupUserAgentProfile {
                id: TicketLookupUserAgentProfileId::IdentifiedMinimal,
                label: "Ferry FYI minimal".into(),
                user_agent: "FerryFYI/1.0".into(),
            },
        ],
    )
}

/// build one already-selected typed handler response.
fn response(name: &str) -> AdminTicketSettingsResponse {
    let (status, envelope) = match name {
        "ticket-get" | "ticket-head" => (
            200,
            AdminTicketSettingsApiEnvelope::Route {
                body: AdminTicketSettingsResponseBody::Settings(settings(
                    TicketLookupUserAgentProfileId::IdentifiedContact,
                )),
                wsf_status: STATUS,
            },
        ),
        "ticket-put" => (
            200,
            AdminTicketSettingsApiEnvelope::Route {
                body: AdminTicketSettingsResponseBody::Settings(settings(
                    TicketLookupUserAgentProfileId::IdentifiedMinimal,
                )),
                wsf_status: STATUS,
            },
        ),
        "ticket-put-invalid" => (
            400,
            AdminTicketSettingsApiEnvelope::Route {
                body: AdminTicketSettingsResponseBody::Error(
                    AdminTicketSettingsErrorBody::Mutation("Invalid ticket lookup settings".into()),
                ),
                wsf_status: STATUS,
            },
        ),
        "ticket-get-failure" => (
            500,
            AdminTicketSettingsApiEnvelope::ErrorHandler {
                body: AdminTicketSettingsResponseBody::Error(
                    AdminTicketSettingsErrorBody::InternalError,
                ),
                wsf_status: STATUS,
            },
        ),
        _ => unreachable!(),
    };
    AdminTicketSettingsResponse {
        envelope,
        metadata: AdminTicketSettingsResponseMetadata {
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
fn row(name: &str, response: &AdminTicketSettingsWireResponse) {
    let plan = match name {
        "ticket-head" => {
            response.plan_read(AdminTicketSettingsReadMethod::Head, Freshness::default())
        }
        "ticket-get" | "ticket-get-failure" => {
            response.plan_read(AdminTicketSettingsReadMethod::Get, Freshness::default())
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

/// compare normal reads, implicit HEAD, writes, and both error envelope orders.
#[test]
fn emits_admin_ticket_settings_wire() {
    println!("admin ticket settings wire begin");
    // preserve fixture order for stable source comparison.
    for name in [
        "ticket-get",
        "ticket-head",
        "ticket-put",
        "ticket-put-invalid",
        "ticket-get-failure",
    ] {
        let response = encode_admin_ticket_settings_response(response(name)).unwrap();
        row(name, &response);
    }
    println!("admin ticket settings wire end");
}
