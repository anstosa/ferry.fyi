use std::fmt::Write as _;

use crate::{
    contract::generated_ads::{AdCampaignReportTotals, AdSlotId},
    http::buffered_response::ContentLengthPlan,
};

use super::*;
use crate::api::admin_ad_campaign_routes::AdminAdCampaignRoutesErrorBody;

const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000001";
const SHARE_ID: &str = "00000000-0000-4000-8000-000000000002";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// construct one canonical campaign projection.
fn campaign() -> AdCampaign {
    AdCampaign {
        advertiser_name: "Island Coffee".into(),
        arrival_terminal_id: Some("7".into()),
        body: "Open early".into(),
        departure_terminal_id: Some("3".into()),
        ended_early_at: None,
        ends_at: "2026-09-01T07:00:00.000Z".into(),
        headline: "Coffee nearby".into(),
        id: CAMPAIGN_ID.into(),
        placement_key: "schedule--3--7".into(),
        report_name: "September sponsor".into(),
        slot: AdSlotId::Schedule,
        starts_at: "2026-08-05T07:00:00.000Z".into(),
        target_url: "https://example.invalid/menu".into(),
    }
}

/// construct one canonical aggregate report.
fn report() -> AdCampaignReport {
    AdCampaignReport {
        campaign: campaign(),
        daily: vec![AdDailyMetrics {
            business_date: "2026-08-05".into(),
            click_count: "7".into(),
            opportunity_count: "123".into(),
            served_count: "229".into(),
            viewable_count: "183".into(),
        }],
        methodology: "Aggregate informational reporting by the exposure's America/Los_Angeles issuance date. An opportunity is a fully visible slot marker for one continuous second, including scheduled pauses when serving is switched off. A viewable impression is at least 50% of the creative for one continuous second. Click-through rate divides clicks by served ads; viewable click-through rate divides clicks by viewable impressions. Counts are not unique people, audited fraud-free traffic, or billable units.".into(),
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

/// construct one private share summary.
fn share(revoked: bool) -> AdReportShareSummary {
    AdReportShareSummary {
        campaign_id: CAMPAIGN_ID.into(),
        created_at: "2026-08-28T12:00:00.000Z".into(),
        id: SHARE_ID.into(),
        revoked_at: revoked.then(|| "2026-08-29T12:00:00.000Z".into()),
    }
}

/// map one source case to its typed route response.
fn response(name: &str) -> AdminAdCampaignRoutesResponse {
    let (status, envelope, disposition) = match name {
        "campaign-list" | "campaign-head" => (
            200,
            AdminAdCampaignRoutesEnvelope::Route {
                body: AdminAdCampaignRoutesResponseBody::Campaigns(vec![campaign()]),
                wsf_status: STATUS,
            },
            None,
        ),
        "campaign-post" => (
            201,
            AdminAdCampaignRoutesEnvelope::Route {
                body: AdminAdCampaignRoutesResponseBody::Campaign(campaign()),
                wsf_status: STATUS,
            },
            None,
        ),
        "campaign-report" => (
            200,
            AdminAdCampaignRoutesEnvelope::Route {
                body: AdminAdCampaignRoutesResponseBody::Report(Box::new(report())),
                wsf_status: STATUS,
            },
            None,
        ),
        "campaign-csv" | "campaign-csv-head" => (
            200,
            AdminAdCampaignRoutesEnvelope::Csv {
                body: "\"date\",\"placement\",\"opportunities\",\"served\",\"viewable\",\"clicks\"\n\"2026-08-05\",\"schedule--3--7\",\"123\",\"229\",\"183\",\"7\"".into(),
                wsf_status: STATUS,
            },
            Some(format!("attachment; filename=ad-campaign-{CAMPAIGN_ID}.csv")),
        ),
        "campaign-shares" => (
            200,
            AdminAdCampaignRoutesEnvelope::Route {
                body: AdminAdCampaignRoutesResponseBody::Shares(vec![share(false)]),
                wsf_status: STATUS,
            },
            None,
        ),
        "campaign-share-post" => (
            201,
            AdminAdCampaignRoutesEnvelope::Route {
                body: AdminAdCampaignRoutesResponseBody::CreatedShare(AdReportShareCreated {
                    campaign_id: CAMPAIGN_ID.into(),
                    created_at: "2026-08-28T12:00:00.000Z".into(),
                    id: SHARE_ID.into(),
                    revoked_at: None,
                    url: "https://ferry.invalid/ad-reports/#adr_inert-sentinel".into(),
                }),
                wsf_status: STATUS,
            },
            None,
        ),
        "campaign-share-revoke" => (
            200,
            AdminAdCampaignRoutesEnvelope::Route {
                body: AdminAdCampaignRoutesResponseBody::RevokedShare(share(true)),
                wsf_status: STATUS,
            },
            None,
        ),
        "campaign-failure" => (
            500,
            AdminAdCampaignRoutesEnvelope::ErrorHandler {
                body: AdminAdCampaignRoutesResponseBody::Error(
                    AdminAdCampaignRoutesErrorBody::InternalError,
                ),
                wsf_status: STATUS,
            },
            None,
        ),
        _ => unreachable!(),
    };
    AdminAdCampaignRoutesResponse {
        envelope,
        metadata: AdminAdCampaignRoutesMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_disposition: disposition,
            content_length: None,
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// print exact metadata and transmitted bytes for TypeScript comparison.
fn row(name: &str, response: &AdminAdCampaignWireResponse) {
    let plan = match name {
        "campaign-head" | "campaign-csv-head" => {
            response.plan_read(AdminAdCampaignReadMethod::Head, Freshness::default())
        }
        "campaign-post" | "campaign-share-post" | "campaign-share-revoke" => {
            response.plan_post(Freshness::default())
        }
        _ => response.plan_read(AdminAdCampaignReadMethod::Get, Freshness::default()),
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
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{bytes}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type,
        response.metadata.x_robots_tag.unwrap_or("-"),
        response
            .metadata
            .content_disposition
            .as_deref()
            .unwrap_or("-"),
    );
}

/// compare every campaign, report, CSV, share, and shared-error body shape.
#[test]
fn emits_admin_ad_campaign_wire() {
    println!("admin ad campaign wire begin");
    // preserve fixture order for stable source comparison.
    for name in [
        "campaign-list",
        "campaign-head",
        "campaign-post",
        "campaign-report",
        "campaign-csv",
        "campaign-csv-head",
        "campaign-shares",
        "campaign-share-post",
        "campaign-share-revoke",
        "campaign-failure",
    ] {
        let response = encode_admin_ad_campaign_response(response(name)).unwrap();
        row(name, &response);
    }
    println!("admin ad campaign wire end");
}
