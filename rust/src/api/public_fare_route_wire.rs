//! Encode public fare decisions through the ordinary API wrapper and sender policy.

use crate::{
    contract::{
        FareCatalog, FareCurrentCatalogResponse, FareCurrentQuoteResponse, FareDefaultRate,
        FareDefaultRateComparison, FareDefaultRates, FareFreshness, FareLineItem,
        FareLineItemSelection, FareNoFare, FareNoFareResponse, FareQuote, FareQuoteRequest,
        FareStaleQuoteResponse, FareTotal, FareTripRequest, FareUnavailableResponse, WsfStatus,
    },
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
        rate_limit::{Draft8Headers, LimitHit, LimitPolicy, draft8_headers},
    },
};

use super::{
    fares::{
        FareCatalogApiEnvelope, FareCatalogResponse, FareCatalogResponseBody,
        FareCatalogResponseMetadata, FareCatalogResult, FareQuoteApiEnvelope, FareQuoteResponse,
        FareQuoteResponseBody,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
};

/// encode the exact typed catalog or no-fare value for JSONB persistence
pub fn encode_persisted_fare_catalog(
    value: &FareCatalogResult,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match value {
        FareCatalogResult::Catalog(catalog) => write_catalog(&mut writer, catalog)?,
        FareCatalogResult::NoFare(no_fare) => write_no_fare(&mut writer, no_fare)?,
    }
    Ok(writer.finish())
}

/// encode the exact typed quote value for JSONB persistence
pub fn encode_persisted_fare_quote(value: &FareQuote) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    write_quote(&mut writer, value)?;
    Ok(writer.finish())
}

#[path = "public_fare_route_wire_generated.rs"]
mod generated;

// expose the canonical constructor source identity for contract verification
pub use generated::PUBLIC_FARE_WIRE_SOURCE_SHA256;

use generated::{
    CATALOG_FIELDS, CURRENT_CATALOG_FIELDS, CURRENT_QUOTE_FIELDS, DEFAULT_RATE_COMPARISON_FIELDS,
    DEFAULT_RATE_FIELDS, DEFAULT_RATES_FIELDS, ERROR_ENVELOPE_FIELDS, FRESHNESS_FIELDS,
    LINE_ITEM_FIELDS, LINE_ITEM_SELECTION_FIELDS, NO_FARE_FIELDS, NO_FARE_RESPONSE_FIELDS,
    NORMAL_ENVELOPE_FIELDS, QUOTE_FIELDS, STALE_QUOTE_FIELDS, TOTAL_FIELDS, TRIP_REQUEST_FIELDS,
    UNAVAILABLE_FIELDS,
};

const RATE_REFUSAL: &str = "Too many requests, please try again later.";

/// Distinguish GET representation transmission from implicit Express HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicFareReadMethod {
    Get,
    Head,
}

impl PublicFareReadMethod {
    /// Return the method token used by the shared buffered sender.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// Retain one limiter observation until its trusted partition digest is available.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicFareLimitMetadata {
    pub hit: LimitHit,
    pub observed_at_ms: u64,
    pub policy: LimitPolicy,
}

impl PublicFareLimitMetadata {
    /// Format the installed draft-8 fields from the already-selected trusted key.
    pub fn draft8_headers(self, sha256_first_six_bytes: [u8; 6]) -> Draft8Headers {
        draft8_headers(
            self.policy,
            self.hit,
            self.observed_at_ms,
            sha256_first_six_bytes,
        )
    }
}

/// Keep response metadata, limiter fields, and the exact buffered representation together.
pub struct PublicFareWireResponse {
    pub metadata: FareCatalogResponseMetadata,
    pub rate_limit: Option<PublicFareLimitMetadata>,
    representation: Vec<u8>,
}

impl PublicFareWireResponse {
    /// Lend the complete representation even when HEAD later suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply GET/HEAD validators and preserve the representation length for HEAD.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: PublicFareReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// Apply the same buffered sender without conditional-read semantics for POST.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// Finalize one prepared representation through the shared strong-ETag policy.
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

/// Encode one catalog decision with normal or shared-error envelope order.
pub(super) fn encode_catalog_response(
    response: &FareCatalogResponse,
    rate_limit: Option<PublicFareLimitMetadata>,
) -> Result<PublicFareWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        FareCatalogApiEnvelope::Route { wsf_status, body } => {
            write_route_envelope(&mut writer, *wsf_status, |writer| {
                write_catalog_body(writer, body)
            })?;
        }
        FareCatalogApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, *wsf_status, |writer| {
                write_catalog_body(writer, body)
            })?;
        }
    }
    Ok(PublicFareWireResponse {
        metadata: response.metadata,
        rate_limit,
        representation: writer.finish(),
    })
}

/// Encode one quote decision with normal or shared-error envelope order.
pub(super) fn encode_quote_response(
    response: &FareQuoteResponse,
    rate_limit: Option<PublicFareLimitMetadata>,
) -> Result<PublicFareWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        FareQuoteApiEnvelope::Route { wsf_status, body } => {
            write_route_envelope(&mut writer, *wsf_status, |writer| {
                write_quote_body(writer, body)
            })?;
        }
        FareQuoteApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, *wsf_status, |writer| {
                write_quote_body(writer, body)
            })?;
        }
    }
    Ok(PublicFareWireResponse {
        metadata: response.metadata,
        rate_limit,
        representation: writer.finish(),
    })
}

/// Encode the installed limiter's default string through the already-active API wrapper.
pub(super) fn encode_rate_refusal(
    wsf_status: WsfStatus,
    rate_limit: PublicFareLimitMetadata,
) -> Result<PublicFareWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    write_route_envelope(&mut writer, wsf_status, |writer| {
        writer.string(RATE_REFUSAL)
    })?;
    Ok(PublicFareWireResponse {
        metadata: FareCatalogResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status: 429,
            surrogate_control: "no-store",
            x_robots_tag: Some("noindex, noarchive"),
        },
        rate_limit: Some(rate_limit),
        representation: writer.finish(),
    })
}

/// Preserve the ordinary wrapper's status-first insertion order.
fn write_route_envelope(
    writer: &mut ScheduleJsonWriter,
    wsf_status: WsfStatus,
    body: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(NORMAL_ENVELOPE_FIELDS[0], |writer| {
            write_wsf_status(writer, wsf_status)
        })?;
        object.field(NORMAL_ENVELOPE_FIELDS[1], body)
    })
}

/// Preserve the shared error handler's body-first insertion order.
fn write_error_envelope(
    writer: &mut ScheduleJsonWriter,
    wsf_status: WsfStatus,
    body: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(ERROR_ENVELOPE_FIELDS[0], body)?;
        object.field(ERROR_ENVELOPE_FIELDS[1], |writer| {
            write_wsf_status(writer, wsf_status)
        })
    })
}

/// Write the exact catalog response union selected by the controller decision owner.
fn write_catalog_body(
    writer: &mut ScheduleJsonWriter,
    body: &FareCatalogResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        FareCatalogResponseBody::Current(response) => {
            write_current_catalog_response(writer, response)
        }
        FareCatalogResponseBody::NoFare(response) => write_no_fare_response(writer, response),
        FareCatalogResponseBody::Unavailable(response) => {
            write_unavailable_response(writer, response)
        }
        FareCatalogResponseBody::InternalError => write_internal_error(writer),
    }
}

/// Write the exact quote response union selected by the controller decision owner.
fn write_quote_body(
    writer: &mut ScheduleJsonWriter,
    body: &FareQuoteResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        FareQuoteResponseBody::Current(response) => write_current_quote_response(writer, response),
        FareQuoteResponseBody::NoFare(response) => write_no_fare_response(writer, response),
        FareQuoteResponseBody::Stale(response) => write_stale_quote_response(writer, response),
        FareQuoteResponseBody::Unavailable(response) => {
            write_unavailable_response(writer, response)
        }
        FareQuoteResponseBody::InternalError => write_internal_error(writer),
    }
}

/// Write the shared private-error projection without exposing its cause.
fn write_internal_error(writer: &mut ScheduleJsonWriter) -> Result<(), ScheduleWireError> {
    writer.object(|object| object.string("error", "internal_error"))
}

/// Preserve current catalog key order and omit only an absent enrichment.
fn write_current_catalog_response(
    writer: &mut ScheduleJsonWriter,
    response: &FareCurrentCatalogResponse,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(CURRENT_CATALOG_FIELDS[0], |writer| {
            write_catalog(writer, &response.catalog)
        })?;
        // Undefined default rates are omitted rather than serialized as null.
        if let Some(default_rates) = &response.default_rates {
            object.field(CURRENT_CATALOG_FIELDS[1], |writer| {
                write_default_rates(writer, default_rates)
            })?;
        }
        object.string(CURRENT_CATALOG_FIELDS[2], response.state.as_str())
    })
}

/// Preserve current quote response key order.
fn write_current_quote_response(
    writer: &mut ScheduleJsonWriter,
    response: &FareCurrentQuoteResponse,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(CURRENT_QUOTE_FIELDS[0], |writer| {
            write_quote(writer, &response.quote)
        })?;
        object.string(CURRENT_QUOTE_FIELDS[1], response.state.as_str())
    })
}

/// Preserve optional enrichment before the no-fare source value.
fn write_no_fare_response(
    writer: &mut ScheduleJsonWriter,
    response: &FareNoFareResponse,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // The conditional spread contributes no key when enrichment is absent.
        if let Some(default_rates) = &response.default_rates {
            object.field(NO_FARE_RESPONSE_FIELDS[0], |writer| {
                write_default_rates(writer, default_rates)
            })?;
        }
        object.field(NO_FARE_RESPONSE_FIELDS[1], |writer| {
            write_no_fare(writer, &response.no_fare)
        })?;
        object.string(NO_FARE_RESPONSE_FIELDS[2], response.state.as_str())
    })
}

/// Preserve stale quote fallback fields and the explicit source timestamp.
fn write_stale_quote_response(
    writer: &mut ScheduleJsonWriter,
    response: &FareStaleQuoteResponse,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string(STALE_QUOTE_FIELDS[0], &response.calculator_url)?;
        object.field(STALE_QUOTE_FIELDS[1], |writer| {
            write_quote(writer, &response.quote)
        })?;
        object.number(STALE_QUOTE_FIELDS[2], response.stale_at)?;
        object.string(STALE_QUOTE_FIELDS[3], response.state.as_str())
    })
}

/// Preserve the safe unavailable projection and normalized public reason.
fn write_unavailable_response(
    writer: &mut ScheduleJsonWriter,
    response: &FareUnavailableResponse,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string(UNAVAILABLE_FIELDS[0], &response.calculator_url)?;
        object.string(UNAVAILABLE_FIELDS[1], response.reason.as_str())?;
        object.string(UNAVAILABLE_FIELDS[2], response.state.as_str())
    })
}

/// Preserve the provider catalog constructor's key order and required null.
fn write_catalog(
    writer: &mut ScheduleJsonWriter,
    catalog: &FareCatalog,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        nullable_string(
            object,
            CATALOG_FIELDS[0],
            catalog.collection_description.as_deref(),
        )?;
        object.field(CATALOG_FIELDS[1], |writer| {
            writer.array(&catalog.fares, write_line_item)
        })?;
        object.field(CATALOG_FIELDS[2], |writer| {
            write_freshness(writer, &catalog.freshness)
        })?;
        object.string(CATALOG_FIELDS[3], catalog.kind.as_str())?;
        object.field(CATALOG_FIELDS[4], |writer| {
            write_trip_request(writer, &catalog.request)
        })
    })
}

/// Preserve each normalized WSF line-item field in constructor order.
fn write_line_item(
    writer: &mut ScheduleJsonWriter,
    line_item: &FareLineItem,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number(LINE_ITEM_FIELDS[0], line_item.amount)?;
        object.string(LINE_ITEM_FIELDS[1], &line_item.category)?;
        object.boolean(LINE_ITEM_FIELDS[2], line_item.direction_independent)?;
        object.number(LINE_ITEM_FIELDS[3], line_item.id)?;
        object.string(LINE_ITEM_FIELDS[4], &line_item.label)
    })
}

/// Preserve freshness constructor order rather than interface declaration order.
fn write_freshness(
    writer: &mut ScheduleJsonWriter,
    freshness: &FareFreshness,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number(FRESHNESS_FIELDS[0], freshness.fetched_at)?;
        object.string(FRESHNESS_FIELDS[1], &freshness.policy_version)?;
        nullable_string(
            object,
            FRESHNESS_FIELDS[2],
            freshness.source_cache_flush_date.as_deref(),
        )?;
        object.string(FRESHNESS_FIELDS[3], &freshness.valid_from)?;
        object.string(FRESHNESS_FIELDS[4], &freshness.valid_through)
    })
}

/// Preserve the controller-normalized trip request field order.
fn write_trip_request(
    writer: &mut ScheduleJsonWriter,
    request: &FareTripRequest,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| write_trip_request_fields(object, request))
}

/// Append trip fields to either trip or quote request objects.
fn write_trip_request_fields(
    object: &mut ScheduleJsonObject<'_>,
    request: &FareTripRequest,
) -> Result<(), ScheduleWireError> {
    write_trip_request_values(
        object,
        &request.arriving_terminal_id,
        &request.departing_terminal_id,
        request.round_trip,
        &request.trip_date,
    )
}

/// Append borrowed trip values without cloning strings for quote serialization.
fn write_trip_request_values(
    object: &mut ScheduleJsonObject<'_>,
    arriving_terminal_id: &str,
    departing_terminal_id: &str,
    round_trip: bool,
    trip_date: &str,
) -> Result<(), ScheduleWireError> {
    object.string(TRIP_REQUEST_FIELDS[0], arriving_terminal_id)?;
    object.string(TRIP_REQUEST_FIELDS[1], departing_terminal_id)?;
    object.boolean(TRIP_REQUEST_FIELDS[2], round_trip)?;
    object.string(TRIP_REQUEST_FIELDS[3], trip_date)
}

/// Preserve no-fare source order and required nullable strings.
fn write_no_fare(
    writer: &mut ScheduleJsonWriter,
    no_fare: &FareNoFare,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(NO_FARE_FIELDS[0], |writer| {
            write_freshness(writer, &no_fare.freshness)
        })?;
        object.string(NO_FARE_FIELDS[1], no_fare.kind.as_str())?;
        nullable_string(object, NO_FARE_FIELDS[2], no_fare.message.as_deref())?;
        object.field(NO_FARE_FIELDS[3], |writer| {
            write_trip_request(writer, &no_fare.request)
        })?;
        nullable_string(object, NO_FARE_FIELDS[4], no_fare.source_url.as_deref())
    })
}

/// Preserve quote constructor order and source total ordering.
fn write_quote(
    writer: &mut ScheduleJsonWriter,
    quote: &FareQuote,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(QUOTE_FIELDS[0], |writer| {
            write_freshness(writer, &quote.freshness)
        })?;
        object.string(QUOTE_FIELDS[1], quote.kind.as_str())?;
        object.field(QUOTE_FIELDS[2], |writer| {
            write_quote_request(writer, &quote.request)
        })?;
        object.field(QUOTE_FIELDS[3], |writer| {
            writer.array(&quote.totals, write_total)
        })
    })
}

/// Preserve trip fields before the controller-appended line-item array.
fn write_quote_request(
    writer: &mut ScheduleJsonWriter,
    request: &FareQuoteRequest,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        write_trip_request_values(
            object,
            &request.arriving_terminal_id,
            &request.departing_terminal_id,
            request.round_trip,
            &request.trip_date,
        )?;
        object.field("lineItems", |writer| {
            writer.array(&request.line_items, write_line_item_selection)
        })
    })
}

/// Preserve each selected fare id before its quantity.
fn write_line_item_selection(
    writer: &mut ScheduleJsonWriter,
    selection: &FareLineItemSelection,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number(LINE_ITEM_SELECTION_FIELDS[0], selection.fare_line_item_id)?;
        object.number(LINE_ITEM_SELECTION_FIELDS[1], selection.quantity)
    })
}

/// Preserve each WSF total field in mapped constructor order.
fn write_total(
    writer: &mut ScheduleJsonWriter,
    total: &FareTotal,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number(TOTAL_FIELDS[0], total.amount)?;
        object.string(TOTAL_FIELDS[1], &total.brief_description)?;
        object.string(TOTAL_FIELDS[2], &total.description)?;
        object.string(TOTAL_FIELDS[3], total.r#type.as_str())
    })
}

/// Preserve passenger before vehicle rates.
fn write_default_rates(
    writer: &mut ScheduleJsonWriter,
    rates: &FareDefaultRates,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field(DEFAULT_RATES_FIELDS[0], |writer| {
            write_default_rate_comparison(writer, &rates.passenger)
        })?;
        object.field(DEFAULT_RATES_FIELDS[1], |writer| {
            write_default_rate_comparison(writer, &rates.standard_vehicle)
        })
    })
}

/// Preserve required nullable one-way and round-trip rate fields.
fn write_default_rate_comparison(
    writer: &mut ScheduleJsonWriter,
    comparison: &FareDefaultRateComparison,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        nullable_default_rate(
            object,
            DEFAULT_RATE_COMPARISON_FIELDS[0],
            comparison.one_way.as_ref(),
        )?;
        nullable_default_rate(
            object,
            DEFAULT_RATE_COMPARISON_FIELDS[1],
            comparison.round_trip.as_ref(),
        )
    })
}

/// Write one present rate or its explicit JSON null.
fn nullable_default_rate(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    rate: Option<&FareDefaultRate>,
) -> Result<(), ScheduleWireError> {
    object.field(key, |writer| match rate {
        Some(rate) => write_default_rate(writer, rate),
        None => writer.null(),
    })
}

/// Preserve amount, source freshness, and independent rate state.
fn write_default_rate(
    writer: &mut ScheduleJsonWriter,
    rate: &FareDefaultRate,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number(DEFAULT_RATE_FIELDS[0], rate.amount)?;
        object.field(DEFAULT_RATE_FIELDS[1], |writer| {
            write_freshness(writer, &rate.freshness)
        })?;
        object.string(DEFAULT_RATE_FIELDS[2], rate.state.as_str())
    })
}

/// Write a required nullable string without conflating null and omission.
fn nullable_string(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    object.field(key, |writer| match value {
        Some(value) => writer.string(value),
        None => writer.null(),
    })
}

#[cfg(test)]
#[path = "public_fare_route_tests.rs"]
mod tests;
