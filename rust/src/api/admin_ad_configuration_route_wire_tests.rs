use std::fmt::Write as _;

use crate::{
    contract::generated_ads::{AdPlacement, AdSlotId},
    http::buffered_response::ContentLengthPlan,
};

use super::*;
use crate::api::admin_ad_configuration_routes::AdminAdConfigurationErrorBody;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// construct one canonical configuration projection.
fn configuration(enabled: bool, changed: bool) -> AdConfiguration {
    AdConfiguration {
        ads_enabled: enabled,
        placements: vec![AdPlacement {
            advertiser_name: "Island Coffee".into(),
            arrival_terminal_id: Some("7".into()),
            body: if changed {
                "Open all day"
            } else {
                "Open early"
            }
            .into(),
            departure_terminal_id: Some("3".into()),
            enabled: changed,
            headline: if changed {
                "Coffee and pastries"
            } else {
                "Coffee nearby"
            }
            .into(),
            key: "schedule--3--7".into(),
            slot: AdSlotId::Schedule,
            target_url: "https://example.invalid/menu".into(),
        }],
    }
}

/// map one source case to its typed route response.
fn response(name: &str) -> AdminAdConfigurationResponse {
    let (status, envelope) = match name {
        "config-get" | "config-head" => (
            200,
            AdminAdConfigurationEnvelope::Route {
                body: AdminAdConfigurationResponseBody::Configuration(configuration(false, false)),
                wsf_status: STATUS,
            },
        ),
        "config-global-put" => (
            200,
            AdminAdConfigurationEnvelope::Route {
                body: AdminAdConfigurationResponseBody::Configuration(configuration(true, false)),
                wsf_status: STATUS,
            },
        ),
        "config-placement-put" => (
            200,
            AdminAdConfigurationEnvelope::Route {
                body: AdminAdConfigurationResponseBody::Configuration(configuration(true, true)),
                wsf_status: STATUS,
            },
        ),
        "config-global-error" => (
            400,
            AdminAdConfigurationEnvelope::Route {
                body: AdminAdConfigurationResponseBody::Error(
                    AdminAdConfigurationErrorBody::Mutation("Invalid ad settings".into()),
                ),
                wsf_status: STATUS,
            },
        ),
        "config-read-failure" => (
            500,
            AdminAdConfigurationEnvelope::ErrorHandler {
                body: AdminAdConfigurationResponseBody::Error(
                    AdminAdConfigurationErrorBody::InternalError,
                ),
                wsf_status: STATUS,
            },
        ),
        _ => unreachable!(),
    };
    AdminAdConfigurationResponse {
        envelope,
        metadata: AdminAdConfigurationMetadata {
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
fn row(name: &str, response: &AdminAdConfigurationWireResponse) {
    let plan = match name {
        "config-head" => {
            response.plan_read(AdminAdConfigurationReadMethod::Head, Freshness::default())
        }
        "config-get" | "config-read-failure" => {
            response.plan_read(AdminAdConfigurationReadMethod::Get, Freshness::default())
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

/// compare configuration reads, implicit HEAD, both writes, and error orders.
#[test]
fn emits_admin_ad_configuration_wire() {
    println!("admin ad configuration wire begin");
    // preserve fixture order for stable source comparison.
    for name in [
        "config-get",
        "config-head",
        "config-global-put",
        "config-placement-put",
        "config-global-error",
        "config-read-failure",
    ] {
        let response = encode_admin_ad_configuration_response(response(name)).unwrap();
        row(name, &response);
    }
    println!("admin ad configuration wire end");
}
