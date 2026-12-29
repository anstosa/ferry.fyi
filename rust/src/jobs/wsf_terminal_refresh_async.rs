//! Await terminal provider and bulletin persistence while retaining synchronous cache ownership.

use super::*;

/// Own synchronous terminal, bulletin-cache, route, camera, and clock effects.
pub trait WsfTerminalRefreshCacheEffects {
    type Bulletin;
    type Camera;
    type Error;
    type Mates;
    type Routes;
    type Terminal;

    /// Purge removed terminal and route cache entries before the seen-at clock.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error>;

    /// Read the server clock at the one seen-at and final publication points.
    fn now_ms(&mut self) -> i64;

    /// Resolve the canonical public slug or return no static match.
    fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String>;

    /// Return the configured base URL exactly as interpolated by the source.
    fn base_url(&self) -> &str;

    /// Get or update one in-memory bulletin before persistence begins.
    fn get_or_update_bulletin(
        &mut self,
        data: &TerminalBulletinRecord,
    ) -> Result<Self::Bulletin, Self::Error>;

    /// Read the normalized bulletin ID used by terminal inactivation.
    fn bulletin_id(&self, bulletin: &Self::Bulletin) -> String;

    /// Apply the accepted stable bulletin ordering.
    fn sort_bulletins(&mut self, bulletins: Vec<Self::Bulletin>) -> Vec<Self::Bulletin>;

    /// Load already-cached cameras in terminal display order.
    fn sorted_cameras(&mut self, terminal_id: &str) -> Result<Vec<Self::Camera>, Self::Error>;

    /// Find one existing terminal by public ID.
    fn find_terminal(&mut self, terminal_id: &str) -> Result<Option<Self::Terminal>, Self::Error>;

    /// Construct a new terminal before getOrCreate's initial save.
    fn construct_terminal(
        &mut self,
        data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<Self::Terminal, Self::Error>;

    /// Update an existing terminal during the first pass.
    fn update_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<(), Self::Error>;

    /// Execute one synchronous terminal cache save.
    fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error>;

    /// Read the public terminal ID from a cached handle.
    fn terminal_id<'a>(&self, terminal: &'a Self::Terminal) -> &'a str;

    /// Resolve mates only after every refreshed terminal is cached.
    fn route_mates(&mut self, terminal_id: &str) -> Result<Self::Mates, Self::Error>;

    /// Resolve routes only after mates for the same terminal.
    fn routes(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error>;

    /// Publish mates and routes before the second-pass save.
    fn link_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        mates: Self::Mates,
        routes: Self::Routes,
    ) -> Result<(), Self::Error>;

    /// Read the cache size for sanitized completion telemetry.
    fn cached_terminal_count(&mut self) -> usize;
}

/// Own only provider requests and bulletin SQL operations that must truly await.
pub trait WsfTerminalRefreshAsyncEffects<B> {
    type ProviderError;
    type PersistenceError;

    /// Fetch and parse the terminal cache-flush marker.
    fn fetch_cache_flush(
        &mut self,
    ) -> impl std::future::Future<Output = Result<f64, Self::ProviderError>> + '_;

    /// Fetch verbose terminals, preserving absent versus present-empty responses.
    fn fetch_verbose_terminals(
        &mut self,
    ) -> impl std::future::Future<
        Output = Result<Option<Vec<WsfVerboseTerminal>>, Self::ProviderError>,
    > + '_;

    /// Await one active bulletin write before the next bulletin can start.
    fn persist_active_bulletin<'a>(
        &'a mut self,
        bulletin: &'a mut B,
        seen_at_seconds: i64,
    ) -> impl std::future::Future<Output = Result<(), Self::PersistenceError>> + 'a;

    /// Await missing-bulletin inactivation after every active write settles.
    fn mark_inactive_bulletins<'a>(
        &'a mut self,
        terminal_id: &'a str,
        active_ids: &'a [String],
        seen_at_seconds: i64,
    ) -> impl std::future::Future<Output = Result<(), Self::PersistenceError>> + 'a;
}

/// Preserve the authority that rejected without collapsing provider, persistence, and cache faults.
#[derive(Debug, PartialEq)]
pub enum WsfTerminalRefreshAsyncSource<P, D, C> {
    Provider(P),
    Persistence(D),
    Cache(C),
}

/// Retain both first-pass completion and second-pass link cursor on partial failure.
#[derive(Debug, PartialEq)]
pub struct WsfTerminalRefreshAsyncError<P, D, C> {
    pub phase: WsfTerminalRefreshPhase,
    pub refreshed_terminals: usize,
    pub linked_terminals: usize,
    pub source: WsfTerminalRefreshAsyncSource<P, D, C>,
}

/// Retain the actor's tentative cursor until a scheduler confirms handoff.
#[derive(Clone, Copy)]
pub struct WsfTerminalRefreshCommit {
    flush: f64,
    source_updated_at: f64,
}

impl WsfTerminalRefreshCommit {
    /// Promote the actor's suppression and freshness markers together.
    pub fn commit(self, state: &mut WsfTerminalRefreshState) {
        state.last_flush_date = Some(self.flush);
        state
            .last_bulletin_source_updated_at
            .set(Some(self.source_updated_at));
    }
}

/// Run the source terminal flow with awaited provider and bulletin persistence effects.
pub async fn refresh_wsf_terminals_async<A, C>(
    state: &mut WsfTerminalRefreshState,
    force_bulletins: bool,
    effects: &mut A,
    cache: &mut C,
) -> Result<
    WsfTerminalRefreshResult,
    WsfTerminalRefreshAsyncError<A::ProviderError, A::PersistenceError, C::Error>,
>
where
    C: WsfTerminalRefreshCacheEffects,
    A: WsfTerminalRefreshAsyncEffects<C::Bulletin>,
{
    let (result, commit) = stage_wsf_terminals_async(state, force_bulletins, effects, cache).await?;
    // this caller owns both apply and acknowledgement
    if let Some(commit) = commit {
        commit.commit(state);
    }
    Ok(result)
}

/// Apply terminal data while keeping cursor advancement tentative.
pub async fn stage_wsf_terminals_async<A, C>(
    state: &WsfTerminalRefreshState,
    force_bulletins: bool,
    effects: &mut A,
    cache: &mut C,
) -> Result<
    (WsfTerminalRefreshResult, Option<WsfTerminalRefreshCommit>),
    WsfTerminalRefreshAsyncError<A::ProviderError, A::PersistenceError, C::Error>,
>
where
    C: WsfTerminalRefreshCacheEffects,
    A: WsfTerminalRefreshAsyncEffects<C::Bulletin>,
{
    let cache_flush_date = effects.fetch_cache_flush().await.map_err(|source| {
        async_provider_error(WsfTerminalRefreshPhase::FetchCacheFlush, 0, 0, source)
    })?;
    // Rust f64 equality preserves JavaScript NaN inequality and signed-zero equality
    if state.last_flush_date == Some(cache_flush_date) && !force_bulletins {
        return Ok((WsfTerminalRefreshResult::SkippedUnchanged, None));
    }
    // an absent response is the source's only falsey terminal collection
    let Some(terminals) = effects.fetch_verbose_terminals().await.map_err(|source| {
        async_provider_error(WsfTerminalRefreshPhase::FetchVerboseTerminals, 0, 0, source)
    })?
    else {
        return Ok((WsfTerminalRefreshResult::SkippedNoTerminals, None));
    };
    cache.purge_removed_terminal_data().map_err(|source| {
        async_cache_error(WsfTerminalRefreshPhase::PurgeRemovedData, 0, 0, source)
    })?;
    let seen_at_seconds = cache.now_ms().div_euclid(1_000);
    let mut refreshed_terminals = Vec::new();
    // serial terminal and bulletin loops preserve source persistence ordering
    for mut terminal_data in terminals {
        let terminal_id = terminal_data.terminal_id.to_string();
        // removed terminals are purged globally but never republished
        if REMOVED_TERMINAL_IDS.contains(&terminal_id.as_str()) {
            continue;
        }
        let terminal_slug = cache
            .public_terminal_slug(&terminal_id)
            .unwrap_or_else(|| terminal_id.clone());
        let mut bulletins = Vec::new();
        let source_bulletins = std::mem::take(&mut terminal_data.bulletins);
        // each persistence future settles before the next bulletin is created
        for bulletin_data in source_bulletins {
            let record = TerminalBulletinRecord {
                body_html: bulletin_data.body_html,
                date: bulletin_data.source_updated_at_seconds,
                terminal_id: terminal_id.clone(),
                title: bulletin_data.title,
                url: format!("{}/{terminal_slug}/alerts", cache.base_url()),
            };
            let mut bulletin = cache.get_or_update_bulletin(&record).map_err(|source| {
                async_cache_error(
                    WsfTerminalRefreshPhase::GetOrUpdateBulletin,
                    refreshed_terminals.len(),
                    0,
                    source,
                )
            })?;
            effects
                .persist_active_bulletin(&mut bulletin, seen_at_seconds)
                .await
                .map_err(|source| {
                    async_persistence_error(
                        WsfTerminalRefreshPhase::PersistActiveBulletin,
                        refreshed_terminals.len(),
                        0,
                        source,
                    )
                })?;
            bulletins.push(bulletin);
        }
        let active_ids = bulletins
            .iter()
            .map(|bulletin| cache.bulletin_id(bulletin))
            .collect::<Vec<_>>();
        effects
            .mark_inactive_bulletins(&terminal_id, &active_ids, seen_at_seconds)
            .await
            .map_err(|source| {
                async_persistence_error(
                    WsfTerminalRefreshPhase::MarkInactiveBulletins,
                    refreshed_terminals.len(),
                    0,
                    source,
                )
            })?;
        let bulletins = cache.sort_bulletins(bulletins);
        let cameras = cache.sorted_cameras(&terminal_id).map_err(|source| {
            async_cache_error(
                WsfTerminalRefreshPhase::SortCameras,
                refreshed_terminals.len(),
                0,
                source,
            )
        })?;
        let record = map_terminal_record(terminal_data, terminal_id.clone(), bulletins, cameras);
        let terminal = cache.find_terminal(&terminal_id).map_err(|source| {
            async_cache_error(
                WsfTerminalRefreshPhase::FindTerminal,
                refreshed_terminals.len(),
                0,
                source,
            )
        })?;
        // getOrCreate performs an initial save only for a new terminal
        let mut terminal = match terminal {
            Some(mut terminal) => {
                cache
                    .update_terminal(&mut terminal, record)
                    .map_err(|source| {
                        async_cache_error(
                            WsfTerminalRefreshPhase::UpdateExisting,
                            refreshed_terminals.len(),
                            0,
                            source,
                        )
                    })?;
                terminal
            }
            None => {
                let mut terminal = cache.construct_terminal(record).map_err(|source| {
                    async_cache_error(
                        WsfTerminalRefreshPhase::ConstructTerminal,
                        refreshed_terminals.len(),
                        0,
                        source,
                    )
                })?;
                cache.save_terminal(&mut terminal).map_err(|source| {
                    async_cache_error(
                        WsfTerminalRefreshPhase::InitialCreateSave,
                        refreshed_terminals.len(),
                        0,
                        source,
                    )
                })?;
                terminal
            }
        };
        cache.save_terminal(&mut terminal).map_err(|source| {
            async_cache_error(
                WsfTerminalRefreshPhase::FirstPassSave,
                refreshed_terminals.len(),
                0,
                source,
            )
        })?;
        refreshed_terminals.push(terminal);
    }
    let refreshed_terminal_count = refreshed_terminals.len();
    // all first-pass cache entries exist before any mates or routes are resolved
    for (linked_terminals, terminal) in refreshed_terminals.iter_mut().enumerate() {
        let terminal_id = cache.terminal_id(terminal).to_owned();
        let mates = cache.route_mates(&terminal_id).map_err(|source| {
            async_cache_error(
                WsfTerminalRefreshPhase::RouteMates,
                refreshed_terminal_count,
                linked_terminals,
                source,
            )
        })?;
        let routes = cache.routes(&terminal_id).map_err(|source| {
            async_cache_error(
                WsfTerminalRefreshPhase::Routes,
                refreshed_terminal_count,
                linked_terminals,
                source,
            )
        })?;
        cache
            .link_terminal(terminal, mates, routes)
            .map_err(|source| {
                async_cache_error(
                    WsfTerminalRefreshPhase::LinkTerminal,
                    refreshed_terminal_count,
                    linked_terminals,
                    source,
                )
            })?;
        cache.save_terminal(terminal).map_err(|source| {
            async_cache_error(
                WsfTerminalRefreshPhase::SecondPassSave,
                refreshed_terminal_count,
                linked_terminals,
                source,
            )
        })?;
    }
    let source_updated_at = cache.now_ms() as f64 / 1_000.0;
    let cached_terminals = cache.cached_terminal_count();
    Ok((
        WsfTerminalRefreshResult::Refreshed {
            cached_terminals,
            refreshed_terminals: refreshed_terminal_count,
        },
        Some(WsfTerminalRefreshCommit { flush: cache_flush_date, source_updated_at }),
    ))
}

/// Build one provider-tagged failure without response or entity details.
fn async_provider_error<P, D, C>(
    phase: WsfTerminalRefreshPhase,
    refreshed_terminals: usize,
    linked_terminals: usize,
    source: P,
) -> WsfTerminalRefreshAsyncError<P, D, C> {
    WsfTerminalRefreshAsyncError {
        phase,
        refreshed_terminals,
        linked_terminals,
        source: WsfTerminalRefreshAsyncSource::Provider(source),
    }
}

/// Build one persistence-tagged failure without SQL or bulletin details.
fn async_persistence_error<P, D, C>(
    phase: WsfTerminalRefreshPhase,
    refreshed_terminals: usize,
    linked_terminals: usize,
    source: D,
) -> WsfTerminalRefreshAsyncError<P, D, C> {
    WsfTerminalRefreshAsyncError {
        phase,
        refreshed_terminals,
        linked_terminals,
        source: WsfTerminalRefreshAsyncSource::Persistence(source),
    }
}

/// Build one cache-tagged failure without exposing cached entity data.
fn async_cache_error<P, D, C>(
    phase: WsfTerminalRefreshPhase,
    refreshed_terminals: usize,
    linked_terminals: usize,
    source: C,
) -> WsfTerminalRefreshAsyncError<P, D, C> {
    WsfTerminalRefreshAsyncError {
        phase,
        refreshed_terminals,
        linked_terminals,
        source: WsfTerminalRefreshAsyncSource::Cache(source),
    }
}

#[cfg(test)]
#[path = "wsf_terminal_refresh_async_tests.rs"]
mod tests;
