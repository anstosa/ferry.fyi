//! WSF directed schedule response reconciliation and cache publication.

use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

/// Preserve the provider loading-rule numeric contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfScheduleLoadingRule {
    Passenger,
    Vehicle,
    Both,
    Unknown(i64),
}

impl WsfScheduleLoadingRule {
    /// Project passenger eligibility from current WSF loading rules.
    pub const fn allows_passengers(self) -> bool {
        matches!(self, Self::Passenger | Self::Both)
    }

    /// Project vehicle eligibility from current WSF loading rules.
    pub const fn allows_vehicles(self) -> bool {
        matches!(self, Self::Vehicle | Self::Both)
    }
}

/// Carry the exact WSF schedule fields consumed by one slot projection.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfScheduleTime {
    pub arriving_time: Option<String>,
    pub departing_time: String,
    pub loading_rule: WsfScheduleLoadingRule,
    pub vessel_id: i64,
    pub vessel_name: Option<String>,
    pub vessel_position: Option<f64>,
}

/// Carry one terminal-combo schedule list in provider order.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfTerminalSchedule {
    pub times: Vec<WsfScheduleTime>,
}

/// Keep the outer response limited to the first terminal combo consumed by Node.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfScheduleResponse {
    pub terminal_combos: Vec<WsfTerminalSchedule>,
}

/// Preserve the nullable valid range supplied by the outer schedule refresh.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfSchedulePairValidRange {
    pub from: f64,
    pub to: f64,
}

/// Represent cached vessel identity or the exact schedule fallback fields.
#[derive(Clone, Debug, PartialEq)]
pub enum WsfScheduleSlotVessel<V> {
    Cached(V),
    Fallback {
        abbreviation: String,
        id: String,
        name: String,
        speed: f64,
        tall_vehicle_capacity: f64,
        vehicle_capacity: f64,
        vessel_watch_url: String,
    },
}

/// Preserve the public cancellation label added by the tidal source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfScheduleCancellationReason {
    Tidal,
}

/// Carry one schedule slot after crossing and vessel reconciliation.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfSchedulePairSlot<C, V> {
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
    pub arrival_time: Option<f64>,
    pub cancellation_reason: Option<WsfScheduleCancellationReason>,
    pub crossing: Option<C>,
    pub has_passed: bool,
    pub mate_id: String,
    pub time: f64,
    pub vessel: WsfScheduleSlotVessel<V>,
    pub vessel_position: Option<f64>,
    pub wuid: String,
}

/// Carry the complete data object passed to `Schedule.getOrCreate` and update.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfSchedulePairData<C, V> {
    pub date: String,
    pub forecast_source_updated_at: Option<f64>,
    pub key: String,
    pub mate_id: String,
    pub slots: Vec<WsfSchedulePairSlot<C, V>>,
    pub source_updated_at: f64,
    pub terminal_id: String,
    pub valid_range: Option<WsfSchedulePairValidRange>,
}

/// Fence one asynchronous crossing callback to its schedule-time index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfScheduleCrossingToken {
    pair_id: u64,
    time_index: usize,
}

static NEXT_WSF_SCHEDULE_PAIR_ID: AtomicU64 = AtomicU64::new(1);

/// Keep provider, cache lookup, timing, tidal merge, and publication effects injectable.
pub trait WsfSchedulePairEffects {
    type Crossing;
    type Error;
    type Schedule;
    type Vessel;

    /// Fetch one directed WSF schedule response.
    fn fetch_schedule(
        &mut self,
        terminal_id: &str,
        mate_id: &str,
        date: &str,
    ) -> Result<Option<WsfScheduleResponse>, Self::Error>;

    /// Initiate one crossing lookup without awaiting its result.
    fn start_crossing_lookup(
        &mut self,
        time_index: usize,
        terminal_id: &str,
        mate_id: &str,
        departure_time: f64,
        token: WsfScheduleCrossingToken,
    );

    /// Read a crossing's nullable reported vessel ID.
    fn crossing_vessel_id<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str>;

    /// Read a crossing's nullable reported vessel name.
    fn crossing_vessel_name<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str>;

    /// Resolve one current cached vessel by its string ID.
    fn cached_vessel(&mut self, vessel_id: &str) -> Option<Self::Vessel>;

    /// Resolve the first matching route's crossing time in minutes.
    fn route_crossing_time_minutes(&mut self, terminal_id: &str, mate_id: &str) -> Option<f64>;

    /// Read local epoch seconds for slot passage or source acquisition timing.
    fn local_now_seconds(&mut self) -> f64;

    /// Format the weekly sailing identifier in the current Pacific time zone.
    fn format_wuid(&mut self, departure_time: f64) -> String;

    /// Apply the source's best-effort tidal lookup and merge after all crossings resolve.
    fn merge_tidal_cancellations(
        &mut self,
        date: &str,
        terminal_id: &str,
        mate_id: &str,
        slots: Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>>,
    ) -> Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>>;

    /// Get or construct the schedule; creation includes CacheableModel's first save.
    fn get_or_create_schedule(
        &mut self,
        key: &str,
        data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(Self::Schedule, bool), Self::Error>;

    /// Mutate an existing cached schedule before the shared final save.
    fn update_existing_schedule(
        &mut self,
        schedule: &mut Self::Schedule,
        data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(), Self::Error>;

    /// Execute the final save shared by created and existing schedules.
    fn save_schedule(&mut self, schedule: &mut Self::Schedule) -> Result<(), Self::Error>;
}

/// Name synchronous start failures before crossing callbacks own progress.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfSchedulePairStartError<E> {
    Fetch(E),
    MissingTerminalCombo,
}

/// Return the source's missing-response no-op or its crossing reconciliation barrier.
pub enum WsfSchedulePairStart<C, V> {
    SkippedNoResponse,
    Ready(ReadyWsfSchedulePair<C, V>),
    Running(RunningWsfSchedulePair<C, V>),
}

/// Name the provider-specific start result without repeating associated effect types.
pub type WsfSchedulePairStartResult<E> = Result<
    WsfSchedulePairStart<
        <E as WsfSchedulePairEffects>::Crossing,
        <E as WsfSchedulePairEffects>::Vessel,
    >,
    WsfSchedulePairStartError<<E as WsfSchedulePairEffects>::Error>,
>;

/// Report callbacks without cancelling lookups that survive a Promise-all rejection.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfScheduleCrossingEvent<E> {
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

/// Hold the ordered slot inputs and every initiated crossing lookup.
pub struct RunningWsfSchedulePair<C, V> {
    active: Vec<bool>,
    barrier_failed: bool,
    date: String,
    known_vessel_names: HashMap<String, String>,
    mate_id: String,
    pair_id: u64,
    remaining: usize,
    slots: Vec<Option<WsfSchedulePairSlot<C, V>>>,
    terminal_id: String,
    times: Vec<WsfScheduleTime>,
    valid_range: Option<WsfSchedulePairValidRange>,
}

impl<C, V> RunningWsfSchedulePair<C, V> {
    /// Report whether every initiated crossing lookup has settled.
    pub fn background_settled(&self) -> bool {
        self.remaining == 0
    }

    /// Accept one exact crossing callback and project its slot after the await boundary.
    pub fn complete_crossing<E>(
        &mut self,
        token: WsfScheduleCrossingToken,
        outcome: Result<Option<C>, E::Error>,
        effects: &mut E,
    ) -> WsfScheduleCrossingEvent<E::Error>
    where
        E: WsfSchedulePairEffects<Crossing = C, Vessel = V>,
    {
        // foreign pair tokens cannot alias the same provider occurrence index
        if token.pair_id != self.pair_id {
            return WsfScheduleCrossingEvent::Ignored;
        }
        // an unknown or replayed occurrence cannot consume another callback
        let Some(active) = self.active.get_mut(token.time_index) else {
            return WsfScheduleCrossingEvent::Ignored;
        };
        // each initiated lookup settles at most once
        if !std::mem::replace(active, false) {
            return WsfScheduleCrossingEvent::Ignored;
        }
        self.remaining = self
            .remaining
            .checked_sub(1)
            .expect("active WSF crossing count remains positive");
        // a rejected lookup rejects the outer barrier while siblings keep running
        let crossing = match outcome {
            Ok(crossing) => crossing,
            Err(source) => {
                let first = !self.barrier_failed;
                self.barrier_failed = true;
                return WsfScheduleCrossingEvent::Failure {
                    background_settled: self.background_settled(),
                    first,
                    source,
                };
            }
        };
        let time = &self.times[token.time_index];
        let departure_time = wsf_date_to_timestamp(&time.departing_time);
        let vessel =
            schedule_slot_vessel(time, crossing.as_ref(), &self.known_vessel_names, effects);
        let arrival_time = schedule_arrival_time(
            time.arriving_time.as_deref(),
            departure_time,
            &self.terminal_id,
            &self.mate_id,
            effects,
        );
        let has_passed = departure_time < effects.local_now_seconds();
        let wuid = effects.format_wuid(departure_time);
        self.slots[token.time_index] = Some(WsfSchedulePairSlot {
            allows_passengers: time.loading_rule.allows_passengers(),
            allows_vehicles: time.loading_rule.allows_vehicles(),
            arrival_time,
            cancellation_reason: None,
            crossing,
            has_passed,
            mate_id: self.mate_id.clone(),
            time: departure_time,
            vessel,
            vessel_position: time.vessel_position,
            wuid,
        });
        // sibling callbacks still project slots after an earlier rejection
        if self.barrier_failed {
            return if self.background_settled() {
                WsfScheduleCrossingEvent::SettledAfterFailure
            } else {
                WsfScheduleCrossingEvent::Running
            };
        }
        // Promise.all resolves only after every lookup fulfills
        if self.background_settled() {
            WsfScheduleCrossingEvent::Succeeded
        } else {
            WsfScheduleCrossingEvent::Running
        }
    }

    /// Consume the successful crossing barrier into the serial publication stage.
    pub fn into_ready(self) -> Option<ReadyWsfSchedulePair<C, V>> {
        // failed, active, or partial barriers cannot reach tidal or cache publication
        if self.barrier_failed || !self.background_settled() {
            return None;
        }
        Some(ReadyWsfSchedulePair {
            date: self.date,
            mate_id: self.mate_id,
            slots: self.slots.into_iter().collect::<Option<Vec<_>>>()?,
            terminal_id: self.terminal_id,
            valid_range: self.valid_range,
        })
    }
}

/// Hold fully reconciled schedule slots before tidal merge and cache publication.
pub struct ReadyWsfSchedulePair<C, V> {
    date: String,
    mate_id: String,
    slots: Vec<WsfSchedulePairSlot<C, V>>,
    terminal_id: String,
    valid_range: Option<WsfSchedulePairValidRange>,
}

impl<C, V> ReadyWsfSchedulePair<C, V> {
    /// Merge tidal slots into the exact data object consumed by cache publication.
    pub fn into_publication<E>(self, effects: &mut E) -> WsfSchedulePairData<C, V>
    where
        E: WsfSchedulePairEffects<Crossing = C, Vessel = V>,
    {
        self.into_publication_with_merge(effects, |slots, date, terminal_id, mate_id, effects| {
            effects.merge_tidal_cancellations(date, terminal_id, mate_id, slots)
        })
    }

    /// Build the legacy publication shape while delegating only the tidal merge input.
    pub(super) fn into_publication_with_merge<E, F>(
        self,
        effects: &mut E,
        merge: F,
    ) -> WsfSchedulePairData<C, V>
    where
        E: WsfSchedulePairEffects<Crossing = C, Vessel = V>,
        F: FnOnce(
            Vec<WsfSchedulePairSlot<C, V>>,
            &str,
            &str,
            &str,
            &mut E,
        ) -> Vec<WsfSchedulePairSlot<C, V>>,
    {
        let Self {
            date,
            mate_id,
            slots,
            terminal_id,
            valid_range,
        } = self;
        let slots = merge(slots, &date, &terminal_id, &mate_id, effects);
        let key = wsf_schedule_key(&terminal_id, &mate_id, &date);
        WsfSchedulePairData {
            date,
            forecast_source_updated_at: None,
            key,
            mate_id,
            slots,
            source_updated_at: effects.local_now_seconds(),
            terminal_id,
            valid_range,
        }
    }

    /// Borrow the exact route and service date required by the tidal source.
    pub(super) fn tidal_scope(&self) -> (&str, &str, &str) {
        (&self.date, &self.terminal_id, &self.mate_id)
    }

    /// Merge tidal slots and publish through get-or-create, optional update, then save.
    pub fn publish<E>(
        self,
        effects: &mut E,
    ) -> Result<WsfSchedulePairResult, WsfSchedulePairPublishError<E::Error>>
    where
        E: WsfSchedulePairEffects<Crossing = C, Vessel = V>,
    {
        let data = self.into_publication(effects);
        let (mut schedule, was_created) = effects
            .get_or_create_schedule(&data.key, &data)
            .map_err(WsfSchedulePairPublishError::GetOrCreate)?;
        // new schedules were already saved inside CacheableModel.getOrCreate
        if !was_created {
            effects
                .update_existing_schedule(&mut schedule, &data)
                .map_err(WsfSchedulePairPublishError::UpdateExisting)?;
        }
        effects
            .save_schedule(&mut schedule)
            .map_err(WsfSchedulePairPublishError::FinalSave)?;
        Ok(WsfSchedulePairResult {
            slot_count: data.slots.len(),
            was_created,
        })
    }
}

/// Preserve cache publication failure phase without retry or rollback claims.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfSchedulePairPublishError<E> {
    GetOrCreate(E),
    UpdateExisting(E),
    FinalSave(E),
}

/// Return the exact merged sailing count logged by the outer worker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfSchedulePairResult {
    pub slot_count: usize,
    pub was_created: bool,
}

/// Fetch one provider response, index names, and initiate every crossing lookup in order.
pub fn start_wsf_schedule_pair<E: WsfSchedulePairEffects>(
    terminal_id: &str,
    mate_id: &str,
    date: &str,
    valid_range: Option<WsfSchedulePairValidRange>,
    effects: &mut E,
) -> WsfSchedulePairStartResult<E> {
    start_wsf_schedule_pair_with_lookup(
        terminal_id,
        mate_id,
        date,
        valid_range,
        effects,
        |effects, time_index, terminal_id, mate_id, departure_time, token| {
            effects.start_crossing_lookup(time_index, terminal_id, mate_id, departure_time, token);
        },
    )
}

/// Fetch one provider response while delegating each ordered lookup launch.
pub(super) fn start_wsf_schedule_pair_with_lookup<E, F>(
    terminal_id: &str,
    mate_id: &str,
    date: &str,
    valid_range: Option<WsfSchedulePairValidRange>,
    effects: &mut E,
    mut start_crossing_lookup: F,
) -> WsfSchedulePairStartResult<E>
where
    E: WsfSchedulePairEffects,
    F: FnMut(&mut E, usize, &str, &str, f64, WsfScheduleCrossingToken),
{
    let Some(response) = effects
        .fetch_schedule(terminal_id, mate_id, date)
        .map_err(WsfSchedulePairStartError::Fetch)?
    else {
        return Ok(WsfSchedulePairStart::SkippedNoResponse);
    };
    let Some(terminal_combo) = response.terminal_combos.into_iter().next() else {
        return Err(WsfSchedulePairStartError::MissingTerminalCombo);
    };
    let known_vessel_names = known_schedule_vessel_names(&terminal_combo.times);
    // an empty Times list resolves its Promise.all without allocating callback identity
    if terminal_combo.times.is_empty() {
        return Ok(WsfSchedulePairStart::Ready(ReadyWsfSchedulePair {
            date: date.to_owned(),
            mate_id: mate_id.to_owned(),
            slots: Vec::new(),
            terminal_id: terminal_id.to_owned(),
            valid_range,
        }));
    }
    let pair_id = NEXT_WSF_SCHEDULE_PAIR_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
            next.checked_add(1)
        })
        .expect("WSF schedule pair identity space exhausted");
    let time_count = terminal_combo.times.len();
    let running = RunningWsfSchedulePair {
        active: vec![true; time_count],
        barrier_failed: false,
        date: date.to_owned(),
        known_vessel_names,
        mate_id: mate_id.to_owned(),
        pair_id,
        remaining: time_count,
        slots: (0..time_count).map(|_| None).collect(),
        terminal_id: terminal_id.to_owned(),
        times: terminal_combo.times,
        valid_range,
    };
    // Promise.all map initiates every crossing lookup before awaiting the barrier
    for time_index in 0..running.times.len() {
        let token = WsfScheduleCrossingToken {
            pair_id,
            time_index,
        };
        let departure_time = wsf_date_to_timestamp(&running.times[time_index].departing_time);
        start_crossing_lookup(
            effects,
            time_index,
            terminal_id,
            mate_id,
            departure_time,
            token,
        );
    }
    Ok(WsfSchedulePairStart::Running(running))
}

/// Parse WSF's positive millisecond wrapper with the current invalid-value zero fallback.
pub fn wsf_date_to_timestamp(value: &str) -> f64 {
    // the unanchored Node regex selects the first complete ASCII wrapper substring
    for (start, _) in value.match_indices("/Date(") {
        let suffix = &value[start + 6..];
        let bytes = suffix.as_bytes();
        let milliseconds_end = bytes
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .unwrap_or(bytes.len());
        // this candidate must contain digits followed by the source's literal dash
        if milliseconds_end == 0 || bytes.get(milliseconds_end) != Some(&b'-') {
            continue;
        }
        let offset_start = milliseconds_end + 1;
        let offset_length = bytes[offset_start..]
            .iter()
            .position(|byte| !byte.is_ascii_digit())
            .unwrap_or(bytes.len() - offset_start);
        // the timezone digit group is nonempty and immediately closes the wrapper
        if offset_length == 0 || !suffix[offset_start + offset_length..].starts_with(")/") {
            continue;
        }
        let milliseconds = suffix[..milliseconds_end]
            .parse::<f64>()
            .expect("validated decimal digits parse as a binary64");
        return (milliseconds / 1_000.0 + f64::EPSILON).round();
    }
    0.0
}

/// Generate the current in-memory schedule cache key.
pub fn wsf_schedule_key(terminal_id: &str, mate_id: &str, date: &str) -> String {
    format!("{terminal_id}-{mate_id}-{date}")
}

/// Index nonempty, non-synthetic provider names by vessel ID with last-write wins.
fn known_schedule_vessel_names(times: &[WsfScheduleTime]) -> HashMap<String, String> {
    let mut names = HashMap::new();
    // the source indexes every scheduled time before crossing reconciliation starts
    for time in times {
        let Some(name) = time.vessel_name.as_deref() else {
            continue;
        };
        let vessel_id = time.vessel_id.to_string();
        // empty and generated names are not trusted as cross-slot metadata
        if name.is_empty() || name == format!("Vessel {vessel_id}") {
            continue;
        }
        names.insert(vessel_id, name.to_owned());
    }
    names
}

/// Resolve a cached vessel or build the source's minimal synthetic fallback.
fn schedule_slot_vessel<E: WsfSchedulePairEffects>(
    time: &WsfScheduleTime,
    crossing: Option<&E::Crossing>,
    known_vessel_names: &HashMap<String, String>,
    effects: &mut E,
) -> WsfScheduleSlotVessel<E::Vessel> {
    let crossing_vessel_id = crossing.and_then(|crossing| effects.crossing_vessel_id(crossing));
    let (vessel_id, vessel_name) = match crossing_vessel_id.filter(|value| !value.is_empty()) {
        Some(vessel_id) => {
            let reported_name =
                crossing.and_then(|crossing| effects.crossing_vessel_name(crossing));
            let vessel_name = reported_name
                .map(str::to_owned)
                .or_else(|| known_vessel_names.get(vessel_id).cloned());
            (vessel_id.to_owned(), vessel_name)
        }
        None => (time.vessel_id.to_string(), time.vessel_name.clone()),
    };
    // cached metadata always wins over schedule or crossing fallback fields
    if let Some(vessel) = effects.cached_vessel(&vessel_id) {
        return WsfScheduleSlotVessel::Cached(vessel);
    }
    let name = vessel_name.unwrap_or_else(|| format!("Vessel {vessel_id}"));
    WsfScheduleSlotVessel::Fallback {
        abbreviation: name.clone(),
        id: vessel_id,
        name,
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
    }
}

/// Parse a truthy provider arrival or compute the first matching route fallback.
fn schedule_arrival_time<E: WsfSchedulePairEffects>(
    arriving_time: Option<&str>,
    departure_time: f64,
    terminal_id: &str,
    mate_id: &str,
    effects: &mut E,
) -> Option<f64> {
    // JavaScript uses a truthy check before parsing the provider arrival
    if let Some(arriving_time) = arriving_time.filter(|value| !value.is_empty()) {
        return Some(wsf_date_to_timestamp(arriving_time));
    }
    let crossing_time = effects.route_crossing_time_minutes(terminal_id, mate_id)?;
    // zero and NaN crossing times are falsey and cannot estimate an arrival
    if crossing_time == 0.0 || crossing_time.is_nan() {
        return None;
    }
    Some(departure_time + crossing_time * 60.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CACHE_SOURCE: &str = include_str!("../../../server/models/CacheableModel.ts");
    const DATE_SOURCE: &str = include_str!("../../../server/lib/wsf/date.ts");
    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateSchedules.ts");

    // prove timestamp parsing preserves valid rounding and invalid-value zero fallback
    #[test]
    fn wsf_timestamp_parser_matches_current_positive_wire_contract() {
        assert_eq!(
            wsf_date_to_timestamp("/Date(1782072000499-0700)/"),
            1_782_072_000.0
        );
        assert_eq!(
            wsf_date_to_timestamp("/Date(1782072000500-0700)/"),
            1_782_072_001.0
        );
        assert_eq!(wsf_date_to_timestamp("/Date(0-0700)/"), 0.0);
        assert_eq!(wsf_date_to_timestamp("/Date(123+0700)/"), 0.0);
        assert_eq!(
            wsf_date_to_timestamp("prefix /Date(1499-0700)/ suffix /Date(2500-0800)/"),
            1.0
        );
        assert_eq!(
            wsf_date_to_timestamp("/Date(nope-0700)/ then /Date(2500-0800)/ tail"),
            3.0
        );
        assert!(wsf_date_to_timestamp(&format!("/Date({}-0700)/", "9".repeat(400))).is_infinite());
        assert_eq!(wsf_date_to_timestamp("not-a-date"), 0.0);
        assert!(DATE_SOURCE.contains(r"/\/Date\((\d+)-\d+\)\//"));
        assert!(DATE_SOURCE.contains("return round(Number(match[1]) / 1000);"));
    }

    // prove absent responses close crossing, time, tidal, and publication effects
    #[test]
    fn missing_response_returns_zero_work_before_any_downstream_effect() {
        let mut effects = Effects::missing();
        assert!(matches!(
            start_wsf_schedule_pair("17", "11", "2026-06-27", None, &mut effects).unwrap(),
            WsfSchedulePairStart::SkippedNoResponse
        ));
        assert_eq!(
            effects.calls,
            vec![Call::Fetch(
                "17".to_owned(),
                "11".to_owned(),
                "2026-06-27".to_owned(),
            )]
        );
        assert!(NODE_SOURCE.contains("if (!response)"));
        assert!(NODE_SOURCE.contains("return 0;"));
    }

    // prove all lookups launch first and callback order does not change slot order or mapping
    #[test]
    fn crossing_barrier_maps_slots_in_provider_order_with_current_fallbacks() {
        let mut effects = Effects::present(false);
        let range = Some(WsfSchedulePairValidRange { from: 1.0, to: 2.0 });
        let WsfSchedulePairStart::Running(mut running) =
            start_wsf_schedule_pair("17", "11", "2026-06-27", range, &mut effects).unwrap()
        else {
            panic!("present Times must start crossing lookups");
        };
        assert_eq!(
            effects
                .starts
                .iter()
                .map(|start| (start.index, start.departure))
                .collect::<Vec<_>>(),
            vec![(0, 1_782_072_000.0), (1, 1_782_075_600.0)]
        );
        let tokens = effects.tokens();
        assert_eq!(
            running.complete_crossing(
                tokens[1],
                Ok(Some(FakeCrossing::reported("75", None))),
                &mut effects,
            ),
            WsfScheduleCrossingEvent::Running
        );
        assert_eq!(
            running.complete_crossing(tokens[0], Ok(None), &mut effects),
            WsfScheduleCrossingEvent::Succeeded
        );
        let ready = running
            .into_ready()
            .expect("successful barrier is publishable");
        let result = ready.publish(&mut effects).unwrap();
        assert_eq!(
            result,
            WsfSchedulePairResult {
                slot_count: 2,
                was_created: false,
            }
        );
        let data = effects.published_data.as_ref().expect("publication data");
        assert_eq!(data.key, "17-11-2026-06-27");
        assert_eq!(data.valid_range, range);
        assert_eq!(data.forecast_source_updated_at, None);
        assert_eq!(data.source_updated_at, 2_000_000_003.0);
        assert_eq!(data.slots[0].arrival_time, Some(1_782_074_100.0));
        assert_eq!(
            data.slots[0].vessel,
            WsfScheduleSlotVessel::Cached("cached-52")
        );
        assert!(data.slots[0].allows_vehicles);
        assert!(data.slots[0].allows_passengers);
        assert_eq!(data.slots[1].arrival_time, Some(0.0));
        assert_eq!(
            data.slots[1].vessel,
            WsfScheduleSlotVessel::Fallback {
                abbreviation: "Suquamish".to_owned(),
                id: "75".to_owned(),
                name: "Suquamish".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            }
        );
        assert!(!data.slots[1].allows_vehicles);
        assert!(data.slots[1].allows_passengers);
        assert_eq!(
            effects.publication_calls(),
            vec![
                Call::Merge,
                Call::Clock,
                Call::GetOrCreate,
                Call::Update,
                Call::Save
            ]
        );
        assert!(NODE_SOURCE.contains("const slots = await Promise.all("));
        assert!(NODE_SOURCE.contains("Times.map("));
    }

    // prove the post-tidal data can cross into the typed cache adapter before publication
    #[test]
    fn ready_pair_exposes_merged_publication_without_cache_effects() {
        let mut effects = Effects::present(false);
        let ready = settle_present_pair(&mut effects);

        let data = ready.into_publication(&mut effects);

        assert_eq!(data.key, "17-11-2026-06-27");
        assert_eq!(data.slots.len(), 2);
        assert!(
            data.slots
                .iter()
                .all(|slot| slot.cancellation_reason.is_none())
        );
        assert_eq!(effects.publication_calls(), vec![Call::Merge, Call::Clock]);
        assert!(effects.published_data.is_none());
    }

    // prove created schedules skip update but still execute the source's shared final save
    #[test]
    fn created_schedule_keeps_get_or_create_then_final_save_order() {
        let mut effects = Effects::present(true);
        let ready = settle_present_pair(&mut effects);
        assert_eq!(
            ready.publish(&mut effects).unwrap(),
            WsfSchedulePairResult {
                slot_count: 2,
                was_created: true,
            }
        );
        assert_eq!(
            effects.publication_calls(),
            vec![Call::Merge, Call::Clock, Call::GetOrCreate, Call::Save]
        );
        assert_eq!(
            effects
                .published_data
                .as_ref()
                .expect("created schedule data")
                .valid_range,
            None
        );
        assert!(NODE_SOURCE.contains("if (!wasCreated)"));
        assert!(NODE_SOURCE.contains("schedule.save();"));
        assert!(CACHE_SOURCE.contains("instance.save();"));
    }

    // prove existing update and final-save failures stop the serial publication boundary
    #[test]
    fn publication_failures_preserve_partial_effect_order_without_retry() {
        let mut create_failure = Effects::present(false);
        create_failure.fail_get_or_create = true;
        let ready = settle_present_pair(&mut create_failure);
        assert_eq!(
            ready.publish(&mut create_failure).unwrap_err(),
            WsfSchedulePairPublishError::GetOrCreate("get-or-create failed")
        );
        assert_eq!(
            create_failure.publication_calls(),
            vec![Call::Merge, Call::Clock, Call::GetOrCreate]
        );

        let mut update_failure = Effects::present(false);
        update_failure.fail_update = true;
        let ready = settle_present_pair(&mut update_failure);
        assert_eq!(
            ready.publish(&mut update_failure).unwrap_err(),
            WsfSchedulePairPublishError::UpdateExisting("update failed")
        );
        assert_eq!(
            update_failure.publication_calls(),
            vec![Call::Merge, Call::Clock, Call::GetOrCreate, Call::Update]
        );

        let mut save_failure = Effects::present(false);
        save_failure.fail_save = true;
        let ready = settle_present_pair(&mut save_failure);
        assert_eq!(
            ready.publish(&mut save_failure).unwrap_err(),
            WsfSchedulePairPublishError::FinalSave("save failed")
        );
        assert_eq!(
            save_failure.publication_calls(),
            vec![
                Call::Merge,
                Call::Clock,
                Call::GetOrCreate,
                Call::Update,
                Call::Save
            ]
        );
    }

    // prove crossing rejection blocks publication while fulfilled siblings still project
    #[test]
    fn crossing_rejection_blocks_publication_without_cancelling_siblings() {
        let mut effects = Effects::present(false);
        let WsfSchedulePairStart::Running(mut running) =
            start_wsf_schedule_pair("17", "11", "2026-06-27", None, &mut effects).unwrap()
        else {
            panic!("present Times must start crossing lookups");
        };
        let tokens = effects.tokens();
        assert_eq!(
            running.complete_crossing(tokens[0], Err("crossing failed"), &mut effects),
            WsfScheduleCrossingEvent::Failure {
                background_settled: false,
                first: true,
                source: "crossing failed",
            }
        );
        assert_eq!(
            running.complete_crossing(tokens[1], Ok(None), &mut effects),
            WsfScheduleCrossingEvent::SettledAfterFailure
        );
        assert!(running.into_ready().is_none());
        assert!(effects.publication_calls().is_empty());
    }

    // prove equal occurrence indexes from concurrent pairs cannot settle each other
    #[test]
    fn crossing_tokens_reject_foreign_pairs_and_callback_replay() {
        let mut first_effects = Effects::present(false);
        let WsfSchedulePairStart::Running(mut first) =
            start_wsf_schedule_pair("17", "11", "2026-06-27", None, &mut first_effects).unwrap()
        else {
            panic!("first present pair must start crossing lookups");
        };
        let first_tokens = first_effects.tokens();
        let mut second_effects = Effects::present(false);
        let WsfSchedulePairStart::Running(mut second) =
            start_wsf_schedule_pair("17", "11", "2026-06-27", None, &mut second_effects).unwrap()
        else {
            panic!("second present pair must start crossing lookups");
        };
        let second_tokens = second_effects.tokens();

        assert_ne!(first_tokens[0], second_tokens[0]);
        assert_eq!(
            first.complete_crossing(second_tokens[0], Ok(None), &mut first_effects),
            WsfScheduleCrossingEvent::Ignored
        );
        assert!(!first.background_settled());
        assert_eq!(
            first.complete_crossing(first_tokens[0], Ok(None), &mut first_effects),
            WsfScheduleCrossingEvent::Running
        );
        assert_eq!(
            first.complete_crossing(first_tokens[0], Ok(None), &mut first_effects),
            WsfScheduleCrossingEvent::Ignored
        );
        assert_eq!(
            first.complete_crossing(first_tokens[1], Ok(None), &mut first_effects),
            WsfScheduleCrossingEvent::Succeeded
        );
        assert!(first.into_ready().is_some());
        assert_eq!(
            second.complete_crossing(second_tokens[0], Ok(None), &mut second_effects),
            WsfScheduleCrossingEvent::Running
        );
        assert_eq!(
            second.complete_crossing(second_tokens[1], Ok(None), &mut second_effects),
            WsfScheduleCrossingEvent::Succeeded
        );
        assert!(second.into_ready().is_some());
    }

    #[derive(Clone, Debug, Eq, PartialEq)]
    struct FakeCrossing {
        vessel_id: Option<String>,
        vessel_name: Option<String>,
    }

    impl FakeCrossing {
        /// Construct one terminal-reported vessel assignment.
        fn reported(vessel_id: &str, vessel_name: Option<&str>) -> Self {
            Self {
                vessel_id: Some(vessel_id.to_owned()),
                vessel_name: vessel_name.map(str::to_owned),
            }
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        CachedVessel(String),
        Clock,
        CrossingName,
        CrossingVessel,
        Fetch(String, String, String),
        GetOrCreate,
        Merge,
        RouteTime,
        Save,
        Update,
        Wuid(f64),
    }

    #[derive(Clone, Copy, Debug)]
    struct Start {
        departure: f64,
        index: usize,
        token: WsfScheduleCrossingToken,
    }

    struct Effects {
        calls: Vec<Call>,
        created: bool,
        fail_get_or_create: bool,
        fail_save: bool,
        fail_update: bool,
        present: bool,
        published_data: Option<WsfSchedulePairData<FakeCrossing, &'static str>>,
        starts: Vec<Start>,
    }

    impl Effects {
        /// Construct the missing-response effect fixture.
        fn missing() -> Self {
            Self {
                calls: Vec::new(),
                created: false,
                fail_get_or_create: false,
                fail_save: false,
                fail_update: false,
                present: false,
                published_data: None,
                starts: Vec::new(),
            }
        }

        /// Construct the two-sailing provider and cache fixture.
        fn present(created: bool) -> Self {
            Self {
                created,
                present: true,
                ..Self::missing()
            }
        }

        /// Snapshot crossing tokens in provider initiation order.
        fn tokens(&self) -> Vec<WsfScheduleCrossingToken> {
            self.starts.iter().map(|start| start.token).collect()
        }

        /// Retain only tidal and publication calls for concise barrier assertions.
        fn publication_calls(&self) -> Vec<Call> {
            let Some(publication_index) = self
                .calls
                .iter()
                .position(|call| matches!(call, Call::Merge))
            else {
                return Vec::new();
            };
            self.calls[publication_index..]
                .iter()
                .filter(|call| {
                    matches!(
                        call,
                        Call::Merge | Call::Clock | Call::GetOrCreate | Call::Update | Call::Save
                    )
                })
                .cloned()
                .collect()
        }
    }

    impl WsfSchedulePairEffects for Effects {
        type Crossing = FakeCrossing;
        type Error = &'static str;
        type Schedule = &'static str;
        type Vessel = &'static str;

        /// Return the configured provider response without network access.
        fn fetch_schedule(
            &mut self,
            terminal_id: &str,
            mate_id: &str,
            date: &str,
        ) -> Result<Option<WsfScheduleResponse>, Self::Error> {
            self.calls.push(Call::Fetch(
                terminal_id.to_owned(),
                mate_id.to_owned(),
                date.to_owned(),
            ));
            // absent fixture closes the pipeline at the provider guard
            if !self.present {
                return Ok(None);
            }
            Ok(Some(response()))
        }

        /// Capture every crossing lookup without touching a database.
        fn start_crossing_lookup(
            &mut self,
            time_index: usize,
            _terminal_id: &str,
            _mate_id: &str,
            departure_time: f64,
            token: WsfScheduleCrossingToken,
        ) {
            self.starts.push(Start {
                departure: departure_time,
                index: time_index,
                token,
            });
        }

        /// Read the fake crossing vessel ID.
        fn crossing_vessel_id<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
            self.calls.push(Call::CrossingVessel);
            crossing.vessel_id.as_deref()
        }

        /// Read the fake crossing vessel name.
        fn crossing_vessel_name<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
            self.calls.push(Call::CrossingName);
            crossing.vessel_name.as_deref()
        }

        /// Resolve only the scheduled Kennewick fixture from cache.
        fn cached_vessel(&mut self, vessel_id: &str) -> Option<Self::Vessel> {
            self.calls.push(Call::CachedVessel(vessel_id.to_owned()));
            (vessel_id == "52").then_some("cached-52")
        }

        /// Return the configured 35-minute route fallback.
        fn route_crossing_time_minutes(
            &mut self,
            _terminal_id: &str,
            _mate_id: &str,
        ) -> Option<f64> {
            self.calls.push(Call::RouteTime);
            Some(35.0)
        }

        /// Return sequential synthetic clock values for slots then acquisition time.
        fn local_now_seconds(&mut self) -> f64 {
            self.calls.push(Call::Clock);
            2_000_000_000.0
                + self
                    .calls
                    .iter()
                    .filter(|call| **call == Call::Clock)
                    .count() as f64
        }

        /// Return a deterministic WUID fixture while recording its time.
        fn format_wuid(&mut self, departure_time: f64) -> String {
            self.calls.push(Call::Wuid(departure_time));
            format!("wuid-{departure_time:.0}")
        }

        /// Preserve source order while modeling a successful best-effort tidal merge.
        fn merge_tidal_cancellations(
            &mut self,
            _date: &str,
            _terminal_id: &str,
            _mate_id: &str,
            slots: Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>>,
        ) -> Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>> {
            self.calls.push(Call::Merge);
            slots
        }

        /// Capture the data and return the configured create decision.
        fn get_or_create_schedule(
            &mut self,
            _key: &str,
            data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
        ) -> Result<(Self::Schedule, bool), Self::Error> {
            self.calls.push(Call::GetOrCreate);
            self.published_data = Some(data.clone());
            // construction failure stops before existing update or shared final save
            if self.fail_get_or_create {
                return Err("get-or-create failed");
            }
            Ok(("schedule", self.created))
        }

        /// Record or reject the existing-schedule mutation.
        fn update_existing_schedule(
            &mut self,
            _schedule: &mut Self::Schedule,
            _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::Update);
            // configured mutation failure stops before final save
            if self.fail_update {
                return Err("update failed");
            }
            Ok(())
        }

        /// Record or reject the shared final save.
        fn save_schedule(&mut self, _schedule: &mut Self::Schedule) -> Result<(), Self::Error> {
            self.calls.push(Call::Save);
            // configured save failure is terminal and is not retried
            if self.fail_save {
                return Err("save failed");
            }
            Ok(())
        }
    }

    /// Settle both crossing lookups and return the ready publication handle.
    fn settle_present_pair(
        effects: &mut Effects,
    ) -> ReadyWsfSchedulePair<FakeCrossing, &'static str> {
        let WsfSchedulePairStart::Running(mut running) =
            start_wsf_schedule_pair("17", "11", "2026-06-27", None, effects).unwrap()
        else {
            panic!("present Times must start crossing lookups");
        };
        let tokens = effects.tokens();
        assert_eq!(
            running.complete_crossing(tokens[0], Ok(None), effects),
            WsfScheduleCrossingEvent::Running
        );
        assert_eq!(
            running.complete_crossing(tokens[1], Ok(None), effects),
            WsfScheduleCrossingEvent::Succeeded
        );
        running.into_ready().expect("successful crossing barrier")
    }

    /// Build the two-sailing WSF provider fixture.
    fn response() -> WsfScheduleResponse {
        WsfScheduleResponse {
            terminal_combos: vec![WsfTerminalSchedule {
                times: vec![
                    WsfScheduleTime {
                        arriving_time: None,
                        departing_time: "/Date(1782072000000-0700)/".to_owned(),
                        loading_rule: WsfScheduleLoadingRule::Both,
                        vessel_id: 52,
                        vessel_name: Some("Kennewick".to_owned()),
                        vessel_position: Some(2.0),
                    },
                    WsfScheduleTime {
                        arriving_time: Some("invalid".to_owned()),
                        departing_time: "/Date(1782075600000-0700)/".to_owned(),
                        loading_rule: WsfScheduleLoadingRule::Passenger,
                        vessel_id: 75,
                        vessel_name: Some("Suquamish".to_owned()),
                        vessel_position: Some(1.0),
                    },
                ],
            }],
        }
    }
}
