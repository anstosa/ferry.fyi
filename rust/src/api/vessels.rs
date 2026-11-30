//! public vessel snapshot assembly and get-route response decisions

extern crate alloc;

use alloc::{boxed::Box, collections::BTreeMap, string::String};

use crate::contract::{HttpMethod, Vessel, VesselSnapshot, WsfStatus};

/// one private model read projected through the canonical public vessel
#[derive(Clone, Debug, PartialEq)]
pub struct VesselSnapshotRow {
    pub status_updated_at_ms: Option<f64>,
    pub vessel: Vessel,
}

/// assemble the canonical coherent snapshot from one keyed model read
pub fn assemble_public_vessel_snapshot(
    rows: BTreeMap<String, VesselSnapshotRow>,
) -> VesselSnapshot {
    let mut source_updated_at: Option<f64> = None;
    let mut vessels = BTreeMap::new();
    // project every model row while retaining only finite source observations
    for (key, row) in rows {
        // convert the current millisecond model timestamp to public epoch seconds
        if let Some(status_updated_at_ms) = row.status_updated_at_ms
            && status_updated_at_ms.is_finite()
        {
            let seconds = status_updated_at_ms / 1_000.0;
            source_updated_at =
                Some(source_updated_at.map_or(seconds, |current| current.min(seconds)));
        }
        vessels.insert(key, row.vessel);
    }
    VesselSnapshot {
        source_updated_at,
        vessels,
    }
}

/// exact public service result for one vessel lookup
#[derive(Clone, Debug, PartialEq)]
pub enum PublicVesselResult {
    Available { vessel: Box<Vessel> },
    NotFound,
    Warming,
}

/// classify a model lookup using the current service readiness rule
pub fn classify_public_vessel(
    vessel: Option<Vessel>,
    service_status: WsfStatus,
) -> PublicVesselResult {
    match vessel {
        Some(vessel) => PublicVesselResult::Available {
            vessel: Box::new(vessel),
        },
        None if service_status.core_ready == Some(true) => PublicVesselResult::NotFound,
        None => PublicVesselResult::Warming,
    }
}

/// completed directory read or one private rejected service effect
#[derive(Clone, Debug, PartialEq)]
pub enum VesselDirectoryReadOutcome {
    Completed(BTreeMap<String, Vessel>),
    Failed,
}

/// completed snapshot read or one private rejected service effect
#[derive(Clone, Debug, PartialEq)]
pub enum VesselSnapshotReadOutcome {
    Completed(VesselSnapshot),
    Failed,
}

/// completed detail read or one private rejected service effect
#[derive(Clone, Debug, PartialEq)]
pub enum VesselDetailReadOutcome {
    Completed(PublicVesselResult),
    Failed,
}

/// exact error values returned by the ordinary api boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VesselErrorBody {
    InternalError,
    RefreshUnavailable,
    ResourceNotFound,
}

impl VesselErrorBody {
    /// return the exact public error field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::RefreshUnavailable => "Unable to refresh vessel data",
            Self::ResourceNotFound => "resource_not_found",
        }
    }
}

/// exact availability status returned by the vessel detail route
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VesselStatusBody {
    Warming,
}

impl VesselStatusBody {
    /// return the exact public status field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::Warming => "warming",
        }
    }
}

/// typed body admitted inside the ordinary api envelope
#[derive(Clone, Debug, PartialEq)]
pub enum VesselResponseBody {
    Directory(BTreeMap<String, Vessel>),
    Error(VesselErrorBody),
    Snapshot(VesselSnapshot),
    Status(VesselStatusBody),
    Vessel(Box<Vessel>),
}

/// preserve the current wrapper and error-handler field ordering boundaries
#[derive(Clone, Debug, PartialEq)]
pub enum VesselApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: VesselResponseBody,
    },
    ErrorHandler {
        body: VesselResponseBody,
        wsf_status: WsfStatus,
    },
}

/// handler-adjacent metadata shared by the public vessel get routes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VesselResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral public vessel response
#[derive(Clone, Debug, PartialEq)]
pub struct VesselResponse {
    pub envelope: VesselApiEnvelope,
    pub metadata: VesselResponseMetadata,
}

impl VesselResponse {
    /// preserve express implicit head while retaining semantic response metadata
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// map one fleet-directory read through the ordinary api wrapper
pub fn handle_list_vessels(
    outcome: VesselDirectoryReadOutcome,
    wsf_status: WsfStatus,
) -> VesselResponse {
    match outcome {
        VesselDirectoryReadOutcome::Completed(vessels) => route_response(
            200,
            VesselResponseBody::Directory(vessels),
            wsf_status,
            None,
        ),
        VesselDirectoryReadOutcome::Failed => failed_response(wsf_status),
    }
}

/// map one coherent snapshot read through the ordinary api wrapper
pub fn handle_get_vessel_snapshot(
    outcome: VesselSnapshotReadOutcome,
    wsf_status: WsfStatus,
) -> VesselResponse {
    match outcome {
        VesselSnapshotReadOutcome::Completed(snapshot) => route_response(
            200,
            VesselResponseBody::Snapshot(snapshot),
            wsf_status,
            None,
        ),
        VesselSnapshotReadOutcome::Failed => failed_response(wsf_status),
    }
}

/// Match the handled POST failure, not the generic middleware error envelope.
pub fn vessel_refresh_failure_response(wsf_status: WsfStatus) -> VesselResponse {
    route_response(
        502,
        VesselResponseBody::Error(VesselErrorBody::RefreshUnavailable),
        wsf_status,
        Some("noindex, noarchive"),
    )
}

/// map one public vessel lookup through its route-specific states
pub fn handle_get_vessel(
    outcome: VesselDetailReadOutcome,
    wsf_status: WsfStatus,
) -> VesselResponse {
    match outcome {
        VesselDetailReadOutcome::Completed(PublicVesselResult::Available { vessel }) => {
            route_response(200, VesselResponseBody::Vessel(vessel), wsf_status, None)
        }
        VesselDetailReadOutcome::Completed(PublicVesselResult::Warming) => route_response(
            503,
            VesselResponseBody::Status(VesselStatusBody::Warming),
            wsf_status,
            Some("noindex, noarchive"),
        ),
        VesselDetailReadOutcome::Completed(PublicVesselResult::NotFound) => route_response(
            404,
            VesselResponseBody::Error(VesselErrorBody::ResourceNotFound),
            wsf_status,
            Some("noindex, noarchive"),
        ),
        VesselDetailReadOutcome::Failed => failed_response(wsf_status),
    }
}

/// build one response produced by a registered vessel route
fn route_response(
    status: u16,
    body: VesselResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> VesselResponse {
    VesselResponse {
        envelope: VesselApiEnvelope::Route { wsf_status, body },
        metadata: metadata(status, x_robots_tag),
    }
}

/// hide one rejected service effect behind the shared error handler
fn failed_response(wsf_status: WsfStatus) -> VesselResponse {
    VesselResponse {
        envelope: VesselApiEnvelope::ErrorHandler {
            body: VesselResponseBody::Error(VesselErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// bind ordinary live-api response metadata
const fn metadata(status: u16, x_robots_tag: Option<&'static str>) -> VesselResponseMetadata {
    VesselResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
