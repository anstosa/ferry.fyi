//! Hydrate the reviewed WSF seed into the actual process-local model caches.

use super::{
    wsf_bulletin_sql,
    wsf_seed_catalog::{SeedCatalog, SeedCatalogError},
    wsf_seed_input::{WsfSeedGalleyHoursRule, WsfSeedInput, WsfSeedRouteData, WsfSeedTerminalData},
};
use ferry_application::jobs::{
    wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinCacheError, WsfBulletinCacheUpdate,
        WsfBulletinCreationPreparation, WsfBulletinHandle, WsfBulletinInput, sort_wsf_bulletins,
    },
    wsf_bulletin_notifications::{WsfBulletinDateError, WsfBulletinNotification},
    wsf_bulletin_terminal_adapter::persist_wsf_terminal_bulletin,
    wsf_camera_model_cache::{
        WsfCameraHandle, WsfCameraModelCache, WsfCameraModelCacheError, WsfCameraModelCacheUpdate,
    },
    wsf_camera_refresh::{CameraRefreshRecord, ConfiguredCameraRecord},
    wsf_camera_refresh_async::{
        WsfCameraRefreshProviderCompletion, refresh_wsf_cameras_from_completion,
    },
    wsf_camera_static_authority::WsfCameraStaticAuthority,
    wsf_route_model_cache::{
        WsfRouteHandle, WsfRouteIdentityMismatch, WsfRouteMateAuthority, WsfRouteModelCache,
    },
    wsf_route_refresh::WsfRouteProjection,
    wsf_route_refresh_async::WsfRouteStaticDataAuthority,
    wsf_route_static_authority::{
        WsfRouteStaticAuthority, WsfRouteStaticGalleyRule, WsfRouteStaticMetadata,
    },
    wsf_schedule_refresh::WsfSchedulePair,
    wsf_seed::{WsfSeedEffects, WsfSeedRecord, WsfSeedTerminalRelations},
    wsf_terminal_model_cache::{
        WsfTerminalHandle, WsfTerminalModelCache, WsfTerminalModelCacheError,
        WsfTerminalPayloadHandle,
    },
    wsf_terminal_refresh::{
        TerminalBulletinRecord, TerminalCacheRecord, WsfTerminalRefreshAsyncEffects,
        WsfTerminalRefreshCacheEffects, WsfTerminalRefreshCommit, WsfTerminalRefreshResult,
        WsfTerminalRefreshState, WsfVerboseTerminal, stage_wsf_terminals_async,
    },
    wsf_terminal_static_authority::WsfTerminalStaticAuthority,
};
use ferry_application::persistence::wsf_bulletin_sql::{
    WsfBulletinMarkInactiveError, mark_inactive_wsf_bulletins_for_terminal,
};
use std::{
    cmp::Ordering,
    convert::Infallible,
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) type WsfSeedRouteHandle = WsfRouteHandle<WsfRouteStaticMetadata>;
pub(super) type WsfSeedTerminalHandle =
    WsfTerminalHandle<WsfBulletinHandle, WsfCameraHandle, Vec<WsfSeedRouteHandle>>;
pub(super) type WsfSeedTerminalPayloadHandle =
    WsfTerminalPayloadHandle<WsfBulletinHandle, WsfCameraHandle, Vec<WsfSeedRouteHandle>>;
pub(super) type WsfSeedTerminalCache =
    WsfTerminalModelCache<WsfBulletinHandle, WsfCameraHandle, Vec<WsfSeedRouteHandle>>;

/// Preserve each rejecting cache or generated seed authority boundary.
#[derive(Debug, PartialEq)]
pub(super) enum WsfSeedModelsError {
    Revoked,
    TerminalBaseDefaults,
    Bulletin(WsfBulletinCacheError<SeedCatalogError>),
    BulletinDate(WsfBulletinDateError),
    CameraOrder(WsfCameraModelCacheError<SeedCatalogError>),
    CameraOverride(WsfCameraModelCacheError<Infallible>),
    Route(WsfRouteIdentityMismatch),
    RouteStaticMismatch {
        route_id: String,
        field: &'static str,
    },
    Terminal(WsfTerminalModelCacheError<Infallible>),
    TerminalOrder(SeedCatalogError),
}

/// Preserve tentative terminal refresh settlement and its inert bulletin candidates.
pub(super) struct LiveTerminalRefresh {
    pub(super) notifications: Vec<(String, WsfBulletinNotification)>,
    pub(super) result: Result<(WsfTerminalRefreshResult, Option<WsfTerminalRefreshCommit>), ()>,
}

/// Expose the terminal read ports only after `initialize_wsf_seed` publishes readiness.
pub(super) struct WsfSeedReadyModels<'a> {
    pub(super) bulletin_authority: &'a mut SeedCatalog,
    pub(super) terminals: &'a WsfSeedTerminalCache,
}

/// Own the single in-process seed input, normalization catalog, and mutable model caches.
pub(super) struct WsfSeedModels {
    input: WsfSeedInput,
    catalog: SeedCatalog,
    bulletins: WsfBulletinCache,
    cameras: WsfCameraModelCache,
    routes: WsfRouteModelCache<WsfRouteStaticMetadata>,
    terminals: WsfSeedTerminalCache,
    core_ready: bool,
    hydrated_terminal_count: Option<usize>,
}

impl WsfSeedModels {
    /// Bind already-validated typed input to its exact generated normalization catalog.
    pub(super) fn new(input: WsfSeedInput, catalog: SeedCatalog) -> Self {
        Self {
            input,
            catalog,
            bulletins: WsfBulletinCache::default(),
            cameras: WsfCameraModelCache::new(),
            routes: WsfRouteModelCache::new(),
            terminals: WsfTerminalModelCache::new(),
            core_ready: false,
            hydrated_terminal_count: None,
        }
    }

    /// Report only the readiness published after complete base and relation hydration.
    pub(super) const fn core_ready(&self) -> bool {
        self.core_ready
    }

    /// Retain the successful fixed hydration count for the runtime logger boundary.
    pub(super) const fn hydrated_terminal_count(&self) -> Option<usize> {
        self.hydrated_terminal_count
    }

    /// Refuse cache composition until `WsfSeedEffects::publish_core_ready` has run.
    pub(super) fn ready_models(&mut self) -> Option<WsfSeedReadyModels<'_>> {
        // no cache owner escapes before both seed passes complete successfully
        if !self.core_ready {
            return None;
        }
        Some(WsfSeedReadyModels {
            bulletin_authority: &mut self.catalog,
            terminals: &self.terminals,
        })
    }

    /// Borrow the authoritative route cache only on its terminal-actor owner thread.
    pub(super) fn live_route_cache(&mut self) -> &mut WsfRouteModelCache<WsfRouteStaticMetadata> {
        &mut self.routes
    }

    /// Borrow the terminal cache for one actor-local short status projection.
    pub(super) const fn terminal_cache(&self) -> &WsfSeedTerminalCache {
        &self.terminals
    }

    /// Apply one settled camera response through the reviewed static and cache authorities.
    pub(super) fn apply_live_cameras(
        &mut self,
        response: Option<ferry_application::jobs::wsf_camera_refresh::WsfCamerasResponse>,
    ) -> Result<(usize, bool), ()> {
        let mut configured = WsfCameraStaticAuthority::new();
        let mut overrides = WsfCameraStaticAuthority::new();
        let result = refresh_wsf_cameras_from_completion::<(), _, _, ()>(
            WsfCameraRefreshProviderCompletion {
                response,
                provider_status: ferry_application::jobs::wsf_json_provider::WsfJsonStatus::new(),
                unavailable: None,
            },
            &mut configured,
            &mut self.cameras,
            &mut overrides,
        )
        .map_err(|_| ())?;
        let refreshed = matches!(
            result.result,
            ferry_application::jobs::wsf_camera_refresh::WsfCameraRefreshResult::Refreshed { .. }
        );
        Ok((self.cameras.len(), refreshed))
    }

    /// Copy current source-ordered route crossing times for one terminal identity.
    pub(super) fn crossing_durations(&self, terminal_id: &str) -> Vec<f64> {
        self.routes
            .routes_by_terminal(terminal_id)
            .into_iter()
            .map(|route| route.publication().projection.details.crossing_time)
            .collect()
    }

    /// Enumerate terminal and sorted mate pairs in current model own-key order.
    pub(super) fn schedule_pairs(&self) -> Vec<WsfSchedulePair> {
        let mut pairs = Vec::new();
        // the terminal refresh already publishes each mate list in source-compatible order
        for terminal in self.terminals.ordered_handles() {
            let publication = terminal.publication();
            let Some(links) = publication.links.as_ref() else {
                continue;
            };
            // preserve each terminal's current complete directed mate list
            for mate in &links.mates {
                pairs.push(WsfSchedulePair {
                    mate_id: mate.publication().record.id.clone(),
                    terminal_id: terminal.id().to_owned(),
                });
            }
        }
        pairs
    }

    /// Resolve the first current route containing both directed endpoints.
    pub(super) fn route_crossing_time_minutes(
        &self,
        terminal_id: &str,
        mate_id: &str,
    ) -> Option<f64> {
        self.routes
            .routes_by_terminal(terminal_id)
            .into_iter()
            .find_map(|route| {
                let publication = route.publication();
                // only a route containing the mate supplies the arrival fallback
                publication
                    .terminal_ids
                    .iter()
                    .any(|candidate| candidate == mate_id)
                    .then_some(publication.projection.details.crossing_time)
            })
    }

    /// Apply settled terminals under the cooperative refresh fence without promoting the cursor.
    #[expect(clippy::too_many_arguments, reason = "the actor keeps apply and admission separate")]
    pub(super) async fn apply_live_terminals(
        &mut self,
        state: &WsfTerminalRefreshState,
        flush: f64,
        terminals: Option<Vec<WsfVerboseTerminal>>,
        persistence: &mut wsf_bulletin_sql::Database,
        startup_time_seconds: Option<f64>,
        fence: &AtomicBool,
    ) -> LiveTerminalRefresh {
        // a verbose body is authoritative even after an ambiguous acknowledgement
        let reobserve = terminals.is_some();
        let mut async_effects = LiveTerminalAsyncEffects {
            fence,
            flush: Some(flush),
            persistence,
            terminals: Some(terminals),
        };
        let mut notifications = Vec::new();
        let mut cache = LiveTerminalCacheEffects {
            base_url: "https://ferry.fyi",
            bulletins: &mut self.bulletins,
            cameras: &self.cameras,
            catalog: &mut self.catalog,
            fence,
            notifications: &mut notifications,
            routes: &mut self.routes,
            startup_time_seconds,
            terminals: &mut self.terminals,
        };
        let result =
            stage_wsf_terminals_async(state, reobserve, &mut async_effects, &mut cache)
                .await
                .map_err(|_| ());
        LiveTerminalRefresh {
            notifications,
            result,
        }
    }

    /// Normalize seed bulletin inputs without entering the notification-starting adapter.
    fn terminal_record(
        &mut self,
        data: &WsfSeedTerminalData,
    ) -> Result<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>, WsfSeedModelsError> {
        // these reviewed base defaults are replaced by every canonical Terminal.save
        if !data.aliases.is_empty()
            || data.popularity != 0.0
            || !data.vessel_watch_url.is_empty()
            || WsfTerminalStaticAuthority
                .public_terminal_slug(&data.record.id)
                .is_none()
        {
            return Err(WsfSeedModelsError::TerminalBaseDefaults);
        }
        let mut bulletins = Vec::with_capacity(data.raw_bulletins().len());
        // preserve bundled bulletin order while using only the exact normalization authority
        for record in data.raw_bulletins() {
            let update = self
                .bulletins
                .get_or_update(
                    &WsfBulletinInput {
                        body_html: record.body_html.clone(),
                        body_text: None,
                        date: record.date,
                        terminal_id: record.terminal_id.clone(),
                        title: record.title.clone(),
                        url: Some(record.url.clone()),
                    },
                    &mut self.catalog,
                )
                .map_err(WsfSeedModelsError::Bulletin)?;
            let WsfBulletinCacheUpdate {
                bulletin,
                creation_notification,
                ..
            } = update;
            // legacy seed stores inputs and never starts Bulletin constructor notification work
            drop(creation_notification);
            bulletins.push(bulletin);
        }
        let source = &data.record;
        Ok(TerminalCacheRecord {
            abbreviation: source.abbreviation.clone(),
            bulletins,
            cameras: Vec::new(),
            has_elevator: source.has_elevator,
            has_food: source.has_food,
            has_overhead_loading: source.has_overhead_loading,
            has_restroom: source.has_restroom,
            has_waiting_room: source.has_waiting_room,
            id: source.id.clone(),
            info: source.info.clone(),
            latitude: source.latitude,
            location_address: source.location_address.clone(),
            location_link: source.location_link.clone(),
            location_order: source.location_order,
            longitude: source.longitude,
            name: source.name.clone(),
            terminal_url: source.terminal_url.clone(),
            wait_times: source.wait_times.clone(),
        })
    }

    /// Verify decoded route metadata against the generated authority before cache publication.
    fn route_projection(
        data: &WsfSeedRouteData,
    ) -> Result<WsfRouteProjection<WsfRouteStaticMetadata>, WsfSeedModelsError> {
        let route_id = &data.projection.details.route_id;
        let mut authority = WsfRouteStaticAuthority;
        let canonical = authority.static_route_data(route_id);
        let decoded = &data.projection.static_data;
        require_route_field(
            canonical.date == Some(decoded.date.as_str()),
            route_id,
            "date",
        )?;
        require_route_field(
            canonical.average_vehicle_capacity == decoded.average_vehicle_capacity,
            route_id,
            "averageVehicleCapacity",
        )?;
        require_route_field(
            galley_hours_match(decoded.galley_hours.as_deref(), canonical.galley_hours),
            route_id,
            "galleyHours",
        )?;
        require_route_field(
            canonical.normal_vehicle_capacity == decoded.normal_vehicle_capacity,
            route_id,
            "normalVehicleCapacity",
        )?;
        require_route_field(
            canonical.normal_vehicle_max_capacity == decoded.normal_vehicle_max_capacity,
            route_id,
            "normalVehicleMaxCapacity",
        )?;
        Ok(WsfRouteProjection {
            details: data.projection.details.clone(),
            static_data: canonical,
        })
    }
}

/// Reject the first route field that differs from the generated canonical source.
fn require_route_field(
    matches: bool,
    route_id: &str,
    field: &'static str,
) -> Result<(), WsfSeedModelsError> {
    // mismatch prevents any route handle construction or save
    if !matches {
        return Err(WsfSeedModelsError::RouteStaticMismatch {
            route_id: route_id.to_owned(),
            field,
        });
    }
    Ok(())
}

/// Compare galley rule presence, array order, times, positions, and day order exactly.
fn galley_hours_match(
    decoded: Option<&[WsfSeedGalleyHoursRule]>,
    canonical: Option<&[WsfRouteStaticGalleyRule]>,
) -> bool {
    let (Some(decoded), Some(canonical)) = (decoded, canonical) else {
        return decoded.is_none() && canonical.is_none();
    };
    // every source-ordered rule and nested day must match before using static references
    decoded.len() == canonical.len()
        && decoded.iter().zip(canonical).all(|(decoded, canonical)| {
            decoded.vessel_position == canonical.vessel_position
                && decoded.days.as_slice() == canonical.days
                && decoded.start_time == canonical.start_time
                && decoded.end_time == canonical.end_time
        })
}

impl WsfSeedEffects for WsfSeedModels {
    type Camera = WsfCameraHandle;
    type CameraData = ConfiguredCameraRecord;
    type Cameras = Vec<WsfCameraHandle>;
    type Error = WsfSeedModelsError;
    type Mates = Vec<WsfSeedTerminalPayloadHandle>;
    type Route = WsfSeedRouteHandle;
    type RouteData = WsfSeedRouteData;
    type Routes = Vec<WsfSeedRouteHandle>;
    type Terminal = WsfSeedTerminalHandle;
    type TerminalData = WsfSeedTerminalData;

    /// Clone cameras in the typed decoder's JavaScript `Object.values` order.
    fn seed_cameras(&mut self) -> Vec<WsfSeedRecord<Self::CameraData>> {
        self.input.camera_records()
    }

    /// Match Camera.getOrCreate and its canonical override-applying initial save.
    fn get_or_create_camera(
        &mut self,
        record: &WsfSeedRecord<Self::CameraData>,
    ) -> Result<(Self::Camera, bool), Self::Error> {
        let mut overrides = WsfCameraStaticAuthority::new();
        let WsfCameraModelCacheUpdate {
            camera,
            was_created,
        } = self
            .cameras
            .get_or_create(
                CameraRefreshRecord::Configured(record.data.clone()),
                &mut overrides,
            )
            .map_err(WsfSeedModelsError::CameraOverride)?;
        Ok((camera, was_created))
    }

    /// Apply only the bundled presence-aware fields to an existing Camera identity.
    fn update_camera(
        &mut self,
        camera: &mut Self::Camera,
        data: &Self::CameraData,
    ) -> Result<(), Self::Error> {
        self.cameras
            .update::<Infallible>(camera, CameraRefreshRecord::Configured(data.clone()))
            .map_err(WsfSeedModelsError::CameraOverride)
    }

    /// Reapply canonical Camera overrides on the shared final save.
    fn save_camera(&mut self, camera: &mut Self::Camera) -> Result<(), Self::Error> {
        self.cameras
            .save(camera, &mut WsfCameraStaticAuthority::new())
            .map_err(WsfSeedModelsError::CameraOverride)
    }

    /// Clone routes in the typed decoder's JavaScript `Object.values` order.
    fn seed_routes(&mut self) -> Vec<WsfSeedRecord<Self::RouteData>> {
        self.input.route_records()
    }

    /// Match Route.getOrCreate including its initial cache save.
    fn get_or_create_route(
        &mut self,
        record: &WsfSeedRecord<Self::RouteData>,
    ) -> Result<(Self::Route, bool), Self::Error> {
        let projection = Self::route_projection(&record.data)?;
        let update = self
            .routes
            .get_or_create(projection, record.data.terminal_ids.clone());
        Ok((update.route, update.was_created))
    }

    /// Replace an existing Route publication without changing its retained identity.
    fn update_route(
        &mut self,
        route: &mut Self::Route,
        data: &Self::RouteData,
    ) -> Result<(), Self::Error> {
        let projection = Self::route_projection(data)?;
        self.routes
            .update(route, projection, data.terminal_ids.clone())
            .map_err(WsfSeedModelsError::Route)
    }

    /// Save the same Route identity under its canonical source ID.
    fn save_route(&mut self, route: &mut Self::Route) -> Result<(), Self::Error> {
        self.routes.save(route);
        Ok(())
    }

    /// Clone terminals in the typed decoder's JavaScript `Object.values` order.
    fn seed_terminals(&mut self) -> Vec<WsfSeedRecord<Self::TerminalData>> {
        self.input.terminal_records()
    }

    /// Construct and normalize only a missing Terminal before its canonical initial save.
    fn get_or_create_terminal(
        &mut self,
        record: &WsfSeedRecord<Self::TerminalData>,
    ) -> Result<(Self::Terminal, bool), Self::Error> {
        // existing getOrCreate ignores new data until the explicit update branch
        if let Some(terminal) = self.terminals.get(&record.id) {
            return Ok((terminal, false));
        }
        let data = self.terminal_record(&record.data)?;
        let update = self
            .terminals
            .get_or_create(data, &mut WsfTerminalStaticAuthority)
            .map_err(WsfSeedModelsError::Terminal)?;
        Ok((update.terminal, update.was_created))
    }

    /// Normalize and replace one existing Terminal's base publication.
    fn update_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        data: &Self::TerminalData,
    ) -> Result<(), Self::Error> {
        let data = self.terminal_record(data)?;
        self.terminals
            .update::<Infallible>(terminal, data)
            .map_err(WsfSeedModelsError::Terminal)
    }

    /// Reapply canonical Terminal static fields on every source save.
    fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error> {
        self.terminals
            .save(terminal, &mut WsfTerminalStaticAuthority)
            .map_err(WsfSeedModelsError::Terminal)
    }

    /// Remove only the canonical retired terminal and route model entries.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
        self.terminals.purge_removed();
        self.routes.purge_removed();
        Ok(())
    }

    /// Snapshot surviving terminals in JavaScript own-key order before linking.
    fn cached_terminals(&mut self) -> Vec<Self::Terminal> {
        self.terminals.ordered_handles()
    }

    /// Borrow one retained Terminal cache identity for relation lookup.
    fn terminal_id<'a>(&mut self, terminal: &'a Self::Terminal) -> &'a str {
        terminal.id()
    }

    /// Resolve and stable-sort Camera handles through the generated locale ranking.
    fn sorted_cameras_by_terminal(
        &mut self,
        terminal_id: &str,
    ) -> Result<Self::Cameras, Self::Error> {
        self.cameras
            .sorted_by_terminal_id(terminal_id, &mut self.catalog)
            .map_err(WsfSeedModelsError::CameraOrder)
    }

    /// Resolve source-ordered unique mates and propagate generated comparator rejection.
    fn route_mates_by_terminal(&mut self, terminal_id: &str) -> Result<Self::Mates, Self::Error> {
        let mut authority = SeedMateAuthority {
            catalog: &mut self.catalog,
            terminals: &self.terminals,
            comparison_error: None,
        };
        let mates = self.routes.route_mates(terminal_id, &mut authority);
        // no partially ordered relation list is published after a comparator rejection
        if let Some(error) = authority.comparison_error {
            return Err(WsfSeedModelsError::TerminalOrder(error));
        }
        Ok(mates
            .into_iter()
            .map(|terminal| terminal.payload_handle())
            .collect())
    }

    /// Return retained Route identities in source object-key order.
    fn routes_by_terminal(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error> {
        Ok(self.routes.routes_by_terminal(terminal_id))
    }

    /// Publish sorted cameras, cycle-free mates, and shared routes as one update.
    fn update_terminal_relations(
        &mut self,
        terminal: &mut Self::Terminal,
        relations: WsfSeedTerminalRelations<Self::Cameras, Self::Mates, Self::Routes>,
    ) -> Result<(), Self::Error> {
        let publication = terminal.publication();
        let mut record = publication.record.as_ref().clone();
        record.cameras = relations.cameras;
        self.terminals
            .update::<Infallible>(terminal, record)
            .map_err(WsfSeedModelsError::Terminal)?;
        self.terminals
            .link(terminal, relations.mates, relations.routes);
        Ok(())
    }

    /// Return the actual retained terminal model count after all relation saves.
    fn terminal_count(&mut self) -> usize {
        self.terminals.len()
    }

    /// Retain the successful count until the runtime's logging composition consumes it.
    fn log_hydrated_seed(&mut self, terminal_count: usize) {
        self.hydrated_terminal_count = Some(terminal_count);
    }

    /// Open guarded model access only after complete hydration returns successfully.
    fn publish_core_ready(&mut self) {
        // every retained terminal must have its second-pass links before readiness opens
        let all_linked = self
            .terminals
            .ordered_handles()
            .into_iter()
            .all(|terminal| terminal.publication().links.is_some());
        self.core_ready = self.hydrated_terminal_count == Some(self.terminals.len()) && all_linked;
    }
}

struct LiveTerminalAsyncEffects<'a> {
    fence: &'a AtomicBool,
    flush: Option<f64>,
    persistence: &'a mut wsf_bulletin_sql::Database,
    terminals: Option<Option<Vec<WsfVerboseTerminal>>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LiveTerminalPersistenceError {
    Active,
    Inactive,
    Revoked,
}

impl WsfTerminalRefreshAsyncEffects<WsfBulletinHandle> for LiveTerminalAsyncEffects<'_> {
    type ProviderError = ();
    type PersistenceError = LiveTerminalPersistenceError;

    /// Return the already-settled cache marker exactly once.
    async fn fetch_cache_flush(&mut self) -> Result<f64, Self::ProviderError> {
        // cooperative loss never enters the cache mutation flow
        if !self.fence.load(AtomicOrdering::Acquire) {
            return Err(());
        }
        self.flush.take().ok_or(())
    }

    /// Return the already-settled verbose response exactly once.
    async fn fetch_verbose_terminals(
        &mut self,
    ) -> Result<Option<Vec<WsfVerboseTerminal>>, Self::ProviderError> {
        self.terminals.take().ok_or(())
    }

    /// Persist one normalized active bulletin before the next cache mutation.
    async fn persist_active_bulletin<'a>(
        &'a mut self,
        bulletin: &'a mut WsfBulletinHandle,
        seen_at_seconds: i64,
    ) -> Result<(), Self::PersistenceError> {
        // a revoked acknowledgement cannot start the next statement or mutation
        if !self.fence.load(AtomicOrdering::Acquire) {
            return Err(LiveTerminalPersistenceError::Revoked);
        }
        persist_wsf_terminal_bulletin(bulletin, seen_at_seconds as f64, self.persistence)
            .await
            .map(|_| ())
            .map_err(|_| LiveTerminalPersistenceError::Active)?;
        self.fence.load(AtomicOrdering::Acquire)
            .then_some(())
            .ok_or(LiveTerminalPersistenceError::Revoked)
    }

    /// Mark absent bulletin identities inactive after active persistence completes.
    async fn mark_inactive_bulletins<'a>(
        &'a mut self,
        terminal_id: &'a str,
        active_ids: &'a [String],
        seen_at_seconds: i64,
    ) -> Result<(), Self::PersistenceError> {
        // preserve statement custody and abort later work on revocation
        if !self.fence.load(AtomicOrdering::Acquire) {
            return Err(LiveTerminalPersistenceError::Revoked);
        }
        mark_inactive_wsf_bulletins_for_terminal(
            self.persistence,
            terminal_id,
            active_ids,
            seen_at_seconds as f64,
        )
        .await
        .map_err(
            |_: WsfBulletinMarkInactiveError<wsf_bulletin_sql::DatabaseError>| {
                LiveTerminalPersistenceError::Inactive
            },
        )?;
        self.fence.load(AtomicOrdering::Acquire)
            .then_some(())
            .ok_or(LiveTerminalPersistenceError::Revoked)
    }
}

struct LiveTerminalCacheEffects<'a> {
    base_url: &'static str,
    bulletins: &'a mut WsfBulletinCache,
    cameras: &'a WsfCameraModelCache,
    catalog: &'a mut SeedCatalog,
    fence: &'a AtomicBool,
    notifications: &'a mut Vec<(String, WsfBulletinNotification)>,
    routes: &'a mut WsfRouteModelCache<WsfRouteStaticMetadata>,
    startup_time_seconds: Option<f64>,
    terminals: &'a mut WsfSeedTerminalCache,
}

impl LiveTerminalCacheEffects<'_> {
    /// Require the cooperative refresh fence before a cache mutation.
    fn require_owner(&self) -> Result<(), WsfSeedModelsError> {
        self.fence.load(AtomicOrdering::Acquire)
            .then_some(())
            .ok_or(WsfSeedModelsError::Revoked)
    }
}

impl WsfTerminalRefreshCacheEffects for LiveTerminalCacheEffects<'_> {
    type Bulletin = WsfBulletinHandle;
    type Camera = WsfCameraHandle;
    type Error = WsfSeedModelsError;
    type Mates = Vec<WsfSeedTerminalPayloadHandle>;
    type Routes = Vec<WsfSeedRouteHandle>;
    type Terminal = WsfSeedTerminalHandle;

    /// Purge only canonical retired terminal and route identities.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
        self.require_owner()?;
        self.terminals.purge_removed();
        self.routes.purge_removed();
        Ok(())
    }

    /// Sample one actor-local epoch millisecond clock.
    fn now_ms(&mut self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .unwrap_or(i64::MAX)
    }

    /// Resolve the canonical public slug without deriving new static data.
    fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        WsfTerminalStaticAuthority
            .public_terminal_slug(terminal_id)
            .map(str::to_owned)
    }

    /// Return the canonical public origin used by production bulletin landings.
    fn base_url(&self) -> &str {
        self.base_url
    }

    /// Normalize one bulletin through the retained cache and reviewed authority.
    fn get_or_update_bulletin(
        &mut self,
        data: &TerminalBulletinRecord,
    ) -> Result<Self::Bulletin, Self::Error> {
        self.require_owner()?;
        let update = self
            .bulletins
            .get_or_update(
                &WsfBulletinInput {
                    body_html: data.body_html.clone(),
                    body_text: None,
                    date: data.date,
                    terminal_id: data.terminal_id.clone(),
                    title: data.title.clone(),
                    url: Some(data.url.clone()),
                },
                self.catalog,
            )
            .map_err(WsfSeedModelsError::Bulletin)?;
        // cache creation and admission deliberately use separate authorities
        if let Some(startup_time_seconds) = self.startup_time_seconds {
            let preparation = update.bulletin
                .prepare_notification(startup_time_seconds, self.catalog)
                .map_err(WsfSeedModelsError::BulletinDate)?;
            // re-observe still-eligible revisions from a failed earlier handoff
            if let WsfBulletinCreationPreparation::Ready(notification) = preparation {
                let id = update.bulletin.publication().id.clone();
                self.notifications.push((id, notification));
            }
        }
        Ok(update.bulletin)
    }

    /// Read the normalized bulletin primary key used by inactive cleanup.
    fn bulletin_id(&self, bulletin: &Self::Bulletin) -> String {
        bulletin.publication().id.clone()
    }

    /// Preserve the installed level and recency ordering.
    fn sort_bulletins(&mut self, mut bulletins: Vec<Self::Bulletin>) -> Vec<Self::Bulletin> {
        sort_wsf_bulletins(&mut bulletins);
        bulletins
    }

    /// Resolve current cached cameras in canonical terminal display order.
    fn sorted_cameras(&mut self, terminal_id: &str) -> Result<Vec<Self::Camera>, Self::Error> {
        self.cameras
            .sorted_by_terminal_id(terminal_id, self.catalog)
            .map_err(WsfSeedModelsError::CameraOrder)
    }

    /// Find one retained terminal cache identity.
    fn find_terminal(&mut self, terminal_id: &str) -> Result<Option<Self::Terminal>, Self::Error> {
        Ok(self.terminals.get(terminal_id))
    }

    /// Construct one missing terminal before its initial save.
    fn construct_terminal(
        &mut self,
        data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<Self::Terminal, Self::Error> {
        self.require_owner()?;
        self.terminals
            .construct(data)
            .map_err(WsfSeedModelsError::Terminal)
    }

    /// Replace base terminal data while retaining the existing identity and links.
    fn update_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        data: TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<(), Self::Error> {
        self.require_owner()?;
        self.terminals
            .update::<Infallible>(terminal, data)
            .map_err(WsfSeedModelsError::Terminal)
    }

    /// Apply canonical static terminal overrides on every publication.
    fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error> {
        self.require_owner()?;
        self.terminals
            .save(terminal, &mut WsfTerminalStaticAuthority)
            .map_err(WsfSeedModelsError::Terminal)
    }

    /// Borrow the stable public terminal ID.
    fn terminal_id<'a>(&self, terminal: &'a Self::Terminal) -> &'a str {
        terminal.id()
    }

    /// Resolve cycle-free mate payloads through current route relationships.
    fn route_mates(&mut self, terminal_id: &str) -> Result<Self::Mates, Self::Error> {
        let mut authority = SeedMateAuthority {
            catalog: self.catalog,
            terminals: self.terminals,
            comparison_error: None,
        };
        let mates = self.routes.route_mates(terminal_id, &mut authority);
        if let Some(error) = authority.comparison_error {
            return Err(WsfSeedModelsError::TerminalOrder(error));
        }
        Ok(mates
            .into_iter()
            .map(|terminal| terminal.payload_handle())
            .collect())
    }

    /// Resolve retained route identities in source cache order.
    fn routes(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error> {
        Ok(self.routes.routes_by_terminal(terminal_id))
    }

    /// Publish terminal links only after every first-pass terminal exists.
    fn link_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        mates: Self::Mates,
        routes: Self::Routes,
    ) -> Result<(), Self::Error> {
        self.require_owner()?;
        self.terminals.link(terminal, mates, routes);
        Ok(())
    }

    /// Return the authoritative terminal cache count after linking.
    fn cached_terminal_count(&mut self) -> usize {
        self.terminals.len()
    }
}

struct SeedMateAuthority<'a> {
    catalog: &'a mut SeedCatalog,
    terminals: &'a WsfSeedTerminalCache,
    comparison_error: Option<SeedCatalogError>,
}

impl WsfRouteMateAuthority for SeedMateAuthority<'_> {
    type Terminal = WsfSeedTerminalHandle;

    /// Resolve only current retained terminal identities.
    fn terminal_by_id(&mut self, terminal_id: &str) -> Option<Self::Terminal> {
        self.terminals.get(terminal_id)
    }

    /// Preserve the first catalog failure while satisfying the infallible cache sort callback.
    fn compare_terminal_names(
        &mut self,
        left: &Self::Terminal,
        right: &Self::Terminal,
    ) -> Ordering {
        let left = &left.publication().record.name;
        let right = &right.publication().record.name;
        // later comparisons remain stable after the first exact-rank rejection
        if self.comparison_error.is_some() {
            return Ordering::Equal;
        }
        // retain exact generated rank ordering or capture the first unavailable rank
        match self.catalog.compare_terminal_names(left, right) {
            Ok(ordering) => ordering,
            Err(error) => {
                self.comparison_error = Some(error);
                Ordering::Equal
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferry_application::jobs::{
        wsf_camera_refresh::CameraPatchField,
        wsf_seed::{WsfSeedHydration, WsfSeedInitialization, WsfSeedState, initialize_wsf_seed},
    };

    /// Hydrate the actual bundled graph and prove guarded cache, override, and link publication.
    #[test]
    fn bundled_seed_hydrates_actual_model_caches_before_readiness() {
        let input = WsfSeedInput::bundled().expect("typed bundled seed");
        let catalog = SeedCatalog::bundled().expect("generated seed catalog");
        let mut models = WsfSeedModels::new(input, catalog);
        assert!(!models.core_ready());
        assert!(models.ready_models().is_none());
        WsfSeedEffects::publish_core_ready(&mut models);
        assert!(!models.core_ready());

        let mut state = WsfSeedState::new();
        assert_eq!(
            initialize_wsf_seed(&mut state, &mut models).expect("hydrate bundled models"),
            WsfSeedInitialization {
                core_ready_published: true,
                hydration: WsfSeedHydration::Hydrated {
                    cameras: 61,
                    linked_terminals: 19,
                    routes: 10,
                    terminals: 19,
                },
            }
        );
        assert!(models.core_ready());
        assert_eq!(models.hydrated_terminal_count(), Some(19));
        assert_eq!(models.cameras.len(), 61);
        assert_eq!(models.routes.len(), 10);
        assert!(!models.bulletins.ordered_handles().is_empty());

        let camera = models.cameras.get("1233").expect("seed camera");
        assert!(matches!(
            camera.publication().order_from_terminal,
            CameraPatchField::Value(_)
        ));

        let ready = models.ready_models().expect("ready seed models");
        assert_eq!(ready.terminals.len(), 19);

        let terminal = ready.terminals.get("1").expect("seed terminal");
        let publication = terminal.publication();
        assert!(publication.static_data.is_some());
        assert!(!publication.record.cameras.is_empty());
        let links = publication.links.as_ref().expect("seed terminal links");
        assert!(!links.routes.is_empty());
        assert!(!links.mates.is_empty());
        let bulletin = publication.record.bulletins.first().expect("seed bulletin");
        assert!(
            !bulletin
                .serialize(ready.bulletin_authority)
                .body_text
                .is_empty()
        );
    }

    /// Publish a live bulletin without preparing notifications on a muted actor.
    #[test]
    fn muted_bulletin_refresh_accepts_new_provider_bulletins() {
        let input = WsfSeedInput::bundled().expect("typed bundled seed");
        let catalog = SeedCatalog::bundled().expect("generated seed catalog");
        let mut models = WsfSeedModels::new(input, catalog);
        models.catalog.enable_live_provider();
        let mut notifications = Vec::new();
        let mut cache = LiveTerminalCacheEffects {
            base_url: "https://ferry.fyi",
            bulletins: &mut models.bulletins,
            cameras: &models.cameras,
            catalog: &mut models.catalog,
            fence: &AtomicBool::new(true),
            notifications: &mut notifications,
            routes: &mut models.routes,
            startup_time_seconds: None,
            terminals: &mut models.terminals,
        };
        let bulletin = cache
            .get_or_update_bulletin(&TerminalBulletinRecord {
                body_html: "<p>Check the current schedule.</p>".to_owned(),
                date: 1_796_064_601.0,
                terminal_id: "1".to_owned(),
                title: "Service alert".to_owned(),
                url: "/terminals/ana".to_owned(),
            })
            .expect("muted live bulletin");
        assert_eq!(bulletin.publication().terminal_id, "1");
        assert!(notifications.is_empty());
        assert_eq!(models.bulletins.ordered_handles().len(), 1);
    }

    /// Reject decoded route metadata drift before constructing any cache publication.
    #[test]
    fn decoded_route_metadata_must_match_generated_authority() {
        let input = WsfSeedInput::bundled().expect("typed bundled seed");
        let mut routes = input.route_records();
        let mut route = routes.remove(0).data;
        route.projection.static_data.date = "drift".to_owned();
        assert!(matches!(
            WsfSeedModels::route_projection(&route),
            Err(WsfSeedModelsError::RouteStaticMismatch {
                route_id,
                field: "date",
            }) if route_id == "1"
        ));
    }
}
