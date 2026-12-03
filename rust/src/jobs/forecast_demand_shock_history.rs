//! index exact demand-shock history without signal or regime aggregation

use std::{cmp::Ordering, collections::BTreeMap};

const FINALIZATION_LAG_SECONDS: f64 = 10.0 * 60.0;

/// preserve the runtime route-ID shapes interpolated by the TypeScript index
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DemandShockRouteId {
    Text(String),
    Int4(i32),
}

impl DemandShockRouteId {
    /// append the exact JavaScript string-interpolation spelling
    fn append_interpolated(&self, key: &mut String) {
        match self {
            Self::Text(value) => key.push_str(value),
            Self::Int4(value) => key.push_str(&value.to_string()),
        }
    }
}

/// retain only crossing fields read by the actual demand-shock index selectors
#[derive(Clone, Debug, PartialEq)]
pub struct DemandShockCrossing {
    pub arrival_id: DemandShockRouteId,
    pub departure_id: DemandShockRouteId,
    pub departure_delta: Option<f64>,
    pub departure_time: f64,
    pub drive_up_capacity: f64,
    pub is_cancelled: bool,
    pub reservable_capacity: Option<f64>,
    pub total_capacity: f64,
}

/// identify one canonical string route and its original target departure
#[derive(Clone, Debug, PartialEq)]
pub struct DemandShockTarget {
    pub arrival_id: String,
    pub departure_id: String,
    pub departure_time: f64,
}

/// retain the four exact forecast daypart values
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DemandShockDaypart {
    All,
    Evening,
    Midday,
    Morning,
    Overnight,
}

impl DemandShockDaypart {
    /// return the canonical TypeScript literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Evening => "evening",
            Self::Midday => "midday",
            Self::Morning => "morning",
            Self::Overnight => "overnight",
        }
    }
}

/// carry a valid Pacific local hour or Luxon's invalid numeric field
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandShockHour {
    Valid(u8),
    Invalid,
}

impl DemandShockHour {
    /// append the exact source key spelling
    fn append_key(self, key: &mut String) {
        match self {
            Self::Valid(value) => key.push_str(&value.to_string()),
            Self::Invalid => key.push_str("NaN"),
        }
    }

    /// apply the source circular offset while preserving invalid arithmetic
    fn wrapping_offset(self, offset: i8) -> Self {
        match self {
            Self::Valid(value) => {
                let shifted = (i16::from(value) + i16::from(offset) + 24).rem_euclid(24);
                Self::Valid(u8::try_from(shifted).expect("wrapped hours fit u8"))
            }
            Self::Invalid => Self::Invalid,
        }
    }
}

/// carry a valid service weekday or Luxon's invalid numeric field
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandShockWeekday {
    Valid(u8),
    Invalid,
}

impl DemandShockWeekday {
    /// append the exact source key spelling
    fn append_key(self, key: &mut String) {
        match self {
            Self::Valid(value) => key.push_str(&value.to_string()),
            Self::Invalid => key.push_str("NaN"),
        }
    }
}

/// carry a valid local month or Luxon's invalid numeric field
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandShockMonth {
    Valid(u8),
    Invalid,
}

/// preserve the service-date bucket calculated from one Pacific instant
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemandShockBucket {
    daypart: DemandShockDaypart,
    hour: DemandShockHour,
    service_date: String,
    weekday: DemandShockWeekday,
}

impl DemandShockBucket {
    /// return the actual local-time daypart
    pub const fn daypart(&self) -> DemandShockDaypart {
        self.daypart
    }

    /// return the actual local hour or invalid field
    pub const fn hour(&self) -> DemandShockHour {
        self.hour
    }

    /// borrow the exact Pacific service-date label
    pub fn service_date(&self) -> &str {
        &self.service_date
    }

    /// return the Pacific service-date weekday or invalid field
    pub const fn weekday(&self) -> DemandShockWeekday {
        self.weekday
    }
}

/// carry one validated Pacific projection after the 03:00 service-day rule
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DemandShockPacificServiceCalendar {
    local_hour: u8,
    local_month: u8,
    service_date: String,
    service_weekday: u8,
}

impl DemandShockPacificServiceCalendar {
    /// construct fields emitted by the authoritative Pacific calendar port
    pub fn new(
        local_hour: u8,
        local_month: u8,
        service_date: String,
        service_weekday: u8,
    ) -> Option<Self> {
        // reject fields no valid Luxon Pacific DateTime can produce
        if local_hour >= 24
            || !(1..=12).contains(&local_month)
            || service_date.is_empty()
            || !(1..=7).contains(&service_weekday)
        {
            return None;
        }
        Some(Self {
            local_hour,
            local_month,
            service_date,
            service_weekday,
        })
    }
}

/// delegate Pacific zone and 03:00 service-day projection to one authority
pub trait DemandShockPacificProjection {
    type Error;
    type Identity: Clone + Eq;

    /// identify the exact Pacific projection table or implementation
    fn identity(&self) -> Self::Identity;

    /// project one epoch second through Luxon's Pacific service-calendar behavior
    fn project_pacific_service_calendar(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<DemandShockPacificServiceCalendar>, Self::Error>;
}

/// distinguish unsupported NaN ordering from projection failures
#[derive(Debug, Eq, PartialEq)]
pub enum DemandShockHistoryError<E> {
    NaNAdjustedDepartureTime { source_index: usize },
    Projection(E),
    ProjectionIdentityMismatch,
}

/// report the only adjusted-time domain without a portable stable sort
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandShockAdjustedDepartureTimeError {
    NaN,
}

/// calculate the source adjusted departure time over its portable non-NaN domain
pub fn get_adjusted_departure_time(
    crossing: &DemandShockCrossing,
) -> Result<f64, DemandShockAdjustedDepartureTimeError> {
    let departure_delta = crossing.departure_delta.unwrap_or(0.0);
    // JavaScript Math.max is NaN when either operand is NaN
    if crossing.departure_time.is_nan() || departure_delta.is_nan() {
        return Err(DemandShockAdjustedDepartureTimeError::NaN);
    }
    let nonnegative_delta = if departure_delta > 0.0 {
        departure_delta
    } else {
        0.0
    };
    let adjusted = crossing.departure_time + nonnegative_delta;
    // opposite infinities can create the same unclassified NaN result
    if adjusted.is_nan() {
        return Err(DemandShockAdjustedDepartureTimeError::NaN);
    }
    Ok(adjusted)
}

/// describe one epoch through the authoritative Pacific service bucket
pub fn get_demand_bucket<P>(
    seconds: f64,
    projection: &mut P,
) -> Result<DemandShockBucket, DemandShockHistoryError<P::Error>>
where
    P: DemandShockPacificProjection,
{
    let projection_identity = projection.identity();
    project_bucket(seconds, &projection_identity, projection).map(|(bucket, _)| bucket)
}

/// retain one prepared occurrence after stable chronological sorting
#[derive(Debug)]
pub struct DemandShockIndexedCrossing<'a> {
    adjusted_departure_time: f64,
    bucket: DemandShockBucket,
    crossing: &'a DemandShockCrossing,
    month: DemandShockMonth,
    source_index: usize,
}

impl<'a> DemandShockIndexedCrossing<'a> {
    /// return the exact adjusted timestamp used by ranges
    pub const fn adjusted_departure_time(&self) -> f64 {
        self.adjusted_departure_time
    }

    /// borrow the prepared Pacific bucket
    pub const fn bucket(&self) -> &DemandShockBucket {
        &self.bucket
    }

    /// borrow the original crossing occurrence
    pub const fn crossing(&self) -> &'a DemandShockCrossing {
        self.crossing
    }

    /// return the projected local month or invalid field
    pub const fn month(&self) -> DemandShockMonth {
        self.month
    }

    /// return the original occurrence position retained across stable ties
    pub const fn source_index(&self) -> usize {
        self.source_index
    }
}

/// own sorted rows and the two exact source string-key indexes
#[derive(Debug)]
pub struct DemandShockHistoryIndex<'a, I> {
    rows: Vec<DemandShockIndexedCrossing<'a>>,
    rows_by_bucket: BTreeMap<String, Vec<usize>>,
    rows_by_direction: BTreeMap<String, Vec<usize>>,
    projection_identity: I,
}

impl<'a, I> DemandShockHistoryIndex<'a, I> {
    /// return the number of retained source occurrences
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// report whether the source contained no occurrences
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// iterate every row in stable adjusted chronological order
    pub fn rows(&self) -> impl Iterator<Item = &DemandShockIndexedCrossing<'a>> {
        self.rows.iter()
    }
}

/// build the reusable direction and bucket indexes from every source occurrence
pub fn create_demand_shock_history_index<'a, P>(
    history: &'a [DemandShockCrossing],
    projection: &mut P,
) -> Result<DemandShockHistoryIndex<'a, P::Identity>, DemandShockHistoryError<P::Error>>
where
    P: DemandShockPacificProjection,
{
    let projection_identity = projection.identity();
    let mut rows = Vec::with_capacity(history.len());
    // map every occurrence before the source stable chronological sort
    for (source_index, crossing) in history.iter().enumerate() {
        let adjusted_departure_time = get_adjusted_departure_time(crossing)
            .map_err(|_| DemandShockHistoryError::NaNAdjustedDepartureTime { source_index })?;
        let (bucket, month) =
            project_bucket(adjusted_departure_time, &projection_identity, projection)?;
        rows.push(DemandShockIndexedCrossing {
            adjusted_departure_time,
            bucket,
            crossing,
            month,
            source_index,
        });
    }
    // stable sorting retains source occurrence order for equal adjusted times
    rows.sort_by(|left, right| {
        compare_non_nan(left.adjusted_departure_time, right.adjusted_departure_time)
    });
    let mut rows_by_bucket = BTreeMap::<String, Vec<usize>>::new();
    let mut rows_by_direction = BTreeMap::<String, Vec<usize>>::new();
    // append each sorted occurrence once to both exact indexes
    for (row_index, row) in rows.iter().enumerate() {
        rows_by_direction
            .entry(direction_key_for_crossing(row.crossing))
            .or_default()
            .push(row_index);
        rows_by_bucket
            .entry(direction_bucket_key_for_crossing(row.crossing, &row.bucket))
            .or_default()
            .push(row_index);
    }
    Ok(DemandShockHistoryIndex {
        rows,
        rows_by_bucket,
        rows_by_direction,
        projection_identity,
    })
}

/// select strict-as-of direction rows from all prior adjusted history
pub fn get_eligible_direction_rows<'i, 'a, I>(
    history: &'i DemandShockHistoryIndex<'a, I>,
    target: &DemandShockTarget,
    as_of: f64,
) -> Result<Vec<&'i DemandShockIndexedCrossing<'a>>, DemandShockHistoryError<()>> {
    get_eligible_direction_rows_from(history, target, as_of, f64::NEG_INFINITY)
}

/// select strict-as-of direction rows from one explicit half-open lower bound
pub fn get_eligible_direction_rows_from<'i, 'a, I>(
    history: &'i DemandShockHistoryIndex<'a, I>,
    target: &DemandShockTarget,
    as_of: f64,
    start: f64,
) -> Result<Vec<&'i DemandShockIndexedCrossing<'a>>, DemandShockHistoryError<()>> {
    let direction_key = direction_key_for_target(target);
    let direction_rows = history
        .rows_by_direction
        .get(&direction_key)
        .map_or(&[][..], Vec::as_slice);
    let finalized_before = as_of - FINALIZATION_LAG_SECONDS;
    let range = rows_in_time_range(history, direction_rows, start, finalized_before);
    let mut eligible = Vec::with_capacity(range.len());
    // filter only the outcomes used by the actual index operation
    for &row_index in range {
        let row = &history.rows[row_index];
        let crossing = row.crossing;
        // preserve original departure-time exclusion and valid outcome checks
        if crossing.departure_time != target.departure_time
            && !crossing.is_cancelled
            && crossing.total_capacity > 0.0
        {
            eligible.push(row);
        }
    }
    Ok(eligible)
}

/// select five comparable buckets by offset order without a chronological merge
pub fn get_comparable_demand_rows<'i, 'a, P>(
    history: &'i DemandShockHistoryIndex<'a, P::Identity>,
    target: &DemandShockTarget,
    anchor_time: f64,
    start: f64,
    end: f64,
    projection: &mut P,
) -> Result<Vec<&'i DemandShockIndexedCrossing<'a>>, DemandShockHistoryError<P::Error>>
where
    P: DemandShockPacificProjection,
{
    get_comparable_demand_rows_with_anchor(history, target, anchor_time, start, end, projection)
        .map(|selection| selection.rows)
}

/// retain sibling-only comparable rows with their exact accepted anchor projection
pub(super) struct DemandShockComparableRows<'i, 'a> {
    pub(super) anchor_hour: DemandShockHour,
    pub(super) anchor_month: DemandShockMonth,
    pub(super) rows: Vec<&'i DemandShockIndexedCrossing<'a>>,
}

/// validate one sibling operation against the index's captured projection authority
pub(super) fn validate_demand_shock_projection_identity<'a, I, P>(
    history: &DemandShockHistoryIndex<'a, I>,
    projection: &P,
) -> Result<(), DemandShockHistoryError<P::Error>>
where
    P: DemandShockPacificProjection<Identity = I>,
    I: Eq,
{
    // a replaced authority cannot supply calendar bounds for this index
    if projection.identity() != history.projection_identity {
        return Err(DemandShockHistoryError::ProjectionIdentityMismatch);
    }
    Ok(())
}

/// select comparable rows and retain their exact accepted anchor projection for siblings
pub(super) fn get_comparable_demand_rows_with_anchor<'i, 'a, P>(
    history: &'i DemandShockHistoryIndex<'a, P::Identity>,
    target: &DemandShockTarget,
    anchor_time: f64,
    start: f64,
    end: f64,
    projection: &mut P,
) -> Result<DemandShockComparableRows<'i, 'a>, DemandShockHistoryError<P::Error>>
where
    P: DemandShockPacificProjection,
{
    let (anchor_bucket, anchor_month) =
        project_bucket(anchor_time, &history.projection_identity, projection)?;
    let anchor_hour = anchor_bucket.hour;
    let mut comparable = Vec::new();
    // concatenate the five circular hour buckets in exact offset order
    for offset in -2..=2 {
        let mut bucket = anchor_bucket.clone();
        bucket.hour = anchor_bucket.hour.wrapping_offset(offset);
        let key = direction_bucket_key_for_target(target, &bucket);
        let bucket_rows = history
            .rows_by_bucket
            .get(&key)
            .map_or(&[][..], Vec::as_slice);
        let range = rows_in_time_range(history, bucket_rows, start, end);
        // retain each bucket's stable chronological order before the next offset
        for &row_index in range {
            comparable.push(&history.rows[row_index]);
        }
    }
    comparable.retain(|row| {
        let crossing = row.crossing;
        crossing.departure_time != target.departure_time
            && !crossing.is_cancelled
            && crossing.total_capacity > 0.0
    });
    Ok(DemandShockComparableRows {
        anchor_hour,
        anchor_month,
        rows: comparable,
    })
}

/// project one source timestamp through the held Pacific calendar authority
fn project_bucket<P>(
    seconds: f64,
    expected_identity: &P::Identity,
    projection: &mut P,
) -> Result<(DemandShockBucket, DemandShockMonth), DemandShockHistoryError<P::Error>>
where
    P: DemandShockPacificProjection,
{
    // prevent one index from mixing Pacific projection authorities
    if &projection.identity() != expected_identity {
        return Err(DemandShockHistoryError::ProjectionIdentityMismatch);
    }
    let calendar = projection
        .project_pacific_service_calendar(seconds)
        .map_err(DemandShockHistoryError::Projection)?;
    // reject a projection-side authority change after the observation
    if &projection.identity() != expected_identity {
        return Err(DemandShockHistoryError::ProjectionIdentityMismatch);
    }
    Ok(match calendar {
        Some(calendar) => (
            DemandShockBucket {
                daypart: daypart_for_hour(calendar.local_hour),
                hour: DemandShockHour::Valid(calendar.local_hour),
                service_date: calendar.service_date,
                weekday: DemandShockWeekday::Valid(calendar.service_weekday),
            },
            DemandShockMonth::Valid(calendar.local_month),
        ),
        None => (
            DemandShockBucket {
                daypart: DemandShockDaypart::Evening,
                hour: DemandShockHour::Invalid,
                service_date: String::new(),
                weekday: DemandShockWeekday::Invalid,
            },
            DemandShockMonth::Invalid,
        ),
    })
}

/// reproduce the actual local-hour daypart thresholds
const fn daypart_for_hour(hour: u8) -> DemandShockDaypart {
    // overnight ends at local hour five
    if hour < 5 {
        return DemandShockDaypart::Overnight;
    }
    // morning ends at local hour eleven
    if hour < 11 {
        return DemandShockDaypart::Morning;
    }
    // midday ends at local hour sixteen
    if hour < 16 {
        return DemandShockDaypart::Midday;
    }
    DemandShockDaypart::Evening
}

/// return the first row at one bound with source-compatible NaN comparisons
fn time_start_index<'a, I>(
    history: &DemandShockHistoryIndex<'a, I>,
    rows: &[usize],
    seconds: f64,
) -> usize {
    let mut low = 0;
    let mut high = rows.len();
    // a NaN bound keeps every comparison false and therefore returns zero
    // narrow the same lower-bound half-open range
    while low < high {
        let middle = (low + high) / 2;
        // advance only past adjusted times strictly before the bound
        if history.rows[rows[middle]].adjusted_departure_time < seconds {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// return one half-open slice and preserve empty reversed ranges
fn rows_in_time_range<'r, 'a, I>(
    history: &DemandShockHistoryIndex<'a, I>,
    rows: &'r [usize],
    start: f64,
    end: f64,
) -> &'r [usize] {
    let start_index = time_start_index(history, rows, start);
    let end_index = time_start_index(history, rows, end);
    // JavaScript slice returns empty when its normalized end precedes its start
    if end_index <= start_index {
        return &[];
    }
    &rows[start_index..end_index]
}

/// build the exact interpolation key for one raw crossing direction
fn direction_key_for_crossing(crossing: &DemandShockCrossing) -> String {
    let mut key = String::new();
    crossing.departure_id.append_interpolated(&mut key);
    key.push('-');
    crossing.arrival_id.append_interpolated(&mut key);
    key
}

/// build the exact interpolation key for one canonical target direction
fn direction_key_for_target(target: &DemandShockTarget) -> String {
    format!("{}-{}", target.departure_id, target.arrival_id)
}

/// extend one crossing direction with exact bucket fields
fn direction_bucket_key_for_crossing(
    crossing: &DemandShockCrossing,
    bucket: &DemandShockBucket,
) -> String {
    let mut key = direction_key_for_crossing(crossing);
    append_bucket_key(&mut key, bucket);
    key
}

/// extend one target direction with exact bucket fields
fn direction_bucket_key_for_target(
    target: &DemandShockTarget,
    bucket: &DemandShockBucket,
) -> String {
    let mut key = direction_key_for_target(target);
    append_bucket_key(&mut key, bucket);
    key
}

/// append weekday, daypart and hour using source string interpolation
fn append_bucket_key(key: &mut String, bucket: &DemandShockBucket) {
    key.push(':');
    bucket.weekday.append_key(key);
    key.push(':');
    key.push_str(bucket.daypart.as_str());
    key.push(':');
    bucket.hour.append_key(key);
}

/// retain stable ordering across all non-NaN binary64 values
fn compare_non_nan(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right)
        .expect("non-NaN adjusted times compare")
}
