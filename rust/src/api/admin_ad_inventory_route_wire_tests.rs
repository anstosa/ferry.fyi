use std::fmt::Write as _;

use crate::{
    contract::generated_ads::{
        AdInventoryDailyMetrics, AdInventoryHourMetrics, AdInventoryPlacementSummary,
        AdInventoryWeekdayMetrics,
    },
    http::buffered_response::ContentLengthPlan,
};

use super::*;
use crate::api::admin_ad_inventory_route::AdminAdInventoryErrorBody;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// construct the canonical selected inventory report.
fn report() -> AdInventoryReport {
    let hour_of_day = (0..24)
        .map(|hour| AdInventoryHourMetrics {
            hour: f64::from(hour),
            opportunity_count: if hour == 8 { "30" } else { "0" }.into(),
        })
        .collect();
    let weekday = (0..7)
        .map(|index| AdInventoryWeekdayMetrics {
            opportunity_count: if index == 3 { "30" } else { "0" }.into(),
            weekday: f64::from(index + 1),
        })
        .collect();
    AdInventoryReport {
        daily: vec![
            AdInventoryDailyMetrics {
                business_date: "2026-08-20".into(),
                opportunity_count: "30".into(),
                placement_key: "schedule--3--7".into(),
            },
            AdInventoryDailyMetrics {
                business_date: "2026-08-20".into(),
                opportunity_count: "20".into(),
                placement_key: "home".into(),
            },
        ],
        end_date: "2026-08-20".into(),
        placements: vec![
            AdInventoryPlacementSummary {
                opportunity_count: "30".into(),
                placement_key: "schedule--3--7".into(),
            },
            AdInventoryPlacementSummary {
                opportunity_count: "20".into(),
                placement_key: "home".into(),
            },
        ],
        selected_placement: Some(AdInventoryPlacementBreakdown {
            hour_of_day,
            hourly_data_start_date: Some("2026-08-20".into()),
            opportunity_count: "30".into(),
            placement_key: "schedule--3--7".into(),
            weekday,
        }),
        start_date: "2026-08-01".into(),
        total_opportunity_count: "50".into(),
    }
}

/// map one source case to its typed inventory response.
fn response(name: &str) -> AdminAdInventoryResponse {
    let (status, body) = match name {
        "inventory-get" | "inventory-head" => (
            200,
            AdminAdInventoryResponseBody::Report(Box::new(report())),
        ),
        "inventory-error" => (
            400,
            AdminAdInventoryResponseBody::Error(AdminAdInventoryErrorBody::Service(
                "Invalid report range".into(),
            )),
        ),
        _ => unreachable!(),
    };
    AdminAdInventoryResponse {
        envelope: AdminAdInventoryApiEnvelope {
            body,
            wsf_status: STATUS,
        },
        metadata: AdminAdInventoryResponseMetadata {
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
fn row(name: &str, response: &AdminAdInventoryWireResponse) {
    let method = if name == "inventory-head" {
        AdminAdInventoryReadMethod::Head
    } else {
        AdminAdInventoryReadMethod::Get
    };
    let plan = response.plan_read(method, Freshness::default());
    let ContentLengthPlan::Set(length) = plan.content_length else {
        panic!("missing complete representation length");
    };
    let mut bytes = String::new();
    // include transmitted bytes only.
    for byte in plan.body.unwrap_or_default() {
        write!(&mut bytes, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t-\t{bytes}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
    );
}

/// compare selected inventory, implicit HEAD, and the caught range error.
#[test]
fn emits_admin_ad_inventory_wire() {
    println!("admin ad inventory wire begin");
    // preserve fixture order for stable source comparison.
    for name in ["inventory-get", "inventory-head", "inventory-error"] {
        let response = encode_admin_ad_inventory_response(response(name)).unwrap();
        row(name, &response);
    }
    println!("admin ad inventory wire end");
}
