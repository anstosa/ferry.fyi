//! WSF route-pair cache updates and the four-worker refresh pool.

pub const ROUTE_REFRESH_CONCURRENCY: usize = 4;
pub const REMOVED_TERMINAL_IDS: [&str; 1] = ["19"];

/// Adapt one WSF terminals-and-mates record after numeric ID stringification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfRouteMate {
    pub arriving_terminal_id: String,
    pub departing_terminal_id: String,
}

/// Keep only route-detail fields used by the current cache projection.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfRouteDetails {
    pub abbreviation: String,
    pub crossing_time: f64,
    pub description: String,
    pub route_id: String,
}

/// Carry canonical static metadata beside provider-owned route fields.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfRouteProjection<S> {
    pub details: WsfRouteDetails,
    pub static_data: S,
}

/// Keep provider, canonical metadata, and route-cache effects injectable.
pub trait WsfRoutePairEffects {
    type Error;
    type Route;
    type StaticData;

    /// Fetch the first route detail for one directed terminal pair.
    fn fetch_route_details(
        &mut self,
        mate: &WsfRouteMate,
    ) -> Result<Option<WsfRouteDetails>, Self::Error>;

    /// Load reviewed static metadata before provider fields override it.
    fn static_route_data(&mut self, route_id: &str) -> Self::StaticData;

    /// Find an existing route by the provider route ID.
    fn find_route(&mut self, route_id: &str) -> Result<Option<Self::Route>, Self::Error>;

    /// Construct a new route before the internal `getOrCreate` save.
    fn construct_route(
        &mut self,
        projection: &WsfRouteProjection<Self::StaticData>,
        terminal_ids: &[String],
    ) -> Result<Self::Route, Self::Error>;

    /// Read current terminal order before merging the directed pair.
    fn route_terminal_ids(&mut self, route: &Self::Route) -> Vec<String>;

    /// Update provider/static data and the merged terminal list.
    fn update_route(
        &mut self,
        route: &mut Self::Route,
        projection: &WsfRouteProjection<Self::StaticData>,
        terminal_ids: &[String],
    ) -> Result<(), Self::Error>;

    /// Execute one synchronous cache-model save.
    fn save_route(&mut self, route: &mut Self::Route) -> Result<(), Self::Error>;
}

/// Name each rejecting provider or cache boundary for one pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfRoutePairPhase {
    FetchRouteDetails,
    FindRoute,
    ConstructRoute,
    InitialCreateSave,
    CreatedBranchSave,
    UpdateExisting,
    SaveExisting,
}

/// Preserve one pair error without introducing automatic retry.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfRoutePairError<E> {
    pub phase: WsfRoutePairPhase,
    pub source: E,
}

/// Return either the updated cache handle or the source's missing-data no-op.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfRoutePairResult<R> {
    Missing,
    Updated(R),
}

/// Fetch and apply one directed route pair with exact create/update save behavior.
pub fn update_wsf_route_pair<E: WsfRoutePairEffects>(
    mate: &WsfRouteMate,
    effects: &mut E,
) -> Result<WsfRoutePairResult<E::Route>, WsfRoutePairError<E::Error>> {
    let Some(details) = effects
        .fetch_route_details(mate)
        .map_err(|source| WsfRoutePairError {
            phase: WsfRoutePairPhase::FetchRouteDetails,
            source,
        })?
    else {
        return Ok(WsfRoutePairResult::Missing);
    };
    let static_data = effects.static_route_data(&details.route_id);
    let projection = WsfRouteProjection {
        details,
        static_data,
    };
    let route = effects
        .find_route(&projection.details.route_id)
        .map_err(|source| WsfRoutePairError {
            phase: WsfRoutePairPhase::FindRoute,
            source,
        })?;
    // getOrCreate saves a new route internally before the shared final save
    match route {
        Some(mut route) => {
            let mut terminal_ids = effects.route_terminal_ids(&route);
            // Set preserves existing order before appending unseen pair terminals
            for terminal_id in [&mate.departing_terminal_id, &mate.arriving_terminal_id] {
                // duplicate terminal IDs do not move within the cached route
                if !terminal_ids.contains(terminal_id) {
                    terminal_ids.push(terminal_id.clone());
                }
            }
            effects
                .update_route(&mut route, &projection, &terminal_ids)
                .map_err(|source| WsfRoutePairError {
                    phase: WsfRoutePairPhase::UpdateExisting,
                    source,
                })?;
            effects
                .save_route(&mut route)
                .map_err(|source| WsfRoutePairError {
                    phase: WsfRoutePairPhase::SaveExisting,
                    source,
                })?;
            Ok(WsfRoutePairResult::Updated(route))
        }
        None => {
            let terminal_ids = vec![
                mate.departing_terminal_id.clone(),
                mate.arriving_terminal_id.clone(),
            ];
            let mut route = effects
                .construct_route(&projection, &terminal_ids)
                .map_err(|source| WsfRoutePairError {
                    phase: WsfRoutePairPhase::ConstructRoute,
                    source,
                })?;
            effects
                .save_route(&mut route)
                .map_err(|source| WsfRoutePairError {
                    phase: WsfRoutePairPhase::InitialCreateSave,
                    source,
                })?;
            // the created branch performs the same final save as existing routes
            effects
                .save_route(&mut route)
                .map_err(|source| WsfRoutePairError {
                    phase: WsfRoutePairPhase::CreatedBranchSave,
                    source,
                })?;
            Ok(WsfRoutePairResult::Updated(route))
        }
    }
}

/// Fence asynchronous pair completion to one worker and pair index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfRoutePairToken(u64);

/// Start provider/cache work for one worker-owned queue entry.
pub trait WsfRoutePoolEffects {
    /// Initiate one pair promise without waiting for its result.
    fn start_route_pair(
        &mut self,
        worker_index: usize,
        pair_index: usize,
        mate: &WsfRouteMate,
        token: WsfRoutePairToken,
    );
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ActiveRouteWorker {
    pair_index: usize,
    token: WsfRoutePairToken,
}

/// Report one callback while allowing post-rejection workers to keep draining.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfRoutePoolEvent<E> {
    Ignored,
    Running,
    Succeeded,
    Failure {
        background_settled: bool,
        first: bool,
        source: E,
    },
    SettledAfterFailure,
}

/// Model the shared-index four-worker pool and its non-cancelling Promise-all rejection.
pub struct WsfRoutePool<R> {
    active_workers: [Option<ActiveRouteWorker>; ROUTE_REFRESH_CONCURRENCY],
    barrier_failed: bool,
    mates: Vec<WsfRouteMate>,
    next_pair_index: usize,
    next_token: u64,
    results: Vec<Option<R>>,
}

impl<R> WsfRoutePool<R> {
    /// Launch up to four initial workers in pair-index order.
    pub fn start<E: WsfRoutePoolEffects>(mates: Vec<WsfRouteMate>, effects: &mut E) -> Self {
        let results = (0..mates.len()).map(|_| None).collect();
        let mut pool = Self {
            active_workers: [None; ROUTE_REFRESH_CONCURRENCY],
            barrier_failed: false,
            mates,
            next_pair_index: 0,
            next_token: 1,
            results,
        };
        let worker_count = ROUTE_REFRESH_CONCURRENCY.min(pool.mates.len());
        // Array.from invokes workers in ascending order until their first await
        for worker_index in 0..worker_count {
            pool.launch_next(worker_index, effects);
        }
        pool
    }

    /// Expose whether the outer Promise-all has already rejected.
    pub const fn barrier_failed(&self) -> bool {
        self.barrier_failed
    }

    /// Expose whether every surviving worker has exhausted or failed its queue.
    pub fn background_settled(&self) -> bool {
        self.active_workers.iter().all(Option::is_none)
    }

    /// Accept one worker completion, then claim the next pair only after success.
    pub fn complete<E: WsfRoutePoolEffects, Error>(
        &mut self,
        token: WsfRoutePairToken,
        outcome: Result<Option<R>, Error>,
        effects: &mut E,
    ) -> WsfRoutePoolEvent<Error> {
        let Some(worker_index) = self
            .active_workers
            .iter()
            .position(|worker| worker.map(|active| active.token) == Some(token))
        else {
            return WsfRoutePoolEvent::Ignored;
        };
        let active = self.active_workers[worker_index]
            .take()
            .expect("located route worker remains active");
        // a rejected worker exits its while loop and never claims another pair
        let result = match outcome {
            Ok(result) => result,
            Err(source) => {
                let first = !self.barrier_failed;
                self.barrier_failed = true;
                return WsfRoutePoolEvent::Failure {
                    background_settled: self.background_settled(),
                    first,
                    source,
                };
            }
        };
        self.results[active.pair_index] = result;
        // a fulfilled worker immediately claims the next shared queue index
        if self.next_pair_index < self.mates.len() {
            self.launch_next(worker_index, effects);
        }
        // later workers continue after Promise-all has already rejected
        if self.barrier_failed {
            return if self.background_settled() {
                WsfRoutePoolEvent::SettledAfterFailure
            } else {
                WsfRoutePoolEvent::Running
            };
        }
        // successful Promise-all completion requires every worker to settle
        if self.background_settled() {
            WsfRoutePoolEvent::Succeeded
        } else {
            WsfRoutePoolEvent::Running
        }
    }

    /// Consume results only after every pair completed without a worker failure.
    pub fn into_successful_results(self) -> Option<Vec<Option<R>>> {
        // failure or active work forbids downstream purge and logging
        if self.barrier_failed
            || !self.background_settled()
            || self.next_pair_index < self.mates.len()
        {
            return None;
        }
        Some(self.results)
    }

    /// Claim one shared queue index and initiate it for the selected worker.
    fn launch_next<E: WsfRoutePoolEffects>(&mut self, worker_index: usize, effects: &mut E) {
        let pair_index = self.next_pair_index;
        self.next_pair_index += 1;
        let token = WsfRoutePairToken(self.next_token);
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("WSF route-pair token space exhausted");
        self.active_workers[worker_index] = Some(ActiveRouteWorker { pair_index, token });
        effects.start_route_pair(worker_index, pair_index, &self.mates[pair_index], token);
    }
}

/// Filter retired terminal pairs before any worker or route-detail request starts.
pub fn active_wsf_route_mates(mates: Vec<WsfRouteMate>) -> Vec<WsfRouteMate> {
    mates
        .into_iter()
        .filter(|mate| {
            // either directed endpoint retires the full pair
            !REMOVED_TERMINAL_IDS.contains(&mate.departing_terminal_id.as_str())
                && !REMOVED_TERMINAL_IDS.contains(&mate.arriving_terminal_id.as_str())
        })
        .collect()
}

/// Keep retired terminal and route cache traversal injectable.
pub trait RemovedTerminalCacheEffects {
    type Error;
    type Route;
    type Terminal;

    /// Find one retired terminal cache entry by its exact public ID.
    fn find_terminal(&mut self, terminal_id: &str) -> Option<Self::Terminal>;

    /// Purge one present retired terminal entry.
    fn purge_terminal(&mut self, terminal: Self::Terminal) -> Result<(), Self::Error>;

    /// Snapshot current route cache values after terminal purges finish.
    fn routes(&mut self) -> Vec<Self::Route>;

    /// Read one route's current terminal IDs.
    fn route_terminal_ids<'a>(&mut self, route: &'a Self::Route) -> &'a [String];

    /// Purge one route containing any retired terminal.
    fn purge_route(&mut self, route: Self::Route) -> Result<(), Self::Error>;
}

/// Report aggregate retired cache removals without cache contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RemovedTerminalPurgeResult {
    pub routes_purged: usize,
    pub terminals_purged: usize,
}

/// Purge retired terminals first, then every cached route that references one.
pub fn purge_removed_terminal_cache<E: RemovedTerminalCacheEffects>(
    effects: &mut E,
) -> Result<RemovedTerminalPurgeResult, E::Error> {
    let mut terminals_purged = 0;
    // preserve configured retired-terminal order before route traversal
    for terminal_id in REMOVED_TERMINAL_IDS {
        let Some(terminal) = effects.find_terminal(terminal_id) else {
            continue;
        };
        effects.purge_terminal(terminal)?;
        terminals_purged += 1;
    }
    let routes = effects.routes();
    let mut routes_purged = 0;
    // values(Route.getAll()) preserves its cache enumeration for this pass
    for route in routes {
        let should_purge = effects
            .route_terminal_ids(&route)
            .iter()
            .any(|terminal_id| REMOVED_TERMINAL_IDS.contains(&terminal_id.as_str()));
        // active routes remain untouched
        if !should_purge {
            continue;
        }
        effects.purge_route(route)?;
        routes_purged += 1;
    }
    Ok(RemovedTerminalPurgeResult {
        routes_purged,
        terminals_purged,
    })
}

/// Keep top-level mates fetching, worker starts, purge, and summary reads injectable.
pub trait WsfRoutesRefreshEffects: WsfRoutePoolEffects {
    type Error;
    type Route;

    /// Fetch the complete terminals-and-mates list for the selected service date.
    fn fetch_mates(&mut self, date: &str) -> Result<Option<Vec<WsfRouteMate>>, Self::Error>;

    /// Purge retired terminal and route cache entries after every successful pool.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error>;

    /// Read one updated route ID after purge for ordered telemetry.
    fn route_id<'a>(&self, route: &'a Self::Route) -> &'a str;

    /// Read the post-purge route cache size.
    fn cached_route_count(&mut self) -> usize;
}

/// Return the source's absent-mates skip or an active bounded pool.
pub enum WsfRoutesRefreshStart<R> {
    SkippedNoMates,
    Running(RunningWsfRoutesRefresh<R>),
}

/// Own the active mates count and pool until success permits purge.
pub struct RunningWsfRoutesRefresh<R> {
    active_mates: usize,
    pool: WsfRoutePool<R>,
}

impl<R> RunningWsfRoutesRefresh<R> {
    /// Forward one provider/cache completion into the exact worker state machine.
    pub fn complete_pair<E: WsfRoutePoolEffects, Error>(
        &mut self,
        token: WsfRoutePairToken,
        outcome: Result<Option<R>, Error>,
        effects: &mut E,
    ) -> WsfRoutePoolEvent<Error> {
        self.pool.complete(token, outcome, effects)
    }

    /// Purge retired cache entries and build ordered telemetry only after pool success.
    pub fn finish<E: WsfRoutesRefreshEffects<Route = R>>(
        self,
        effects: &mut E,
    ) -> Result<WsfRoutesRefreshResult, WsfRoutesRefreshFinishError<E::Error>> {
        let results = self
            .pool
            .into_successful_results()
            .ok_or(WsfRoutesRefreshFinishError::PoolNotSuccessful)?;
        effects
            .purge_removed_terminal_data()
            .map_err(WsfRoutesRefreshFinishError::Purge)?;
        let updated_route_ids = results
            .into_iter()
            .flatten()
            .map(|route| effects.route_id(&route).to_owned())
            .collect();
        Ok(WsfRoutesRefreshResult {
            active_mates: self.active_mates,
            cached_routes: effects.cached_route_count(),
            updated_route_ids,
        })
    }
}

/// Preserve fixed aggregate completion fields without route contents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfRoutesRefreshResult {
    pub active_mates: usize,
    pub cached_routes: usize,
    pub updated_route_ids: Vec<String>,
}

/// Reject purge before success and preserve a real purge failure.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfRoutesRefreshFinishError<E> {
    PoolNotSuccessful,
    Purge(E),
}

/// Fetch mates, filter retired terminals, and start the bounded route worker pool.
pub fn start_wsf_routes_refresh<E: WsfRoutesRefreshEffects>(
    date: &str,
    effects: &mut E,
) -> Result<WsfRoutesRefreshStart<E::Route>, E::Error> {
    let Some(mates) = effects.fetch_mates(date)? else {
        return Ok(WsfRoutesRefreshStart::SkippedNoMates);
    };
    let active_mates = active_wsf_route_mates(mates);
    let active_mate_count = active_mates.len();
    let pool = WsfRoutePool::start(active_mates, effects);
    Ok(WsfRoutesRefreshStart::Running(RunningWsfRoutesRefresh {
        active_mates: active_mate_count,
        pool,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CACHEABLE_SOURCE: &str = include_str!("../../../server/models/CacheableModel.ts");
    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateRoutes.ts");
    const NODE_TEST: &str = include_str!("../../../tests/server/update-routes.test.ts");
    const REMOVED_SOURCE: &str = include_str!("../../../server/lib/wsf/removedTerminals.ts");

    // prove missing detail returns before canonical metadata or cache mutation
    #[test]
    fn missing_route_detail_is_a_pair_ordered_no_op() {
        let mut effects = PairEffects::missing();
        assert_eq!(
            update_wsf_route_pair(&mate(14, 5), &mut effects).unwrap(),
            WsfRoutePairResult::Missing
        );
        assert_eq!(effects.calls, vec![PairCall::Fetch("14", "5")]);
        assert!(NODE_SOURCE.contains("const [routeData] ="));
        assert!(NODE_SOURCE.contains("if (!routeData)"));
    }

    // prove new routes preserve canonical metadata and the double-save cache behavior
    #[test]
    fn new_route_constructs_with_pair_then_saves_twice() {
        let mut effects = PairEffects::new_route();
        let result = update_wsf_route_pair(&mate(14, 5), &mut effects).unwrap();
        assert_eq!(
            result,
            WsfRoutePairResult::Updated(FakeRoute::new("7", vec!["14", "5"]))
        );
        assert_eq!(
            effects.calls,
            vec![
                PairCall::Fetch("14", "5"),
                PairCall::Static("7"),
                PairCall::Find("7"),
                PairCall::Construct("7", vec!["14", "5"]),
                PairCall::Save("7"),
                PairCall::Save("7"),
            ]
        );
        assert!(NODE_SOURCE.contains("...getStaticRouteData(routeId)"));
        assert!(NODE_TEST.contains("attaches static galley hours"));
        assert!(CACHEABLE_SOURCE.contains("instance.save();"));
    }

    // prove existing terminal Set order is retained before unseen pair endpoints
    #[test]
    fn existing_route_merges_terminal_ids_then_updates_and_saves() {
        let mut effects = PairEffects::existing_route(vec!["1", "14"]);
        let result = update_wsf_route_pair(&mate(14, 5), &mut effects).unwrap();
        assert_eq!(
            result,
            WsfRoutePairResult::Updated(FakeRoute::new("7", vec!["1", "14", "5"]))
        );
        assert!(
            effects
                .calls
                .contains(&PairCall::Update("7", vec!["1", "14", "5"]))
        );
        assert_eq!(effects.calls.last(), Some(&PairCall::Save("7")));
        assert!(NODE_SOURCE.contains("new Set([...route.terminalIds, departingId, arrivingId])"));
    }

    // prove failure after getOrCreate's initial save does not fabricate success
    #[test]
    fn created_branch_save_failure_is_phased_after_initial_save() {
        let mut effects = PairEffects::new_route();
        effects.fail_save_occurrence = Some(2);
        let error = update_wsf_route_pair(&mate(14, 5), &mut effects).unwrap_err();
        assert_eq!(error.phase, WsfRoutePairPhase::CreatedBranchSave);
        assert_eq!(effects.save_count, 2);
    }

    // prove initial four launches and replacement claims follow completion order
    #[test]
    fn worker_pool_bounds_concurrency_and_preserves_result_indices() {
        let mates = (0..6).map(|index| mate(index, index + 1)).collect();
        let mut effects = PoolEffects::new();
        let mut pool = WsfRoutePool::start(mates, &mut effects);
        assert_eq!(
            effects
                .starts
                .iter()
                .map(|start| (start.worker, start.pair))
                .collect::<Vec<_>>(),
            vec![(0, 0), (1, 1), (2, 2), (3, 3)]
        );
        let tokens = effects.tokens();
        assert_eq!(
            pool.complete(tokens[2], Ok::<_, ()>(Some(12)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            effects
                .starts
                .last()
                .map(|start| (start.worker, start.pair)),
            Some((2, 4))
        );
        assert_eq!(
            pool.complete(tokens[0], Ok::<_, ()>(Some(10)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            effects
                .starts
                .last()
                .map(|start| (start.worker, start.pair)),
            Some((0, 5))
        );
        let token_4 = effects.starts[4].token;
        let token_5 = effects.starts[5].token;
        assert_eq!(
            pool.complete(token_4, Ok::<_, ()>(Some(14)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            pool.complete(tokens[1], Ok::<_, ()>(None), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            pool.complete(token_5, Ok::<_, ()>(Some(15)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            pool.complete(tokens[3], Ok::<_, ()>(Some(13)), &mut effects),
            WsfRoutePoolEvent::Succeeded
        );
        assert_eq!(
            pool.into_successful_results(),
            Some(vec![Some(10), None, Some(12), Some(13), Some(14), Some(15)])
        );
        assert!(NODE_SOURCE.contains("const ROUTE_REFRESH_CONCURRENCY = 4;"));
        assert!(NODE_SOURCE.contains("updatedRoutes[pairIndex] = await updateRoutePair"));
    }

    // prove rejection stops only its worker while surviving workers drain the queue
    #[test]
    fn failed_worker_rejects_barrier_without_cancelling_survivors() {
        let mates = (0..7).map(|index| mate(index, index + 1)).collect();
        let mut effects = PoolEffects::new();
        let mut pool = WsfRoutePool::<u8>::start(mates, &mut effects);
        let initial = effects.tokens();
        assert_eq!(
            pool.complete(initial[1], Err("failed"), &mut effects),
            WsfRoutePoolEvent::Failure {
                background_settled: false,
                first: true,
                source: "failed",
            }
        );
        assert!(pool.barrier_failed());
        assert_eq!(
            pool.complete(initial[0], Ok::<_, &str>(Some(0)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            pool.complete(initial[2], Ok::<_, &str>(Some(2)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            pool.complete(initial[3], Ok::<_, &str>(Some(3)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            effects
                .starts
                .iter()
                .map(|start| start.pair)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4, 5, 6]
        );
        let later = [
            effects.starts[4].token,
            effects.starts[5].token,
            effects.starts[6].token,
        ];
        assert_eq!(
            pool.complete(later[0], Ok::<_, &str>(Some(4)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            pool.complete(later[1], Ok::<_, &str>(Some(5)), &mut effects),
            WsfRoutePoolEvent::Running
        );
        assert_eq!(
            pool.complete(later[2], Ok::<_, &str>(Some(6)), &mut effects),
            WsfRoutePoolEvent::SettledAfterFailure
        );
        assert_eq!(pool.into_successful_results(), None);
    }

    // prove removed pairs are filtered before starts and purge follows only pool success
    #[test]
    fn top_level_filters_removed_pairs_and_purges_after_success() {
        let mut effects = RefreshEffects::with_mates(vec![mate(14, 5), mate(19, 1), mate(2, 19)]);
        let WsfRoutesRefreshStart::Running(mut running) =
            start_wsf_routes_refresh("2026-06-26", &mut effects).unwrap()
        else {
            panic!("present mates must start a pool");
        };
        assert_eq!(effects.pool.starts.len(), 1);
        assert_eq!(effects.pool.starts[0].mate, mate(14, 5));
        let token = effects.pool.starts[0].token;
        assert_eq!(
            running.complete_pair(
                token,
                Ok::<_, &str>(Some(FakeRoute::new("7", vec!["14", "5"]))),
                &mut effects
            ),
            WsfRoutePoolEvent::Succeeded
        );
        let result = running.finish(&mut effects).unwrap();
        assert_eq!(result.active_mates, 1);
        assert_eq!(result.updated_route_ids, vec!["7"]);
        assert_eq!(
            effects.calls,
            vec![
                RefreshCall::Fetch("2026-06-26"),
                RefreshCall::Purge,
                RefreshCall::CachedCount
            ]
        );
        assert!(REMOVED_SOURCE.contains("removedTerminalIds = [\"19\"]"));
        assert!(NODE_SOURCE.contains("purgeRemovedTerminalData();"));
    }

    // prove retired terminal purge precedes an ordered route scan and exact route purges
    #[test]
    fn retired_cache_purge_removes_terminal_then_only_referencing_routes() {
        let mut effects = PurgeEffects {
            calls: Vec::new(),
            routes: Some(vec![
                FakeRoute::new("active", vec!["14", "5"]),
                FakeRoute::new("retired", vec!["19", "1"]),
                FakeRoute::new("also-retired", vec!["2", "19"]),
            ]),
            terminal: Some("19".to_owned()),
        };
        assert_eq!(
            purge_removed_terminal_cache(&mut effects).unwrap(),
            RemovedTerminalPurgeResult {
                routes_purged: 2,
                terminals_purged: 1,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                PurgeCall::FindTerminal("19"),
                PurgeCall::PurgeTerminal("19"),
                PurgeCall::Routes,
                PurgeCall::ReadRoute("active"),
                PurgeCall::ReadRoute("retired"),
                PurgeCall::PurgeRoute("retired"),
                PurgeCall::ReadRoute("also-retired"),
                PurgeCall::PurgeRoute("also-retired"),
            ]
        );
        assert!(REMOVED_SOURCE.contains("Terminal.getByIndex(terminalId)?.purge();"));
        assert!(REMOVED_SOURCE.contains("route.terminalIds.some(isRemovedTerminalId)"));
    }

    // prove absent mates and failed pools cannot reach retired-data purge
    #[test]
    fn skipped_or_failed_refresh_never_purges() {
        let mut missing = RefreshEffects::missing();
        assert!(matches!(
            start_wsf_routes_refresh("2026-06-26", &mut missing).unwrap(),
            WsfRoutesRefreshStart::SkippedNoMates
        ));
        assert_eq!(missing.calls, vec![RefreshCall::Fetch("2026-06-26")]);

        let mut effects = RefreshEffects::with_mates(vec![mate(14, 5)]);
        let WsfRoutesRefreshStart::Running(mut running) =
            start_wsf_routes_refresh("2026-06-26", &mut effects).unwrap()
        else {
            panic!("present mates must start a pool");
        };
        let token = effects.pool.starts[0].token;
        assert!(matches!(
            running.complete_pair(token, Err("failed"), &mut effects),
            WsfRoutePoolEvent::Failure { first: true, .. }
        ));
        assert_eq!(
            running.finish(&mut effects),
            Err(WsfRoutesRefreshFinishError::PoolNotSuccessful)
        );
        assert!(!effects.calls.contains(&RefreshCall::Purge));
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct FakeRoute {
        id: String,
        terminal_ids: Vec<String>,
    }

    impl FakeRoute {
        /// Construct one cache route fixture.
        fn new(id: &str, terminal_ids: Vec<&str>) -> Self {
            Self {
                id: id.to_owned(),
                terminal_ids: terminal_ids.into_iter().map(str::to_owned).collect(),
            }
        }
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum PairCall {
        Construct(&'static str, Vec<&'static str>),
        Fetch(&'static str, &'static str),
        Find(&'static str),
        Save(&'static str),
        Static(&'static str),
        Update(&'static str, Vec<&'static str>),
    }

    struct PairEffects {
        calls: Vec<PairCall>,
        existing: Option<FakeRoute>,
        fail_save_occurrence: Option<usize>,
        route_details: Option<WsfRouteDetails>,
        save_count: usize,
    }

    impl PairEffects {
        /// Construct the missing route-detail fixture.
        fn missing() -> Self {
            Self {
                calls: Vec::new(),
                existing: None,
                fail_save_occurrence: None,
                route_details: None,
                save_count: 0,
            }
        }

        /// Construct a new route-detail fixture.
        fn new_route() -> Self {
            Self {
                calls: Vec::new(),
                existing: None,
                fail_save_occurrence: None,
                route_details: Some(details()),
                save_count: 0,
            }
        }

        /// Construct an existing route fixture.
        fn existing_route(terminal_ids: Vec<&str>) -> Self {
            Self {
                existing: Some(FakeRoute::new("7", terminal_ids)),
                ..Self::new_route()
            }
        }
    }

    impl WsfRoutePairEffects for PairEffects {
        type Error = &'static str;
        type Route = FakeRoute;
        type StaticData = &'static str;

        /// Return the scripted first route detail.
        fn fetch_route_details(
            &mut self,
            mate: &WsfRouteMate,
        ) -> Result<Option<WsfRouteDetails>, Self::Error> {
            self.calls.push(PairCall::Fetch(
                leak(&mate.departing_terminal_id),
                leak(&mate.arriving_terminal_id),
            ));
            Ok(self.route_details.take())
        }

        /// Return one canonical static metadata marker.
        fn static_route_data(&mut self, route_id: &str) -> Self::StaticData {
            self.calls.push(PairCall::Static(leak(route_id)));
            "galley-hours"
        }

        /// Return the scripted cached route.
        fn find_route(&mut self, route_id: &str) -> Result<Option<Self::Route>, Self::Error> {
            self.calls.push(PairCall::Find(leak(route_id)));
            Ok(self.existing.take())
        }

        /// Construct a new route without saving it.
        fn construct_route(
            &mut self,
            projection: &WsfRouteProjection<Self::StaticData>,
            terminal_ids: &[String],
        ) -> Result<Self::Route, Self::Error> {
            self.calls.push(PairCall::Construct(
                leak(&projection.details.route_id),
                leaked_ids(terminal_ids),
            ));
            Ok(FakeRoute {
                id: projection.details.route_id.clone(),
                terminal_ids: terminal_ids.to_vec(),
            })
        }

        /// Return current terminal order.
        fn route_terminal_ids(&mut self, route: &Self::Route) -> Vec<String> {
            route.terminal_ids.clone()
        }

        /// Apply route projection and terminal IDs.
        fn update_route(
            &mut self,
            route: &mut Self::Route,
            projection: &WsfRouteProjection<Self::StaticData>,
            terminal_ids: &[String],
        ) -> Result<(), Self::Error> {
            self.calls.push(PairCall::Update(
                leak(&projection.details.route_id),
                leaked_ids(terminal_ids),
            ));
            route.id = projection.details.route_id.clone();
            route.terminal_ids = terminal_ids.to_vec();
            Ok(())
        }

        /// Record and optionally fail one save occurrence.
        fn save_route(&mut self, route: &mut Self::Route) -> Result<(), Self::Error> {
            self.save_count += 1;
            self.calls.push(PairCall::Save(leak(&route.id)));
            // distinguish getOrCreate's initial save from the shared branch save
            if self.fail_save_occurrence == Some(self.save_count) {
                return Err("save failed");
            }
            Ok(())
        }
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct StartCall {
        mate: WsfRouteMate,
        pair: usize,
        token: WsfRoutePairToken,
        worker: usize,
    }

    struct PoolEffects {
        starts: Vec<StartCall>,
    }

    impl PoolEffects {
        /// Construct an empty pool start recorder.
        const fn new() -> Self {
            Self { starts: Vec::new() }
        }

        /// Return current start tokens in launch order.
        fn tokens(&self) -> Vec<WsfRoutePairToken> {
            self.starts.iter().map(|start| start.token).collect()
        }
    }

    impl WsfRoutePoolEffects for PoolEffects {
        /// Record one worker start.
        fn start_route_pair(
            &mut self,
            worker_index: usize,
            pair_index: usize,
            mate: &WsfRouteMate,
            token: WsfRoutePairToken,
        ) {
            self.starts.push(StartCall {
                mate: mate.clone(),
                pair: pair_index,
                token,
                worker: worker_index,
            });
        }
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum PurgeCall {
        FindTerminal(&'static str),
        PurgeRoute(&'static str),
        PurgeTerminal(&'static str),
        ReadRoute(&'static str),
        Routes,
    }

    struct PurgeEffects {
        calls: Vec<PurgeCall>,
        routes: Option<Vec<FakeRoute>>,
        terminal: Option<String>,
    }

    impl RemovedTerminalCacheEffects for PurgeEffects {
        type Error = &'static str;
        type Route = FakeRoute;
        type Terminal = String;

        /// Return the scripted retired terminal.
        fn find_terminal(&mut self, terminal_id: &str) -> Option<Self::Terminal> {
            self.calls.push(PurgeCall::FindTerminal(leak(terminal_id)));
            self.terminal.take()
        }

        /// Record one terminal purge.
        fn purge_terminal(&mut self, terminal: Self::Terminal) -> Result<(), Self::Error> {
            self.calls.push(PurgeCall::PurgeTerminal(leak(&terminal)));
            Ok(())
        }

        /// Return the scripted route snapshot.
        fn routes(&mut self) -> Vec<Self::Route> {
            self.calls.push(PurgeCall::Routes);
            self.routes.take().unwrap_or_default()
        }

        /// Record and return one route's terminal IDs.
        fn route_terminal_ids<'a>(&mut self, route: &'a Self::Route) -> &'a [String] {
            self.calls.push(PurgeCall::ReadRoute(leak(&route.id)));
            &route.terminal_ids
        }

        /// Record one route purge.
        fn purge_route(&mut self, route: Self::Route) -> Result<(), Self::Error> {
            self.calls.push(PurgeCall::PurgeRoute(leak(&route.id)));
            Ok(())
        }
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum RefreshCall {
        CachedCount,
        Fetch(&'static str),
        Purge,
    }

    struct RefreshEffects {
        calls: Vec<RefreshCall>,
        mates: Option<Vec<WsfRouteMate>>,
        pool: PoolEffects,
    }

    impl RefreshEffects {
        /// Construct a present mates response.
        fn with_mates(mates: Vec<WsfRouteMate>) -> Self {
            Self {
                calls: Vec::new(),
                mates: Some(mates),
                pool: PoolEffects::new(),
            }
        }

        /// Construct an absent mates response.
        fn missing() -> Self {
            Self {
                calls: Vec::new(),
                mates: None,
                pool: PoolEffects::new(),
            }
        }
    }

    impl WsfRoutePoolEffects for RefreshEffects {
        /// Record one worker start through the nested recorder.
        fn start_route_pair(
            &mut self,
            worker_index: usize,
            pair_index: usize,
            mate: &WsfRouteMate,
            token: WsfRoutePairToken,
        ) {
            self.pool
                .start_route_pair(worker_index, pair_index, mate, token);
        }
    }

    impl WsfRoutesRefreshEffects for RefreshEffects {
        type Error = &'static str;
        type Route = FakeRoute;

        /// Return the scripted mates response.
        fn fetch_mates(&mut self, date: &str) -> Result<Option<Vec<WsfRouteMate>>, Self::Error> {
            self.calls.push(RefreshCall::Fetch(leak(date)));
            Ok(self.mates.take())
        }

        /// Record retired-data purge.
        fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
            self.calls.push(RefreshCall::Purge);
            Ok(())
        }

        /// Return one fake route ID.
        fn route_id<'a>(&self, route: &'a Self::Route) -> &'a str {
            &route.id
        }

        /// Return the fixture post-purge cache count.
        fn cached_route_count(&mut self) -> usize {
            self.calls.push(RefreshCall::CachedCount);
            1
        }
    }

    /// Construct one mate with numeric-source stringification.
    fn mate(departing: usize, arriving: usize) -> WsfRouteMate {
        WsfRouteMate {
            arriving_terminal_id: arriving.to_string(),
            departing_terminal_id: departing.to_string(),
        }
    }

    /// Construct one route-detail response.
    fn details() -> WsfRouteDetails {
        WsfRouteDetails {
            abbreviation: "muk-cl".to_owned(),
            crossing_time: 20.0,
            description: "Mukilteo / Clinton".to_owned(),
            route_id: "7".to_owned(),
        }
    }

    /// Leak test-only short strings for concise call equality.
    fn leak(value: &str) -> &'static str {
        Box::leak(value.to_owned().into_boxed_str())
    }

    /// Convert test-only terminal IDs to stable call strings.
    fn leaked_ids(values: &[String]) -> Vec<&'static str> {
        values.iter().map(|value| leak(value)).collect()
    }
}
