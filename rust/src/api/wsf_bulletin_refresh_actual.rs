//! Connect the public bulletin flight to the actual actor-local terminal publication.

use crate::jobs::wsf_terminal_refresh::{
    WsfTerminalFreshnessView, WsfTerminalRefreshAsyncEffects, WsfTerminalRefreshAsyncError,
    WsfTerminalRefreshCacheEffects, WsfTerminalRefreshState, refresh_wsf_terminals_async,
};

use super::bulletin_refresh::{BulletinFreshness, LocalBulletinRefreshEffects};

/// Borrow only the real publication marker and the request clock.
pub struct WsfBulletinFreshnessSource<F> {
    marker: WsfTerminalFreshnessView,
    now_ms: F,
}

impl<F: Fn() -> i64> WsfBulletinFreshnessSource<F> {
    /// Bind a lookup-only view independent of the terminal actor's mutable state.
    pub fn new(marker: WsfTerminalFreshnessView, now_ms: F) -> Self {
        Self { marker, now_ms }
    }
}

impl<F: Fn() -> i64> BulletinFreshness for WsfBulletinFreshnessSource<F> {
    /// Read the single current marker, including while the actor awaits an effect.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        self.marker.bulletin_source_updated_at()
    }

    /// Defer the wall clock read until the public refresh gate requires it.
    fn now_ms(&self) -> i64 {
        (self.now_ms)()
    }
}

/// Bind actual async terminal actor ownership for one externally admitted flight.
pub struct WsfBulletinRefreshActor<'a, A, C> {
    state: &'a mut WsfTerminalRefreshState,
    effects: &'a mut A,
    cache: &'a mut C,
}

impl<'a, A, C> WsfBulletinRefreshActor<'a, A, C> {
    /// Retain the same state used by scheduled terminal updates, not a shadow marker.
    pub fn new(
        state: &'a mut WsfTerminalRefreshState,
        effects: &'a mut A,
        cache: &'a mut C,
    ) -> Self {
        Self {
            state,
            effects,
            cache,
        }
    }
}

impl<A, C> LocalBulletinRefreshEffects for WsfBulletinRefreshActor<'_, A, C>
where
    C: WsfTerminalRefreshCacheEffects,
    A: WsfTerminalRefreshAsyncEffects<C::Bulletin>,
{
    type Error = WsfTerminalRefreshAsyncError<A::ProviderError, A::PersistenceError, C::Error>;

    /// Await the actual owner; a source skip is still a fulfilled updateTerminals call.
    async fn refresh_terminals(&mut self, force_bulletins: bool) -> Result<(), Self::Error> {
        refresh_wsf_terminals_async(self.state, force_bulletins, self.effects, self.cache)
            .await
            .map(|_| ())
    }
}
