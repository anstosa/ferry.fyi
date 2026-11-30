//! WSF vessel metadata mapping, cache-flush gating, and model mutation ordering.

// keep the held TypeScript-derived static catalog at its actual mapping owner
#[path = "wsf_vessel_static_authority.rs"]
mod static_authority;
// expose the exact generated catalog provenance beside its actual owner
pub use static_authority::{
    WSF_VESSEL_STATIC_JSON_SHA256, WSF_VESSEL_STATIC_UPDATE_SHA256, WsfVesselStaticAuthority,
};

const VESSEL_WATCH_BASE: &str = "https://www.wsdot.com/ferries/vesselwatch/default.aspx?view=";

/// Keep only the WSF status values read by the current metadata mapper.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselStatus {
    InService,
    InMaintenance,
    OutOfService,
}

/// Preserve whether one verbose-vessel number was absent, explicit null, or finite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WsfVesselMetadataNumber {
    Absent,
    Null,
    Value(f64),
}

impl WsfVesselMetadataNumber {
    /// Borrow one finite value while collapsing nullish states only at a consumer boundary.
    pub const fn as_option(&self) -> Option<&f64> {
        match self {
            Self::Value(value) => Some(value),
            Self::Absent | Self::Null => None,
        }
    }

    /// Apply JavaScript nullish-coalescing semantics for the capacity-only sum.
    const fn nullish_or_zero(self) -> f64 {
        match self {
            Self::Value(value) => value,
            Self::Absent | Self::Null => 0.0,
        }
    }
}

/// Adapt only fields read from the canonical WSF verbose-vessel response.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfVerboseVessel {
    pub abbreviation: String,
    pub ada_accessible: bool,
    pub ada_info: Option<String>,
    pub beam: String,
    pub car_deck_restroom: bool,
    pub class_id: i64,
    pub elevator: bool,
    pub horsepower: WsfVesselMetadataNumber,
    pub length: String,
    pub main_cabin_galley: bool,
    pub main_cabin_restroom: bool,
    pub max_passenger_count: WsfVesselMetadataNumber,
    pub public_wifi: bool,
    pub regular_deck_space: WsfVesselMetadataNumber,
    pub speed_in_knots: WsfVesselMetadataNumber,
    pub status: WsfVesselStatus,
    pub tall_deck_clearance: WsfVesselMetadataNumber,
    pub tall_deck_space: WsfVesselMetadataNumber,
    pub tonnage: WsfVesselMetadataNumber,
    pub vessel_id: i64,
    pub vessel_name: String,
    pub year_built: WsfVesselMetadataNumber,
    pub year_rebuilt: WsfVesselMetadataNumber,
}

/// Preserve the exact model data projection written by `updateVessels`.
#[derive(Clone, Debug, PartialEq)]
pub struct VesselMetadataRecord {
    pub abbreviation: String,
    pub beam: String,
    pub class_id: String,
    pub has_car_deck_restroom: bool,
    pub has_elevator: bool,
    pub has_galley: bool,
    pub has_restroom: bool,
    pub has_wifi: bool,
    pub horsepower: WsfVesselMetadataNumber,
    pub id: String,
    pub in_maintenance: bool,
    pub in_service: bool,
    pub info_ada: Option<String>,
    pub is_ada_accessible: bool,
    pub length: String,
    pub max_clearance: WsfVesselMetadataNumber,
    pub name: String,
    pub passenger_capacity: WsfVesselMetadataNumber,
    pub speed: WsfVesselMetadataNumber,
    pub tall_vehicle_capacity: WsfVesselMetadataNumber,
    pub vessel_watch_url: String,
    pub vehicle_capacity: f64,
    pub weight: WsfVesselMetadataNumber,
    pub year_built: WsfVesselMetadataNumber,
    pub year_rebuilt: WsfVesselMetadataNumber,
}

/// Project one verbose response and apply the reviewed canonical local override.
pub fn map_vessel_metadata(input: WsfVerboseVessel) -> VesselMetadataRecord {
    let id = input.vessel_id.to_string();
    let mut record = VesselMetadataRecord {
        abbreviation: input.abbreviation,
        beam: input.beam,
        class_id: input.class_id.to_string(),
        has_car_deck_restroom: input.car_deck_restroom,
        has_elevator: input.elevator,
        has_galley: input.main_cabin_galley,
        has_restroom: input.car_deck_restroom || input.main_cabin_restroom,
        has_wifi: input.public_wifi,
        horsepower: input.horsepower,
        id,
        in_maintenance: input.status == WsfVesselStatus::InMaintenance,
        in_service: input.status == WsfVesselStatus::InService,
        info_ada: input.ada_info,
        is_ada_accessible: input.ada_accessible,
        length: input.length,
        max_clearance: input.tall_deck_clearance,
        name: input.vessel_name,
        passenger_capacity: input.max_passenger_count,
        speed: input.speed_in_knots,
        tall_vehicle_capacity: input.tall_deck_space,
        vessel_watch_url: String::new(),
        vehicle_capacity: input.regular_deck_space.nullish_or_zero()
            + input.tall_deck_space.nullish_or_zero(),
        weight: input.tonnage,
        year_built: input.year_built,
        year_rebuilt: input.year_rebuilt,
    };
    record.vessel_watch_url = format!("{VESSEL_WATCH_BASE}{}", record.name);
    // preserve explicit false overrides as well as true; absent fields retain provider data
    if let Some(has_wifi) = WsfVesselStaticAuthority::new().wifi_override(&record.id) {
        record.has_wifi = has_wifi;
    }
    record
}

/// Keep the parsed WSF cache marker distinct from local wall-clock timestamps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VesselCacheFlushTimestamp(f64);

impl VesselCacheFlushTimestamp {
    /// Construct the rounded epoch-seconds value returned by `wsfDateToTimestamp`.
    pub const fn from_epoch_seconds(value: u64) -> Self {
        Self(value as f64)
    }

    /// Retain the source binary64 marker without narrowing it to unsigned integer range.
    pub const fn from_source_seconds(value: f64) -> Self {
        Self(value)
    }

    /// Expose the marker for provider adapters and diagnostics.
    pub const fn epoch_seconds(self) -> f64 {
        self.0
    }
}

/// Retain the last fully completed metadata marker between serialized long cycles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfVesselMetadataState {
    last_flush: Option<VesselCacheFlushTimestamp>,
}

impl WsfVesselMetadataState {
    /// Construct the module-level null cache marker.
    pub const fn new() -> Self {
        Self { last_flush: None }
    }

    /// Expose only the last marker whose full model loop completed.
    pub const fn last_flush(self) -> Option<VesselCacheFlushTimestamp> {
        self.last_flush
    }
}

impl Default for WsfVesselMetadataState {
    /// Preserve the module-level null marker as the default state.
    fn default() -> Self {
        Self::new()
    }
}

/// Keep provider reads and in-memory model effects behind a narrow adapter.
pub trait WsfVesselMetadataEffects {
    type Error;
    type Vessel;

    /// Fetch and parse the WSF cache-flush date before any verbose-vessel read.
    fn fetch_cache_flush(&mut self) -> Result<VesselCacheFlushTimestamp, Self::Error>;

    /// Fetch the verbose response, preserving absent and empty as the same skip policy.
    fn fetch_verbose_vessels(&mut self) -> Result<Option<Vec<WsfVerboseVessel>>, Self::Error>;

    /// Find an existing cached vessel by the exact string form of its public ID.
    fn find_vessel(&mut self, id: &str) -> Result<Option<Self::Vessel>, Self::Error>;

    /// Construct a new model before the initial `getOrCreate` save.
    fn construct_vessel(&mut self, data: VesselMetadataRecord)
    -> Result<Self::Vessel, Self::Error>;

    /// Apply the data projection to an existing model before saving it.
    fn update_vessel(
        &mut self,
        vessel: &mut Self::Vessel,
        data: VesselMetadataRecord,
    ) -> Result<(), Self::Error>;

    /// Execute one synchronous cache-model save.
    fn save_vessel(&mut self, vessel: &mut Self::Vessel) -> Result<(), Self::Error>;

    /// Read the post-refresh cache size used by the completion summary.
    fn cached_vessel_count(&mut self) -> usize;
}

/// Name every provider or model boundary that can reject the refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselMetadataPhase {
    FetchCacheFlush,
    FetchVerboseVessels,
    FindVessel,
    ConstructVessel,
    InitialCreateSave,
    CreatedBranchSave,
    UpdateExisting,
    SaveExisting,
}

/// Preserve the original dependency error and known completed-vessel count.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfVesselMetadataError<E> {
    pub completed_vessels: usize,
    pub phase: WsfVesselMetadataPhase,
    pub source: E,
}

/// Project an error into fixed telemetry without provider or model details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfVesselMetadataFailureTelemetry {
    pub completed_vessels: usize,
    pub phase: WsfVesselMetadataPhase,
}

impl<E> WsfVesselMetadataError<E> {
    /// Remove the private dependency error before returning telemetry.
    pub const fn telemetry(&self) -> WsfVesselMetadataFailureTelemetry {
        WsfVesselMetadataFailureTelemetry {
            completed_vessels: self.completed_vessels,
            phase: self.phase,
        }
    }
}

/// Expose only fixed skip states and aggregate completion counts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselMetadataResult {
    SkippedUnchanged,
    SkippedNoData,
    Refreshed {
        cached_vessels: usize,
        created_vessels: usize,
        received_vessels: usize,
        updated_vessels: usize,
    },
}

/// Run one serialized vessel metadata refresh without provider or database ownership.
pub fn refresh_wsf_vessel_metadata<E: WsfVesselMetadataEffects>(
    state: &mut WsfVesselMetadataState,
    effects: &mut E,
) -> Result<WsfVesselMetadataResult, WsfVesselMetadataError<E::Error>> {
    let cache_flush = effects
        .fetch_cache_flush()
        .map_err(|source| WsfVesselMetadataError {
            completed_vessels: 0,
            phase: WsfVesselMetadataPhase::FetchCacheFlush,
            source,
        })?;
    // unchanged cache skips before the verbose provider request
    if state.last_flush == Some(cache_flush) {
        return Ok(WsfVesselMetadataResult::SkippedUnchanged);
    }
    let vessels = effects
        .fetch_verbose_vessels()
        .map_err(|source| WsfVesselMetadataError {
            completed_vessels: 0,
            phase: WsfVesselMetadataPhase::FetchVerboseVessels,
            source,
        })?;
    // absent and empty responses both leave the successful marker unchanged
    let Some(vessels) = vessels.filter(|vessels| !vessels.is_empty()) else {
        return Ok(WsfVesselMetadataResult::SkippedNoData);
    };

    let received_vessels = vessels.len();
    let mut created_vessels = 0;
    let mut updated_vessels = 0;
    // synchronous model failures stop the forEach-equivalent at the first error
    for (completed_vessels, input) in vessels.into_iter().enumerate() {
        let data = map_vessel_metadata(input);
        let existing = effects
            .find_vessel(&data.id)
            .map_err(|source| WsfVesselMetadataError {
                completed_vessels,
                phase: WsfVesselMetadataPhase::FindVessel,
                source,
            })?;
        // getOrCreate performs one initial save before returning a new model
        match existing {
            Some(mut vessel) => {
                effects.update_vessel(&mut vessel, data).map_err(|source| {
                    WsfVesselMetadataError {
                        completed_vessels,
                        phase: WsfVesselMetadataPhase::UpdateExisting,
                        source,
                    }
                })?;
                effects
                    .save_vessel(&mut vessel)
                    .map_err(|source| WsfVesselMetadataError {
                        completed_vessels,
                        phase: WsfVesselMetadataPhase::SaveExisting,
                        source,
                    })?;
                updated_vessels += 1;
            }
            None => {
                let mut vessel =
                    effects
                        .construct_vessel(data)
                        .map_err(|source| WsfVesselMetadataError {
                            completed_vessels,
                            phase: WsfVesselMetadataPhase::ConstructVessel,
                            source,
                        })?;
                effects
                    .save_vessel(&mut vessel)
                    .map_err(|source| WsfVesselMetadataError {
                        completed_vessels,
                        phase: WsfVesselMetadataPhase::InitialCreateSave,
                        source,
                    })?;
                // the created branch calls save again after getOrCreate already saved
                effects
                    .save_vessel(&mut vessel)
                    .map_err(|source| WsfVesselMetadataError {
                        completed_vessels,
                        phase: WsfVesselMetadataPhase::CreatedBranchSave,
                        source,
                    })?;
                created_vessels += 1;
            }
        }
    }
    let cached_vessels = effects.cached_vessel_count();
    // only the fully completed loop advances the cache-flush marker
    state.last_flush = Some(cache_flush);
    Ok(WsfVesselMetadataResult::Refreshed {
        cached_vessels,
        created_vessels,
        received_vessels,
        updated_vessels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const CACHEABLE_MODEL_SOURCE: &str = include_str!("../../../server/models/CacheableModel.ts");
    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateVessels.ts");
    const OVERRIDES_SOURCE: &str = include_str!("../../../shared/data/vessels.json");
    const TYPES_SOURCE: &str = include_str!("../../../server/typings/wsf.ts");

    // prove field mapping, nullish capacity defaults, statuses, URL, and local override
    #[test]
    fn mapping_matches_current_wsf_projection_and_override() {
        let mut input = verbose_vessel(74, "Chimacum");
        input.public_wifi = false;
        input.main_cabin_restroom = true;
        input.regular_deck_space = WsfVesselMetadataNumber::Absent;
        input.tall_deck_space = WsfVesselMetadataNumber::Value(20.0);
        input.status = WsfVesselStatus::InMaintenance;
        let record = map_vessel_metadata(input);
        assert_eq!(
            record,
            VesselMetadataRecord {
                abbreviation: "Chi".to_owned(),
                beam: "64".to_owned(),
                class_id: "7".to_owned(),
                has_car_deck_restroom: true,
                has_elevator: true,
                has_galley: true,
                has_restroom: true,
                has_wifi: true,
                horsepower: WsfVesselMetadataNumber::Value(6_000.0),
                id: "74".to_owned(),
                in_maintenance: true,
                in_service: false,
                info_ada: Some("accessible".to_owned()),
                is_ada_accessible: true,
                length: "362".to_owned(),
                max_clearance: WsfVesselMetadataNumber::Value(15.0),
                name: "Chimacum".to_owned(),
                passenger_capacity: WsfVesselMetadataNumber::Value(1_500.0),
                speed: WsfVesselMetadataNumber::Value(18.0),
                tall_vehicle_capacity: WsfVesselMetadataNumber::Value(20.0),
                vessel_watch_url:
                    "https://www.wsdot.com/ferries/vesselwatch/default.aspx?view=Chimacum"
                        .to_owned(),
                vehicle_capacity: 20.0,
                weight: WsfVesselMetadataNumber::Value(4_000.0),
                year_built: WsfVesselMetadataNumber::Value(2_017.0),
                year_rebuilt: WsfVesselMetadataNumber::Value(0.0),
            }
        );
        let normalized_override = OVERRIDES_SOURCE.split_whitespace().collect::<String>();
        assert_eq!(normalized_override, r#"{"74":{"hasWiFi":true}}"#);
        assert!(NODE_SOURCE.contains("VesselData.CarDeckRestroom || VesselData.MainCabinRestroom"));
        assert!(NODE_SOURCE.contains("(VesselData.RegDeckSpace ?? 0) +"));
        assert!(TYPES_SOURCE.contains("export interface VesselsVerboseResponse"));
    }

    // prove an unchanged marker returns before the verbose provider boundary
    #[test]
    fn unchanged_flush_marker_skips_verbose_fetch() {
        let mut state = WsfVesselMetadataState::new();
        let mut first = FakeEffects::with_vessels(vec![verbose_vessel(1, "One")]);
        refresh_wsf_vessel_metadata(&mut state, &mut first).unwrap();
        let mut second = FakeEffects::with_vessels(vec![verbose_vessel(2, "Two")]);
        assert_eq!(
            refresh_wsf_vessel_metadata(&mut state, &mut second).unwrap(),
            WsfVesselMetadataResult::SkippedUnchanged
        );
        assert_eq!(second.calls, vec![Call::FetchFlush]);
        assert!(NODE_SOURCE.contains("if (cacheFlushDate === lastFlushDate)"));
    }

    // prove absent and empty provider data never advances the marker
    #[test]
    fn no_data_skips_without_advancing_flush_marker() {
        // cover both optional-response shapes consumed by the same Node guard
        for vessels in [None, Some(Vec::new())] {
            let mut state = WsfVesselMetadataState::new();
            let mut effects = FakeEffects::with_optional_vessels(vessels);
            assert_eq!(
                refresh_wsf_vessel_metadata(&mut state, &mut effects).unwrap(),
                WsfVesselMetadataResult::SkippedNoData
            );
            assert_eq!(state.last_flush(), None);
            assert_eq!(effects.calls, vec![Call::FetchFlush, Call::FetchVerbose]);
        }
        assert!(NODE_SOURCE.contains("if (!vessels?.length)"));
    }

    // prove new models save twice while existing models update then save once
    #[test]
    fn successful_refresh_preserves_new_and_existing_model_order() {
        let mut state = WsfVesselMetadataState::new();
        let mut effects = FakeEffects::with_vessels(vec![
            verbose_vessel(1, "New"),
            verbose_vessel(2, "Existing"),
        ]);
        effects.models.insert(2, "old".to_owned());
        let result = refresh_wsf_vessel_metadata(&mut state, &mut effects).unwrap();
        assert_eq!(
            result,
            WsfVesselMetadataResult::Refreshed {
                cached_vessels: 2,
                created_vessels: 1,
                received_vessels: 2,
                updated_vessels: 1,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::FetchFlush,
                Call::FetchVerbose,
                Call::Find(1),
                Call::Construct(1),
                Call::Save(1),
                Call::Save(1),
                Call::Find(2),
                Call::Update(2),
                Call::Save(2),
                Call::CachedCount,
            ]
        );
        assert_eq!(
            state.last_flush(),
            Some(VesselCacheFlushTimestamp::from_epoch_seconds(1_781_907_800))
        );
        assert!(NODE_SOURCE.contains("const [vessel, wasCreated] = Vessel.getOrCreate("));
        assert!(CACHEABLE_MODEL_SOURCE.contains("instance.save();"));
    }

    // prove a second created-model save failure keeps the initial save but not the marker
    #[test]
    fn created_branch_save_failure_stops_loop_after_initial_model_save() {
        let mut state = WsfVesselMetadataState::new();
        let mut effects = FakeEffects::with_vessels(vec![
            verbose_vessel(1, "First"),
            verbose_vessel(2, "Blocked"),
        ]);
        effects.fail_at = Some((Call::Save(1), 2));
        let error = refresh_wsf_vessel_metadata(&mut state, &mut effects).unwrap_err();
        assert_eq!(error.phase, WsfVesselMetadataPhase::CreatedBranchSave);
        assert_eq!(error.completed_vessels, 0);
        assert_eq!(error.telemetry().completed_vessels, 0);
        assert_eq!(effects.models.get(&1).map(String::as_str), Some("First"));
        assert!(!effects.calls.contains(&Call::Find(2)));
        assert_eq!(state.last_flush(), None);
    }

    // prove getOrCreate does not expose a model when its own initial save throws
    #[test]
    fn initial_create_save_failure_leaves_model_uncached_and_marker_unchanged() {
        let mut state = WsfVesselMetadataState::new();
        let mut effects = FakeEffects::with_vessels(vec![verbose_vessel(1, "First")]);
        effects.fail_at = Some((Call::Save(1), 1));
        let error = refresh_wsf_vessel_metadata(&mut state, &mut effects).unwrap_err();
        assert_eq!(error.phase, WsfVesselMetadataPhase::InitialCreateSave);
        assert!(!effects.models.contains_key(&1));
        assert_eq!(
            effects.calls,
            vec![
                Call::FetchFlush,
                Call::FetchVerbose,
                Call::Find(1),
                Call::Construct(1),
                Call::Save(1),
            ]
        );
        assert_eq!(state.last_flush(), None);
    }

    // prove existing update mutation remains visible if its following save throws
    #[test]
    fn existing_save_failure_preserves_partial_update_and_retry_marker() {
        let mut state = WsfVesselMetadataState::new();
        let mut effects = FakeEffects::with_vessels(vec![verbose_vessel(2, "Updated")]);
        effects.models.insert(2, "Old".to_owned());
        effects.fail_at = Some((Call::Save(2), 1));
        let error = refresh_wsf_vessel_metadata(&mut state, &mut effects).unwrap_err();
        assert_eq!(error.phase, WsfVesselMetadataPhase::SaveExisting);
        assert_eq!(effects.models.get(&2).map(String::as_str), Some("Updated"));
        assert_eq!(state.last_flush(), None);
        assert!(!effects.calls.contains(&Call::CachedCount));
    }

    // prove provider failures are phased and never mutate the marker
    #[test]
    fn provider_failures_are_phased_and_sanitized() {
        // cover both ordered provider boundaries
        for (failure, phase, calls) in [
            (
                Call::FetchFlush,
                WsfVesselMetadataPhase::FetchCacheFlush,
                vec![Call::FetchFlush],
            ),
            (
                Call::FetchVerbose,
                WsfVesselMetadataPhase::FetchVerboseVessels,
                vec![Call::FetchFlush, Call::FetchVerbose],
            ),
        ] {
            let mut state = WsfVesselMetadataState::new();
            let mut effects = FakeEffects::with_vessels(vec![verbose_vessel(1, "One")]);
            effects.fail_at = Some((failure, 1));
            let error = refresh_wsf_vessel_metadata(&mut state, &mut effects).unwrap_err();
            assert_eq!(
                error.telemetry(),
                WsfVesselMetadataFailureTelemetry {
                    completed_vessels: 0,
                    phase,
                }
            );
            assert_eq!(effects.calls, calls);
            assert_eq!(state.last_flush(), None);
        }
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        CachedCount,
        Construct(i64),
        FetchFlush,
        FetchVerbose,
        Find(i64),
        Save(i64),
        Update(i64),
    }

    struct FakeEffects {
        calls: Vec<Call>,
        fail_at: Option<(Call, usize)>,
        flush: VesselCacheFlushTimestamp,
        models: BTreeMap<i64, String>,
        seen_calls: BTreeMap<String, usize>,
        vessels: Option<Vec<WsfVerboseVessel>>,
    }

    struct FakeVessel {
        id: i64,
        name: String,
    }

    impl FakeEffects {
        /// Construct one provider response with the default cache marker.
        fn with_vessels(vessels: Vec<WsfVerboseVessel>) -> Self {
            Self::with_optional_vessels(Some(vessels))
        }

        /// Construct an optional provider response with the default cache marker.
        fn with_optional_vessels(vessels: Option<Vec<WsfVerboseVessel>>) -> Self {
            Self {
                calls: Vec::new(),
                fail_at: None,
                flush: VesselCacheFlushTimestamp::from_epoch_seconds(1_781_907_800),
                models: BTreeMap::new(),
                seen_calls: BTreeMap::new(),
                vessels,
            }
        }

        /// Record a call and fail only its selected occurrence.
        fn record(&mut self, call: Call) -> Result<(), &'static str> {
            self.calls.push(call);
            let key = format!("{call:?}");
            let occurrence = self.seen_calls.entry(key).or_default();
            *occurrence += 1;
            // deterministic failure injection distinguishes the two created saves
            if self.fail_at == Some((call, *occurrence)) {
                return Err("fixture failure");
            }
            Ok(())
        }
    }

    impl WsfVesselMetadataEffects for FakeEffects {
        type Error = &'static str;
        type Vessel = FakeVessel;

        /// Return the scripted cache marker.
        fn fetch_cache_flush(&mut self) -> Result<VesselCacheFlushTimestamp, Self::Error> {
            self.record(Call::FetchFlush)?;
            Ok(self.flush)
        }

        /// Return the scripted optional verbose response once.
        fn fetch_verbose_vessels(&mut self) -> Result<Option<Vec<WsfVerboseVessel>>, Self::Error> {
            self.record(Call::FetchVerbose)?;
            Ok(self.vessels.take())
        }

        /// Find one in-memory fixture model.
        fn find_vessel(&mut self, id: &str) -> Result<Option<Self::Vessel>, Self::Error> {
            let id = id.parse().expect("fixture vessel ID is numeric");
            self.record(Call::Find(id))?;
            Ok(self.models.get(&id).map(|name| FakeVessel {
                id,
                name: name.clone(),
            }))
        }

        /// Construct one fixture model without saving it.
        fn construct_vessel(
            &mut self,
            data: VesselMetadataRecord,
        ) -> Result<Self::Vessel, Self::Error> {
            let id = data.id.parse().expect("fixture vessel ID is numeric");
            self.record(Call::Construct(id))?;
            Ok(FakeVessel {
                id,
                name: data.name,
            })
        }

        /// Apply an existing fixture update immediately.
        fn update_vessel(
            &mut self,
            vessel: &mut Self::Vessel,
            data: VesselMetadataRecord,
        ) -> Result<(), Self::Error> {
            self.record(Call::Update(vessel.id))?;
            self.models.insert(vessel.id, data.name.clone());
            vessel.name = data.name;
            Ok(())
        }

        /// Record one synchronous fixture save.
        fn save_vessel(&mut self, vessel: &mut Self::Vessel) -> Result<(), Self::Error> {
            self.record(Call::Save(vessel.id))?;
            self.models.insert(vessel.id, vessel.name.clone());
            Ok(())
        }

        /// Return the fixture cache size after recording the summary read.
        fn cached_vessel_count(&mut self) -> usize {
            self.calls.push(Call::CachedCount);
            self.models.len()
        }
    }

    /// Construct one complete verbose fixture with every mapped field populated.
    fn verbose_vessel(vessel_id: i64, vessel_name: &str) -> WsfVerboseVessel {
        WsfVerboseVessel {
            abbreviation: vessel_name.chars().take(3).collect(),
            ada_accessible: true,
            ada_info: Some("accessible".to_owned()),
            beam: "64".to_owned(),
            car_deck_restroom: true,
            class_id: 7,
            elevator: true,
            horsepower: WsfVesselMetadataNumber::Value(6_000.0),
            length: "362".to_owned(),
            main_cabin_galley: true,
            main_cabin_restroom: true,
            max_passenger_count: WsfVesselMetadataNumber::Value(1_500.0),
            public_wifi: true,
            regular_deck_space: WsfVesselMetadataNumber::Value(124.0),
            speed_in_knots: WsfVesselMetadataNumber::Value(18.0),
            status: WsfVesselStatus::InService,
            tall_deck_clearance: WsfVesselMetadataNumber::Value(15.0),
            tall_deck_space: WsfVesselMetadataNumber::Value(20.0),
            tonnage: WsfVesselMetadataNumber::Value(4_000.0),
            vessel_id,
            vessel_name: vessel_name.to_owned(),
            year_built: WsfVesselMetadataNumber::Value(2_017.0),
            year_rebuilt: WsfVesselMetadataNumber::Value(0.0),
        }
    }
}
