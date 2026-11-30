//! Bind retained live Vessel publications to the typed route-map loader port.

use std::convert::Infallible;

use crate::jobs::wsf_vessel_model_cache::WsfVesselModelCacheRead;

use super::{
    snapshot_route_map_live_vessels::{
        RouteMapLiveVesselsError, with_projected_route_map_live_vessels,
    },
    snapshot_route_map_loader::{RouteMapVesselDirectoryRead, RouteMapVesselProjectionInvalid},
    snapshot_route_map_vessels::RouteMapVesselsError,
    snapshot_route_map_vessels::{ProjectedRouteMapVesselsSource, RouteMapSchedule},
};

impl RouteMapVesselDirectoryRead for WsfVesselModelCacheRead {
    /// Project only schedule-selected live values inside their retained publication lifetime.
    fn with_projected_vessels<T>(
        &self,
        schedule: RouteMapSchedule<'_>,
        observed_at_millis: i64,
        use_source: impl FnOnce(
            Result<ProjectedRouteMapVesselsSource<'_>, RouteMapVesselProjectionInvalid>,
        ) -> T,
    ) -> T {
        with_projected_route_map_live_vessels(
            schedule,
            observed_at_millis,
            || Ok::<_, Infallible>(self.clone()),
            |source| use_source(source.map_err(projection_invalid)),
        )
    }
}

/// Hide live model diagnostics at the existing public integrity boundary.
fn projection_invalid(
    failure: RouteMapLiveVesselsError<Infallible>,
) -> RouteMapVesselProjectionInvalid {
    match failure {
        RouteMapLiveVesselsError::Source(source) => match source {},
        RouteMapLiveVesselsError::InvalidNullField { .. }
        | RouteMapLiveVesselsError::InvalidRequiredField { .. }
        | RouteMapLiveVesselsError::Projection(RouteMapVesselsError::InvalidVesselNumber {
            ..
        }) => RouteMapVesselProjectionInvalid::PublicShape,
        RouteMapLiveVesselsError::Projection(RouteMapVesselsError::Directory(source)) => {
            match source {}
        }
        RouteMapLiveVesselsError::Projection(
            RouteMapVesselsError::DuplicateDirectoryKey { .. }
            | RouteMapVesselsError::InvalidObservedAt,
        )
        | RouteMapLiveVesselsError::Encoding(_) => {
            RouteMapVesselProjectionInvalid::DirectoryStructure
        }
    }
}

#[cfg(test)]
#[path = "snapshot_route_map_live_loader_tests.rs"]
mod tests;
