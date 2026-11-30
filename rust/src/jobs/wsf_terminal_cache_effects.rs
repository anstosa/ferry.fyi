//! Connect the terminal refresh actor to the actual shared model caches.

use std::cmp::Ordering;

use super::{
    wsf_bulletin_cache::{WsfBulletinHandle, WsfBulletinNormalizationAuthority},
    wsf_bulletin_terminal_adapter::{
        WsfBulletinNotificationTaskAuthority, WsfBulletinTerminalAdapter,
        WsfBulletinTerminalCacheError,
    },
    wsf_camera_model_cache::{
        WsfCameraHandle, WsfCameraModelCache, WsfCameraModelCacheError, WsfCameraTitleComparator,
    },
    wsf_route_model_cache::{WsfRouteHandle, WsfRouteMateAuthority, WsfRouteModelCache},
    wsf_terminal_model_cache::{
        WsfTerminalHandle, WsfTerminalModelCache, WsfTerminalModelCacheError,
        WsfTerminalModelCacheRead, WsfTerminalOverrideAuthority, WsfTerminalPayloadHandle,
    },
    wsf_terminal_refresh::{
        TerminalBulletinRecord, TerminalCacheRecord, WsfTerminalRefreshCacheEffects,
    },
};

/// Retain the source route handles and terminal identities without creating cycles.
pub type WsfRefreshTerminalHandle<S> =
    WsfTerminalHandle<WsfBulletinHandle, WsfCameraHandle, Vec<WsfRouteHandle<S>>>;

/// retain one live nested terminal payload without retaining its mate links.
pub type WsfRefreshTerminalPayloadHandle<S> =
    WsfTerminalPayloadHandle<WsfBulletinHandle, WsfCameraHandle, Vec<WsfRouteHandle<S>>>;

/// Share the same actual terminal cache across route and terminal refresh.
pub type WsfRefreshTerminalCache<S> =
    WsfTerminalModelCache<WsfBulletinHandle, WsfCameraHandle, Vec<WsfRouteHandle<S>>>;

/// share a lookup-only live view without duplicating the Terminal index
pub type WsfRefreshTerminalCacheRead<S> =
    WsfTerminalModelCacheRead<WsfBulletinHandle, WsfCameraHandle, Vec<WsfRouteHandle<S>>>;

/// Preserve the external clock and canonical static metadata boundaries.
pub trait WsfTerminalRefreshMetadata {
    /// Read the actual process clock in milliseconds.
    fn now_ms(&mut self) -> i64;

    /// Return a canonical static public terminal slug when present.
    fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String>;

    /// Return the configured base URL exactly as interpolated by the source.
    fn base_url(&self) -> &str;

    /// Compare two terminal names through the installed locale semantics.
    fn compare_terminal_names(&mut self, left: &str, right: &str) -> Ordering;
}

/// Preserve the cache or external normalization boundary that rejected.
#[derive(Debug)]
pub enum WsfTerminalCacheEffectsError<H, N, T, C> {
    Bulletin(WsfBulletinTerminalCacheError<H, N>),
    Terminal(WsfTerminalModelCacheError<T>),
    Camera(WsfCameraModelCacheError<C>),
}

/// Use the real process-local model caches rather than a second refresh-specific store.
pub struct WsfTerminalCacheEffects<'a, A, N, S, O> {
    pub bulletins: &'a mut WsfBulletinTerminalAdapter<A, N>,
    pub cameras: &'a WsfCameraModelCache,
    pub routes: &'a mut WsfRouteModelCache<S>,
    pub terminals: &'a mut WsfRefreshTerminalCache<S>,
    pub metadata: &'a mut O,
}

impl<A, N, S, O> WsfTerminalRefreshCacheEffects for WsfTerminalCacheEffects<'_, A, N, S, O>
where
    A: WsfBulletinNormalizationAuthority,
    N: WsfBulletinNotificationTaskAuthority,
    O: WsfTerminalRefreshMetadata
        + WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle>
        + WsfCameraTitleComparator,
{
    type Bulletin = WsfBulletinHandle;
    type Camera = WsfCameraHandle;
    type Error = WsfTerminalCacheEffectsError<
        A::HtmlError,
        N::Error,
        <O as WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle>>::Error,
        <O as WsfCameraTitleComparator>::Error,
    >;
    type Mates = Vec<WsfRefreshTerminalPayloadHandle<S>>;
    type Routes = Vec<WsfRouteHandle<S>>;
    type Terminal = WsfRefreshTerminalHandle<S>;

    /// Purge the retired terminal and every route containing a retired terminal.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
        self.terminals.purge_removed();
        self.routes.purge_removed();
        Ok(())
    }

    /// Read the same external clock used by the refresh's two time samples.
    fn now_ms(&mut self) -> i64 {
        self.metadata.now_ms()
    }

    /// Resolve the canonical static slug without inventing terminal facts.
    fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        self.metadata.public_terminal_slug(terminal_id)
    }

    /// Retain the exact configured base URL.
    fn base_url(&self) -> &str {
        self.metadata.base_url()
    }

    /// Start retained constructor notification work before returning the bulletin handle.
    fn get_or_update_bulletin(
        &mut self,
        data: &TerminalBulletinRecord,
    ) -> Result<Self::Bulletin, Self::Error> {
        self.bulletins
            .get_or_update(data)
            .map(|update| update.bulletin)
            .map_err(WsfTerminalCacheEffectsError::Bulletin)
    }

    /// Read the actual stable normalized bulletin ID.
    fn bulletin_id(&self, bulletin: &Self::Bulletin) -> String {
        self.bulletins.bulletin_id(bulletin)
    }

    /// Use the actual normalized bulletin model ordering.
    fn sort_bulletins(&mut self, bulletins: Vec<Self::Bulletin>) -> Vec<Self::Bulletin> {
        self.bulletins.sort(bulletins)
    }

    /// Use the current camera cache and propagate actual display-sort rejection.
    fn sorted_cameras(&mut self, terminal_id: &str) -> Result<Vec<Self::Camera>, Self::Error> {
        self.cameras
            .sorted_by_terminal_id(terminal_id, self.metadata)
            .map_err(WsfTerminalCacheEffectsError::Camera)
    }

    /// Resolve the same terminal object for existing cache entries.
    fn find_terminal(&mut self, terminal_id: &str) -> Result<Option<Self::Terminal>, Self::Error> {
        Ok(self.terminals.get(terminal_id))
    }

    /// Move the new record into a model without copying projected strings or arrays.
    fn construct_terminal(
        &mut self,
        data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<Self::Terminal, Self::Error> {
        self.terminals
            .construct(data)
            .map_err(WsfTerminalCacheEffectsError::Terminal)
    }

    /// Replace the existing publication while preserving model identity and old links.
    fn update_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<(), Self::Error> {
        self.terminals
            .update(terminal, data)
            .map_err(WsfTerminalCacheEffectsError::Terminal)
    }

    /// Apply canonical terminal overrides on every source save.
    fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error> {
        self.terminals
            .save(terminal, self.metadata)
            .map_err(WsfTerminalCacheEffectsError::Terminal)
    }

    /// Borrow the stable ID without cloning a publication.
    fn terminal_id<'b>(&self, terminal: &'b Self::Terminal) -> &'b str {
        terminal.id()
    }

    /// Resolve mates to their current live payload identities in source route order.
    fn route_mates(&mut self, terminal_id: &str) -> Result<Self::Mates, Self::Error> {
        let mut authority = TerminalMateLookup {
            terminals: self.terminals,
            metadata: self.metadata,
        };
        Ok(self
            .routes
            .route_mates(terminal_id, &mut authority)
            .into_iter()
            .map(|terminal| terminal.payload_handle())
            .collect())
    }

    /// Retain actual route identities in source object-key order.
    fn routes(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error> {
        Ok(self.routes.routes_by_terminal(terminal_id))
    }

    /// Publish payload-only mate identities without retaining terminal Rc cycles.
    fn link_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        mates: Self::Mates,
        routes: Self::Routes,
    ) -> Result<(), Self::Error> {
        self.terminals.link(terminal, mates, routes);
        Ok(())
    }

    /// Report actual cached model count.
    fn cached_terminal_count(&mut self) -> usize {
        self.terminals.len()
    }
}

struct TerminalMateLookup<'a, S, O> {
    terminals: &'a WsfRefreshTerminalCache<S>,
    metadata: &'a mut O,
}

impl<S, O: WsfTerminalRefreshMetadata> WsfRouteMateAuthority for TerminalMateLookup<'_, S, O> {
    type Terminal = WsfRefreshTerminalHandle<S>;

    /// Lookup the source's current terminal object by ID.
    fn terminal_by_id(&mut self, terminal_id: &str) -> Option<Self::Terminal> {
        self.terminals.get(terminal_id)
    }

    /// Compare names of current publications rather than provider or static aliases.
    fn compare_terminal_names(
        &mut self,
        left: &Self::Terminal,
        right: &Self::Terminal,
    ) -> Ordering {
        self.metadata.compare_terminal_names(
            &left.publication().record.name,
            &right.publication().record.name,
        )
    }
}

#[cfg(test)]
#[path = "wsf_terminal_cache_effects_tests.rs"]
mod tests;
