//! Adapt the actual held Terminal cache to the directional SSR selection callback.

use std::{cell::RefCell, collections::BTreeMap};

use crate::{
    contract::TerminalPoint,
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
};

use super::{
    canonical_resolver::catalog_id_for_slug,
    snapshot_directional_schedule_loader::{
        DirectionalScheduleSelectionRequest, DirectionalScheduleSelectionView,
        DirectionalScheduleTerminalRead, DirectionalScheduleTerminalReadFailure,
    },
    snapshot_live_terminal_projection::{
        LiveTerminalProjectionGap, with_live_terminal_projection_source,
    },
};

/// Preserve projection rejection separately from an ordinary missing selection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectionalLiveTerminalReadError {
    AuthorityBorrowed,
    Projection(LiveTerminalProjectionGap),
}

/// Borrow the actual cache and dock snapshot while owning one route-prefix authority.
pub struct DirectionalLiveTerminalRead<'a, A> {
    bulletin_authority: RefCell<A>,
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    docks: &'a BTreeMap<String, TerminalPoint>,
}

impl<'a, A> DirectionalLiveTerminalRead<'a, A> {
    /// Construct one detached directional read view without sampling cache children yet.
    pub fn new(
        cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
        docks: &'a BTreeMap<String, TerminalPoint>,
        bulletin_authority: A,
    ) -> Self {
        Self {
            bulletin_authority: RefCell::new(bulletin_authority),
            cache,
            docks,
        }
    }

    /// Resolve one exact top-level pair and retain typed projection rejection.
    pub fn try_with_selected<T>(
        &self,
        request: DirectionalScheduleSelectionRequest<'_>,
        use_values: impl FnOnce(DirectionalScheduleSelectionView<'_>) -> T,
    ) -> Result<Option<T>, DirectionalLiveTerminalReadError>
    where
        A: WsfBulletinNormalizationAuthority,
    {
        let Some(terminal_id) = catalog_id_for_slug(request.terminal_slug) else {
            return Ok(None);
        };
        let Some(terminal) = self.cache.get(terminal_id) else {
            return Ok(None);
        };
        let mate_id = match request.mate_slug {
            Some(slug) => {
                let Some(mate_id) = catalog_id_for_slug(slug) else {
                    return Ok(None);
                };
                mate_id.to_owned()
            }
            None => {
                let publication = terminal.publication();
                let Some(mate) = publication
                    .links
                    .as_ref()
                    .and_then(|links| links.mates.first())
                else {
                    return Ok(None);
                };
                mate.publication().record.id.clone()
            }
        };
        // source selection reads the mate from the top-level directory, not its nested copy.
        let Some(mate) = self.cache.get(&mate_id) else {
            return Ok(None);
        };
        let terminal_dock = self.docks.get(terminal_id).cloned();
        let mate_dock = self.docks.get(&mate_id).cloned();
        let mut authority = self
            .bulletin_authority
            .try_borrow_mut()
            .map_err(|_| DirectionalLiveTerminalReadError::AuthorityBorrowed)?;

        // build mate first so raw projection custody follows the loader's mate-first order.
        let selected = with_live_terminal_projection_source(
            &mate,
            mate_dock,
            &mut *authority,
            |mate, authority| {
                with_live_terminal_projection_source(
                    &terminal,
                    terminal_dock,
                    authority,
                    |terminal, _| {
                        use_values(DirectionalScheduleSelectionView {
                            mate: mate.into_terminal_projection_source(),
                            terminal: terminal.into_terminal_projection_source(),
                        })
                    },
                )
            },
        )
        .map_err(DirectionalLiveTerminalReadError::Projection)?
        .map_err(DirectionalLiveTerminalReadError::Projection)?;
        Ok(Some(selected))
    }
}

impl<A> DirectionalScheduleTerminalRead for DirectionalLiveTerminalRead<'_, A>
where
    A: WsfBulletinNormalizationAuthority,
{
    /// Map projection rejection to the loader's existing unavailable selection boundary.
    fn with_selected<T>(
        &self,
        request: DirectionalScheduleSelectionRequest<'_>,
        use_values: impl FnOnce(DirectionalScheduleSelectionView<'_>) -> T,
    ) -> Result<Option<T>, DirectionalScheduleTerminalReadFailure> {
        // authority contention is unavailable while malformed held source is integrity failure.
        self.try_with_selected(request, use_values)
            .map_err(|error| match error {
                DirectionalLiveTerminalReadError::AuthorityBorrowed => {
                    DirectionalScheduleTerminalReadFailure::SourceUnavailable
                }
                DirectionalLiveTerminalReadError::Projection(_) => {
                    DirectionalScheduleTerminalReadFailure::Integrity
                }
            })
    }
}

#[cfg(test)]
#[path = "snapshot_directional_live_terminal_read_tests.rs"]
mod tests;
