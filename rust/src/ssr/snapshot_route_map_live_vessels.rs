//! Project current WSF Vessel publications into the held route-map SSR source.

use std::convert::Infallible;

use crate::jobs::{
    wsf_short_refresh_json::WsfOptionalNullable, wsf_vessel_model_cache::WsfVesselModelCacheRead,
};

use super::snapshot_route_map_vessels::{
    ProjectedRouteMapVesselsSource, RouteMapPoint, RouteMapSchedule, RouteMapVesselDirectoryEntry,
    RouteMapVesselInput, RouteMapVesselNumberField, RouteMapVesselsEncodingError,
    RouteMapVesselsError, project_route_map_vessels, route_map_vessels_source_json,
};
use super::snapshot_scalars::ecmascript_iso;

/// Name a live public field whose current publication cannot enter the SSR schema.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteMapLiveVesselField {
    Heading,
    IsAtDock,
    Location,
    Speed,
}

/// Preserve the two invalid nullish states of required public speed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteMapLiveRequiredFieldState {
    Absent,
    Null,
}

/// Fail closed at source, projection, and final encoding boundaries.
#[derive(Clone, Debug, PartialEq)]
pub enum RouteMapLiveVesselsError<E> {
    Source(E),
    InvalidNullField {
        cache_index: usize,
        field: RouteMapLiveVesselField,
    },
    InvalidRequiredField {
        cache_index: usize,
        field: RouteMapLiveVesselField,
        state: RouteMapLiveRequiredFieldState,
    },
    Projection(RouteMapVesselsError<Infallible>),
    Encoding(RouteMapVesselsEncodingError),
}

/// Borrow one typed source while selected live publications remain retained.
pub fn with_projected_route_map_live_vessels<'schedule, T, E>(
    schedule: RouteMapSchedule<'schedule>,
    observed_at_millis: i64,
    read_cache: impl FnOnce() -> Result<WsfVesselModelCacheRead, E>,
    use_source: impl FnOnce(
        Result<ProjectedRouteMapVesselsSource<'_>, RouteMapLiveVesselsError<E>>,
    ) -> T,
) -> T {
    // invalid clocks fail before every schedule state and cache lookup
    if ecmascript_iso(observed_at_millis).is_none() {
        return use_source(Err(RouteMapLiveVesselsError::Projection(
            RouteMapVesselsError::InvalidObservedAt,
        )));
    }
    // unavailable and empty-ID schedules delegate directly without admitting the cache
    let assigned_vessel_ids = match schedule {
        RouteMapSchedule::Available {
            assigned_vessel_ids,
        } if assigned_vessel_ids.iter().any(|id| !id.is_empty()) => assigned_vessel_ids,
        _ => {
            return use_source(
                project_route_map_vessels(schedule, observed_at_millis, || {
                    Ok::<&[RouteMapVesselDirectoryEntry<'_>], Infallible>(&[])
                })
                .map_err(RouteMapLiveVesselsError::Projection),
            );
        }
    };
    let cache = match read_cache() {
        Ok(cache) => cache,
        Err(error) => return use_source(Err(RouteMapLiveVesselsError::Source(error))),
    };
    let mut publications = Vec::new();
    // retain only selected publications while preserving their full-cache source indexes
    for (cache_index, handle) in cache.ordered_handles().into_iter().enumerate() {
        let handle_id = handle.id();
        // unrelated stable identities never materialize their current publication values
        if assigned_vessel_ids.contains(&handle_id.as_str()) {
            publications.push((cache_index, handle.publication()));
        }
    }
    let mut directory = Vec::new();

    // inspect only the selected values retained by the identity pass above
    for (cache_index, publication) in &publications {
        let metadata = &publication.metadata;
        let status = &publication.status;
        let speed = match required_speed(*cache_index, &status.speed) {
            Ok(speed) => speed,
            Err(error) => return use_source(Err(error)),
        };
        let heading = optional_number(
            *cache_index,
            RouteMapLiveVesselField::Heading,
            &status.heading,
        );
        let heading = match heading {
            Ok(heading) => heading,
            Err(error) => return use_source(Err(error)),
        };
        let is_at_dock = optional_boolean(
            *cache_index,
            RouteMapLiveVesselField::IsAtDock,
            &status.is_at_dock,
        );
        let is_at_dock = match is_at_dock {
            Ok(is_at_dock) => is_at_dock,
            Err(error) => return use_source(Err(error)),
        };
        let location = match optional_location(*cache_index, &status.location) {
            Ok(location) => location,
            Err(error) => return use_source(Err(error)),
        };
        // preserve full-cache diagnostic indexes after dropping unrelated values
        if let Err(error) = validate_live_numbers(*cache_index, speed, heading, location) {
            return use_source(Err(error));
        }
        directory.push(RouteMapVesselDirectoryEntry {
            directory_key: &metadata.id,
            vessel: RouteMapVesselInput {
                abbreviation: &metadata.abbreviation,
                heading,
                id: &metadata.id,
                in_maintenance: metadata.in_maintenance,
                in_service: metadata.in_service,
                is_at_dock,
                location,
                name: &metadata.name,
                speed,
            },
        });
    }

    let source = project_route_map_vessels(schedule, observed_at_millis, || {
        Ok::<_, Infallible>(directory.as_slice())
    })
    .map_err(RouteMapLiveVesselsError::Projection);
    use_source(source)
}

/// Encode the exact route-map vessel source from one conditionally admitted cache read.
pub fn encode_route_map_live_vessels<'schedule, E>(
    schedule: RouteMapSchedule<'schedule>,
    observed_at_millis: i64,
    read_cache: impl FnOnce() -> Result<WsfVesselModelCacheRead, E>,
) -> Result<Vec<u8>, RouteMapLiveVesselsError<E>> {
    with_projected_route_map_live_vessels(schedule, observed_at_millis, read_cache, |source| {
        source.and_then(|source| encode_source(&source))
    })
}

/// Serialize one already-projected source without widening an encoding failure.
fn encode_source<E>(
    source: &ProjectedRouteMapVesselsSource<'_>,
) -> Result<Vec<u8>, RouteMapLiveVesselsError<E>> {
    route_map_vessels_source_json(source).map_err(RouteMapLiveVesselsError::Encoding)
}

/// Reject selected nonfinite numbers before narrowing the retained directory.
fn validate_live_numbers<E>(
    cache_index: usize,
    speed: f64,
    heading: Option<f64>,
    location: Option<RouteMapPoint>,
) -> Result<(), RouteMapLiveVesselsError<E>> {
    // required speed remains the first finite-number validator field
    if !speed.is_finite() {
        return Err(invalid_number(
            cache_index,
            RouteMapVesselNumberField::Speed,
        ));
    }
    // optional heading is validated only when the model field is present
    if heading.is_some_and(|value| !value.is_finite()) {
        return Err(invalid_number(
            cache_index,
            RouteMapVesselNumberField::Heading,
        ));
    }
    // present points retain latitude-before-longitude validation order
    if let Some(location) = location {
        if !location.latitude.is_finite() {
            return Err(invalid_number(
                cache_index,
                RouteMapVesselNumberField::Latitude,
            ));
        }
        if !location.longitude.is_finite() {
            return Err(invalid_number(
                cache_index,
                RouteMapVesselNumberField::Longitude,
            ));
        }
    }
    Ok(())
}

/// Retain the original cache index in one pure projection failure.
fn invalid_number<E>(
    cache_index: usize,
    field: RouteMapVesselNumberField,
) -> RouteMapLiveVesselsError<E> {
    RouteMapLiveVesselsError::Projection(RouteMapVesselsError::InvalidVesselNumber {
        directory_index: cache_index,
        field,
    })
}

/// Require live speed without fabricating the complete shared Vessel contract.
fn required_speed<E>(
    cache_index: usize,
    value: &WsfOptionalNullable<f64>,
) -> Result<f64, RouteMapLiveVesselsError<E>> {
    // absent and null both violate required finite speed but retain distinct evidence
    match value {
        WsfOptionalNullable::Value(value) => Ok(*value),
        WsfOptionalNullable::Absent => Err(RouteMapLiveVesselsError::InvalidRequiredField {
            cache_index,
            field: RouteMapLiveVesselField::Speed,
            state: RouteMapLiveRequiredFieldState::Absent,
        }),
        WsfOptionalNullable::Null => Err(RouteMapLiveVesselsError::InvalidRequiredField {
            cache_index,
            field: RouteMapLiveVesselField::Speed,
            state: RouteMapLiveRequiredFieldState::Null,
        }),
    }
}

/// Preserve undefined optional numbers while rejecting source null like validation does.
fn optional_number<E>(
    cache_index: usize,
    field: RouteMapLiveVesselField,
    value: &WsfOptionalNullable<f64>,
) -> Result<Option<f64>, RouteMapLiveVesselsError<E>> {
    // `toPublicSsrVessel` copies null but the exact optional finite validator rejects it
    match value {
        WsfOptionalNullable::Absent => Ok(None),
        WsfOptionalNullable::Null => {
            Err(RouteMapLiveVesselsError::InvalidNullField { cache_index, field })
        }
        WsfOptionalNullable::Value(value) => Ok(Some(*value)),
    }
}

/// Preserve undefined optional booleans while rejecting source null like validation does.
fn optional_boolean<E>(
    cache_index: usize,
    field: RouteMapLiveVesselField,
    value: &WsfOptionalNullable<bool>,
) -> Result<Option<bool>, RouteMapLiveVesselsError<E>> {
    // a present false remains present while null cannot satisfy the boolean validator
    match value {
        WsfOptionalNullable::Absent => Ok(None),
        WsfOptionalNullable::Null => {
            Err(RouteMapLiveVesselsError::InvalidNullField { cache_index, field })
        }
        WsfOptionalNullable::Value(value) => Ok(Some(*value)),
    }
}

/// Preserve undefined optional points while rejecting source null like validation does.
fn optional_location<E>(
    cache_index: usize,
    value: &WsfOptionalNullable<crate::contract::MapPoint>,
) -> Result<Option<RouteMapPoint>, RouteMapLiveVesselsError<E>> {
    // a present point is copied by value without admitting any private model fields
    match value {
        WsfOptionalNullable::Absent => Ok(None),
        WsfOptionalNullable::Null => Err(RouteMapLiveVesselsError::InvalidNullField {
            cache_index,
            field: RouteMapLiveVesselField::Location,
        }),
        WsfOptionalNullable::Value(value) => Ok(Some(RouteMapPoint {
            latitude: value.latitude,
            longitude: value.longitude,
        })),
    }
}

#[cfg(test)]
#[path = "snapshot_route_map_live_vessels_tests.rs"]
mod tests;
