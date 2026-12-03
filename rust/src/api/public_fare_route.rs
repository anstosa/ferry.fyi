//! Own public fare route admission, request projection, service execution, and final status timing.

use std::sync::{Arc, Mutex};

use js_json_text::{Json, Kind};

use crate::{
    contract::{FareLineItemSelection, FareQuoteRequest, FareTripRequest, WsfStatus},
    http::rate_limit::{IpPartition, LimitPolicy, MemoryLimiter},
};

use super::{
    fares::{
        FareCatalogReadOutcome, FareProviderUnavailableReason, FareQuoteReadOutcome,
        handle_get_fare_catalog, handle_post_fare_quote, parse_fare_catalog_request,
        parse_fare_quote_request,
    },
    public_fare_catalog_service::{
        EnrichedPublicFareCatalog, PublicFareDefaultRateTasks, PublicFareQueryEffects,
        get_enriched_public_fare_catalog, get_public_fare_quote,
    },
    public_fare_route_wire::{
        PublicFareLimitMetadata, PublicFareWireResponse, encode_catalog_response,
        encode_quote_response, encode_rate_refusal,
    },
    public_schedule_json::ScheduleWireError,
};

const MINUTE_MS: u64 = 60 * 1_000;

/// The controller-local limiter is fixed and independent from the outer anonymous-read budget.
pub const PUBLIC_FARE_RATE_LIMIT_POLICY: LimitPolicy = LimitPolicy {
    identifier: "fares",
    environment_variable: "",
    default_limit: 60,
    window_ms: MINUTE_MS,
};

/// Preserve the three catalog query values before controller normalization.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PublicFareCatalogQuery<'a> {
    pub arriving_terminal_id: Option<&'a str>,
    pub departing_terminal_id: Option<&'a str>,
    pub trip_date: Option<&'a str>,
}

impl PublicFareCatalogQuery<'_> {
    /// Apply the canonical controller parser and force one-way lookup mode.
    pub fn parse(self) -> Option<FareTripRequest> {
        parse_fare_catalog_request(
            self.departing_terminal_id,
            self.arriving_terminal_id,
            self.trip_date,
        )
    }
}

/// Sample WSF status only after route admission and every awaited service effect finish.
pub trait PublicFareRouteStatusPort {
    /// Return the final ordinary API status object for this send.
    fn wsf_status(&mut self) -> WsfStatus;
}

/// A synchronization failure closes the nested limiter rather than resetting its budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicFareRateLimitError {
    Poisoned,
}

/// Own one process-local nested budget and the active default-rate task registry.
#[derive(Clone)]
pub struct PublicFareRoute {
    default_rate_tasks: Arc<PublicFareDefaultRateTasks>,
    limiter: Arc<Mutex<MemoryLimiter<IpPartition>>>,
}

impl Default for PublicFareRoute {
    /// Construct one route owner with the fixed production limiter policy.
    fn default() -> Self {
        Self::new(Arc::new(PublicFareDefaultRateTasks::default()))
    }
}

impl PublicFareRoute {
    /// Bind an existing process-wide task owner to one independent fare limiter instance.
    pub fn new(default_rate_tasks: Arc<PublicFareDefaultRateTasks>) -> Self {
        Self {
            default_rate_tasks,
            limiter: Arc::new(Mutex::new(MemoryLimiter::new(
                PUBLIC_FARE_RATE_LIMIT_POLICY,
                None,
            ))),
        }
    }

    /// Construct a smaller deterministic budget only inside focused route tests.
    #[cfg(test)]
    pub(super) fn with_test_limit(limit: u64) -> Self {
        let limit = limit.to_string();
        Self {
            default_rate_tasks: Arc::new(PublicFareDefaultRateTasks::default()),
            limiter: Arc::new(Mutex::new(MemoryLimiter::new(
                PUBLIC_FARE_RATE_LIMIT_POLICY,
                Some(&limit),
            ))),
        }
    }

    /// Admit, parse, execute, and encode one GET or implicit HEAD catalog request.
    pub async fn read_catalog<E, S>(
        &self,
        effects: Arc<E>,
        query: PublicFareCatalogQuery<'_>,
        trusted_partition: IpPartition,
        now_ms: u64,
        status: &mut S,
    ) -> Result<PublicFareWireResponse, ScheduleWireError>
    where
        E: PublicFareQueryEffects + Send + 'static,
        S: PublicFareRouteStatusPort,
    {
        let rate_limit = match self.admit(trusted_partition, now_ms) {
            Ok(rate_limit) => rate_limit,
            // A poisoned limiter follows the shared private-error boundary.
            Err(PublicFareRateLimitError::Poisoned) => {
                let response = handle_get_fare_catalog(
                    FareCatalogReadOutcome::Failed,
                    None,
                    status.wsf_status(),
                );
                return encode_catalog_response(&response, None);
            }
        };
        // The nested middleware rejects before parsing or starting service effects.
        if rate_limit.hit.is_blocked() {
            return encode_rate_refusal(status.wsf_status(), rate_limit);
        }
        let response = match query.parse() {
            Some(request) => {
                let request = Arc::new(request);
                let outcome = get_enriched_public_fare_catalog(
                    Arc::clone(&self.default_rate_tasks),
                    effects,
                    request,
                )
                .await;
                match outcome {
                    Ok(EnrichedPublicFareCatalog {
                        default_rates,
                        outcome,
                    }) => handle_get_fare_catalog(
                        FareCatalogReadOutcome::Completed(Arc::unwrap_or_clone(outcome)),
                        Arc::unwrap_or_clone(default_rates),
                        status.wsf_status(),
                    ),
                    Err(_) => handle_get_fare_catalog(
                        FareCatalogReadOutcome::Failed,
                        None,
                        status.wsf_status(),
                    ),
                }
            }
            // Invalid inputs remain a successful typed unavailable response.
            None => handle_get_fare_catalog(
                FareCatalogReadOutcome::Completed(
                    super::fares::PublicFareCatalogOutcome::Unavailable(
                        FareProviderUnavailableReason::InvalidRequest,
                    ),
                ),
                None,
                status.wsf_status(),
            ),
        };
        encode_catalog_response(&response, Some(rate_limit))
    }

    /// Admit, project, execute, and encode one POST quote request.
    pub async fn quote<J, E, S>(
        &self,
        effects: Arc<E>,
        json: &J,
        root: Option<J::Node>,
        trusted_partition: IpPartition,
        now_ms: u64,
        status: &mut S,
    ) -> Result<PublicFareWireResponse, ScheduleWireError>
    where
        J: Json,
        E: PublicFareQueryEffects + Send + 'static,
        S: PublicFareRouteStatusPort,
    {
        let rate_limit = match self.admit(trusted_partition, now_ms) {
            Ok(rate_limit) => rate_limit,
            // A poisoned limiter follows the shared private-error boundary.
            Err(PublicFareRateLimitError::Poisoned) => {
                let response =
                    handle_post_fare_quote(FareQuoteReadOutcome::Failed, status.wsf_status());
                return encode_quote_response(&response, None);
            }
        };
        // The nested middleware rejects before body projection or service effects.
        if rate_limit.hit.is_blocked() {
            return encode_rate_refusal(status.wsf_status(), rate_limit);
        }
        let outcome = match project_fare_quote_request(json, root) {
            Some(request) => match get_public_fare_quote(effects.as_ref(), &request).await {
                Ok(outcome) => FareQuoteReadOutcome::Completed(outcome),
                Err(_) => FareQuoteReadOutcome::Failed,
            },
            // The controller returns the same typed response for every shape rejection.
            None => {
                FareQuoteReadOutcome::Completed(super::fares::PublicFareQuoteOutcome::Unavailable(
                    FareProviderUnavailableReason::InvalidRequest,
                ))
            }
        };
        let response = handle_post_fare_quote(outcome, status.wsf_status());
        encode_quote_response(&response, Some(rate_limit))
    }

    /// Apply one existing minute-maintenance tick without starting a timer.
    pub fn rotate_limiter(&self) -> Result<(), PublicFareRateLimitError> {
        let mut limiter = self
            .limiter
            .lock()
            .map_err(|_| PublicFareRateLimitError::Poisoned)?;
        limiter.rotate();
        Ok(())
    }

    /// Count one trusted partition before any request-specific work begins.
    fn admit(
        &self,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> Result<PublicFareLimitMetadata, PublicFareRateLimitError> {
        let mut limiter = self
            .limiter
            .lock()
            .map_err(|_| PublicFareRateLimitError::Poisoned)?;
        let hit = limiter.hit(trusted_partition, now_ms);
        Ok(PublicFareLimitMetadata {
            hit,
            observed_at_ms: now_ms,
            policy: PUBLIC_FARE_RATE_LIMIT_POLICY,
        })
    }
}

/// Project the controller's permissive quote body while ignoring undeclared fields.
pub fn project_fare_quote_request<J: Json>(
    json: &J,
    root: Option<J::Node>,
) -> Option<FareQuoteRequest> {
    let root = root?;
    // Arrays null and primitives fail the controller's initial object gate.
    if !matches!(json.kind(root), Kind::Object) {
        return None;
    }
    let departing_terminal_id = string_field(json, root, "departingTerminalId");
    let arriving_terminal_id = string_field(json, root, "arrivingTerminalId");
    let trip_date = string_field(json, root, "tripDate");
    let line_items = json.field(root, "lineItems")?;
    // Only a dense decoded array satisfies Array.isArray.
    if !matches!(json.kind(line_items), Kind::Array) {
        return None;
    }
    let count = json.array_len(line_items)?;
    let mut selections = Vec::with_capacity(count);
    // Retain each input item and its original array order.
    for index in 0..count {
        let item = json.array_item(line_items, index)?;
        // Nulls arrays and primitive entries fail the per-item object gate.
        if !matches!(json.kind(item), Kind::Object) {
            return None;
        }
        selections.push(FareLineItemSelection {
            fare_line_item_id: number_field(json, item, "fareLineItemId")?,
            quantity: number_field(json, item, "quantity")?,
        });
    }
    parse_fare_quote_request(
        departing_terminal_id,
        arriving_terminal_id,
        trip_date,
        Some(&selections),
    )
}

/// Read one exact string field without JavaScript coercion.
fn string_field<'a, J: Json>(json: &'a J, root: J::Node, field: &str) -> Option<&'a str> {
    let node = json.field(root, field)?;
    match json.kind(node) {
        Kind::String(value) => Some(value),
        _ => None,
    }
}

/// Read one exact numeric field without finite or integer narrowing.
fn number_field<J: Json>(json: &J, root: J::Node, field: &str) -> Option<f64> {
    let node = json.field(root, field)?;
    match json.kind(node) {
        Kind::Number(value) => Some(value),
        _ => None,
    }
}
