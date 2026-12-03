//! connect owner ad campaign, report, and share handlers to exact API bytes.

use crate::{
    contract::{
        WsfStatus,
        generated_ads::{
            AdCampaign, AdCampaignReport, AdDailyMetrics, AdReportShareCreated,
            AdReportShareSummary,
        },
    },
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_ad_campaign_routes::{
        AdminAdCampaignPlacementFilter, AdminAdCampaignRoutesEffects,
        AdminAdCampaignRoutesEnvelope, AdminAdCampaignRoutesMetadata,
        AdminAdCampaignRoutesResponse, AdminAdCampaignRoutesResponseBody,
        handle_get_admin_ad_campaign_report_csv_with_status,
        handle_get_admin_ad_campaign_report_with_status, handle_get_admin_ad_campaigns_with_status,
        handle_get_admin_ad_report_shares_with_status, handle_post_admin_ad_campaign_with_status,
        handle_post_admin_ad_report_share_with_status,
        handle_post_end_admin_ad_campaign_with_status,
        handle_post_revoke_admin_ad_report_share_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish GET representation transmission from implicit Express HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminAdCampaignReadMethod {
    Get,
    Head,
}

impl AdminAdCampaignReadMethod {
    /// return the exact shared-sender method token.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain owner metadata and one complete serialized representation.
pub struct AdminAdCampaignWireResponse {
    pub metadata: AdminAdCampaignRoutesMetadata,
    representation: Vec<u8>,
}

impl AdminAdCampaignWireResponse {
    /// lend source bytes even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong validators, length, freshness, and implicit HEAD behavior.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: AdminAdCampaignReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// apply the same sender without conditional-read semantics for POST.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// finalize one already-buffered representation.
    fn plan<'body, 'request>(
        &'body self,
        method: &'static str,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method,
                status: self.metadata.status,
                body: Some(&self.representation),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// execute the campaign list route and finalize its response bytes.
pub async fn read_admin_ad_campaigns_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    filter: AdminAdCampaignPlacementFilter<'_>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_get_admin_ad_campaigns_with_status(authorizer, user, filter, status, effects).await,
    )
}

/// execute one confirmed campaign schedule and finalize its response bytes.
pub async fn post_admin_ad_campaign_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_post_admin_ad_campaign_with_status(authorizer, user, body, status, effects).await,
    )
}

/// execute one confirmed campaign end and finalize its response bytes.
pub async fn post_end_admin_ad_campaign_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_post_end_admin_ad_campaign_with_status(
            authorizer,
            user,
            campaign_id,
            body,
            status,
            effects,
        )
        .await,
    )
}

/// execute one campaign report read and finalize its response bytes.
pub async fn read_admin_ad_campaign_report_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_get_admin_ad_campaign_report_with_status(
            authorizer,
            user,
            campaign_id,
            status,
            effects,
        )
        .await,
    )
}

/// execute the wrapped CSV attachment route and finalize its response bytes.
pub async fn read_admin_ad_campaign_report_csv_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_get_admin_ad_campaign_report_csv_with_status(
            authorizer,
            user,
            campaign_id,
            status,
            effects,
        )
        .await,
    )
}

/// execute one report-share list and finalize its response bytes.
pub async fn read_admin_ad_report_shares_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_get_admin_ad_report_shares_with_status(
            authorizer,
            user,
            campaign_id,
            status,
            effects,
        )
        .await,
    )
}

/// execute one confirmed report-share creation and finalize its response bytes.
pub async fn post_admin_ad_report_share_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    campaign_id: &str,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_post_admin_ad_report_share_with_status(
            authorizer,
            user,
            campaign_id,
            body,
            status,
            effects,
        )
        .await,
    )
}

/// execute one confirmed report-share revocation and finalize its response bytes.
pub async fn post_revoke_admin_ad_report_share_route<E: AdminAdCampaignRoutesEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    share_id: &str,
    body: AdminTypedConfirmationBody,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    encode_admin_ad_campaign_response(
        handle_post_revoke_admin_ad_report_share_with_status(
            authorizer, user, share_id, body, status, effects,
        )
        .await,
    )
}

/// serialize one selected route outcome without repeating source effects.
pub fn encode_admin_ad_campaign_response(
    response: AdminAdCampaignRoutesResponse,
) -> Result<AdminAdCampaignWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match response.envelope {
        AdminAdCampaignRoutesEnvelope::Route { body, wsf_status } => {
            write_envelope(&mut writer, wsf_status, false, |writer| {
                write_body(writer, &body)
            })?;
        }
        AdminAdCampaignRoutesEnvelope::ErrorHandler { body, wsf_status } => {
            write_envelope(&mut writer, wsf_status, true, |writer| {
                write_body(writer, &body)
            })?;
        }
        AdminAdCampaignRoutesEnvelope::Csv { body, wsf_status } => {
            write_envelope(&mut writer, wsf_status, false, |writer| {
                writer.string(&body)
            })?;
        }
    }
    Ok(AdminAdCampaignWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// preserve ordinary and shared-error envelope property order.
fn write_envelope(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
    shared_error: bool,
    body: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // shared error handling receives a prewrapped body-first object.
        if shared_error {
            object.field("body", body)?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))
        } else {
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
            object.field("body", body)
        }
    })
}

/// write one canonical campaign route body.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminAdCampaignRoutesResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminAdCampaignRoutesResponseBody::Campaign(campaign) => write_campaign(writer, campaign),
        AdminAdCampaignRoutesResponseBody::Campaigns(campaigns) => {
            writer.array(campaigns, write_campaign)
        }
        AdminAdCampaignRoutesResponseBody::CreatedShare(share) => {
            write_created_share(writer, share)
        }
        AdminAdCampaignRoutesResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
        AdminAdCampaignRoutesResponseBody::Report(report) => write_report(writer, report),
        AdminAdCampaignRoutesResponseBody::RevokedShare(share) => write_share(writer, share),
        AdminAdCampaignRoutesResponseBody::Shares(shares) => writer.array(shares, write_share),
    }
}

/// preserve the canonical campaign constructor order and explicit nulls.
fn write_campaign(
    writer: &mut ScheduleJsonWriter,
    campaign: &AdCampaign,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("advertiserName", &campaign.advertiser_name)?;
        object.field("arrivalTerminalId", |writer| {
            write_nullable_string(writer, campaign.arrival_terminal_id.as_deref())
        })?;
        object.string("body", &campaign.body)?;
        object.field("departureTerminalId", |writer| {
            write_nullable_string(writer, campaign.departure_terminal_id.as_deref())
        })?;
        object.field("endedEarlyAt", |writer| {
            write_nullable_string(writer, campaign.ended_early_at.as_deref())
        })?;
        object.string("endsAt", &campaign.ends_at)?;
        object.string("headline", &campaign.headline)?;
        object.string("id", &campaign.id)?;
        object.string("placementKey", &campaign.placement_key)?;
        object.string("reportName", &campaign.report_name)?;
        object.string("slot", campaign.slot.as_str())?;
        object.string("startsAt", &campaign.starts_at)?;
        object.string("targetUrl", &campaign.target_url)
    })
}

/// preserve report, daily metrics, and totals constructor order.
fn write_report(
    writer: &mut ScheduleJsonWriter,
    report: &AdCampaignReport,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("campaign", |writer| {
            write_campaign(writer, &report.campaign)
        })?;
        object.field("daily", |writer| {
            writer.array(&report.daily, write_daily_metrics)
        })?;
        object.string("methodology", &report.methodology)?;
        object.field("totals", |writer| {
            let totals = &report.totals;
            writer.object(|object| {
                object.string("clickCount", &totals.click_count)?;
                object.field("clickThroughRate", |writer| {
                    write_nullable_string(writer, totals.click_through_rate.as_deref())
                })?;
                object.string("opportunityCount", &totals.opportunity_count)?;
                object.string("servedCount", &totals.served_count)?;
                object.field("viewableClickThroughRate", |writer| {
                    write_nullable_string(writer, totals.viewable_click_through_rate.as_deref())
                })?;
                object.field("viewabilityRate", |writer| {
                    write_nullable_string(writer, totals.viewability_rate.as_deref())
                })?;
                object.string("viewableCount", &totals.viewable_count)
            })
        })
    })
}

/// write one daily campaign metric row in source order.
fn write_daily_metrics(
    writer: &mut ScheduleJsonWriter,
    row: &AdDailyMetrics,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("businessDate", &row.business_date)?;
        object.string("clickCount", &row.click_count)?;
        object.string("opportunityCount", &row.opportunity_count)?;
        object.string("servedCount", &row.served_count)?;
        object.string("viewableCount", &row.viewable_count)
    })
}

/// write one share summary in source order.
fn write_share(
    writer: &mut ScheduleJsonWriter,
    share: &AdReportShareSummary,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| write_share_fields(object, share))
}

/// write a created share by spreading its summary before the URL.
fn write_created_share(
    writer: &mut ScheduleJsonWriter,
    share: &AdReportShareCreated,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("campaignId", &share.campaign_id)?;
        object.string("createdAt", &share.created_at)?;
        object.string("id", &share.id)?;
        object.field("revokedAt", |writer| {
            write_nullable_string(writer, share.revoked_at.as_deref())
        })?;
        object.string("url", &share.url)
    })
}

/// write the four fields shared by list and revoke responses.
fn write_share_fields(
    object: &mut super::public_schedule_json::ScheduleJsonObject<'_>,
    share: &AdReportShareSummary,
) -> Result<(), ScheduleWireError> {
    object.string("campaignId", &share.campaign_id)?;
    object.string("createdAt", &share.created_at)?;
    object.string("id", &share.id)?;
    object.field("revokedAt", |writer| {
        write_nullable_string(writer, share.revoked_at.as_deref())
    })
}

/// write a present string or explicit null.
fn write_nullable_string(
    writer: &mut ScheduleJsonWriter,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => writer.string(value),
        None => writer.null(),
    }
}

#[cfg(test)]
#[path = "admin_ad_campaign_route_wire_tests.rs"]
mod tests;
