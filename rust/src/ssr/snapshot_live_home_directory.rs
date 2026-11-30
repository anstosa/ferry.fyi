//! Borrow the public home directory from retained live Terminal publications.

use std::{collections::BTreeMap, rc::Rc};

use crate::{
    api::public_content_read::PublicContent,
    contract::TerminalPoint,
    jobs::{
        wsf_bulletin_cache::WsfBulletinHandle, wsf_camera_model_cache::WsfCameraHandle,
        wsf_route_model_cache::WsfRouteHandle, wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
        wsf_terminal_model_cache::WsfTerminalPublication,
        wsf_terminal_refresh::WsfTerminalCoordinatePresence,
    },
};

use super::{
    snapshot_home::{HomeAddress, HomeTerminalLocation, HomeTerminalSummary},
    snapshot_home_loader::{
        HomeCollectionIntegrityFailure, HomeCollectionRead, HomeCollectionView,
        HomeSnapshotServices, HomeSourceReadFailure,
    },
    snapshot_notice_reads::SnapshotNoticesRead,
};

type ActualTerminalPublication = WsfTerminalPublication<
    WsfBulletinHandle,
    WsfCameraHandle,
    Vec<WsfRouteHandle<WsfRouteStaticMetadata>>,
>;

/// Name a required home-directory coordinate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveHomeDirectoryCoordinateField {
    Latitude,
    Longitude,
}

/// Preserve the cache state that cannot cross the public summary contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LiveHomeDirectoryCoordinateState {
    Missing,
    Null,
    NonFinite,
}

/// Reject a current publication before the canonical snapshot validator sees it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LiveHomeDirectoryError {
    Coordinate {
        terminal_id: String,
        field: LiveHomeDirectoryCoordinateField,
        state: LiveHomeDirectoryCoordinateState,
    },
}

struct LiveHomeTerminal {
    publication: Rc<ActualTerminalPublication>,
    latitude: f64,
    longitude: f64,
}

/// Retain one atomic directory observation without duplicating complete Terminal values.
pub struct LiveHomeDirectory<N> {
    terminals: Result<Vec<LiveHomeTerminal>, LiveHomeDirectoryError>,
    notices: N,
}

impl<N> LiveHomeDirectory<N> {
    /// Retain detailed held diagnostics without exposing them from the loader.
    pub fn projection_error(&self) -> Option<&LiveHomeDirectoryError> {
        self.terminals.as_ref().err()
    }
}

impl<N: SnapshotNoticesRead> HomeCollectionRead for LiveHomeDirectory<N> {
    /// Build narrow borrowed summaries only for the existing loader callback lifetime.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(HomeCollectionView<'_>) -> T,
    ) -> Result<T, HomeCollectionIntegrityFailure> {
        let terminals = self
            .terminals
            .as_ref()
            .map_err(|_| HomeCollectionIntegrityFailure)?
            .iter()
            .map(LiveHomeTerminal::summary)
            .collect::<Vec<_>>();
        Ok(self.notices.with_notices(|notices| {
            use_values(HomeCollectionView {
                terminals: &terminals,
                notices,
            })
        }))
    }
}

impl LiveHomeTerminal {
    /// Borrow only the exact `toTerminalSummary` allow-list from one frozen publication.
    fn summary(&self) -> HomeTerminalSummary<'_> {
        let record = &self.publication.record;
        HomeTerminalSummary {
            abbreviation: &record.abbreviation,
            id: &record.id,
            location: HomeTerminalLocation {
                address: Some(HomeAddress {
                    city: record.location_address.city.as_deref(),
                    line1: record.location_address.line_one.as_deref(),
                    line2: record.location_address.line_two.as_deref(),
                    state: record.location_address.state.as_deref(),
                    zip: record.location_address.zip.as_deref(),
                }),
                latitude: self.latitude,
                link: record.location_link.as_deref(),
                longitude: self.longitude,
            },
            name: &record.name,
            source_key: &record.id,
        }
    }
}

/// Retain the source observation and any deferred projection failure before feature resolution.
pub fn capture_live_home_directory<N: SnapshotNoticesRead>(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &BTreeMap<String, TerminalPoint>,
    notices: N,
) -> LiveHomeDirectory<N> {
    LiveHomeDirectory {
        terminals: capture_terminals(cache, docks),
        notices,
    }
}

/// Bind the actual terminal directory and owned content/feature source owners.
pub struct LiveHomeSnapshotServices<'a, C, F> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
    content: C,
    feature: F,
}

impl<'a, C, F> LiveHomeSnapshotServices<'a, C, F> {
    /// Retain the owners without observing any source before home admission.
    pub const fn new(
        cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        docks: &'a BTreeMap<String, TerminalPoint>,
        content: C,
        feature: F,
    ) -> Self {
        Self {
            cache,
            docks,
            content,
            feature,
        }
    }
}

impl<C, F, ContentError, FeatureError> HomeSnapshotServices for LiveHomeSnapshotServices<'_, C, F>
where
    C: Fn() -> Result<PublicContent, ContentError>,
    F: Fn() -> Result<bool, FeatureError>,
{
    type Collections = LiveHomeDirectory<PublicContent>;

    /// Capture the synchronous terminal publication before the independently owned content read.
    fn read_home_collections(&self) -> Result<Self::Collections, HomeSourceReadFailure> {
        // the current source starts terminal serialization before public content
        let terminals = capture_terminals(self.cache, self.docks);
        let notices = (self.content)().map_err(|_| HomeSourceReadFailure)?;
        // a malformed retained summary still waits for the later feature read
        Ok(LiveHomeDirectory { terminals, notices })
    }

    /// Resolve only the actual public leaderboard feature after the collection group succeeds.
    fn read_home_leaderboards_enabled(&self) -> Result<bool, HomeSourceReadFailure> {
        (self.feature)().map_err(|_| HomeSourceReadFailure)
    }
}

/// Freeze current cache publications in `Object.values` order and apply validated dock overlays.
fn capture_terminals(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &BTreeMap<String, TerminalPoint>,
) -> Result<Vec<LiveHomeTerminal>, LiveHomeDirectoryError> {
    let handles = cache.ordered_handles();
    let mut terminals = Vec::with_capacity(handles.len());
    // preserve one current immutable publication for every own-key ordered model
    for handle in handles {
        let publication = handle.publication();
        let record = &publication.record;
        // public dock settings replace both source coordinates as one validated point
        let (latitude, longitude) = match docks.get(&record.id) {
            Some(dock) => (
                finite_coordinate(
                    &record.id,
                    LiveHomeDirectoryCoordinateField::Latitude,
                    dock.latitude,
                )?,
                finite_coordinate(
                    &record.id,
                    LiveHomeDirectoryCoordinateField::Longitude,
                    dock.longitude,
                )?,
            ),
            None => (
                required_coordinate(
                    &record.id,
                    LiveHomeDirectoryCoordinateField::Latitude,
                    record.latitude,
                )?,
                required_coordinate(
                    &record.id,
                    LiveHomeDirectoryCoordinateField::Longitude,
                    record.longitude,
                )?,
            ),
        };
        terminals.push(LiveHomeTerminal {
            publication,
            latitude,
            longitude,
        });
    }
    Ok(terminals)
}

/// Resolve one required source coordinate without collapsing absence, null, or nonfinite data.
fn required_coordinate(
    terminal_id: &str,
    field: LiveHomeDirectoryCoordinateField,
    value: WsfTerminalCoordinatePresence,
) -> Result<f64, LiveHomeDirectoryError> {
    // retain the source presence state in the typed rejection
    match value {
        WsfTerminalCoordinatePresence::Absent => Err(coordinate_error(
            terminal_id,
            field,
            LiveHomeDirectoryCoordinateState::Missing,
        )),
        WsfTerminalCoordinatePresence::Null => Err(coordinate_error(
            terminal_id,
            field,
            LiveHomeDirectoryCoordinateState::Null,
        )),
        WsfTerminalCoordinatePresence::Value(value) => finite_coordinate(terminal_id, field, value),
    }
}

/// Reject a nonfinite source or dock value before invoking the snapshot callback.
fn finite_coordinate(
    terminal_id: &str,
    field: LiveHomeDirectoryCoordinateField,
    value: f64,
) -> Result<f64, LiveHomeDirectoryError> {
    // public SSR permits finite coordinates only
    if !value.is_finite() {
        return Err(coordinate_error(
            terminal_id,
            field,
            LiveHomeDirectoryCoordinateState::NonFinite,
        ));
    }
    Ok(value)
}

/// Allocate diagnostics only on the rejected path.
fn coordinate_error(
    terminal_id: &str,
    field: LiveHomeDirectoryCoordinateField,
    state: LiveHomeDirectoryCoordinateState,
) -> LiveHomeDirectoryError {
    LiveHomeDirectoryError::Coordinate {
        terminal_id: terminal_id.to_owned(),
        field,
        state,
    }
}

#[cfg(test)]
#[path = "snapshot_live_home_directory_tests.rs"]
mod tests;
