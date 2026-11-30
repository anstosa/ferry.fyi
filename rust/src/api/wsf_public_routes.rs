//! actual terminal, vessel, and camera public-read service composition

use crate::{
    contract::WsfStatus,
    jobs::{
        public_camera_frame_service::{
            PublicCameraFrameServiceResult, PublicCameraFrameSourceTimestamp,
        },
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::{WsfRefreshTerminalCache, WsfRefreshTerminalCacheRead},
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
    persistence::wsf_terminal_docks_sql::WsfTerminalDockSqlTransport,
};

use super::{
    bulletin_refresh::{
        BulletinFreshness, BulletinReadMethod, BulletinRefreshFailure, BulletinRefreshWait,
        read_bulletin_freshness,
    },
    camera_line_detection::CameraLineDetectionReadOutcome,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
    terminals::{TerminalErrorBody, TerminalStatusBody},
    vessel_refresh::VesselRefreshWait,
    vessels::{VesselErrorBody, VesselStatusBody},
    wsf_public_route_wire::{
        WsfPublicRouteStatusPort, WsfPublicWireResponse, encode_camera_frame_body,
        encode_camera_line_detection_body, error_body, internal_error, invalid_camera_ids_body,
        route_bytes, source_updated_at_body, status_body,
    },
    wsf_terminal_public_wire::{
        WsfPublicTerminalWireResult, WsfTerminalPublicDockWarning,
        encode_wsf_terminal_directory_wire_from_sql, read_wsf_public_terminal_wire_from_sql,
    },
    wsf_vessel_public_wire::{
        WsfPublicVesselWireResult, encode_wsf_vessel_public_wire,
        encode_wsf_vessel_snapshot_wire_from_view, write_wsf_vessel_publication,
    },
    wsf_vessel_refresh_actual::{WsfVesselRefreshWireFailure, read_wsf_vessel_refresh_wire},
};

/// read the live terminal directory after optional dock SQL completes
pub async fn read_wsf_terminal_directory_route<A, T, W, S>(
    cache: WsfRefreshTerminalCacheRead<WsfRouteStaticMetadata>,
    dock_transport: &mut T,
    warn: &mut W,
    bulletin_authority: &mut A,
    status: &mut S,
) -> WsfPublicWireResponse
where
    A: WsfBulletinNormalizationAuthority,
    T: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
    S: WsfPublicRouteStatusPort,
{
    match encode_wsf_terminal_directory_wire_from_sql(
        &cache,
        dock_transport,
        warn,
        bulletin_authority,
    )
    .await
    {
        Ok(body) => route_bytes(200, body, status.wsf_status(), None),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// Read one actual held terminal without querying dock SQL on a cache miss.
pub async fn read_wsf_terminal_detail_route<A, T, W, S>(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    terminal_id: &str,
    dock_transport: &mut T,
    warn: &mut W,
    bulletin_authority: &mut A,
    status: &mut S,
) -> WsfPublicWireResponse
where
    A: WsfBulletinNormalizationAuthority,
    T: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
    S: WsfPublicRouteStatusPort,
{
    // resolve the model before optional storage can suspend the request
    let terminal = cache.get(terminal_id);
    let result = read_wsf_public_terminal_wire_from_sql(
        terminal,
        dock_transport,
        warn,
        bulletin_authority,
        || status.core_ready(),
    )
    .await;
    match result {
        Ok(WsfPublicTerminalWireResult::Available(body)) => {
            route_bytes(200, body, status.wsf_status(), None)
        }
        Ok(WsfPublicTerminalWireResult::Warming) => route_bytes(
            503,
            status_body(TerminalStatusBody::Warming.value()),
            status.wsf_status(),
            Some("noindex, noarchive"),
        ),
        Ok(WsfPublicTerminalWireResult::NotFound) => route_bytes(
            404,
            error_body(TerminalErrorBody::ResourceNotFound.value()),
            status.wsf_status(),
            Some("noindex, noarchive"),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// Encode the actual held vessel directory without inventing complete contract values.
pub fn read_wsf_vessel_directory_route<S>(
    cache: &WsfVesselModelCacheRead,
    status: &mut S,
) -> WsfPublicWireResponse
where
    S: WsfPublicRouteStatusPort,
{
    match encode_wsf_vessel_directory_wire(cache) {
        Ok(body) => route_bytes(200, body, status.wsf_status(), None),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// Encode one coherent actual fleet snapshot through the ordinary wrapper.
pub fn read_wsf_vessel_snapshot_route<S>(
    cache: &WsfVesselModelCacheRead,
    status: &mut S,
) -> WsfPublicWireResponse
where
    S: WsfPublicRouteStatusPort,
{
    match encode_wsf_vessel_snapshot_wire_from_view(cache) {
        Ok(body) => route_bytes(200, body, status.wsf_status(), None),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// Resolve one actual held vessel before sampling readiness on a miss.
pub fn read_wsf_vessel_detail_route<S>(
    cache: &WsfVesselModelCacheRead,
    vessel_id: &str,
    status: &mut S,
) -> WsfPublicWireResponse
where
    S: WsfPublicRouteStatusPort,
{
    // an available model suppresses readiness sampling
    let result = if let Some(vessel) = cache.get(vessel_id) {
        encode_wsf_vessel_public_wire(&vessel).map(WsfPublicVesselWireResult::Available)
    } else {
        Ok(if status.core_ready() {
            WsfPublicVesselWireResult::NotFound
        } else {
            WsfPublicVesselWireResult::Warming
        })
    };
    match result {
        Ok(WsfPublicVesselWireResult::Available(body)) => {
            route_bytes(200, body, status.wsf_status(), None)
        }
        Ok(WsfPublicVesselWireResult::Warming) => route_bytes(
            503,
            status_body(VesselStatusBody::Warming.value()),
            status.wsf_status(),
            Some("noindex, noarchive"),
        ),
        Ok(WsfPublicVesselWireResult::NotFound) => route_bytes(
            404,
            error_body(VesselErrorBody::ResourceNotFound.value()),
            status.wsf_status(),
            Some("noindex, noarchive"),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// Preserve worker-stop custody separately from the public POST response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfPublicRefreshWorkerStopped;

/// Await one admitted actual vessel update and wrap this waiter's live snapshot.
pub async fn finish_wsf_vessel_refresh_route<S>(
    wait: VesselRefreshWait,
    cache: &WsfVesselModelCacheRead,
    status: &mut S,
) -> Result<WsfPublicWireResponse, WsfPublicRefreshWorkerStopped>
where
    S: WsfPublicRouteStatusPort,
{
    match read_wsf_vessel_refresh_wire(wait, cache).await {
        Ok(body) => Ok(route_bytes(200, body, status.wsf_status(), None)),
        Err(WsfVesselRefreshWireFailure::Rejected)
        | Err(WsfVesselRefreshWireFailure::SnapshotEncoding(_)) => Ok(route_bytes(
            502,
            error_body(VesselErrorBody::RefreshUnavailable.value()),
            status.wsf_status(),
            Some("noindex, noarchive"),
        )),
        Err(WsfVesselRefreshWireFailure::WorkerStopped) => Err(WsfPublicRefreshWorkerStopped),
    }
}

/// Wrap the current actual bulletin freshness marker without consulting its clock.
pub fn read_wsf_bulletin_freshness_route<S>(
    method: BulletinReadMethod,
    source: &impl BulletinFreshness,
    status: &mut S,
) -> WsfPublicWireResponse
where
    S: WsfPublicRouteStatusPort,
{
    let reply = read_bulletin_freshness(method, source);
    bulletin_freshness_response(reply.source_updated_at, status.wsf_status())
}

/// Await one already-admitted bulletin flight before reading current freshness.
pub async fn finish_wsf_bulletin_refresh_route<S>(
    wait: BulletinRefreshWait,
    source: &impl BulletinFreshness,
    status: &mut S,
) -> Result<WsfPublicWireResponse, WsfPublicRefreshWorkerStopped>
where
    S: WsfPublicRouteStatusPort,
{
    match wait.response(source).await {
        Ok(reply) => Ok(bulletin_freshness_response(
            reply.source_updated_at,
            status.wsf_status(),
        )),
        Err(BulletinRefreshFailure::Rejected) => Ok(route_bytes(
            502,
            error_body("Unable to refresh bulletins"),
            status.wsf_status(),
            Some("noindex, noarchive"),
        )),
        Err(BulletinRefreshFailure::WorkerStopped) => Err(WsfPublicRefreshWorkerStopped),
    }
}

/// Wrap one completed actual frame-tracker service result without starting provider work.
pub fn write_wsf_camera_frame_route<S>(
    result: &PublicCameraFrameServiceResult,
    status: &mut S,
) -> WsfPublicWireResponse
where
    S: WsfPublicRouteStatusPort,
{
    let source_updated_at = match result.source_timestamp() {
        PublicCameraFrameSourceTimestamp::Missing
        | PublicCameraFrameSourceTimestamp::NotANumber => None,
        PublicCameraFrameSourceTimestamp::Numeric(value) => Some(value),
    };
    match encode_camera_frame_body(
        &result.envelope().frames,
        result.ordered_camera_ids(),
        source_updated_at,
    ) {
        Ok(body) => route_bytes(200, body, status.wsf_status(), None),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// Wrap cached-only camera-line results without granting refresh authority.
pub fn write_wsf_camera_line_detection_route<S>(
    outcome: &CameraLineDetectionReadOutcome,
    status: &mut S,
) -> WsfPublicWireResponse
where
    S: WsfPublicRouteStatusPort,
{
    match outcome {
        CameraLineDetectionReadOutcome::Completed {
            detections,
            ordered_camera_ids,
            status_wire_orders,
        } => {
            match encode_camera_line_detection_body(
                detections,
                ordered_camera_ids,
                status_wire_orders,
            ) {
                Ok(body) => route_bytes(200, body, status.wsf_status(), None),
                Err(_) => internal_error(status.wsf_status()),
            }
        }
        CameraLineDetectionReadOutcome::InvalidCameraIds(invalid_camera_ids) => route_bytes(
            400,
            invalid_camera_ids_body("Invalid camera ids", invalid_camera_ids),
            status.wsf_status(),
            None,
        ),
        CameraLineDetectionReadOutcome::Failed => internal_error(status.wsf_status()),
    }
}

/// Expose the shared ordinary error boundary to physical service adapters.
pub fn write_wsf_public_internal_error<S>(status: &mut S) -> WsfPublicWireResponse
where
    S: WsfPublicRouteStatusPort,
{
    internal_error(status.wsf_status())
}

/// Serialize the current live vessel handles in source own-key order.
fn encode_wsf_vessel_directory_wire(
    cache: &WsfVesselModelCacheRead,
) -> Result<Vec<u8>, ScheduleWireError> {
    let publications = cache
        .ordered_handles()
        .into_iter()
        .map(|handle| handle.publication())
        .collect::<Vec<_>>();
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|entries| {
        // the actual cache already retains JavaScript own-key ordering
        for publication in &publications {
            entries.field(&publication.metadata.id, |writer| {
                write_wsf_vessel_publication(writer, publication)
            })?;
        }
        Ok(())
    })?;
    Ok(writer.finish())
}

/// Wrap one actual bulletin marker, which contains no fallible source strings.
pub(super) fn bulletin_freshness_response(
    source_updated_at: Option<f64>,
    status: WsfStatus,
) -> WsfPublicWireResponse {
    match source_updated_at_body(source_updated_at) {
        Ok(body) => route_bytes(200, body, status, None),
        Err(_) => internal_error(status),
    }
}

#[cfg(test)]
#[path = "wsf_public_routes_tests.rs"]
mod tests;
