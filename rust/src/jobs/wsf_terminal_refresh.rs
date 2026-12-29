//! Complete WSF terminal refresh with serial bulletin persistence and two-pass linking.

use std::{cell::Cell, rc::Rc};

use super::wsf_route_refresh::REMOVED_TERMINAL_IDS;

const TERMINAL_DETAIL_BASE: &str =
    "https://wsdot.com/ferries/vesselwatch/terminaldetail.aspx?terminalid=";

/// Preserve whether one verbose-terminal coordinate was absent, explicit null, or finite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WsfTerminalCoordinatePresence {
    Absent,
    Null,
    Value(f64),
}

/// Name the exact property action required by JavaScript object serialization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WsfTerminalCoordinateWireValue {
    Omit,
    Null,
    Value(f64),
}

impl WsfTerminalCoordinatePresence {
    /// Coerce one coordinate exactly as subtraction inside `getDistanceMiles` does.
    pub const fn js_arithmetic_number(self) -> f64 {
        match self {
            Self::Absent => f64::NAN,
            Self::Null => 0.0,
            Self::Value(value) => value,
        }
    }

    /// Project undefined, null, and finite values into their exact JSON property actions.
    pub const fn wire_value(self) -> WsfTerminalCoordinateWireValue {
        match self {
            Self::Absent => WsfTerminalCoordinateWireValue::Omit,
            Self::Null => WsfTerminalCoordinateWireValue::Null,
            Self::Value(value) => WsfTerminalCoordinateWireValue::Value(value),
        }
    }
}

/// Preserve source optional text as omitted, explicit null, or a present string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsfTerminalTextPresence {
    Absent,
    Null,
    Value(String),
}

impl WsfTerminalTextPresence {
    /// Borrow present text without treating an empty string as absent.
    pub fn as_deref(&self) -> Option<&str> {
        match self {
            Self::Value(value) => Some(value),
            Self::Absent | Self::Null => None,
        }
    }

    /// Consume text at the source's nullish-only concatenation boundary.
    pub fn into_nullish_string(self) -> String {
        match self {
            Self::Value(value) => value,
            Self::Absent | Self::Null => String::new(),
        }
    }
}

/// Preserve the location object insertion order used by the provider or static replacement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTerminalLocationOrder {
    Provider,
    Static,
}

/// Keep one WSF bulletin after date parsing at the adapter boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfTerminalBulletin {
    pub body_html: String,
    pub source_updated_at_seconds: f64,
    pub title: String,
}

/// Keep one WSF wait-time row after date parsing at the adapter boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfTerminalWaitTime {
    pub description: String,
    pub source_updated_at_seconds: f64,
    pub title: WsfTerminalTextPresence,
}

/// Adapt only fields read by the current verbose-terminal projection.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfVerboseTerminal {
    pub abbreviation: String,
    pub ada_info: WsfTerminalTextPresence,
    pub address_city: WsfTerminalTextPresence,
    pub address_line_one: WsfTerminalTextPresence,
    pub address_line_two: WsfTerminalTextPresence,
    pub address_state: WsfTerminalTextPresence,
    pub address_zip: WsfTerminalTextPresence,
    pub airport_info: WsfTerminalTextPresence,
    pub airport_shuttle_info: WsfTerminalTextPresence,
    pub bicycle_info: WsfTerminalTextPresence,
    pub bulletins: Vec<WsfTerminalBulletin>,
    pub construction_info: WsfTerminalTextPresence,
    pub elevator: bool,
    pub food_service: bool,
    pub food_service_info: WsfTerminalTextPresence,
    pub latitude: WsfTerminalCoordinatePresence,
    pub longitude: WsfTerminalCoordinatePresence,
    pub lost_and_found_info: WsfTerminalTextPresence,
    pub map_link: WsfTerminalTextPresence,
    pub motorcycle_info: WsfTerminalTextPresence,
    pub overhead_passenger_loading: bool,
    pub parking_info: WsfTerminalTextPresence,
    pub parking_shuttle_info: WsfTerminalTextPresence,
    pub restroom: bool,
    pub security_info: WsfTerminalTextPresence,
    pub terminal_id: i64,
    pub terminal_name: String,
    pub train_info: WsfTerminalTextPresence,
    pub truck_info: WsfTerminalTextPresence,
    pub wait_times: Vec<WsfTerminalWaitTime>,
    pub waiting_room: bool,
}

/// Preserve the exact bulletin input passed to cache normalization and persistence.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalBulletinRecord {
    pub body_html: String,
    pub date: f64,
    pub terminal_id: String,
    pub title: String,
    pub url: String,
}

/// Preserve the current terminal info projection including nullish-only concatenation.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalInfoRecord {
    pub ada: WsfTerminalTextPresence,
    pub airport: String,
    pub bicycle: WsfTerminalTextPresence,
    pub construction: WsfTerminalTextPresence,
    pub food: WsfTerminalTextPresence,
    pub lost: WsfTerminalTextPresence,
    pub motorcycle: WsfTerminalTextPresence,
    pub parking: String,
    pub security: WsfTerminalTextPresence,
    pub train: WsfTerminalTextPresence,
    pub truck: WsfTerminalTextPresence,
}

/// Preserve one terminal address without inventing required optional fields.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalAddressRecord {
    pub city: WsfTerminalTextPresence,
    pub line_one: WsfTerminalTextPresence,
    pub line_two: WsfTerminalTextPresence,
    pub state: WsfTerminalTextPresence,
    pub zip: WsfTerminalTextPresence,
}

/// Preserve one mapped wait-time record.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalWaitTimeRecord {
    pub description: String,
    pub time: f64,
    pub title: WsfTerminalTextPresence,
}

/// Carry first-pass terminal cache data while links remain unpublished.
#[derive(Clone, Debug)]
pub struct TerminalCacheRecord<B, C> {
    pub abbreviation: String,
    pub bulletins: Vec<B>,
    pub cameras: Vec<C>,
    pub has_elevator: bool,
    pub has_food: bool,
    pub has_overhead_loading: bool,
    pub has_restroom: bool,
    pub has_waiting_room: bool,
    pub id: String,
    pub info: TerminalInfoRecord,
    pub latitude: WsfTerminalCoordinatePresence,
    pub location_address: TerminalAddressRecord,
    pub location_link: WsfTerminalTextPresence,
    pub location_order: WsfTerminalLocationOrder,
    pub longitude: WsfTerminalCoordinatePresence,
    pub name: String,
    pub terminal_url: String,
    pub wait_times: Vec<TerminalWaitTimeRecord>,
}

/// Keep provider, bulletin, cache, camera, and route effects independently injectable.
pub trait WsfTerminalRefreshEffects {
    type Bulletin;
    type Camera;
    type Error;
    type Mates;
    type Routes;
    type Terminal;

    /// Fetch and parse the terminal cache-flush marker.
    fn fetch_cache_flush(&mut self) -> Result<f64, Self::Error>;

    /// Fetch verbose terminals, preserving absent versus present-empty responses.
    fn fetch_verbose_terminals(&mut self) -> Result<Option<Vec<WsfVerboseTerminal>>, Self::Error>;

    /// Purge removed terminal and route cache entries before the seen-at clock.
    fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error>;

    /// Read the server clock in milliseconds at the source's two distinct points.
    fn now_ms(&mut self) -> i64;

    /// Resolve the canonical public slug or return no static match.
    fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String>;

    /// Return the configured base URL exactly as interpolated by the source.
    fn base_url(&self) -> &str;

    /// Get or update one cached bulletin before serial persistence.
    fn get_or_update_bulletin(
        &mut self,
        data: &TerminalBulletinRecord,
    ) -> Result<Self::Bulletin, Self::Error>;

    /// Persist one active bulletin before the next bulletin starts.
    fn persist_active_bulletin(
        &mut self,
        bulletin: &mut Self::Bulletin,
        seen_at_seconds: i64,
    ) -> Result<(), Self::Error>;

    /// Read the normalized bulletin ID used by terminal inactivation.
    fn bulletin_id(&self, bulletin: &Self::Bulletin) -> String;

    /// Mark all missing bulletin IDs inactive after active persistence completes.
    fn mark_inactive_bulletins(
        &mut self,
        terminal_id: &str,
        active_ids: &[String],
        seen_at_seconds: i64,
    ) -> Result<(), Self::Error>;

    /// Sort active bulletins with the current model ordering.
    fn sort_bulletins(&mut self, bulletins: Vec<Self::Bulletin>) -> Vec<Self::Bulletin>;

    /// Load and sort already-cached cameras for one terminal.
    fn sorted_cameras(&mut self, terminal_id: &str) -> Vec<Self::Camera>;

    /// Find one existing terminal by public ID.
    fn find_terminal(&mut self, terminal_id: &str) -> Result<Option<Self::Terminal>, Self::Error>;

    /// Construct a new terminal before getOrCreate's initial save.
    fn construct_terminal(
        &mut self,
        data: &TerminalCacheRecord<Self::Bulletin, Self::Camera>,
    ) -> Result<Self::Terminal, Self::Error>;

    /// Update an existing terminal during the first pass.
    fn update_terminal(
        &mut self,
        terminal: &mut Self::Terminal,
        data: &TerminalCacheRecord<Self::Bulletin, Self::Camera>,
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

/// Retain only markers published after the full two-pass refresh.
#[derive(Debug, PartialEq)]
pub struct WsfTerminalRefreshState {
    last_bulletin_source_updated_at: Rc<Cell<Option<f64>>>,
    last_flush_date: Option<f64>,
}

/// Share only the actor-local bulletin publication marker with API readers.
#[derive(Clone, Debug)]
pub struct WsfTerminalFreshnessView {
    last_bulletin_source_updated_at: Rc<Cell<Option<f64>>>,
}

impl WsfTerminalRefreshState {
    /// Construct the module-level null-marker state.
    pub fn new() -> Self {
        Self {
            last_bulletin_source_updated_at: Rc::new(Cell::new(None)),
            last_flush_date: None,
        }
    }

    /// Expose bulletin freshness only after complete publication.
    pub fn bulletin_source_updated_at(&self) -> Option<f64> {
        self.last_bulletin_source_updated_at.get()
    }

    /// Clone a lookup-only actor-local view without aliasing mutable refresh state.
    pub fn freshness_view(&self) -> WsfTerminalFreshnessView {
        WsfTerminalFreshnessView {
            last_bulletin_source_updated_at: Rc::clone(&self.last_bulletin_source_updated_at),
        }
    }

    /// Expose the last fully published cache-flush marker.
    pub const fn last_flush_date(&self) -> Option<f64> {
        self.last_flush_date
    }
}

impl WsfTerminalFreshnessView {
    /// Read the last fully published bulletin source marker.
    pub fn bulletin_source_updated_at(&self) -> Option<f64> {
        self.last_bulletin_source_updated_at.get()
    }
}

impl Default for WsfTerminalRefreshState {
    /// Preserve the two null module markers as default state.
    fn default() -> Self {
        Self::new()
    }
}

/// Name every rejecting boundary in source order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTerminalRefreshPhase {
    FetchCacheFlush,
    FetchVerboseTerminals,
    PurgeRemovedData,
    GetOrUpdateBulletin,
    PersistActiveBulletin,
    MarkInactiveBulletins,
    SortCameras,
    FindTerminal,
    ConstructTerminal,
    InitialCreateSave,
    UpdateExisting,
    FirstPassSave,
    RouteMates,
    Routes,
    LinkTerminal,
    SecondPassSave,
}

/// Preserve dependency failure without publishing partially refreshed markers.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfTerminalRefreshError<E> {
    pub phase: WsfTerminalRefreshPhase,
    pub refreshed_terminals: usize,
    pub source: E,
}

/// Expose fixed skip states and aggregate successful publication counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTerminalRefreshResult {
    SkippedUnchanged,
    SkippedNoTerminals,
    Refreshed {
        cached_terminals: usize,
        refreshed_terminals: usize,
    },
}

/// Run the complete terminal refresh with serial bulletins and two cache passes.
pub fn refresh_wsf_terminals<E: WsfTerminalRefreshEffects>(
    state: &mut WsfTerminalRefreshState,
    force_bulletins: bool,
    effects: &mut E,
) -> Result<WsfTerminalRefreshResult, WsfTerminalRefreshError<E::Error>> {
    let cache_flush_date = effects
        .fetch_cache_flush()
        .map_err(|source| terminal_error(WsfTerminalRefreshPhase::FetchCacheFlush, 0, source))?;
    // Rust f64 equality preserves JavaScript NaN inequality and signed-zero equality
    if state.last_flush_date == Some(cache_flush_date) && !force_bulletins {
        return Ok(WsfTerminalRefreshResult::SkippedUnchanged);
    }
    // an absent response is the source's only falsey terminal collection
    let Some(terminals) = effects.fetch_verbose_terminals().map_err(|source| {
        terminal_error(WsfTerminalRefreshPhase::FetchVerboseTerminals, 0, source)
    })?
    else {
        return Ok(WsfTerminalRefreshResult::SkippedNoTerminals);
    };
    effects
        .purge_removed_terminal_data()
        .map_err(|source| terminal_error(WsfTerminalRefreshPhase::PurgeRemovedData, 0, source))?;
    let seen_at_seconds = effects.now_ms().div_euclid(1_000);
    let mut refreshed_terminals = Vec::new();
    // serial terminal and bulletin loops preserve persistence ordering
    for mut terminal_data in terminals {
        let terminal_id = terminal_data.terminal_id.to_string();
        // removed terminals are purged globally but never republished
        if REMOVED_TERMINAL_IDS.contains(&terminal_id.as_str()) {
            continue;
        }
        let terminal_slug = effects
            .public_terminal_slug(&terminal_id)
            .unwrap_or_else(|| terminal_id.clone());
        let mut bulletins = Vec::new();
        let source_bulletins = std::mem::take(&mut terminal_data.bulletins);
        // each bulletin persist settles before the next bulletin is created
        for bulletin_data in source_bulletins {
            let record = TerminalBulletinRecord {
                body_html: bulletin_data.body_html,
                date: bulletin_data.source_updated_at_seconds,
                terminal_id: terminal_id.clone(),
                title: bulletin_data.title,
                url: format!("{}/{terminal_slug}/alerts", effects.base_url()),
            };
            let mut bulletin = effects.get_or_update_bulletin(&record).map_err(|source| {
                terminal_error(
                    WsfTerminalRefreshPhase::GetOrUpdateBulletin,
                    refreshed_terminals.len(),
                    source,
                )
            })?;
            effects
                .persist_active_bulletin(&mut bulletin, seen_at_seconds)
                .map_err(|source| {
                    terminal_error(
                        WsfTerminalRefreshPhase::PersistActiveBulletin,
                        refreshed_terminals.len(),
                        source,
                    )
                })?;
            bulletins.push(bulletin);
        }
        let active_ids = bulletins
            .iter()
            .map(|bulletin| effects.bulletin_id(bulletin))
            .collect::<Vec<_>>();
        effects
            .mark_inactive_bulletins(&terminal_id, &active_ids, seen_at_seconds)
            .map_err(|source| {
                terminal_error(
                    WsfTerminalRefreshPhase::MarkInactiveBulletins,
                    refreshed_terminals.len(),
                    source,
                )
            })?;
        let bulletins = effects.sort_bulletins(bulletins);
        let cameras = effects.sorted_cameras(&terminal_id);
        let record = map_terminal_record(terminal_data, terminal_id.clone(), bulletins, cameras);
        let terminal = effects.find_terminal(&terminal_id).map_err(|source| {
            terminal_error(
                WsfTerminalRefreshPhase::FindTerminal,
                refreshed_terminals.len(),
                source,
            )
        })?;
        // getOrCreate performs an initial save only for a new terminal
        let mut terminal = match terminal {
            Some(mut terminal) => {
                effects
                    .update_terminal(&mut terminal, &record)
                    .map_err(|source| {
                        terminal_error(
                            WsfTerminalRefreshPhase::UpdateExisting,
                            refreshed_terminals.len(),
                            source,
                        )
                    })?;
                terminal
            }
            None => {
                let mut terminal = effects.construct_terminal(&record).map_err(|source| {
                    terminal_error(
                        WsfTerminalRefreshPhase::ConstructTerminal,
                        refreshed_terminals.len(),
                        source,
                    )
                })?;
                effects.save_terminal(&mut terminal).map_err(|source| {
                    terminal_error(
                        WsfTerminalRefreshPhase::InitialCreateSave,
                        refreshed_terminals.len(),
                        source,
                    )
                })?;
                terminal
            }
        };
        effects.save_terminal(&mut terminal).map_err(|source| {
            terminal_error(
                WsfTerminalRefreshPhase::FirstPassSave,
                refreshed_terminals.len(),
                source,
            )
        })?;
        refreshed_terminals.push(terminal);
    }
    let refreshed_terminal_count = refreshed_terminals.len();
    // all first-pass cache entries exist before any mates or routes are resolved
    for terminal in &mut refreshed_terminals {
        let terminal_id = effects.terminal_id(terminal).to_owned();
        let mates = effects.route_mates(&terminal_id).map_err(|source| {
            terminal_error(
                WsfTerminalRefreshPhase::RouteMates,
                refreshed_terminal_count,
                source,
            )
        })?;
        let routes = effects.routes(&terminal_id).map_err(|source| {
            terminal_error(
                WsfTerminalRefreshPhase::Routes,
                refreshed_terminal_count,
                source,
            )
        })?;
        effects
            .link_terminal(terminal, mates, routes)
            .map_err(|source| {
                terminal_error(
                    WsfTerminalRefreshPhase::LinkTerminal,
                    refreshed_terminal_count,
                    source,
                )
            })?;
        effects.save_terminal(terminal).map_err(|source| {
            terminal_error(
                WsfTerminalRefreshPhase::SecondPassSave,
                refreshed_terminal_count,
                source,
            )
        })?;
    }
    // publish both markers only after bulletin persistence and terminal linking
    state.last_flush_date = Some(cache_flush_date);
    state
        .last_bulletin_source_updated_at
        .set(Some(effects.now_ms() as f64 / 1_000.0));
    Ok(WsfTerminalRefreshResult::Refreshed {
        cached_terminals: effects.cached_terminal_count(),
        refreshed_terminals: refreshed_terminal_count,
    })
}

/// Build the source's terminal projection after bulletin and camera resolution.
fn map_terminal_record<B, C>(
    terminal: WsfVerboseTerminal,
    terminal_id: String,
    bulletins: Vec<B>,
    cameras: Vec<C>,
) -> TerminalCacheRecord<B, C> {
    TerminalCacheRecord {
        abbreviation: terminal.abbreviation,
        bulletins,
        cameras,
        has_elevator: terminal.elevator,
        has_food: terminal.food_service,
        has_overhead_loading: terminal.overhead_passenger_loading,
        has_restroom: terminal.restroom,
        has_waiting_room: terminal.waiting_room,
        id: terminal_id.clone(),
        info: TerminalInfoRecord {
            ada: terminal.ada_info,
            airport: terminal.airport_info.into_nullish_string()
                + &terminal.airport_shuttle_info.into_nullish_string(),
            bicycle: terminal.bicycle_info,
            construction: terminal.construction_info,
            food: terminal.food_service_info,
            lost: terminal.lost_and_found_info,
            motorcycle: terminal.motorcycle_info,
            parking: terminal.parking_info.into_nullish_string()
                + &terminal.parking_shuttle_info.into_nullish_string(),
            security: terminal.security_info,
            train: terminal.train_info,
            truck: terminal.truck_info,
        },
        latitude: terminal.latitude,
        location_address: TerminalAddressRecord {
            city: terminal.address_city,
            line_one: terminal.address_line_one,
            line_two: terminal.address_line_two,
            state: terminal.address_state,
            zip: terminal.address_zip,
        },
        location_link: terminal.map_link,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: terminal.longitude,
        name: terminal.terminal_name,
        terminal_url: format!("{TERMINAL_DETAIL_BASE}{terminal_id}"),
        wait_times: terminal
            .wait_times
            .into_iter()
            .map(|wait| TerminalWaitTimeRecord {
                description: wait.description,
                time: wait.source_updated_at_seconds,
                title: wait.title,
            })
            .collect(),
    }
}

/// Build one phase-tagged error without provider or entity details.
fn terminal_error<E>(
    phase: WsfTerminalRefreshPhase,
    refreshed_terminals: usize,
    source: E,
) -> WsfTerminalRefreshError<E> {
    WsfTerminalRefreshError {
        phase,
        refreshed_terminals,
        source,
    }
}

#[path = "wsf_terminal_refresh_async.rs"]
mod async_refresh;

pub use async_refresh::{
    WsfTerminalRefreshAsyncEffects, WsfTerminalRefreshAsyncError, WsfTerminalRefreshAsyncSource,
    WsfTerminalRefreshCacheEffects, WsfTerminalRefreshCommit, refresh_wsf_terminals_async,
    stage_wsf_terminals_async,
};

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateTerminals.ts");
    const NODE_TEST: &str = include_str!("../../../tests/server/bulletin-persistence.test.ts");

    // prove unchanged, force, NaN, absent, and present-empty response distinctions
    #[test]
    fn guards_preserve_force_nan_and_falsey_behavior() {
        let mut state = WsfTerminalRefreshState {
            last_bulletin_source_updated_at: Rc::new(Cell::new(Some(1.0))),
            last_flush_date: Some(10.0),
        };
        let mut unchanged = Effects::empty(10.0);
        assert_eq!(
            refresh_wsf_terminals(&mut state, false, &mut unchanged).unwrap(),
            WsfTerminalRefreshResult::SkippedUnchanged
        );
        assert_eq!(unchanged.calls, vec![Call::FetchFlush]);

        let mut forced = Effects::empty(10.0);
        assert!(matches!(
            refresh_wsf_terminals(&mut state, true, &mut forced).unwrap(),
            WsfTerminalRefreshResult::Refreshed {
                refreshed_terminals: 0,
                ..
            }
        ));
        assert!(forced.calls.contains(&Call::Purge));

        let mut nan_state = WsfTerminalRefreshState {
            last_bulletin_source_updated_at: Rc::new(Cell::new(None)),
            last_flush_date: Some(f64::NAN),
        };
        let mut nan = Effects::empty(f64::NAN);
        assert!(matches!(
            refresh_wsf_terminals(&mut nan_state, false, &mut nan).unwrap(),
            WsfTerminalRefreshResult::Refreshed { .. }
        ));

        let mut missing_state = WsfTerminalRefreshState::new();
        let mut missing = Effects::missing(0.0);
        assert_eq!(
            refresh_wsf_terminals(&mut missing_state, false, &mut missing).unwrap(),
            WsfTerminalRefreshResult::SkippedNoTerminals
        );
        assert_eq!(missing.calls, vec![Call::FetchFlush, Call::FetchTerminals]);
        assert_eq!(missing_state.last_flush_date(), None);
        assert!(
            NODE_SOURCE.contains("cacheFlushDate === (capture ? admittedNotificationFlush : lastFlushDate)")
        );
        assert!(NODE_SOURCE.contains("!options.forceBulletins"));
        let handoff = NODE_SOURCE.find("capture.markers.push").unwrap();
        assert!(NODE_SOURCE[handoff..].contains("admittedNotificationFlush = cacheFlushDate"));
        assert!(NODE_SOURCE.contains("if (!terminals)"));
    }

    // prove bulletins persist serially before inactivation, cache write, and publication
    #[test]
    fn bulletin_and_two_pass_order_matches_source() {
        let mut state = WsfTerminalRefreshState::new();
        let mut source = terminal(5, vec![bulletin("a"), bulletin("b")]);
        source.latitude = WsfTerminalCoordinatePresence::Null;
        source.longitude = WsfTerminalCoordinatePresence::Absent;
        source.ada_info = WsfTerminalTextPresence::Null;
        source.address_line_two = WsfTerminalTextPresence::Null;
        source.map_link = WsfTerminalTextPresence::Value(String::new());
        let mut effects = Effects::terminals(vec![source]);
        let result = refresh_wsf_terminals(&mut state, false, &mut effects).unwrap();
        assert_eq!(
            result,
            WsfTerminalRefreshResult::Refreshed {
                cached_terminals: 1,
                refreshed_terminals: 1,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::FetchFlush,
                Call::FetchTerminals,
                Call::Purge,
                Call::Clock(1_234_567),
                Call::Slug("5"),
                Call::GetBulletin("a"),
                Call::PersistBulletin("a", 1_234),
                Call::GetBulletin("b"),
                Call::PersistBulletin("b", 1_234),
                Call::MarkInactive("5", vec!["a", "b"], 1_234),
                Call::SortBulletins,
                Call::Cameras("5"),
                Call::FindTerminal("5"),
                Call::ConstructTerminal("5"),
                Call::SaveTerminal("5"),
                Call::SaveTerminal("5"),
                Call::Mates("5"),
                Call::Routes("5"),
                Call::Link("5"),
                Call::SaveTerminal("5"),
                Call::Clock(2_345_678),
                Call::CachedCount,
            ]
        );
        assert_eq!(state.last_flush_date(), Some(100.0));
        assert_eq!(state.bulletin_source_updated_at(), Some(2_345.678));
        assert_eq!(effects.records[0].info.ada, WsfTerminalTextPresence::Null);
        assert_eq!(
            effects.records[0].info.construction,
            WsfTerminalTextPresence::Absent
        );
        assert_eq!(
            effects.records[0].location_address.line_two,
            WsfTerminalTextPresence::Null
        );
        assert_eq!(
            effects.records[0].location_link,
            WsfTerminalTextPresence::Value(String::new())
        );
        assert_eq!(
            effects.records[0].location_order,
            WsfTerminalLocationOrder::Provider
        );
        assert_eq!(effects.records[0].info.airport, "airportshuttle");
        assert_eq!(effects.records[0].info.parking, "parkingshuttle");
        assert_eq!(
            effects.records[0].latitude,
            WsfTerminalCoordinatePresence::Null
        );
        assert_eq!(
            effects.records[0].longitude,
            WsfTerminalCoordinatePresence::Absent
        );
        assert_eq!(
            effects.bulletin_records[0].url,
            "https://ferry.fyi/clinton/alerts"
        );
        assert!(NODE_SOURCE.contains("await bulletin.persistActive(seenAt);"));
        assert!(NODE_TEST.contains("persists active WSF bulletins"));
    }

    // prove every first-pass terminal is saved before any route linking starts
    #[test]
    fn all_first_pass_cache_writes_precede_second_pass_links() {
        let mut state = WsfTerminalRefreshState::new();
        let mut effects =
            Effects::terminals(vec![terminal(5, Vec::new()), terminal(14, Vec::new())]);
        refresh_wsf_terminals(&mut state, false, &mut effects).unwrap();
        let first_link = effects
            .calls
            .iter()
            .position(|call| matches!(call, Call::Mates(_)))
            .unwrap();
        let terminal_14_saves = effects
            .calls
            .iter()
            .enumerate()
            .filter_map(|(index, call)| (*call == Call::SaveTerminal("14")).then_some(index))
            .collect::<Vec<_>>();
        assert_eq!(terminal_14_saves.len(), 3);
        assert!(first_link > terminal_14_saves[1]);
        assert!(first_link < terminal_14_saves[2]);
        assert!(NODE_SOURCE.contains("refreshedTerminals.forEach((terminal) =>"));
    }

    // prove existing terminals update once without the create-only initial save
    #[test]
    fn existing_terminal_updates_then_saves_once_per_pass() {
        let mut state = WsfTerminalRefreshState::new();
        let mut effects = Effects::terminals(vec![terminal(5, Vec::new())]);
        effects.existing_terminal_ids.push("5".to_owned());
        refresh_wsf_terminals(&mut state, false, &mut effects).unwrap();
        assert!(effects.calls.contains(&Call::UpdateTerminal("5")));
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::ConstructTerminal(_)))
        );
        assert_eq!(
            effects
                .calls
                .iter()
                .filter(|call| **call == Call::SaveTerminal("5"))
                .count(),
            2
        );
        assert!(NODE_SOURCE.contains("if (!wasCreated)"));
    }

    // prove persistence failure stops inactivation, terminal cache, links, and markers
    #[test]
    fn bulletin_failure_leaves_publication_markers_unchanged() {
        let mut state = WsfTerminalRefreshState::new();
        let mut effects = Effects::terminals(vec![terminal(5, vec![bulletin("a"), bulletin("b")])]);
        effects.fail = Some(Call::PersistBulletin("a", 1_234));
        let error = refresh_wsf_terminals(&mut state, false, &mut effects).unwrap_err();
        assert_eq!(error.phase, WsfTerminalRefreshPhase::PersistActiveBulletin);
        assert!(!effects.calls.iter().any(|call| matches!(
            call,
            Call::MarkInactive(_, _, _) | Call::FindTerminal(_) | Call::Mates(_)
        )));
        assert_eq!(state, WsfTerminalRefreshState::new());
    }

    // prove a second-pass failure leaves markers stale after earlier cache mutations
    #[test]
    fn link_dependency_failure_stops_publication_after_first_pass() {
        let mut state = WsfTerminalRefreshState::new();
        let mut effects = Effects::terminals(vec![terminal(5, Vec::new())]);
        effects.fail = Some(Call::Routes("5"));
        let error = refresh_wsf_terminals(&mut state, false, &mut effects).unwrap_err();
        assert_eq!(error.phase, WsfTerminalRefreshPhase::Routes);
        assert_eq!(error.refreshed_terminals, 1);
        assert!(effects.calls.contains(&Call::Mates("5")));
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::Link(_) | Call::CachedCount))
        );
        assert_eq!(state, WsfTerminalRefreshState::new());
    }

    // prove removed terminals are filtered after the global purge and before bulletin work
    #[test]
    fn removed_terminal_is_not_refreshed_or_linked() {
        let mut state = WsfTerminalRefreshState::new();
        let mut effects = Effects::terminals(vec![terminal(19, vec![bulletin("retired")])]);
        assert_eq!(
            refresh_wsf_terminals(&mut state, false, &mut effects).unwrap(),
            WsfTerminalRefreshResult::Refreshed {
                cached_terminals: 0,
                refreshed_terminals: 0
            }
        );
        assert!(effects.calls.contains(&Call::Purge));
        assert!(!effects.calls.iter().any(|call| matches!(
            call,
            Call::Slug(_) | Call::GetBulletin(_) | Call::FindTerminal(_)
        )));
    }

    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        CachedCount,
        Cameras(&'static str),
        Clock(i64),
        ConstructTerminal(&'static str),
        FetchFlush,
        FetchTerminals,
        FindTerminal(&'static str),
        GetBulletin(&'static str),
        Link(&'static str),
        MarkInactive(&'static str, Vec<&'static str>, i64),
        Mates(&'static str),
        PersistBulletin(&'static str, i64),
        Purge,
        Routes(&'static str),
        SaveTerminal(&'static str),
        Slug(&'static str),
        SortBulletins,
        UpdateTerminal(&'static str),
    }

    #[derive(Clone, Debug)]
    struct FakeTerminal {
        id: String,
    }

    struct Effects {
        bulletin_records: Vec<TerminalBulletinRecord>,
        calls: Vec<Call>,
        clocks: Vec<i64>,
        existing_terminal_ids: Vec<String>,
        fail: Option<Call>,
        flush: f64,
        records: Vec<TerminalCacheRecord<String, String>>,
        terminals: Option<Vec<WsfVerboseTerminal>>,
    }

    impl Effects {
        /// Construct a present empty terminal response.
        fn empty(flush: f64) -> Self {
            Self::terminals_with_flush(Vec::new(), flush)
        }

        /// Construct an absent terminal response.
        fn missing(flush: f64) -> Self {
            Self {
                bulletin_records: Vec::new(),
                calls: Vec::new(),
                clocks: vec![1_234_567, 2_345_678],
                existing_terminal_ids: Vec::new(),
                fail: None,
                flush,
                records: Vec::new(),
                terminals: None,
            }
        }

        /// Construct a present response with the default flush marker.
        fn terminals(terminals: Vec<WsfVerboseTerminal>) -> Self {
            Self::terminals_with_flush(terminals, 100.0)
        }

        /// Construct a present response with an explicit flush marker.
        fn terminals_with_flush(terminals: Vec<WsfVerboseTerminal>, flush: f64) -> Self {
            Self {
                bulletin_records: Vec::new(),
                calls: Vec::new(),
                clocks: vec![1_234_567, 2_345_678],
                existing_terminal_ids: Vec::new(),
                fail: None,
                flush,
                records: Vec::new(),
                terminals: Some(terminals),
            }
        }

        /// Record and fail only one exact scripted effect.
        fn record(&mut self, call: Call) -> Result<(), &'static str> {
            self.calls.push(call.clone());
            // deterministic failure injection preserves exact downstream closure
            if self.fail.as_ref() == Some(&call) {
                return Err("fixture failure");
            }
            Ok(())
        }
    }

    impl WsfTerminalRefreshEffects for Effects {
        type Bulletin = String;
        type Camera = String;
        type Error = &'static str;
        type Mates = String;
        type Routes = String;
        type Terminal = FakeTerminal;

        /// Return the scripted flush marker.
        fn fetch_cache_flush(&mut self) -> Result<f64, Self::Error> {
            self.record(Call::FetchFlush)?;
            Ok(self.flush)
        }

        /// Return the scripted optional terminals once.
        fn fetch_verbose_terminals(
            &mut self,
        ) -> Result<Option<Vec<WsfVerboseTerminal>>, Self::Error> {
            self.record(Call::FetchTerminals)?;
            Ok(self.terminals.take())
        }

        /// Record global removed-data purge.
        fn purge_removed_terminal_data(&mut self) -> Result<(), Self::Error> {
            self.record(Call::Purge)
        }

        /// Return each scripted clock in source order.
        fn now_ms(&mut self) -> i64 {
            let value = self.clocks.remove(0);
            self.calls.push(Call::Clock(value));
            value
        }

        /// Resolve the Clinton fixture slug and record lookup.
        fn public_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
            self.calls.push(Call::Slug(leak(terminal_id)));
            (terminal_id == "5").then(|| "clinton".to_owned())
        }

        /// Return the canonical fixture origin.
        fn base_url(&self) -> &str {
            "https://ferry.fyi"
        }

        /// Cache one bulletin and retain its exact input.
        fn get_or_update_bulletin(
            &mut self,
            data: &TerminalBulletinRecord,
        ) -> Result<Self::Bulletin, Self::Error> {
            self.record(Call::GetBulletin(leak(&data.title)))?;
            self.bulletin_records.push(data.clone());
            Ok(data.title.clone())
        }

        /// Persist one bulletin serially.
        fn persist_active_bulletin(
            &mut self,
            bulletin: &mut Self::Bulletin,
            seen_at_seconds: i64,
        ) -> Result<(), Self::Error> {
            self.record(Call::PersistBulletin(leak(bulletin), seen_at_seconds))
        }

        /// Return the fake normalized bulletin ID.
        fn bulletin_id(&self, bulletin: &Self::Bulletin) -> String {
            bulletin.clone()
        }

        /// Record terminal bulletin inactivation.
        fn mark_inactive_bulletins(
            &mut self,
            terminal_id: &str,
            active_ids: &[String],
            seen_at_seconds: i64,
        ) -> Result<(), Self::Error> {
            self.record(Call::MarkInactive(
                leak(terminal_id),
                active_ids.iter().map(|id| leak(id)).collect(),
                seen_at_seconds,
            ))
        }

        /// Record stable bulletin sorting.
        fn sort_bulletins(&mut self, bulletins: Vec<Self::Bulletin>) -> Vec<Self::Bulletin> {
            self.calls.push(Call::SortBulletins);
            bulletins
        }

        /// Return an empty sorted camera list.
        fn sorted_cameras(&mut self, terminal_id: &str) -> Vec<Self::Camera> {
            self.calls.push(Call::Cameras(leak(terminal_id)));
            Vec::new()
        }

        /// Return a scripted existing terminal after recording lookup.
        fn find_terminal(
            &mut self,
            terminal_id: &str,
        ) -> Result<Option<Self::Terminal>, Self::Error> {
            self.record(Call::FindTerminal(leak(terminal_id)))?;
            Ok(self
                .existing_terminal_ids
                .iter()
                .any(|existing| existing == terminal_id)
                .then(|| FakeTerminal {
                    id: terminal_id.to_owned(),
                }))
        }

        /// Construct and capture one first-pass terminal.
        fn construct_terminal(
            &mut self,
            data: &TerminalCacheRecord<Self::Bulletin, Self::Camera>,
        ) -> Result<Self::Terminal, Self::Error> {
            self.record(Call::ConstructTerminal(leak(&data.id)))?;
            self.records.push(clone_record(data));
            Ok(FakeTerminal {
                id: data.id.clone(),
            })
        }

        /// Capture and record one existing terminal update.
        fn update_terminal(
            &mut self,
            terminal: &mut Self::Terminal,
            data: &TerminalCacheRecord<Self::Bulletin, Self::Camera>,
        ) -> Result<(), Self::Error> {
            self.records.push(clone_record(data));
            self.record(Call::UpdateTerminal(leak(&terminal.id)))
        }

        /// Record one cache save.
        fn save_terminal(&mut self, terminal: &mut Self::Terminal) -> Result<(), Self::Error> {
            self.record(Call::SaveTerminal(leak(&terminal.id)))
        }

        /// Return the fixture terminal ID.
        fn terminal_id<'a>(&self, terminal: &'a Self::Terminal) -> &'a str {
            &terminal.id
        }

        /// Resolve fixture mates after first-pass completion.
        fn route_mates(&mut self, terminal_id: &str) -> Result<Self::Mates, Self::Error> {
            self.record(Call::Mates(leak(terminal_id)))?;
            Ok("mates".to_owned())
        }

        /// Resolve fixture routes after mates.
        fn routes(&mut self, terminal_id: &str) -> Result<Self::Routes, Self::Error> {
            self.record(Call::Routes(leak(terminal_id)))?;
            Ok("routes".to_owned())
        }

        /// Record second-pass link publication.
        fn link_terminal(
            &mut self,
            terminal: &mut Self::Terminal,
            _mates: Self::Mates,
            _routes: Self::Routes,
        ) -> Result<(), Self::Error> {
            self.record(Call::Link(leak(&terminal.id)))
        }

        /// Return and record the captured first-pass count.
        fn cached_terminal_count(&mut self) -> usize {
            self.calls.push(Call::CachedCount);
            self.records.len()
        }
    }

    /// Construct one verbose terminal fixture.
    fn terminal(terminal_id: i64, bulletins: Vec<WsfTerminalBulletin>) -> WsfVerboseTerminal {
        WsfVerboseTerminal {
            abbreviation: "CLI".to_owned(),
            ada_info: WsfTerminalTextPresence::Value("ada".to_owned()),
            address_city: WsfTerminalTextPresence::Value("Clinton".to_owned()),
            address_line_one: WsfTerminalTextPresence::Value("1 Dock St".to_owned()),
            address_line_two: WsfTerminalTextPresence::Absent,
            address_state: WsfTerminalTextPresence::Value("WA".to_owned()),
            address_zip: WsfTerminalTextPresence::Value("98236".to_owned()),
            airport_info: WsfTerminalTextPresence::Value("airport".to_owned()),
            airport_shuttle_info: WsfTerminalTextPresence::Value("shuttle".to_owned()),
            bicycle_info: WsfTerminalTextPresence::Value("bike".to_owned()),
            bulletins,
            construction_info: WsfTerminalTextPresence::Absent,
            elevator: false,
            food_service: false,
            food_service_info: WsfTerminalTextPresence::Absent,
            latitude: WsfTerminalCoordinatePresence::Value(47.9),
            longitude: WsfTerminalCoordinatePresence::Value(-122.4),
            lost_and_found_info: WsfTerminalTextPresence::Absent,
            map_link: WsfTerminalTextPresence::Value("map".to_owned()),
            motorcycle_info: WsfTerminalTextPresence::Absent,
            overhead_passenger_loading: false,
            parking_info: WsfTerminalTextPresence::Value("parking".to_owned()),
            parking_shuttle_info: WsfTerminalTextPresence::Value("shuttle".to_owned()),
            restroom: true,
            security_info: WsfTerminalTextPresence::Absent,
            terminal_id,
            terminal_name: "Clinton".to_owned(),
            train_info: WsfTerminalTextPresence::Absent,
            truck_info: WsfTerminalTextPresence::Absent,
            wait_times: Vec::new(),
            waiting_room: false,
        }
    }

    /// Construct one bulletin fixture using its title as normalized identity.
    fn bulletin(title: &str) -> WsfTerminalBulletin {
        WsfTerminalBulletin {
            body_html: "body".to_owned(),
            source_updated_at_seconds: 10.0,
            title: title.to_owned(),
        }
    }

    /// Clone a generic fixture record whose fields are all cloneable strings.
    fn clone_record(
        record: &TerminalCacheRecord<String, String>,
    ) -> TerminalCacheRecord<String, String> {
        TerminalCacheRecord {
            abbreviation: record.abbreviation.clone(),
            bulletins: record.bulletins.clone(),
            cameras: record.cameras.clone(),
            has_elevator: record.has_elevator,
            has_food: record.has_food,
            has_overhead_loading: record.has_overhead_loading,
            has_restroom: record.has_restroom,
            has_waiting_room: record.has_waiting_room,
            id: record.id.clone(),
            info: record.info.clone(),
            latitude: record.latitude,
            location_address: record.location_address.clone(),
            location_link: record.location_link.clone(),
            location_order: record.location_order,
            longitude: record.longitude,
            name: record.name.clone(),
            terminal_url: record.terminal_url.clone(),
            wait_times: record.wait_times.clone(),
        }
    }

    /// Leak bounded test-only labels for concise call equality.
    fn leak(value: &str) -> &'static str {
        Box::leak(value.to_owned().into_boxed_str())
    }
}
