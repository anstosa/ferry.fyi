//! serialize private ad report assets, reports, and exports through the ordinary sender.

use crate::{
    contract::generated_ads::{
        AdCampaign, AdCampaignReport, AdCampaignReportTotals, AdDailyMetrics,
    },
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    ad_report_surface::{
        AdReportDispatch, AdReportHttpResponse, AdReportJsonParserFailure, AdReportJsonStage,
        AdReportPrivateHeaders, AdReportRateLimitResult, AdReportRequest, AdReportResponseBody,
        AdReportResponseMetadata, AdReportSurfaceEffects, dispatch_ad_report_post,
        dispatch_ad_report_static, dispatch_legacy_ad_report,
    },
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
};

/// retain exact report headers and one complete response representation.
pub struct AdReportWireResponse {
    pub metadata: AdReportResponseMetadata,
    representation: Vec<u8>,
}

impl AdReportWireResponse {
    /// lend the complete representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply one ordinary method through the shared buffered sender.
    pub fn plan<'body, 'request>(
        &'body self,
        method: &'request str,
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

/// preserve route fallthrough and both pre-response forwarding boundaries.
pub enum AdReportWireDispatch<Error> {
    Continue,
    ForwardEffect {
        error: Error,
        private: AdReportPrivateHeaders,
        rate_limit: AdReportRateLimitResult,
    },
    ForwardParser(AdReportJsonParserFailure),
    Respond(AdReportWireResponse),
}

/// route and encode one legacy-host redirect GET or implicit HEAD.
pub fn dispatch_legacy_ad_report_wire(
    request: AdReportRequest<'_>,
) -> Result<AdReportWireDispatch<core::convert::Infallible>, ScheduleWireError> {
    encode_static_dispatch(request, dispatch_legacy_ad_report(request), true)
}

/// route and encode one modern static GET or implicit HEAD.
pub fn dispatch_ad_report_static_wire(
    request: AdReportRequest<'_>,
) -> Result<AdReportWireDispatch<core::convert::Infallible>, ScheduleWireError> {
    encode_static_dispatch(request, dispatch_ad_report_static(request), false)
}

/// encode one selected static dispatch with its matching GET representation.
fn encode_static_dispatch(
    request: AdReportRequest<'_>,
    dispatch: AdReportDispatch<core::convert::Infallible, core::convert::Infallible>,
    legacy: bool,
) -> Result<AdReportWireDispatch<core::convert::Infallible>, ScheduleWireError> {
    match dispatch {
        AdReportDispatch::Continue => Ok(AdReportWireDispatch::Continue),
        AdReportDispatch::Respond(response) => {
            let representation = match response.body {
                Some(AdReportResponseBody::Static(asset)) => asset,
                None => static_head_representation(request, legacy),
                _ => unreachable!("static report body changed"),
            };
            Ok(AdReportWireDispatch::Respond(encode_static_response(
                response.metadata,
                representation,
            )))
        }
        AdReportDispatch::ForwardEffect { error, .. } => match error {},
        AdReportDispatch::ForwardParser(_) => unreachable!("static route cannot parse JSON"),
    }
}

/// route and encode one parsed report-data or report-export POST.
pub async fn dispatch_ad_report_post_wire<E: AdReportSurfaceEffects<Report = AdCampaignReport>>(
    request: AdReportRequest<'_>,
    json: AdReportJsonStage<'_>,
    effects: &mut E,
) -> Result<AdReportWireDispatch<E::Error>, ScheduleWireError> {
    match dispatch_ad_report_post(request, json, effects).await {
        AdReportDispatch::Continue => Ok(AdReportWireDispatch::Continue),
        AdReportDispatch::ForwardEffect {
            error,
            private,
            rate_limit,
        } => Ok(AdReportWireDispatch::ForwardEffect {
            error,
            private,
            rate_limit,
        }),
        AdReportDispatch::ForwardParser(error) => Ok(AdReportWireDispatch::ForwardParser(error)),
        AdReportDispatch::Respond(response) => Ok(AdReportWireDispatch::Respond(
            encode_report_response(response)?,
        )),
    }
}

/// recover the source asset retained by Express before HEAD suppression.
fn static_head_representation(request: AdReportRequest<'_>, legacy: bool) -> &'static str {
    let get = AdReportRequest {
        hostname: request.hostname,
        method: "GET",
        path: request.path,
    };
    // Re-enter only the same source router that selected the HEAD request.
    let dispatch = if legacy {
        dispatch_legacy_ad_report(get)
    } else {
        dispatch_ad_report_static(get)
    };
    match dispatch {
        AdReportDispatch::Respond(response) => match response.body {
            Some(AdReportResponseBody::Static(asset)) => asset,
            _ => unreachable!("selected HEAD asset changed"),
        },
        AdReportDispatch::Continue
        | AdReportDispatch::ForwardEffect { .. }
        | AdReportDispatch::ForwardParser(_) => unreachable!("selected HEAD route changed"),
    }
}

/// retain the already-generated static representation and source metadata.
fn encode_static_response(
    metadata: AdReportResponseMetadata,
    representation: &'static str,
) -> AdReportWireResponse {
    AdReportWireResponse {
        metadata,
        representation: representation.as_bytes().to_vec(),
    }
}

/// encode one selected dynamic response body without exposing its token input.
fn encode_report_response(
    response: AdReportHttpResponse<AdCampaignReport>,
) -> Result<AdReportWireResponse, ScheduleWireError> {
    let representation = match response.body {
        Some(AdReportResponseBody::Report(report)) => write_report(&report)?,
        Some(body) => body
            .static_text()
            .expect("selected report response body")
            .as_bytes()
            .to_vec(),
        None => Vec::new(),
    };
    Ok(AdReportWireResponse {
        metadata: response.metadata,
        representation,
    })
}

/// serialize one report in the source return-object order.
fn write_report(report: &AdCampaignReport) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.field("campaign", |writer| {
            write_campaign(writer, &report.campaign)
        })?;
        object.field("daily", |writer| writer.array(&report.daily, write_daily))?;
        object.string("methodology", &report.methodology)?;
        object.field("totals", |writer| write_totals(writer, &report.totals))
    })?;
    Ok(writer.finish())
}

/// preserve the immutable campaign projection order.
fn write_campaign(
    writer: &mut ScheduleJsonWriter,
    campaign: &AdCampaign,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("advertiserName", &campaign.advertiser_name)?;
        nullable_string(
            object,
            "arrivalTerminalId",
            campaign.arrival_terminal_id.as_deref(),
        )?;
        object.string("body", &campaign.body)?;
        nullable_string(
            object,
            "departureTerminalId",
            campaign.departure_terminal_id.as_deref(),
        )?;
        nullable_string(object, "endedEarlyAt", campaign.ended_early_at.as_deref())?;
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

/// preserve one daily aggregate row order.
fn write_daily(
    writer: &mut ScheduleJsonWriter,
    daily: &AdDailyMetrics,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("businessDate", &daily.business_date)?;
        object.string("clickCount", &daily.click_count)?;
        object.string("opportunityCount", &daily.opportunity_count)?;
        object.string("servedCount", &daily.served_count)?;
        object.string("viewableCount", &daily.viewable_count)
    })
}

/// preserve the source's non-struct declaration totals order.
fn write_totals(
    writer: &mut ScheduleJsonWriter,
    totals: &AdCampaignReportTotals,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("clickCount", &totals.click_count)?;
        nullable_string(
            object,
            "clickThroughRate",
            totals.click_through_rate.as_deref(),
        )?;
        object.string("opportunityCount", &totals.opportunity_count)?;
        object.string("servedCount", &totals.served_count)?;
        nullable_string(
            object,
            "viewableClickThroughRate",
            totals.viewable_click_through_rate.as_deref(),
        )?;
        nullable_string(
            object,
            "viewabilityRate",
            totals.viewability_rate.as_deref(),
        )?;
        object.string("viewableCount", &totals.viewable_count)
    })
}

/// encode one explicit nullable string field.
fn nullable_string(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.string(key, value),
        None => object.null(key),
    }
}

#[cfg(test)]
#[path = "ad_report_route_wire_tests.rs"]
mod tests;
