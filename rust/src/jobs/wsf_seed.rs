//! Process-local WSF static seed hydration and core-readiness publication.

/// Seed initialization runs in every server process before scheduler ownership branches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfSeedProcessScope {
    EveryServerProcess,
}

pub const WSF_SEED_PROCESS_SCOPE: WsfSeedProcessScope = WsfSeedProcessScope::EveryServerProcess;

/// Seed failures are required startup failures rather than best-effort work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfSeedFailurePolicy {
    Required,
}

pub const WSF_SEED_FAILURE_POLICY: WsfSeedFailurePolicy = WsfSeedFailurePolicy::Required;

/// Pair a stringified static-data ID with its source object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfSeedRecord<D> {
    pub data: D,
    pub id: String,
}

/// Carry terminal relations in the same object-field order used by the cache update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfSeedTerminalRelations<C, M, R> {
    pub cameras: C,
    pub mates: M,
    pub routes: R,
}

/// Track the module-level duplicate hydration guard.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WsfSeedState {
    has_loaded_seed: bool,
}

impl WsfSeedState {
    /// Construct the source's initial unloaded state.
    pub const fn new() -> Self {
        Self {
            has_loaded_seed: false,
        }
    }

    /// Report whether the one-shot guard has been consumed.
    pub const fn has_loaded_seed(self) -> bool {
        self.has_loaded_seed
    }
}

/// Keep static snapshots, cache mutations, relation linking, and readiness injectable.
pub trait WsfSeedEffects {
    type Camera;
    type CameraData;
    type Cameras;
    type Error;
    type Mates;
    type Route;
    type RouteData;
    type Routes;
    type Terminal;
    type TerminalData;

    /// Snapshot bundled cameras in `Object.values` order.
    fn seed_cameras(&mut self) -> Vec<WsfSeedRecord<Self::CameraData>>;

    /// Get or construct a camera; creation includes CacheableModel's first save.
    fn get_or_create_camera(
        &mut self,
        record: &WsfSeedRecord<Self::CameraData>,
    ) -> Result<(Self::Camera, bool), Self::Error>;

    /// Apply bundled fields to an existing camera.
    fn update_camera(
        &mut self,
        camera: &mut Self::Camera,
        data: &Self::CameraData,
    ) -> Result<(), Self::Error>;

    /// Execute the final save shared by created and existing cameras.
    fn save_camera(&mut self, camera: &mut Self::Camera) -> Result<(), Self::Error>;

    /// Snapshot bundled routes in `Object.values` order.
    fn seed_routes(&mut self) -> Vec<WsfSeedRecord<Self::RouteData>>;

    /// Get or construct a route; creation includes CacheableModel's first save.
    fn get_or_create_route(
        &mut self,
        record: &WsfSeedRecord<Self::RouteData>,
    ) -> Result<(Self::Route, bool), Self::Error>;

    /// Apply bundled fields to an existing route.
    fn update_route(
        &mut self,
        route: &mut Self::Route,
        data: &Self::RouteData,
    ) -> Result<(), Self::Error>;

    /// Execute the final save shared by created and existing routes.
    fn save_route(&mut self, route: &mut Self::Route) -> Result<(), Self::Error>;

    /// Snapshot bundled terminals in `Object.values` order.
    fn seed_terminals(&mut self) -> Vec<WsfSeedRecord<Self::TerminalData>>;

    /// Get or construct a terminal; creation includes CacheableModel's first save.
    fn get_or_create_terminal(
        &mut self,
        record: &WsfSeedRecord<Self::TerminalData>,
    ) -> Result<(Self::Terminal, bool), Self::Error>;

    /// Apply bundled fields to an existing terminal.
    fn update_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        data: &Self::TerminalData,
    ) -> Result<(), Self::Error>;

    /// Execute the final save shared by created and existing terminals.
    fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error>;

    /// Purge retired terminal and route cache entries after every base seed loop.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error>;

    /// Snapshot all surviving cached terminals before relation linking.
    fn cached_terminals(&mut self) -> Vec<Self::Terminal>;

    /// Read one surviving terminal ID for relation lookups.
    fn terminal_id<'a>(&mut self, terminal: &'a Self::Terminal) -> &'a str;

    /// Resolve and display-sort cached cameras for one terminal.
    fn sorted_cameras_by_terminal(
        &mut self,
        terminal_id: &str,
    ) -> Result<Self::Cameras, Self::Error>;

    /// Resolve terminal mates from the fully seeded route cache.
    fn route_mates_by_terminal(&mut self, terminal_id: &str) -> Result<Self::Mates, Self::Error>;

    /// Resolve terminal routes from the fully seeded route cache.
    fn routes_by_terminal(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error>;

    /// Apply all three relation fields in one terminal update.
    fn update_terminal_relations(
        &mut self,
        terminal: &mut Self::Terminal,
        relations: WsfSeedTerminalRelations<Self::Cameras, Self::Mates, Self::Routes>,
    ) -> Result<(), Self::Error>;

    /// Read the post-link terminal cache count for fixed hydration telemetry.
    fn terminal_count(&mut self) -> usize;

    /// Emit the successful hydration count after every relation save.
    fn log_hydrated_seed(&mut self, terminal_count: usize);

    /// Publish WSF core readiness only after hydration returns successfully.
    fn publish_core_ready(&mut self);
}

/// Name each required synchronous seed boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfSeedPhase {
    GetOrCreateCamera,
    UpdateCamera,
    SaveCamera,
    GetOrCreateRoute,
    UpdateRoute,
    SaveRoute,
    GetOrCreateTerminal,
    UpdateTerminal,
    SaveTerminal,
    PurgeRemovedTerminalData,
    LoadTerminalCameras,
    LoadTerminalMates,
    LoadTerminalRoutes,
    UpdateTerminalRelations,
    SaveLinkedTerminal,
}

/// Preserve the failing phase and source-order item index without retry.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfSeedError<E> {
    pub item_index: Option<usize>,
    pub phase: WsfSeedPhase,
    pub source: E,
}

/// Report whether this call performed hydration or hit the duplicate guard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfSeedHydration {
    AlreadyLoaded,
    Hydrated {
        cameras: usize,
        linked_terminals: usize,
        routes: usize,
        terminals: usize,
    },
}

/// Return startup seed work plus the readiness publication fact.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfSeedInitialization {
    pub core_ready_published: bool,
    pub hydration: WsfSeedHydration,
}

/// Hydrate the one-shot static cache in camera, route, terminal, purge, link order.
pub fn hydrate_wsf_seed<E: WsfSeedEffects>(
    state: &mut WsfSeedState,
    effects: &mut E,
) -> Result<WsfSeedHydration, WsfSeedError<E::Error>> {
    // duplicate calls return before static data or cache reads
    if state.has_loaded_seed {
        return Ok(WsfSeedHydration::AlreadyLoaded);
    }
    // the source consumes its guard before any fallible cache mutation
    state.has_loaded_seed = true;

    let cameras = effects.seed_cameras();
    let camera_count = cameras.len();
    // cameras publish completely before routes begin
    for (item_index, record) in cameras.into_iter().enumerate() {
        let (mut camera, was_created) = effects
            .get_or_create_camera(&record)
            .map_err(|source| seed_error(WsfSeedPhase::GetOrCreateCamera, item_index, source))?;
        // created cameras already received the CacheableModel internal save
        if !was_created {
            effects
                .update_camera(&mut camera, &record.data)
                .map_err(|source| seed_error(WsfSeedPhase::UpdateCamera, item_index, source))?;
        }
        effects
            .save_camera(&mut camera)
            .map_err(|source| seed_error(WsfSeedPhase::SaveCamera, item_index, source))?;
    }

    let routes = effects.seed_routes();
    let route_count = routes.len();
    // routes publish completely before terminals begin
    for (item_index, record) in routes.into_iter().enumerate() {
        let (mut route, was_created) = effects
            .get_or_create_route(&record)
            .map_err(|source| seed_error(WsfSeedPhase::GetOrCreateRoute, item_index, source))?;
        // created routes already received the CacheableModel internal save
        if !was_created {
            effects
                .update_route(&mut route, &record.data)
                .map_err(|source| seed_error(WsfSeedPhase::UpdateRoute, item_index, source))?;
        }
        effects
            .save_route(&mut route)
            .map_err(|source| seed_error(WsfSeedPhase::SaveRoute, item_index, source))?;
    }

    let terminals = effects.seed_terminals();
    let terminal_count = terminals.len();
    // every base terminal publishes before retired data is purged
    for (item_index, record) in terminals.into_iter().enumerate() {
        let (mut terminal, was_created) = effects
            .get_or_create_terminal(&record)
            .map_err(|source| seed_error(WsfSeedPhase::GetOrCreateTerminal, item_index, source))?;
        // created terminals already received the CacheableModel internal save
        if !was_created {
            effects
                .update_terminal(&mut terminal, &record.data)
                .map_err(|source| seed_error(WsfSeedPhase::UpdateTerminal, item_index, source))?;
        }
        effects
            .save_terminal(&mut terminal)
            .map_err(|source| seed_error(WsfSeedPhase::SaveTerminal, item_index, source))?;
    }

    effects
        .purge_removed_terminal_data()
        .map_err(|source| WsfSeedError {
            item_index: None,
            phase: WsfSeedPhase::PurgeRemovedTerminalData,
            source,
        })?;

    let cached_terminals = effects.cached_terminals();
    let linked_terminal_count = cached_terminals.len();
    // relation linking traverses the surviving terminal cache snapshot in order
    for (item_index, mut terminal) in cached_terminals.into_iter().enumerate() {
        let terminal_id = effects.terminal_id(&terminal).to_owned();
        let cameras = effects
            .sorted_cameras_by_terminal(&terminal_id)
            .map_err(|source| seed_error(WsfSeedPhase::LoadTerminalCameras, item_index, source))?;
        let mates = effects
            .route_mates_by_terminal(&terminal_id)
            .map_err(|source| seed_error(WsfSeedPhase::LoadTerminalMates, item_index, source))?;
        let routes = effects
            .routes_by_terminal(&terminal_id)
            .map_err(|source| seed_error(WsfSeedPhase::LoadTerminalRoutes, item_index, source))?;
        effects
            .update_terminal_relations(
                &mut terminal,
                WsfSeedTerminalRelations {
                    cameras,
                    mates,
                    routes,
                },
            )
            .map_err(|source| {
                seed_error(WsfSeedPhase::UpdateTerminalRelations, item_index, source)
            })?;
        effects
            .save_terminal(&mut terminal)
            .map_err(|source| seed_error(WsfSeedPhase::SaveLinkedTerminal, item_index, source))?;
    }

    let logged_terminal_count = effects.terminal_count();
    effects.log_hydrated_seed(logged_terminal_count);
    Ok(WsfSeedHydration::Hydrated {
        cameras: camera_count,
        linked_terminals: linked_terminal_count,
        routes: route_count,
        terminals: terminal_count,
    })
}

/// Run startup hydration as required work, then publish WSF core readiness.
pub fn initialize_wsf_seed<E: WsfSeedEffects>(
    state: &mut WsfSeedState,
    effects: &mut E,
) -> Result<WsfSeedInitialization, WsfSeedError<E::Error>> {
    let hydration = hydrate_wsf_seed(state, effects)?;
    effects.publish_core_ready();
    Ok(WsfSeedInitialization {
        core_ready_published: true,
        hydration,
    })
}

/// Construct one indexed required-effect failure.
fn seed_error<E>(phase: WsfSeedPhase, item_index: usize, source: E) -> WsfSeedError<E> {
    WsfSeedError {
        item_index: Some(item_index),
        phase,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CACHE_SOURCE: &str = include_str!("../../../server/models/CacheableModel.ts");
    const INDEX_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");
    const SEED_SOURCE: &str = include_str!("../../../server/lib/wsf/seed.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");

    // prove required base loops, purge, relation linking, telemetry, and readiness order
    #[test]
    fn fresh_startup_hydrates_all_seed_layers_before_readiness() {
        let mut state = WsfSeedState::new();
        let mut effects = Effects::success();
        assert_eq!(
            initialize_wsf_seed(&mut state, &mut effects).unwrap(),
            WsfSeedInitialization {
                core_ready_published: true,
                hydration: WsfSeedHydration::Hydrated {
                    cameras: 2,
                    linked_terminals: 2,
                    routes: 1,
                    terminals: 2,
                },
            }
        );
        assert!(state.has_loaded_seed());
        assert_eq!(
            effects.calls,
            vec![
                Call::SeedCameras,
                Call::GetCamera("camera-new"),
                Call::SaveCamera("camera-new"),
                Call::GetCamera("camera-old"),
                Call::UpdateCamera("camera-old"),
                Call::SaveCamera("camera-old"),
                Call::SeedRoutes,
                Call::GetRoute("route-old"),
                Call::UpdateRoute("route-old"),
                Call::SaveRoute("route-old"),
                Call::SeedTerminals,
                Call::GetTerminal("terminal-new"),
                Call::SaveTerminal("terminal-new"),
                Call::GetTerminal("terminal-old"),
                Call::UpdateTerminal("terminal-old"),
                Call::SaveTerminal("terminal-old"),
                Call::Purge,
                Call::CachedTerminals,
                Call::TerminalId("terminal-new"),
                Call::Cameras("terminal-new"),
                Call::Mates("terminal-new"),
                Call::Routes("terminal-new"),
                Call::UpdateRelations("terminal-new"),
                Call::SaveTerminal("terminal-new"),
                Call::TerminalId("terminal-old"),
                Call::Cameras("terminal-old"),
                Call::Mates("terminal-old"),
                Call::Routes("terminal-old"),
                Call::UpdateRelations("terminal-old"),
                Call::SaveTerminal("terminal-old"),
                Call::TerminalCount,
                Call::Log(2),
                Call::Ready,
            ]
        );
        assert_eq!(WSF_SEED_FAILURE_POLICY, WsfSeedFailurePolicy::Required);
        assert_eq!(
            WSF_SEED_PROCESS_SCOPE,
            WsfSeedProcessScope::EveryServerProcess
        );
        assert!(SEED_SOURCE.contains("values(wsfCore.cameras).forEach"));
        assert!(SEED_SOURCE.contains("purgeRemovedTerminalData();"));
        assert!(INDEX_SOURCE.contains("hydrateWsfSeed();"));
        assert!(INDEX_SOURCE.contains("setWsfCoreReady(true);"));
        assert!(CACHE_SOURCE.contains("instance.save();"));
    }

    // prove a required route failure stops terminals, purge, links, log, and readiness
    #[test]
    fn required_seed_failure_stops_every_downstream_boundary() {
        let mut state = WsfSeedState::new();
        let mut effects = Effects::success();
        effects.fail_route_save = true;
        assert_eq!(
            initialize_wsf_seed(&mut state, &mut effects).unwrap_err(),
            WsfSeedError {
                item_index: Some(0),
                phase: WsfSeedPhase::SaveRoute,
                source: "route save failed",
            }
        );
        assert!(state.has_loaded_seed());
        assert_eq!(effects.calls.last(), Some(&Call::SaveRoute("route-old")));
        assert!(!effects.calls.iter().any(|call| matches!(
            call,
            Call::SeedTerminals | Call::Purge | Call::CachedTerminals | Call::Log(_) | Call::Ready
        )));
    }

    // prove the source consumes its guard before failure and a retry only publishes readiness
    #[test]
    fn retry_after_partial_failure_hits_duplicate_guard_then_publishes_ready() {
        let mut state = WsfSeedState::new();
        let mut first = Effects::success();
        first.fail_route_save = true;
        assert!(initialize_wsf_seed(&mut state, &mut first).is_err());

        let mut retry = Effects::success();
        assert_eq!(
            initialize_wsf_seed(&mut state, &mut retry).unwrap(),
            WsfSeedInitialization {
                core_ready_published: true,
                hydration: WsfSeedHydration::AlreadyLoaded,
            }
        );
        assert_eq!(retry.calls, vec![Call::Ready]);
        assert!(SEED_SOURCE.contains("hasLoadedSeed = true;"));
    }

    // prove relation failures are required and cannot publish misleading readiness
    #[test]
    fn relation_failure_stops_link_save_log_and_readiness() {
        let mut state = WsfSeedState::new();
        let mut effects = Effects::success();
        effects.fail_mates_for = Some("terminal-new");
        assert_eq!(
            initialize_wsf_seed(&mut state, &mut effects).unwrap_err(),
            WsfSeedError {
                item_index: Some(0),
                phase: WsfSeedPhase::LoadTerminalMates,
                source: "mates failed",
            }
        );
        assert_eq!(effects.calls.last(), Some(&Call::Mates("terminal-new")));
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::UpdateRelations(_) | Call::Log(_) | Call::Ready))
        );
    }

    // prove seed initialization occurs before both scheduler branching and app readiness
    #[test]
    fn server_startup_places_seed_before_scheduler_decision() {
        let database = SERVER_SOURCE
            .find("await dbInit;")
            .expect("database readiness");
        let seed = SERVER_SOURCE
            .find("initializeWsfSeed();")
            .expect("startup seed call");
        let app_ready = SERVER_SOURCE
            .find("readiness.markInitialized();")
            .expect("app readiness call");
        let scheduler = SERVER_SOURCE
            .find("if (shouldRunScheduler())")
            .expect("scheduler branch");
        assert!(database < seed);
        assert!(seed < app_ready);
        assert!(seed < scheduler);
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct Data(&'static str);

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct Model(&'static str);

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        CachedTerminals,
        Cameras(&'static str),
        GetCamera(&'static str),
        GetRoute(&'static str),
        GetTerminal(&'static str),
        Log(usize),
        Mates(&'static str),
        Purge,
        Ready,
        Routes(&'static str),
        SaveCamera(&'static str),
        SaveRoute(&'static str),
        SaveTerminal(&'static str),
        SeedCameras,
        SeedRoutes,
        SeedTerminals,
        TerminalCount,
        TerminalId(&'static str),
        UpdateCamera(&'static str),
        UpdateRelations(&'static str),
        UpdateRoute(&'static str),
        UpdateTerminal(&'static str),
    }

    struct Effects {
        calls: Vec<Call>,
        fail_mates_for: Option<&'static str>,
        fail_route_save: bool,
    }

    impl Effects {
        /// Construct a mixed created/existing static seed fixture.
        fn success() -> Self {
            Self {
                calls: Vec::new(),
                fail_mates_for: None,
                fail_route_save: false,
            }
        }
    }

    impl WsfSeedEffects for Effects {
        type Camera = Model;
        type CameraData = Data;
        type Cameras = Vec<&'static str>;
        type Error = &'static str;
        type Mates = Vec<&'static str>;
        type Route = Model;
        type RouteData = Data;
        type Routes = Vec<&'static str>;
        type Terminal = Model;
        type TerminalData = Data;

        /// Return two cameras in bundled object order.
        fn seed_cameras(&mut self) -> Vec<WsfSeedRecord<Self::CameraData>> {
            self.calls.push(Call::SeedCameras);
            vec![record("camera-new"), record("camera-old")]
        }

        /// Return the configured camera create decision.
        fn get_or_create_camera(
            &mut self,
            record: &WsfSeedRecord<Self::CameraData>,
        ) -> Result<(Self::Camera, bool), Self::Error> {
            self.calls.push(Call::GetCamera(record.data.0));
            Ok((Model(record.data.0), record.id.ends_with("new")))
        }

        /// Record existing camera mutation.
        fn update_camera(
            &mut self,
            camera: &mut Self::Camera,
            _data: &Self::CameraData,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::UpdateCamera(camera.0));
            Ok(())
        }

        /// Record the shared final camera save.
        fn save_camera(&mut self, camera: &mut Self::Camera) -> Result<(), Self::Error> {
            self.calls.push(Call::SaveCamera(camera.0));
            Ok(())
        }

        /// Return one existing route after cameras complete.
        fn seed_routes(&mut self) -> Vec<WsfSeedRecord<Self::RouteData>> {
            self.calls.push(Call::SeedRoutes);
            vec![record("route-old")]
        }

        /// Return the existing route fixture.
        fn get_or_create_route(
            &mut self,
            record: &WsfSeedRecord<Self::RouteData>,
        ) -> Result<(Self::Route, bool), Self::Error> {
            self.calls.push(Call::GetRoute(record.data.0));
            Ok((Model(record.data.0), false))
        }

        /// Record existing route mutation.
        fn update_route(
            &mut self,
            route: &mut Self::Route,
            _data: &Self::RouteData,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::UpdateRoute(route.0));
            Ok(())
        }

        /// Record or reject the shared final route save.
        fn save_route(&mut self, route: &mut Self::Route) -> Result<(), Self::Error> {
            self.calls.push(Call::SaveRoute(route.0));
            // selected failure proves later seed stages remain closed
            if self.fail_route_save {
                return Err("route save failed");
            }
            Ok(())
        }

        /// Return two terminals in bundled object order.
        fn seed_terminals(&mut self) -> Vec<WsfSeedRecord<Self::TerminalData>> {
            self.calls.push(Call::SeedTerminals);
            vec![record("terminal-new"), record("terminal-old")]
        }

        /// Return the configured terminal create decision.
        fn get_or_create_terminal(
            &mut self,
            record: &WsfSeedRecord<Self::TerminalData>,
        ) -> Result<(Self::Terminal, bool), Self::Error> {
            self.calls.push(Call::GetTerminal(record.data.0));
            Ok((Model(record.data.0), record.id.ends_with("new")))
        }

        /// Record existing terminal mutation.
        fn update_terminal(
            &mut self,
            terminal: &mut Self::Terminal,
            _data: &Self::TerminalData,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::UpdateTerminal(terminal.0));
            Ok(())
        }

        /// Record every base or linked terminal final save.
        fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error> {
            self.calls.push(Call::SaveTerminal(terminal.0));
            Ok(())
        }

        /// Record retired-data purge after all base terminal saves.
        fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Purge);
            Ok(())
        }

        /// Return surviving terminals in cache enumeration order.
        fn cached_terminals(&mut self) -> Vec<Self::Terminal> {
            self.calls.push(Call::CachedTerminals);
            vec![Model("terminal-new"), Model("terminal-old")]
        }

        /// Read and record the relation lookup ID.
        fn terminal_id<'a>(&mut self, terminal: &'a Self::Terminal) -> &'a str {
            self.calls.push(Call::TerminalId(terminal.0));
            terminal.0
        }

        /// Return the display-sorted camera fixture.
        fn sorted_cameras_by_terminal(
            &mut self,
            terminal_id: &str,
        ) -> Result<Self::Cameras, Self::Error> {
            self.calls.push(Call::Cameras(static_id(terminal_id)));
            Ok(vec!["camera"])
        }

        /// Return or reject the terminal mate fixture.
        fn route_mates_by_terminal(
            &mut self,
            terminal_id: &str,
        ) -> Result<Self::Mates, Self::Error> {
            let terminal_id = static_id(terminal_id);
            self.calls.push(Call::Mates(terminal_id));
            // selected relation failure stops routes, update, save, log, and readiness
            if self.fail_mates_for == Some(terminal_id) {
                return Err("mates failed");
            }
            Ok(vec!["mate"])
        }

        /// Return the terminal route fixture.
        fn routes_by_terminal(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error> {
            self.calls.push(Call::Routes(static_id(terminal_id)));
            Ok(vec!["route"])
        }

        /// Record the single update after all three relation reads.
        fn update_terminal_relations(
            &mut self,
            terminal: &mut Self::Terminal,
            relations: WsfSeedTerminalRelations<Self::Cameras, Self::Mates, Self::Routes>,
        ) -> Result<(), Self::Error> {
            assert_eq!(relations.cameras, vec!["camera"]);
            assert_eq!(relations.mates, vec!["mate"]);
            assert_eq!(relations.routes, vec!["route"]);
            self.calls.push(Call::UpdateRelations(terminal.0));
            Ok(())
        }

        /// Return the post-link terminal cache count.
        fn terminal_count(&mut self) -> usize {
            self.calls.push(Call::TerminalCount);
            2
        }

        /// Record fixed successful hydration telemetry.
        fn log_hydrated_seed(&mut self, terminal_count: usize) {
            self.calls.push(Call::Log(terminal_count));
        }

        /// Record WSF core readiness publication.
        fn publish_core_ready(&mut self) {
            self.calls.push(Call::Ready);
        }
    }

    /// Construct one ID/data fixture with matching values.
    fn record(id: &'static str) -> WsfSeedRecord<Data> {
        WsfSeedRecord {
            data: Data(id),
            id: id.to_owned(),
        }
    }

    /// Recover the static fixture ID without allocating in effect telemetry.
    fn static_id(value: &str) -> &'static str {
        match value {
            "terminal-new" => "terminal-new",
            "terminal-old" => "terminal-old",
            _ => panic!("unexpected terminal fixture"),
        }
    }
}
