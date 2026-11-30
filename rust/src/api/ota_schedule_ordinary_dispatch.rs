//! Bind the OTA manifest and cache-only schedule POST registrations to retained owners.
//!
//! This boundary consumes only a sealed ordinary resolution and an already-decoded OTA body.
//! It neither executes outer middleware nor acquires provider, database, listener, or worker
//! authority. Every unresolved middleware, body, or path condition remains a nonterminal handoff.

use crate::{
    contract::generated_backend_operations::BackendHttpOperation,
    http::{
        api_policy::ApiClass,
        body_policy::BodyProfile,
        ingress_dispatch::{ApiErrorBoundary, IngressBody, IngressMount},
        rate_limit::{LimitPolicy, ordinary_limit},
    },
};

use super::{
    current_schedule::CurrentServiceDate,
    ordinary_api_dispatch::{
        DecodedRouteParameter, OrdinaryApiEndpoint, OrdinaryApiResolution,
        OrdinaryApiResolutionKind, RouteParameterDecodeError,
    },
    ota_manifest::{OtaManifestEffects, OtaManifestJson},
    ota_manifest_route_wire::{OtaManifestWireResponse, serve_ota_manifest_route},
    public_schedule_json::ScheduleWireError,
    public_schedule_route_wire::{
        PublicScheduleRouteStatusPort, PublicScheduleWireResponse,
        read_cached_public_schedule_route,
    },
    public_schedule_service::{
        PublicScheduleCachePort, PublicScheduleInput, PublicScheduleService,
    },
    public_schedule_wire::PublicScheduleLiveWire,
};

const OTA_MANIFEST: &str = "http.api-ota.post.api-ota-manifest";
const CURRENT_SCHEDULE_POST: &str = "http.api-schedule.post.api-schedule-departingid-arrivingid";
const DATED_SCHEDULE_POST: &str = "http.api-schedule.post.api-schedule-departingid-arrivingid-date";

/// Already-decoded route input supplied after the installed common JSON parser.
pub struct OtaScheduleOrdinaryDispatchInput {
    pub ota_manifest_body: Option<OtaManifestJson>,
}

impl OtaScheduleOrdinaryDispatchInput {
    /// Supply one exact decoded OTA value without reparsing or normalizing it.
    pub const fn ota_manifest(body: OtaManifestJson) -> Self {
        Self {
            ota_manifest_body: Some(body),
        }
    }

    /// Supply no OTA body for cache-only schedule POST registrations.
    pub const fn without_ota_body() -> Self {
        Self {
            ota_manifest_body: None,
        }
    }
}

/// Body ownership still owed by the installed common JSON decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OtaScheduleBodyProfile {
    OtaManifestJson,
}

/// A nonterminal return to an already-installed middleware or decoder owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OtaScheduleOrdinaryDispatchHandoff {
    OrdinaryMiddleware,
    NotOtaScheduleOperation,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
    BodyDecoder(OtaScheduleBodyProfile),
}

/// Exact retained route family selected by one registered identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OtaScheduleOrdinaryRouteFamily {
    OtaManifest,
    CurrentSchedulePost,
    DatedSchedulePost,
}

/// The only request method admitted by all three registered operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OtaScheduleOrdinaryMethod {
    Post,
}

/// A canonical route ready for its retained owner, or one nonterminal handoff.
pub enum OtaScheduleOrdinaryDispatch {
    Route(OtaScheduleOrdinaryRoute),
    Handoff(OtaScheduleOrdinaryDispatchHandoff),
}

/// Every reviewed registered identity grouped by its actual route owner.
pub enum OtaScheduleOrdinaryRoute {
    OtaManifest(OtaManifestDispatchRoute),
    CurrentSchedulePost(CurrentSchedulePostDispatchRoute),
    DatedSchedulePost(DatedSchedulePostDispatchRoute),
}

impl OtaScheduleOrdinaryRoute {
    /// Return the exact generated registration retained by the ordinary resolver.
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        match self {
            Self::OtaManifest(route) => route.operation,
            Self::CurrentSchedulePost(route) => route.operation,
            Self::DatedSchedulePost(route) => route.operation,
        }
    }

    /// Return the retained route owner without consuming decoded values.
    pub const fn family(&self) -> OtaScheduleOrdinaryRouteFamily {
        match self {
            Self::OtaManifest(_) => OtaScheduleOrdinaryRouteFamily::OtaManifest,
            Self::CurrentSchedulePost(_) => OtaScheduleOrdinaryRouteFamily::CurrentSchedulePost,
            Self::DatedSchedulePost(_) => OtaScheduleOrdinaryRouteFamily::DatedSchedulePost,
        }
    }

    /// Preserve the exact method admitted by the registered handler.
    pub const fn method(&self) -> OtaScheduleOrdinaryMethod {
        OtaScheduleOrdinaryMethod::Post
    }

    /// Return the outer API class that must already have admitted this route.
    pub const fn api_class(&self) -> ApiClass {
        match self {
            Self::OtaManifest(_) => ApiClass::Ota,
            Self::CurrentSchedulePost(_) | Self::DatedSchedulePost(_) => ApiClass::AnonymousRead,
        }
    }

    /// Return the already-selected common JSON parser profile.
    pub const fn body_profile(&self) -> BodyProfile {
        BodyProfile::CommonJson
    }

    /// Return the installed route-class limiter without admitting or mutating it.
    pub const fn limiter_policy(&self) -> Option<LimitPolicy> {
        ordinary_limit(self.api_class())
    }
}

/// One decoded OTA request retaining top-level manifest response ownership.
pub struct OtaManifestDispatchRoute {
    operation: &'static BackendHttpOperation,
    body: OtaManifestJson,
}

impl OtaManifestDispatchRoute {
    /// Borrow the exact decoded body passed to the retained OTA handler.
    pub const fn body(&self) -> &OtaManifestJson {
        &self.body
    }

    /// Execute the actual top-level OTA wire owner through its typed effect boundary.
    pub async fn execute<E: OtaManifestEffects>(
        self,
        effects: &E,
    ) -> Result<OtaManifestWireResponse, ScheduleWireError> {
        serve_ota_manifest_route(&self.body, effects).await
    }
}

/// One cache-only current schedule POST awaiting the runtime's typed service date.
pub struct CurrentSchedulePostDispatchRoute {
    operation: &'static BackendHttpOperation,
    departing_id: String,
    arriving_id: String,
}

impl CurrentSchedulePostDispatchRoute {
    /// Borrow both exact decoded directional terminal identities.
    pub fn terminal_ids(&self) -> (&str, &str) {
        (&self.departing_id, &self.arriving_id)
    }

    /// Execute the actual cache-only route without worker, provider, timer, or history authority.
    pub fn execute<P>(
        self,
        service: &PublicScheduleService,
        date: CurrentServiceDate<'_>,
        ports: &mut P,
    ) -> Result<PublicScheduleWireResponse, ScheduleWireError>
    where
        P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
        P::LiveSnapshot: PublicScheduleLiveWire,
    {
        read_cached_public_schedule_route(
            service,
            PublicScheduleInput {
                arriving_id: &self.arriving_id,
                date: date.as_str(),
                departing_id: &self.departing_id,
            },
            ports,
        )
    }
}

/// One cache-only dated schedule POST retaining every decoded path segment.
pub struct DatedSchedulePostDispatchRoute {
    operation: &'static BackendHttpOperation,
    departing_id: String,
    arriving_id: String,
    date: String,
}

impl DatedSchedulePostDispatchRoute {
    /// Borrow the exact input passed to the cache-only service owner.
    pub fn input(&self) -> PublicScheduleInput<'_> {
        PublicScheduleInput {
            arriving_id: &self.arriving_id,
            date: &self.date,
            departing_id: &self.departing_id,
        }
    }

    /// Execute the actual cache-only route without worker, provider, timer, or history authority.
    pub fn execute<P>(
        self,
        service: &PublicScheduleService,
        ports: &mut P,
    ) -> Result<PublicScheduleWireResponse, ScheduleWireError>
    where
        P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
        P::LiveSnapshot: PublicScheduleLiveWire,
    {
        let input = PublicScheduleInput {
            arriving_id: &self.arriving_id,
            date: &self.date,
            departing_id: &self.departing_id,
        };
        read_cached_public_schedule_route(service, input, ports)
    }
}

/// Dispatch one sealed registered operation without owning any outer error response.
pub fn dispatch_ota_schedule_ordinary(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: OtaScheduleOrdinaryDispatchInput,
) -> OtaScheduleOrdinaryDispatch {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Public(_)) => {
            return OtaScheduleOrdinaryDispatch::Handoff(
                OtaScheduleOrdinaryDispatchHandoff::NotOtaScheduleOperation,
            );
        }
        _ => {
            return OtaScheduleOrdinaryDispatch::Handoff(
                OtaScheduleOrdinaryDispatchHandoff::OrdinaryMiddleware,
            );
        }
    };
    // reject unrelated registered handlers before decoding their component values
    if !is_ota_schedule_operation(operation.id) {
        return OtaScheduleOrdinaryDispatch::Handoff(
            OtaScheduleOrdinaryDispatchHandoff::NotOtaScheduleOperation,
        );
    }
    // require the exact generated registration and already-selected outer policy
    if !is_exact_registration(operation) || !has_expected_outer_context(resolution, operation.id) {
        return OtaScheduleOrdinaryDispatch::Handoff(
            OtaScheduleOrdinaryDispatchHandoff::OrdinaryMiddleware,
        );
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return OtaScheduleOrdinaryDispatch::Handoff(
                OtaScheduleOrdinaryDispatchHandoff::RouteParameters(error),
            );
        }
    };
    dispatch_registered_operation(
        operation,
        resolution.ingress().request().method,
        &parameters,
        input,
    )
}

/// Bind one exact registration and method to its retained typed route owner.
fn dispatch_registered_operation(
    operation: &'static BackendHttpOperation,
    method: &str,
    parameters: &[DecodedRouteParameter<'_>],
    input: OtaScheduleOrdinaryDispatchInput,
) -> OtaScheduleOrdinaryDispatch {
    let route = match (operation.id, method) {
        (OTA_MANIFEST, "POST") => {
            // require the existing decoder's exact OTA value before handler construction
            let Some(body) = input.ota_manifest_body else {
                return OtaScheduleOrdinaryDispatch::Handoff(
                    OtaScheduleOrdinaryDispatchHandoff::BodyDecoder(
                        OtaScheduleBodyProfile::OtaManifestJson,
                    ),
                );
            };
            OtaScheduleOrdinaryRoute::OtaManifest(OtaManifestDispatchRoute { operation, body })
        }
        (CURRENT_SCHEDULE_POST, "POST") => {
            OtaScheduleOrdinaryRoute::CurrentSchedulePost(CurrentSchedulePostDispatchRoute {
                operation,
                departing_id: match parameter(parameters, "departingId") {
                    Ok(value) => value,
                    Err(handoff) => return OtaScheduleOrdinaryDispatch::Handoff(handoff),
                },
                arriving_id: match parameter(parameters, "arrivingId") {
                    Ok(value) => value,
                    Err(handoff) => return OtaScheduleOrdinaryDispatch::Handoff(handoff),
                },
            })
        }
        (DATED_SCHEDULE_POST, "POST") => {
            OtaScheduleOrdinaryRoute::DatedSchedulePost(DatedSchedulePostDispatchRoute {
                operation,
                departing_id: match parameter(parameters, "departingId") {
                    Ok(value) => value,
                    Err(handoff) => return OtaScheduleOrdinaryDispatch::Handoff(handoff),
                },
                arriving_id: match parameter(parameters, "arrivingId") {
                    Ok(value) => value,
                    Err(handoff) => return OtaScheduleOrdinaryDispatch::Handoff(handoff),
                },
                date: match parameter(parameters, "date") {
                    Ok(value) => value,
                    Err(handoff) => return OtaScheduleOrdinaryDispatch::Handoff(handoff),
                },
            })
        }
        _ => {
            return OtaScheduleOrdinaryDispatch::Handoff(
                OtaScheduleOrdinaryDispatchHandoff::OrdinaryMiddleware,
            );
        }
    };
    OtaScheduleOrdinaryDispatch::Route(route)
}

/// Recognize only the three reviewed registered operation identities.
fn is_ota_schedule_operation(operation_id: &str) -> bool {
    matches!(
        operation_id,
        OTA_MANIFEST | CURRENT_SCHEDULE_POST | DATED_SCHEDULE_POST
    )
}

/// Pin each identity to its generated surface, path, and method declaration.
fn is_exact_registration(operation: &BackendHttpOperation) -> bool {
    let expected = match operation.id {
        OTA_MANIFEST => ("api-ota", "/api/ota/manifest"),
        CURRENT_SCHEDULE_POST => ("api-schedule", "/api/schedule/{departingId}/{arrivingId}"),
        DATED_SCHEDULE_POST => (
            "api-schedule",
            "/api/schedule/{departingId}/{arrivingId}/{date}",
        ),
        _ => return false,
    };
    operation.surface == expected.0 && operation.path == expected.1 && operation.methods == ["POST"]
}

/// Require the existing class, common parser, and ordinary error owner before dispatch.
fn has_expected_outer_context(
    resolution: &OrdinaryApiResolution<'_, '_>,
    operation_id: &str,
) -> bool {
    let expected_class = match operation_id {
        OTA_MANIFEST => ApiClass::Ota,
        CURRENT_SCHEDULE_POST | DATED_SCHEDULE_POST => ApiClass::AnonymousRead,
        _ => return false,
    };
    matches!(
        resolution.ingress().selection().mount,
        IngressMount::OrdinaryApi(class) if class == expected_class
    ) && resolution.ingress().selection().body == IngressBody::Verified(BodyProfile::CommonJson)
        && resolution.ingress().selection().api_error_boundary == ApiErrorBoundary::Ordinary
}

/// Copy one actual decoded path component rather than its encoded request spelling.
fn parameter(
    parameters: &[DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, OtaScheduleOrdinaryDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(OtaScheduleOrdinaryDispatchHandoff::MissingRouteParameter(
            name,
        ))
}

#[cfg(test)]
#[path = "ota_schedule_ordinary_dispatch_tests.rs"]
mod tests;
