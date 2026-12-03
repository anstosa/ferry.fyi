//! connect the authenticated supporter management application to exact API bytes.

use js_json_text::{Json, Kind};

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    persistence::{
        supporter_management_admission::{
            SupporterManagementAdmissionDatabase, SupporterManagementIpHasher,
            SupporterManagementIpSecretSource,
        },
        supporter_management_read_sql::SupporterManagementSubscriptionSqlTransport,
    },
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
    supporter_management::{
        SupporterManagementApiEnvelope, SupporterManagementCompletion,
        SupporterManagementDeliveryError, SupporterManagementPending,
        SupporterManagementProviderBody, SupporterManagementProviderDelivery,
        SupporterManagementProviderFailure, SupporterManagementProviderField,
        SupporterManagementProviderPort, SupporterManagementProviderReceipt,
        SupporterManagementResponse, SupporterManagementResponseBody,
        SupporterManagementResponseMetadata, SupporterManagementStart,
    },
    supporter_management_application::{
        SupporterManagementApplication, SupporterManagementApplicationFailure,
        SupporterManagementApplicationPorts,
    },
};

/// sample WSF status only when one management response is ready to send.
pub trait SupporterManagementRouteStatusPort {
    /// return the final ordinary API status object for this response.
    fn wsf_status(&mut self) -> WsfStatus;
}

/// retain exact private metadata and one complete serialized representation.
pub struct SupporterManagementWireResponse {
    pub metadata: SupporterManagementResponseMetadata,
    representation: Vec<u8>,
}

impl SupporterManagementWireResponse {
    /// lend the exact bytes selected for the response.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply the ordinary buffered sender to this POST response.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "POST",
                status: self.metadata.status,
                body: Some(&self.representation),
                entity: ResponseEntity {
                    etag: None,
                    last_modified_ms: None,
                },
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// couple one serialized response to retained internal failure evidence.
pub struct SupporterManagementWireCompletion<F> {
    pub response: SupporterManagementWireResponse,
    pub failure: Option<F>,
}

/// preserve an accepted provider operation or one immediate wire completion.
pub enum SupporterManagementWireStart<F> {
    Pending(SupporterManagementPending),
    Complete(SupporterManagementWireCompletion<F>),
}

/// retain delivery identity errors separately from serialization errors.
#[derive(Debug)]
pub enum SupporterManagementRouteError {
    Delivery(SupporterManagementDeliveryError),
    Wire(ScheduleWireError),
}

/// run source reads, admission, and provider handoff for one decoded request IP.
pub async fn start_supporter_management_wire<T, D, S, H, P, Status>(
    application: &mut SupporterManagementApplication,
    user: &AuthorizedUser<'_>,
    caller_ip: Option<&str>,
    ports: SupporterManagementApplicationPorts<'_, T, D, S, H, P>,
    status: &mut Status,
) -> Result<
    SupporterManagementWireStart<SupporterManagementApplicationFailure<T, D, H, P>>,
    ScheduleWireError,
>
where
    T: SupporterManagementSubscriptionSqlTransport,
    T::Error: 'static,
    D: SupporterManagementAdmissionDatabase,
    S: SupporterManagementIpSecretSource,
    H: SupporterManagementIpHasher,
    P: SupporterManagementProviderPort,
    Status: SupporterManagementRouteStatusPort,
{
    let start = application
        .start(user, caller_ip.unwrap_or("unknown"), ports, || {
            status.wsf_status()
        })
        .await;
    encode_start(start)
}

/// finish one retained provider response from already-decoded JSON input.
pub fn deliver_supporter_management_wire<J, E, Status>(
    application: &mut SupporterManagementApplication,
    pending: &SupporterManagementPending,
    receipt: &SupporterManagementProviderReceipt,
    delivery: SupporterManagementProviderDelivery<E>,
    json: &J,
    body: Result<Option<J::Node>, E>,
    status: &mut Status,
) -> Result<
    SupporterManagementWireCompletion<SupporterManagementProviderFailure<E>>,
    SupporterManagementRouteError,
>
where
    J: Json,
    Status: SupporterManagementRouteStatusPort,
{
    let completion = application
        .deliver(
            pending,
            receipt,
            delivery,
            || body.map(|root| decode_supporter_management_provider_body(json, root)),
            || status.wsf_status(),
        )
        .map_err(SupporterManagementRouteError::Delivery)?;
    encode_completion(completion).map_err(SupporterManagementRouteError::Wire)
}

/// decode only the provider fields consumed by `url ?? management_url`.
pub fn decode_supporter_management_provider_body<J: Json>(
    json: &J,
    root: Option<J::Node>,
) -> SupporterManagementProviderBody {
    let Some(root) = root.filter(|node| matches!(json.kind(*node), Kind::Object)) else {
        return SupporterManagementProviderBody {
            url: SupporterManagementProviderField::Other,
            management_url: SupporterManagementProviderField::Other,
        };
    };
    SupporterManagementProviderBody {
        url: decode_provider_field(json, root, "url"),
        management_url: decode_provider_field(json, root, "management_url"),
    }
}

/// encode one immediate application start while preserving its typed evidence.
fn encode_start<F>(
    start: SupporterManagementStart<F>,
) -> Result<SupporterManagementWireStart<F>, ScheduleWireError> {
    match start {
        SupporterManagementStart::Pending(pending) => {
            Ok(SupporterManagementWireStart::Pending(pending))
        }
        SupporterManagementStart::Complete(completion) => {
            encode_completion(completion).map(SupporterManagementWireStart::Complete)
        }
    }
}

/// serialize one application completion without discarding diagnostic evidence.
fn encode_completion<F>(
    completion: SupporterManagementCompletion<F>,
) -> Result<SupporterManagementWireCompletion<F>, ScheduleWireError> {
    let response = encode_supporter_management_response(&completion.response)?;
    Ok(SupporterManagementWireCompletion {
        response,
        failure: completion.failure,
    })
}

/// serialize one existing route or shared-error management decision.
pub fn encode_supporter_management_response(
    response: &SupporterManagementResponse,
) -> Result<SupporterManagementWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        SupporterManagementApiEnvelope::Route { wsf_status, body } => {
            writer.object(|object| {
                object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
                object.field("body", |writer| write_management_body(writer, body))
            })?;
        }
        SupporterManagementApiEnvelope::ErrorHandler { body, wsf_status } => {
            writer.object(|object| {
                object.field("body", |writer| write_management_body(writer, body))?;
                object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
            })?;
        }
    }
    Ok(SupporterManagementWireResponse {
        metadata: response.metadata.clone(),
        representation: writer.finish(),
    })
}

/// decode one nullish, string, or rejected provider field.
fn decode_provider_field<J: Json>(
    json: &J,
    root: J::Node,
    field: &str,
) -> SupporterManagementProviderField {
    let Some(node) = json.field(root, field) else {
        return SupporterManagementProviderField::Nullish;
    };
    match json.kind(node) {
        Kind::Null => SupporterManagementProviderField::Nullish,
        Kind::String(value) => SupporterManagementProviderField::String(value.into()),
        Kind::Bool(_) | Kind::Number(_) | Kind::Array | Kind::Object => {
            SupporterManagementProviderField::Other
        }
    }
}

/// write one successful management value or fixed error body.
fn write_management_body(
    writer: &mut ScheduleJsonWriter,
    body: &SupporterManagementResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        SupporterManagementResponseBody::Management(result) => writer.object(|object| {
            object.null("expiresAt")?;
            object.boolean("oneTime", result.one_time)?;
            object.string("url", &result.url)
        }),
        SupporterManagementResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    }
}

#[cfg(test)]
#[path = "supporter_management_route_wire_tests.rs"]
mod tests;
