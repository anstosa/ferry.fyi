//! Durable read-only hydration for the latest active native terminal configuration.

use std::borrow::Cow;
use std::collections::HashSet;

use super::{
    body_policy::native_checkin_policy::{
        AUTOMATIC_CHECKIN_SCHEMA_VERSION, AUTOMATIC_CHECKIN_TERMINAL_IDS,
    },
    native_configuration::{
        AutomaticTerminalRegion, NativeConfigurationPorts,
        canonical_automatic_terminal_region_bytes_v1,
    },
};

const JAVASCRIPT_DATE_LIMIT_MS: i64 = 8_640_000_000_000_000;
const JAVASCRIPT_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const MAX_IDENTIFIER_BYTES: usize = 128;
const UINT32_MAX: f64 = 4_294_967_295.0;

pub const ANDROID_AUTOMATIC_TERMINAL_REGION_BUDGET: usize = 100;
pub const IOS_AUTOMATIC_TERMINAL_REGION_BUDGET: usize = 20;

/// Carry one finite JavaScript Date millisecond value across the database adapter.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct NativeTerminalConfigInstant(i64);

impl NativeTerminalConfigInstant {
    /// Reject timestamps outside JavaScript TimeClip's inclusive range.
    pub const fn new(value: i64) -> Option<Self> {
        // preserve both exact TimeClip endpoints
        if value < -JAVASCRIPT_DATE_LIMIT_MS || value > JAVASCRIPT_DATE_LIMIT_MS {
            return None;
        }
        Some(Self(value))
    }

    /// Return the exact database/query millisecond value.
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// Represent the two database forms currently returned for the bigint generation.
#[derive(Clone, Debug, PartialEq)]
pub enum StoredNativeTerminalConfigGeneration {
    Number(f64),
    Decimal(String),
}

/// Own the one durable row selected by the persistence adapter.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredNativeTerminalConfigRow {
    pub activated_at: NativeTerminalConfigInstant,
    pub config_generation: StoredNativeTerminalConfigGeneration,
    pub content_hash: String,
    pub generated_at: NativeTerminalConfigInstant,
    pub region_json: String,
    pub retain_until: NativeTerminalConfigInstant,
    pub schema_version: u32,
}

/// Require the current descending-generation lookup at or before the supplied clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CurrentNativeTerminalConfigQuery {
    pub activated_at_lte: NativeTerminalConfigInstant,
    pub order: NativeTerminalConfigOrder,
}

/// Preserve the only current-row ordering used by the TypeScript service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalConfigOrder {
    ConfigGenerationDescending,
}

/// Read one already-selected row without generating or writing history.
pub trait NativeTerminalConfigReader {
    type Error;

    /// Return the latest active row under the exact current query.
    fn find_latest_active(
        &mut self,
        query: CurrentNativeTerminalConfigQuery,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, Self::Error>;
}

/// Read one exact generation inside a transaction already owned by the proof caller.
pub trait NativeTerminalConfigGenerationReader {
    type Error;
    type Transaction: ?Sized;

    /// Bind one primary-generation lookup to the supplied current transaction.
    fn find_by_primary_generation(
        &mut self,
        generation: u64,
        transaction: &mut Self::Transaction,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, Self::Error>;
}

/// Carry one exact four-key decoded stored geometry record.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedStoredTerminalRegion {
    pub latitude_e7: f64,
    pub longitude_e7: f64,
    pub radius_millimeters: f64,
    pub terminal_id: String,
}

/// Parse JSON through an explicit bounded adapter without choosing a Rust crate here.
pub trait StoredTerminalRegionJsonPort {
    type Error;

    /// Return only an array whose elements had exactly the four stored geometry keys.
    fn parse_stored_terminal_regions(
        &self,
        region_json: &str,
    ) -> Result<Vec<DecodedStoredTerminalRegion>, Self::Error>;
}

/// Hold validated platform budgets and the complete canonical terminal identifier set.
#[derive(Clone, Copy, Debug)]
pub struct NativeTerminalConfigLoadPolicy<'a> {
    android_region_budget: usize,
    ios_region_budget: usize,
    expected_terminal_ids: &'a [&'a str],
}

impl<'a> NativeTerminalConfigLoadPolicy<'a> {
    /// Validate immutable policy once before it can authorize durable hydration.
    pub fn new(
        android_region_budget: usize,
        ios_region_budget: usize,
        expected_terminal_ids: &'a [&'a str],
    ) -> Option<Self> {
        // reject impossible budgets and empty canonical inventories
        if android_region_budget == 0 || ios_region_budget == 0 || expected_terminal_ids.is_empty()
        {
            return None;
        }
        let mut seen = HashSet::with_capacity(expected_terminal_ids.len());
        // canonical identifiers must already satisfy the shared region contract
        for terminal_id in expected_terminal_ids {
            if !valid_identifier(terminal_id) || !seen.insert(*terminal_id) {
                return None;
            }
        }
        Some(Self {
            android_region_budget,
            ios_region_budget,
            expected_terminal_ids,
        })
    }

    /// Use the generated canonical inventory and current Android and iOS budgets.
    pub fn current() -> Option<Self> {
        Self::new(
            ANDROID_AUTOMATIC_TERMINAL_REGION_BUDGET,
            IOS_AUTOMATIC_TERMINAL_REGION_BUDGET,
            &AUTOMATIC_CHECKIN_TERMINAL_IDS,
        )
    }
}

/// Own the exact revalidated durable generation returned to the configuration join.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadedNativeTerminalConfig {
    activated_at: NativeTerminalConfigInstant,
    config_generation: u64,
    content_hash: String,
    generated_at: NativeTerminalConfigInstant,
    region_json: String,
    regions: Vec<AutomaticTerminalRegion<'static>>,
    retain_until: NativeTerminalConfigInstant,
    schema_version: u32,
}

/// Transfer only the public configuration fields proved by durable hydration.
pub struct PublishedNativeTerminalConfig {
    pub config_generation: u64,
    pub content_hash: String,
    pub generated_at: NativeTerminalConfigInstant,
    pub regions: Vec<AutomaticTerminalRegion<'static>>,
    pub schema_version: u32,
}

impl LoadedNativeTerminalConfig {
    /// Return the verified store generation for exact historical proof binding.
    pub const fn generation(&self) -> u64 {
        self.config_generation
    }

    /// Return the stored activation time needed for candidate chronology.
    pub const fn activated_at(&self) -> NativeTerminalConfigInstant {
        self.activated_at
    }

    /// Borrow the sealed immutable geometry without copying a publication.
    pub fn regions(&self) -> &[AutomaticTerminalRegion<'static>] {
        &self.regions
    }

    /// Consume the sealed loaded snapshot without rehashing or copying its regions.
    pub fn into_publication(self) -> PublishedNativeTerminalConfig {
        PublishedNativeTerminalConfig {
            config_generation: self.config_generation,
            content_hash: self.content_hash,
            generated_at: self.generated_at,
            regions: self.regions,
            schema_version: self.schema_version,
        }
    }
}

/// Preserve fixed readiness failures while keeping database errors private to the adapter.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeTerminalConfigLoadError<E> {
    Read(E),
    MissingDurableConfig,
    InvalidGeneration,
    StaleSchema,
    NoncanonicalRegionJson,
    OverPlatformBudget,
    DuplicateTerminal,
    InvalidCoordinate,
    InvalidRadius,
    IncompleteTerminalSet,
    DigestUnavailable,
    HashMismatch,
}

/// Read and hydrate only the latest active durable generation.
pub fn load_current_native_terminal_config<R, P>(
    reader: &mut R,
    now: NativeTerminalConfigInstant,
    policy: NativeTerminalConfigLoadPolicy<'_>,
    ports: &P,
) -> Result<LoadedNativeTerminalConfig, NativeTerminalConfigLoadError<R::Error>>
where
    R: NativeTerminalConfigReader,
    P: StoredTerminalRegionJsonPort + NativeConfigurationPorts,
{
    let query = CurrentNativeTerminalConfigQuery {
        activated_at_lte: now,
        order: NativeTerminalConfigOrder::ConfigGenerationDescending,
    };
    let row = reader
        .find_latest_active(query)
        .map_err(NativeTerminalConfigLoadError::Read)?
        .ok_or(NativeTerminalConfigLoadError::MissingDurableConfig)?;
    hydrate_stored_native_terminal_config(row, policy, ports)
}

/// Load one exact historical generation inside the caller's current transaction.
pub fn load_native_terminal_config_generation<R, P>(
    reader: &mut R,
    config_generation: f64,
    transaction: &mut R::Transaction,
    policy: NativeTerminalConfigLoadPolicy<'_>,
    ports: &P,
) -> Result<LoadedNativeTerminalConfig, NativeTerminalConfigLoadError<R::Error>>
where
    R: NativeTerminalConfigGenerationReader,
    P: StoredTerminalRegionJsonPort + NativeConfigurationPorts,
{
    let generation = normalize_generation(StoredNativeTerminalConfigGeneration::Number(
        config_generation,
    ))
    .ok_or(NativeTerminalConfigLoadError::InvalidGeneration)?;
    let row = reader
        .find_by_primary_generation(generation, transaction)
        .map_err(NativeTerminalConfigLoadError::Read)?
        .ok_or(NativeTerminalConfigLoadError::MissingDurableConfig)?;
    hydrate_stored_native_terminal_config(row, policy, ports)
}

/// Revalidate exact stored bytes without runtime regeneration or history writes.
fn hydrate_stored_native_terminal_config<E, P>(
    row: StoredNativeTerminalConfigRow,
    policy: NativeTerminalConfigLoadPolicy<'_>,
    ports: &P,
) -> Result<LoadedNativeTerminalConfig, NativeTerminalConfigLoadError<E>>
where
    P: StoredTerminalRegionJsonPort + NativeConfigurationPorts,
{
    let config_generation = normalize_generation(row.config_generation)
        .ok_or(NativeTerminalConfigLoadError::InvalidGeneration)?;
    // reject incompatible durable schemas before observing stored JSON
    if row.schema_version != AUTOMATIC_CHECKIN_SCHEMA_VERSION {
        return Err(NativeTerminalConfigLoadError::StaleSchema);
    }
    let decoded = ports
        .parse_stored_terminal_regions(&row.region_json)
        .map_err(|_| NativeTerminalConfigLoadError::NoncanonicalRegionJson)?;
    // JSON arrays must contain at least one exact stored geometry record
    if decoded.is_empty() {
        return Err(NativeTerminalConfigLoadError::NoncanonicalRegionJson);
    }
    let regions = validate_stored_region_set(decoded, config_generation, policy)?;
    let canonical = canonical_automatic_terminal_region_bytes_v1(&regions);
    // byte-for-byte storage equality rejects whitespace, key-order and row-order drift
    if canonical.as_slice() != row.region_json.as_bytes() {
        return Err(NativeTerminalConfigLoadError::NoncanonicalRegionJson);
    }
    let digest = ports
        .sha256(&canonical)
        .map_err(|_| NativeTerminalConfigLoadError::DigestUnavailable)?;
    let computed_hash = lower_hex_digest(digest);
    // compare the lowercase digest string exactly, including its representation
    if computed_hash != row.content_hash {
        return Err(NativeTerminalConfigLoadError::HashMismatch);
    }
    Ok(LoadedNativeTerminalConfig {
        activated_at: row.activated_at,
        config_generation,
        content_hash: row.content_hash,
        generated_at: row.generated_at,
        region_json: row.region_json,
        regions,
        retain_until: row.retain_until,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    })
}

/// Enforce source error order, complete inventory and canonical UTF-8 ordering.
fn validate_stored_region_set<E>(
    decoded: Vec<DecodedStoredTerminalRegion>,
    config_generation: u64,
    policy: NativeTerminalConfigLoadPolicy<'_>,
) -> Result<Vec<AutomaticTerminalRegion<'static>>, NativeTerminalConfigLoadError<E>> {
    // platform budgets precede per-region geometry validation
    if decoded.len() > policy.android_region_budget || decoded.len() > policy.ios_region_budget {
        return Err(NativeTerminalConfigLoadError::OverPlatformBudget);
    }
    let mut terminal_ids = HashSet::with_capacity(decoded.len());
    // validate duplicates before geometry exactly as the source loop does
    for region in &decoded {
        if !terminal_ids.insert(region.terminal_id.as_str()) {
            return Err(NativeTerminalConfigLoadError::DuplicateTerminal);
        }
        // coordinates must be integral and inside the exact scaled ranges
        if !integral_in_range(region.latitude_e7, -900_000_000.0, 900_000_000.0)
            || !integral_in_range(region.longitude_e7, -1_800_000_000.0, 1_800_000_000.0)
        {
            return Err(NativeTerminalConfigLoadError::InvalidCoordinate);
        }
        // the service first classifies nonpositive or unsafe values as radius failures
        if !safe_positive_integer(region.radius_millimeters) {
            return Err(NativeTerminalConfigLoadError::InvalidRadius);
        }
    }
    // exact set cardinality rejects missing canonical terminals before sorting
    if terminal_ids.len() != policy.expected_terminal_ids.len() {
        return Err(NativeTerminalConfigLoadError::IncompleteTerminalSet);
    }
    // reject every unexpected identifier against the canonical inventory
    for terminal_id in &terminal_ids {
        if !policy.expected_terminal_ids.contains(terminal_id) {
            return Err(NativeTerminalConfigLoadError::IncompleteTerminalSet);
        }
    }
    drop(terminal_ids);

    let mut regions = Vec::with_capacity(decoded.len());
    // convert only values representable by the shared canonical region type
    for region in decoded {
        if region.radius_millimeters > UINT32_MAX {
            return Err(NativeTerminalConfigLoadError::NoncanonicalRegionJson);
        }
        regions.push(AutomaticTerminalRegion {
            config_generation,
            latitude_e7: region.latitude_e7 as i32,
            longitude_e7: region.longitude_e7 as i32,
            radius_millimeters: region.radius_millimeters as u32,
            terminal_id: Cow::Owned(region.terminal_id),
        });
    }
    regions.sort_by(|left, right| {
        left.terminal_id
            .as_bytes()
            .cmp(right.terminal_id.as_bytes())
    });
    Ok(regions)
}

/// Normalize only canonical decimal bigint text or an exact positive safe number.
fn normalize_generation(value: StoredNativeTerminalConfigGeneration) -> Option<u64> {
    let generation = match value {
        StoredNativeTerminalConfigGeneration::Number(value) => {
            // Number-backed rows must remain exact positive safe integers
            if !value.is_finite()
                || value.fract() != 0.0
                || !(1.0..=JAVASCRIPT_MAX_SAFE_INTEGER as f64).contains(&value)
            {
                return None;
            }
            value as u64
        }
        StoredNativeTerminalConfigGeneration::Decimal(value) => {
            // bigint adapters emit unsigned canonical decimal digits only
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            value.parse().ok()?
        }
    };
    (generation > 0 && generation <= JAVASCRIPT_MAX_SAFE_INTEGER).then_some(generation)
}

/// Match JavaScript's safe positive integer predicate.
fn safe_positive_integer(value: f64) -> bool {
    value.is_finite()
        && value.fract() == 0.0
        && (1.0..=JAVASCRIPT_MAX_SAFE_INTEGER as f64).contains(&value)
}

/// Match one integral coordinate inside an inclusive finite range.
fn integral_in_range(value: f64, minimum: f64, maximum: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && (minimum..=maximum).contains(&value)
}

/// Validate the shared identifier constraints for the caller-owned canonical inventory.
fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IDENTIFIER_BYTES
        && !value
            .chars()
            .any(|character| character <= '\u{1f}' || character == '\u{7f}')
}

/// Encode a cryptographic digest with the source's exact lowercase representation.
fn lower_hex_digest(digest: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    // append both lowercase nibbles for every digest byte
    for byte in digest {
        output.push(HEX[usize::from(byte >> 4)] as char);
        output.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    output
}

#[cfg(test)]
#[path = "native_terminal_config_loader_tests.rs"]
mod tests;
