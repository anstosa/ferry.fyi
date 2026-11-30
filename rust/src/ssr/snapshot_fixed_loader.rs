//! Adapt canonical no-I/O snapshot producers to the exact admitted load.

use super::{
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    snapshot_fixed_routes::{
        FixedEditorial, FixedRouteSnapshotError, FixedSnapshotRoute, produce_fixed_route_snapshot,
    },
};

/// Build a canonical fixed-route snapshot without a service lookup or fixture bytes.
pub fn load_fixed_route_snapshot(
    request: SnapshotLoad<'_>,
    editorial: Option<FixedEditorial<'_>>,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let (host, matched, neutral) = match request.selected {
        DocumentLoad::NotFound(plan) => (plan.host, &plan.matched, true),
        DocumentLoad::Public(plan) => (plan.host, &plan.matched, false),
    };
    let fixed_clock =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    let snapshot = produce_fixed_route_snapshot(matched.route, host, fixed_clock, editorial)
        .map_err(|error| match error {
            FixedRouteSnapshotError::UnsupportedRoute => SnapshotLoadFailure::Unavailable,
            _ => SnapshotLoadFailure::Integrity,
        })?;
    // a selected public route must not reuse request-neutral 404 bytes or vice versa
    if (snapshot.route() == FixedSnapshotRoute::NotFound) != neutral {
        return Err(SnapshotLoadFailure::Integrity);
    }
    Ok(LoadedPublicSnapshot::from_validated(
        matched.clone(),
        snapshot.into_validated_snapshot(),
    ))
}
