//! Follow the ordinary schedule controller through API wrapping and buffered body policy.

use crate::{
    contract::WsfStatus,
    http::{
        api_policy::{ApiClass, ErrorHints, ResponseStage, api_error},
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    jobs::public_schedule_historical_read::PublicScheduleHistoricalPort,
};

use super::{
    current_schedule::{
        CurrentScheduleRequest, DatedScheduleRequest, ScheduleResponseMetadata,
        schedule_response_metadata,
    },
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
    public_schedule_service::{
        PublicScheduleActivePort, PublicScheduleCachePort, PublicScheduleInput,
        PublicScheduleService, PublicScheduleServiceError, PublicScheduleServiceResult,
    },
    public_schedule_wire::{PublicScheduleLiveWire, write_public_schedule_payload},
};

/// Distinguish a GET body from its implicit Express HEAD representation.
#[derive(Clone, Copy)]
pub enum PublicScheduleReadMethod {
    Get,
    Head,
}

impl PublicScheduleReadMethod {
    /// Name the request method for buffered freshness and body suppression.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

impl<'a> From<CurrentScheduleRequest<'a>> for PublicScheduleInput<'a> {
    /// Preserve the WSF current service day supplied by the route clock.
    fn from(request: CurrentScheduleRequest<'a>) -> Self {
        Self {
            arriving_id: request.arriving_id,
            date: request.date.as_str(),
            departing_id: request.departing_id,
        }
    }
}

impl<'a> From<DatedScheduleRequest<'a>> for PublicScheduleInput<'a> {
    /// Preserve the unmodified explicit date segment accepted by the route.
    fn from(request: DatedScheduleRequest<'a>) -> Self {
        Self {
            arriving_id: request.arriving_id,
            date: request.date.as_str(),
            departing_id: request.departing_id,
        }
    }
}

/// Sample the current WSF envelope only when the handler is about to send.
pub trait PublicScheduleRouteStatusPort {
    /// Read the ordinary API status for both success and errors.
    fn wsf_status(&mut self) -> WsfStatus;
}

/// Retain ordinary API thrown-error observations without exposing private errors.
pub trait PublicScheduleRouteErrorPort<E> {
    /// Extract only the existing status and authentication challenge hints.
    fn schedule_error_hints<'a>(&self, error: &'a PublicScheduleServiceError<E>) -> ErrorHints<'a>;
}

/// Keep pre-freshness metadata and exact bytes together for the ordinary sender.
pub struct PublicScheduleWireResponse {
    pub metadata: ScheduleResponseMetadata,
    pub www_authenticate: Option<String>,
    representation: Vec<u8>,
}

impl PublicScheduleWireResponse {
    /// Lend the serialized representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Reuse the shared strong-ETag and 304 handling for active reads.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: PublicScheduleReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// Apply the same sender without giving POST conditional-read semantics.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// Feed the wrapped bytes into the shared buffered HTTP policy.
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

/// Execute the shared current/dated active read without mounting transport.
pub async fn read_public_schedule_route<P>(
    service: &PublicScheduleService,
    input: PublicScheduleInput<'_>,
    ports: &mut P,
) -> Result<PublicScheduleWireResponse, ScheduleWireError>
where
    P: PublicScheduleActivePort
        + PublicScheduleRouteStatusPort
        + PublicScheduleRouteErrorPort<<P as PublicScheduleHistoricalPort>::Error>,
    P::LiveSnapshot: PublicScheduleLiveWire,
{
    match service.get_public_schedule(input, ports).await {
        Ok(outcome) => encode_public_schedule_response(&outcome, ports.wsf_status()),
        Err(error) => {
            let hints = ports.schedule_error_hints(&error);
            encode_public_schedule_exception(hints, ports.wsf_status())
        }
    }
}

/// Manual POST is cache-only and has no provider, forecast, timer, or history capability.
pub fn read_cached_public_schedule_route<P>(
    service: &PublicScheduleService,
    input: PublicScheduleInput<'_>,
    ports: &mut P,
) -> Result<PublicScheduleWireResponse, ScheduleWireError>
where
    P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
    P::LiveSnapshot: PublicScheduleLiveWire,
{
    let result = service.get_cached_public_schedule(input, ports);
    encode_public_schedule_response(&result, ports.wsf_status())
}

/// Encode normal sends in the wrapper's WSF-status-first order.
pub fn encode_public_schedule_response<L: PublicScheduleLiveWire>(
    result: &PublicScheduleServiceResult<L>,
    wsf_status: WsfStatus,
) -> Result<PublicScheduleWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    let status = match result {
        PublicScheduleServiceResult::Available { .. } => 200,
        PublicScheduleServiceResult::NotFound => 404,
        PublicScheduleServiceResult::Refreshing | PublicScheduleServiceResult::Warming => 503,
    };
    writer.object(|envelope| {
        envelope.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
        envelope.field("body", |writer| {
            writer.object(|body| match result {
                PublicScheduleServiceResult::Available {
                    schedule,
                    timestamp,
                } => {
                    body.field("schedule", |writer| {
                        write_public_schedule_payload(writer, schedule)
                    })?;
                    body.number("timestamp", *timestamp)
                }
                PublicScheduleServiceResult::NotFound => body.string("error", "resource_not_found"),
                PublicScheduleServiceResult::Refreshing => body.string("status", "refreshing"),
                PublicScheduleServiceResult::Warming => body.string("status", "warming"),
            })
        })
    })?;
    Ok(PublicScheduleWireResponse {
        metadata: schedule_response_metadata(status),
        www_authenticate: None,
        representation: writer.finish(),
    })
}

/// Match explicitly wrapped thrown errors, whose body precedes WSF status.
pub fn encode_public_schedule_exception(
    hints: ErrorHints<'_>,
    wsf_status: WsfStatus,
) -> Result<PublicScheduleWireResponse, ScheduleWireError> {
    let error = api_error(
        ApiClass::AnonymousRead,
        ResponseStage::AfterApiWrapper,
        hints,
    );
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|envelope| {
        envelope.field("body", |writer| {
            writer.object(|body| body.string("error", error.code.wire()))
        })?;
        envelope.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))
    })?;
    Ok(PublicScheduleWireResponse {
        metadata: schedule_response_metadata(error.status),
        www_authenticate: error.www_authenticate.map(str::to_owned),
        representation: writer.finish(),
    })
}

/// Preserve the WSF object's field order and presence.
fn write_wsf_status(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // optional contract fields are absent rather than forced to false
        if let Some(value) = status.core_ready {
            object.boolean("coreReady", value)?;
        }
        object.boolean("offline", status.offline)?;
        // retain an explicitly false warmup flag
        if let Some(value) = status.warming {
            object.boolean("warming", value)?;
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "public_schedule_route_wire_tests.rs"]
mod tests;
