//! connect the owner ad inventory handler to exact GET and HEAD response bytes.

use crate::{
    contract::{
        WsfStatus,
        generated_ads::{AdInventoryPlacementBreakdown, AdInventoryReport},
    },
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_ad_inventory_route::{
        AdminAdInventoryApiEnvelope, AdminAdInventoryEffects, AdminAdInventoryQuery,
        AdminAdInventoryResponse, AdminAdInventoryResponseBody, AdminAdInventoryResponseMetadata,
        handle_get_admin_ad_inventory_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish GET representation transmission from implicit Express HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminAdInventoryReadMethod {
    Get,
    Head,
}

impl AdminAdInventoryReadMethod {
    /// return the exact shared-sender method token.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain owner metadata and one complete serialized representation.
pub struct AdminAdInventoryWireResponse {
    pub metadata: AdminAdInventoryResponseMetadata,
    representation: Vec<u8>,
}

impl AdminAdInventoryWireResponse {
    /// lend source bytes even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong validators, length, freshness, and implicit HEAD behavior.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: AdminAdInventoryReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.token(),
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

/// execute the inventory route and finalize its response bytes.
pub async fn read_admin_ad_inventory_route<E: AdminAdInventoryEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminAdInventoryQuery,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminAdInventoryWireResponse, ScheduleWireError> {
    encode_admin_ad_inventory_response(
        handle_get_admin_ad_inventory_with_status(authorizer, user, query, status, effects).await,
    )
}

/// serialize one selected inventory outcome without repeating source effects.
pub fn encode_admin_ad_inventory_response(
    response: AdminAdInventoryResponse,
) -> Result<AdminAdInventoryWireResponse, ScheduleWireError> {
    let AdminAdInventoryApiEnvelope { wsf_status, body } = response.envelope;
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
        object.field("body", |writer| match body {
            AdminAdInventoryResponseBody::Report(report) => write_report(writer, &report),
            AdminAdInventoryResponseBody::Error(error) => {
                writer.object(|object| object.string("error", error.value()))
            }
        })
    })?;
    Ok(AdminAdInventoryWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// preserve the inventory report constructor and nested array order.
fn write_report(
    writer: &mut ScheduleJsonWriter,
    report: &AdInventoryReport,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("daily", |writer| {
            writer.array(&report.daily, |writer, row| {
                writer.object(|object| {
                    object.string("businessDate", &row.business_date)?;
                    object.string("opportunityCount", &row.opportunity_count)?;
                    object.string("placementKey", &row.placement_key)
                })
            })
        })?;
        object.string("endDate", &report.end_date)?;
        object.field("placements", |writer| {
            writer.array(&report.placements, |writer, placement| {
                writer.object(|object| {
                    object.string("opportunityCount", &placement.opportunity_count)?;
                    object.string("placementKey", &placement.placement_key)
                })
            })
        })?;
        object.field("selectedPlacement", |writer| {
            match &report.selected_placement {
                Some(placement) => write_selected_placement(writer, placement),
                None => writer.null(),
            }
        })?;
        object.string("startDate", &report.start_date)?;
        object.string("totalOpportunityCount", &report.total_opportunity_count)
    })
}

/// preserve the selected placement constructor and fixed bucket order.
fn write_selected_placement(
    writer: &mut ScheduleJsonWriter,
    placement: &AdInventoryPlacementBreakdown,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("hourOfDay", |writer| {
            writer.array(&placement.hour_of_day, |writer, hour| {
                writer.object(|object| {
                    object.number("hour", hour.hour)?;
                    object.string("opportunityCount", &hour.opportunity_count)
                })
            })
        })?;
        object.field("hourlyDataStartDate", |writer| {
            match placement.hourly_data_start_date.as_deref() {
                Some(value) => writer.string(value),
                None => writer.null(),
            }
        })?;
        object.string("opportunityCount", &placement.opportunity_count)?;
        object.string("placementKey", &placement.placement_key)?;
        object.field("weekday", |writer| {
            writer.array(&placement.weekday, |writer, weekday| {
                writer.object(|object| {
                    object.string("opportunityCount", &weekday.opportunity_count)?;
                    object.number("weekday", weekday.weekday)
                })
            })
        })
    })
}

#[cfg(test)]
#[path = "admin_ad_inventory_route_wire_tests.rs"]
mod tests;
