//! terminate or retain admitted public WSF camera reads through their existing typed owners.
//!
//! ordinary parsing retains every nonadmitted dispatch. The existing camera application owns
//! canonical route selection, cache reservations and final response construction. This boundary
//! writes only already-completed responses; frame commands and line-cache task custody are returned
//! unchanged and are never executed, scheduled or replaced here.

use crate::{
    http::{
        buffered_response_writer::BufferedResponseSink, freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
    jobs::camera_frame_status_tracker::CameraFrameHeadCommand,
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_wsf_camera_application::{
        OrdinaryWsfCameraFrameObservation, OrdinaryWsfCameraLineObservation,
        OrdinaryWsfCameraPorts, OrdinaryWsfCameraStart, PendingOrdinaryWsfCameraFrames,
        PendingOrdinaryWsfCameraLineDetection, begin_ordinary_wsf_camera,
    },
};

/// completed output, retained typed task custody, or an untouched parser/application owner.
#[must_use = "camera terminal outcomes may retain commands, cache tasks, or request custody"]
pub enum OrdinaryWsfCameraTerminal<'request, T> {
    Completed,
    FramePending {
        commands: Vec<CameraFrameHeadCommand>,
        pending: PendingOrdinaryWsfCameraFrames<'request, T>,
    },
    LinePending(PendingOrdinaryWsfCameraLineDetection<'request, T>),
    Other(OrdinaryParsedDispatch<'request, T>),
}

/// begin one admitted camera read and write only an immediately completed response.
pub fn execute_ordinary_wsf_camera_terminal<'request, T, F, L, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    camera_ids: &[String],
    ports: OrdinaryWsfCameraPorts<'_, F, L, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<OrdinaryWsfCameraTerminal<'request, T>, OrdinaryTerminalError<O::Error>>
where
    F: crate::jobs::public_camera_frame_service::PublicCameraFrameServicePort,
    L: crate::jobs::public_camera_line_detection_cache::PublicCameraLineDetectionCachePort,
    S: super::wsf_public_route_wire::WsfPublicRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome stays with its current terminal owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(OrdinaryWsfCameraTerminal::Other(other)),
    };
    match begin_ordinary_wsf_camera(request, environment, camera_ids, ports) {
        OrdinaryWsfCameraStart::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(OrdinaryWsfCameraTerminal::Completed)
        }
        OrdinaryWsfCameraStart::FramePending { commands, pending } => {
            Ok(OrdinaryWsfCameraTerminal::FramePending { commands, pending })
        }
        OrdinaryWsfCameraStart::LinePending(pending) => {
            Ok(OrdinaryWsfCameraTerminal::LinePending(pending))
        }
        OrdinaryWsfCameraStart::Other(request) => Ok(OrdinaryWsfCameraTerminal::Other(
            OrdinaryParsedDispatch::Admitted(request),
        )),
    }
}

/// write one exact completed frame observation and retain every nonterminal observation unchanged.
pub fn write_ordinary_wsf_camera_frame_observation<'request, T, O>(
    observation: OrdinaryWsfCameraFrameObservation<'request, T>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryWsfCameraFrameObservation<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    O: BufferedResponseSink,
{
    match observation {
        OrdinaryWsfCameraFrameObservation::Completed(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        other => Ok(Some(other)),
    }
}

/// write completed or failed line observations and retain nonterminal custody unchanged.
pub fn write_ordinary_wsf_camera_line_observation<'request, T, O>(
    observation: OrdinaryWsfCameraLineObservation<'request, T>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryWsfCameraLineObservation<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    O: BufferedResponseSink,
{
    match observation {
        OrdinaryWsfCameraLineObservation::Completed(response)
        | OrdinaryWsfCameraLineObservation::Failed(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        other => Ok(Some(other)),
    }
}

#[cfg(test)]
#[path = "ordinary_wsf_camera_terminal_application_tests.rs"]
mod tests;
