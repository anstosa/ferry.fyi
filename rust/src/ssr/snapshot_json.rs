//! Source-projected outer snapshot validation before fixture renderer IPC.
//!
//! This dependency-free scanner proves the explicit outer schema and every
//! current public source payload shape. It is not the approved production JSON
//! implementation; the retained Node validator owns all unselected branches.

use super::document_cache::HostProfile;
use super::protocol::{
    SSR_RENDERER_MAX_FRAME_BYTES, maximum_render_input_bytes, validate_correlation_id,
};
use super::query_policy::{NormalizedQueryValue, PublicQueryName, public_query_cache_key};
use super::route_match::{FixedMetadata, IndexabilityPolicy, PublicSsrSourceKey, RouteDefinition};

#[path = "snapshot_scalars.rs"]
pub mod scalars;
use super::snapshot_identity::{
    NormalizedQueryKey, NotFoundSnapshotIdentity, RouteParamsJson, SnapshotIdentity,
};
use std::borrow::Cow;

pub use crate::contract::generated_ads::AdCampaignCreative;

include!("snapshot_schema_projection.rs");

const MAX_JSON_DEPTH: usize = 128;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const MAX_JAVASCRIPT_DATE_MILLIS: i64 = 8_640_000_000_000_000;
const SEO_DEFAULT_DESCRIPTION: &str = "Find Washington State Ferries schedules, WSF wait reports, terminal cameras, fares, service alerts and vehicle-capacity forecasts for your trip.";
const SEO_DEFAULT_TITLE: &str = "Washington State Ferries Schedules & Wait Reports - Ferry FYI";

/// Sanitized failure classes from the pre-IPC outer-schema boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SnapshotJsonError {
    ByteLimit,
    ForbiddenField,
    InvalidCorrelationId,
    InvalidJson,
    InvalidRenderInput,
    InvalidRoutePolicy,
    InvalidSourceSchema,
    InvalidSnapshotShape,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SnapshotIndexability {
    Indexable,
    NoIndex,
}

/// Identity fields derived from the same JSON bytes sent to the renderer.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidatedSnapshotIdentity {
    ad: Option<ValidatedAdSnapshot>,
    cacheable: bool,
    canonical_host: HostProfile,
    canonical_path: String,
    host_profile: HostProfile,
    indexability: SnapshotIndexability,
    metadata_description: String,
    metadata_title: String,
    leaderboard_policy: LeaderboardRouteProjection,
    query_key: String,
    query_has_date: bool,
    route_id: String,
    route_param_key_count: usize,
    route_params_json: String,
    route_terminal_id: Option<String>,
    route_vessel_id: Option<String>,
    source_keys: Vec<PublicSsrSourceKey>,
}

/// Keep validated structural identity attached to the exact immutable snapshot bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedValidatedSnapshot {
    json: Vec<u8>,
    identity: ValidatedSnapshotIdentity,
}

impl OwnedValidatedSnapshot {
    /// Validate once before transferring the original owned allocation.
    pub fn from_json(json: Vec<u8>) -> Result<Self, SnapshotJsonError> {
        let identity = validate_snapshot_json(&json)?;
        Ok(Self { json, identity })
    }

    /// Borrow the identical bytes already validated by the Rust scanner.
    pub fn json(&self) -> &[u8] {
        &self.json
    }

    /// Borrow the identity derived from these exact immutable bytes.
    pub(super) const fn identity(&self) -> &ValidatedSnapshotIdentity {
        &self.identity
    }

    /// Release the bytes without letting a caller reuse their validation proof.
    pub fn into_json(self) -> Vec<u8> {
        self.json
    }

    /// Move both components together into the render admission boundary.
    pub fn into_parts(self) -> (Vec<u8>, ValidatedSnapshotIdentity) {
        (self.json, self.identity)
    }
}

impl ValidatedSnapshotIdentity {
    /// Compare the snapshot with the independently selected authoritative ad state.
    pub fn ad(&self) -> Option<&ValidatedAdSnapshot> {
        self.ad.as_ref()
    }

    /// Match the Node runtime's documented source-outcome decision without rescanning.
    pub fn is_cacheable(&self) -> bool {
        self.cacheable
    }

    /// Borrows the checked wire fields for normal route identity validation.
    pub fn as_snapshot_identity(&self) -> SnapshotIdentity<'_> {
        SnapshotIdentity {
            canonical_host: self.canonical_host,
            host_profile: self.host_profile,
            canonical_path: &self.canonical_path,
            route_id: &self.route_id,
            query_key: NormalizedQueryKey(&self.query_key),
            route_params_json: RouteParamsJson(&self.route_params_json),
        }
    }

    /// Borrows the checked wire fields for request-neutral 404 validation.
    pub fn as_not_found_identity(&self) -> NotFoundSnapshotIdentity<'_> {
        NotFoundSnapshotIdentity {
            canonical_host: self.canonical_host,
            host_profile: self.host_profile,
            canonical_path: &self.canonical_path,
            route_id: &self.route_id,
            query_key: NormalizedQueryKey(&self.query_key),
            route_param_key_count: self.route_param_key_count,
        }
    }
}

/// The public ad value from the same validated bytes that can reach Node.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidatedAdSnapshot {
    pub placement_key: String,
    pub creative: Option<AdCampaignCreative>,
}

/// Enforces route-owned source groups, indexing policy, and fixed metadata.
pub fn validate_route_snapshot(
    route: &RouteDefinition,
    snapshot: &ValidatedSnapshotIdentity,
) -> Result<(), SnapshotJsonError> {
    // exact source membership rejects both missing and unreviewed source groups
    if snapshot.source_keys.len() != route.required_sources.len()
        || snapshot
            .source_keys
            .iter()
            .any(|source| !route.required_sources.contains(source))
    {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    let fixed_metadata = match snapshot.canonical_host {
        HostProfile::FerryFyi => route.ferry_metadata,
        HostProfile::HowManyBoatsToday => route.status_metadata,
    };
    // the status host admits only a route with its source-generated fixed profile
    if snapshot.canonical_host == HostProfile::HowManyBoatsToday && fixed_metadata.is_none() {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    // compare source-independent title, description, and canonical path exactly
    if let Some(expected) = fixed_metadata {
        validate_fixed_metadata(expected, snapshot)?;
    }
    let expected_indexability = match route.indexability_policy {
        IndexabilityPolicy::Noindex => Some(SnapshotIndexability::NoIndex),
        IndexabilityPolicy::SeoAndPublicLeaderboards => {
            validate_leaderboard_route_policy(route, snapshot)?;
            None
        }
        IndexabilityPolicy::Seo => fixed_metadata.map_or_else(
            || {
                Some(if snapshot.query_has_date {
                    SnapshotIndexability::NoIndex
                } else {
                    SnapshotIndexability::Indexable
                })
            },
            |metadata| {
                Some(if metadata.indexable {
                    SnapshotIndexability::Indexable
                } else {
                    SnapshotIndexability::NoIndex
                })
            },
        ),
    };
    // conditional public leaderboard indexing is the only policy with two valid results
    if expected_indexability.is_some_and(|expected| snapshot.indexability != expected) {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    Ok(())
}

/// Compares one generated data-independent metadata profile.
fn validate_fixed_metadata(
    expected: FixedMetadata,
    snapshot: &ValidatedSnapshotIdentity,
) -> Result<(), SnapshotJsonError> {
    // every fixed metadata field comes from the canonical TypeScript SEO owner
    if snapshot.canonical_path != expected.canonical_path
        || snapshot.metadata_description != expected.description
        || snapshot.metadata_title != expected.title
    {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    Ok(())
}

/// Enforces the leaderboard loader's source-dependent publication and SEO rules.
fn validate_leaderboard_route_policy(
    route: &RouteDefinition,
    snapshot: &ValidatedSnapshotIdentity,
) -> Result<(), SnapshotJsonError> {
    let policy = &snapshot.leaderboard_policy;
    // the loader always publishes a fresh feature value before leaderboard sources
    if policy.features_outcome != Some(SourceOutcome::Value) {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    let enabled = policy
        .leaderboards_enabled
        .ok_or(SnapshotJsonError::InvalidRoutePolicy)?;
    // select the one source family owned by this leaderboard route
    let target_outcome = if route.id == "leaderboards" {
        policy.leaderboard_index_outcome
    } else if matches!(route.id, "leaderboards-terminal" | "leaderboards-vessel") {
        policy.leaderboard_outcome
    } else {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    };
    // a disabled global feature produces only exact empty data and noindex metadata
    if !enabled {
        if snapshot.indexability != SnapshotIndexability::NoIndex
            || policy.notices_outcome != Some(SourceOutcome::Empty)
            || target_outcome != Some(SourceOutcome::Empty)
        {
            return Err(SnapshotJsonError::InvalidRoutePolicy);
        }
        // detail routes fall back to the generic dynamic-path SEO profile when disabled
        if route.id != "leaderboards"
            && (snapshot.metadata_title != SEO_DEFAULT_TITLE
                || snapshot.metadata_description != SEO_DEFAULT_DESCRIPTION)
        {
            return Err(SnapshotJsonError::InvalidRoutePolicy);
        }
        return Ok(());
    }
    // enabled leaderboards publish content notices as either value or canonical empty
    if !matches!(
        policy.notices_outcome,
        Some(SourceOutcome::Value | SourceOutcome::Empty)
    ) {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    // the index may be empty when both public terminal and vessel directories are empty
    if route.id == "leaderboards" {
        if !matches!(
            target_outcome,
            Some(SourceOutcome::Value | SourceOutcome::Empty)
        ) {
            return Err(SnapshotJsonError::InvalidRoutePolicy);
        }
        return Ok(());
    }
    // enabled detail routes always publish one resolved leaderboard value
    if target_outcome != Some(SourceOutcome::Value) {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    let leaderboard = policy
        .leaderboard
        .as_ref()
        .ok_or(SnapshotJsonError::InvalidRoutePolicy)?;
    validate_leaderboard_detail_metadata(route.id, snapshot, leaderboard)
}

/// Compares one resolved leaderboard entity with its route and generated SEO copy.
fn validate_leaderboard_detail_metadata(
    route_id: &str,
    snapshot: &ValidatedSnapshotIdentity,
    leaderboard: &LeaderboardPayloadProjection,
) -> Result<(), SnapshotJsonError> {
    // select the canonical entity kind and generated SEO template for the route
    let (expected_id, expected_kind, title, description) = if route_id == "leaderboards-terminal" {
        let expected_id = snapshot
            .route_terminal_id
            .as_deref()
            .ok_or(SnapshotJsonError::InvalidRoutePolicy)?;
        (
            expected_id,
            "terminal",
            format!(
                "{} Terminal Leaderboard - Ferry FYI",
                leaderboard.entity.label
            ),
            format!(
                "View public all-time, monthly, and weekly Ferry FYI rankings from eligible foreground check-ins at the {} Washington State Ferries terminal.",
                leaderboard.entity.label
            ),
        )
    } else if route_id == "leaderboards-vessel" {
        let expected_id = snapshot
            .route_vessel_id
            .as_deref()
            .ok_or(SnapshotJsonError::InvalidRoutePolicy)?;
        (
            expected_id,
            "vessel",
            format!(
                "{} Vessel Leaderboard - Ferry FYI",
                leaderboard.entity.label
            ),
            format!(
                "See the public Ferry FYI information page for WSF vessel {}; vessel check-ins and leaderboard rankings are not currently available.",
                leaderboard.entity.label
            ),
        )
    } else {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    };
    // entity identity and metadata are generated from the same resolved directory record
    if leaderboard.entity.id != expected_id
        || leaderboard.entity_id != expected_id
        || leaderboard.entity.kind != expected_kind
        || snapshot.metadata_title != title
        || snapshot.metadata_description != description
    {
        return Err(SnapshotJsonError::InvalidRoutePolicy);
    }
    Ok(())
}

/// Validates bounded renderer JSON and derives snapshot identity from those bytes.
pub fn validate_render_input_json(
    correlation_id: &str,
    input: &[u8],
) -> Result<ValidatedSnapshotIdentity, SnapshotJsonError> {
    validate_correlation_id(correlation_id).map_err(|_| SnapshotJsonError::InvalidCorrelationId)?;
    // reject the complete future request frame before syntax work or copying
    if input.is_empty() || input.len() > maximum_render_input_bytes(correlation_id.len()) {
        return Err(SnapshotJsonError::ByteLimit);
    }
    // byte-oriented scanning requires a valid UTF-8 document
    if std::str::from_utf8(input).is_err() {
        return Err(SnapshotJsonError::InvalidJson);
    }
    let mut cursor = JsonCursor::new(input);
    cursor.skip_whitespace();
    let identity = cursor.parse_render_input()?;
    cursor.skip_whitespace();
    // one renderer request cannot carry trailing JSON or non-whitespace bytes
    if !cursor.is_finished() {
        return Err(SnapshotJsonError::InvalidJson);
    }
    Ok(identity)
}

/// Validate loader-owned snapshot bytes without giving the loader the render envelope.
pub fn validate_snapshot_json(
    input: &[u8],
) -> Result<ValidatedSnapshotIdentity, SnapshotJsonError> {
    if input.is_empty() || input.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(SnapshotJsonError::ByteLimit);
    }
    // the original byte-oriented shape scanner requires a valid UTF-8 document
    if std::str::from_utf8(input).is_err() {
        return Err(SnapshotJsonError::InvalidJson);
    }
    let mut reader = JsonCursor::new(input);
    let identity = reader.parse_snapshot()?;
    reader.skip_whitespace();
    // a complete second value cannot become part of the constructed render request
    if !reader.is_finished() {
        return Err(SnapshotJsonError::InvalidJson);
    }
    Ok(identity)
}

/// Safe errors from the renderer-to-HTTP document boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderOutputError {
    ByteLimit,
    InvalidResult,
}

/// Decode only the canonical renderer result rather than exposing any other child bytes.
pub fn decode_render_output(input: &[u8]) -> Result<Cow<'_, str>, RenderOutputError> {
    // the transport imposes the same upper bound on the containing frame
    if input.is_empty() || input.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(RenderOutputError::ByteLimit);
    }
    decode_canonical_result(input).map_err(|_| RenderOutputError::InvalidResult)
}

/// Mirror the Node worker's exact html/mode return order and shape.
fn decode_canonical_result(input: &[u8]) -> Result<Cow<'_, str>, SnapshotJsonError> {
    let mut cursor = JsonCursor::new(input);
    cursor.expect(b'{')?;
    cursor.parse_exact_string("html")?;
    cursor.expect(b':')?;
    let html = cursor.parse_string()?;
    cursor.expect(b',')?;
    cursor.parse_exact_string("mode")?;
    cursor.expect(b':')?;
    cursor.parse_exact_string("snapshot")?;
    cursor.expect(b'}')?;
    cursor.skip_whitespace();
    // tolerate insignificant whitespace but no extension fields or extra messages
    if !cursor.is_finished() {
        return Err(SnapshotJsonError::InvalidJson);
    }
    // borrow literal markup; escaped code units use the same UTF-8 conversion as Node send
    if html.raw.contains(&b'\\') {
        return html.decoded_with(UnicodeOutput::NodeUtf8).map(Cow::Owned);
    }
    let literal = std::str::from_utf8(html.raw).map_err(|_| SnapshotJsonError::InvalidJson)?;
    Ok(Cow::Borrowed(literal))
}

#[derive(Clone, Copy)]
struct JsonString<'a> {
    raw: &'a [u8],
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum UnicodeOutput {
    Strict,
    NodeUtf8,
}

impl JsonString<'_> {
    /// Compares a decoded JSON string with one canonical ASCII schema token.
    fn equals_ascii(self, expected: &str) -> bool {
        // ordinary unescaped schema keys compare borrowed bytes without allocating
        if !self.raw.contains(&b'\\') {
            return expected.is_ascii() && self.raw == expected.as_bytes();
        }
        self.decoded_ascii().is_ok_and(|value| value == expected)
    }

    /// Decodes the ASCII subset used by all route and schema identity fields.
    fn decoded_ascii(self) -> Result<String, SnapshotJsonError> {
        let mut decoded = String::with_capacity(self.raw.len());
        let mut offset = 0;
        // consume one plain byte or one complete JSON escape per iteration
        while offset < self.raw.len() {
            let byte = self.raw[offset];
            // direct identity bytes must remain canonical ASCII
            if byte != b'\\' {
                if !byte.is_ascii() {
                    return Err(SnapshotJsonError::InvalidSnapshotShape);
                }
                decoded.push(char::from(byte));
                offset += 1;
                continue;
            }
            offset += 1;
            let escaped = *self.raw.get(offset).ok_or(SnapshotJsonError::InvalidJson)?;
            // decode fixed-width Unicode escapes only when they remain ASCII
            if escaped == b'u' {
                let digits = self
                    .raw
                    .get(offset + 1..offset + 5)
                    .ok_or(SnapshotJsonError::InvalidJson)?;
                let code = parse_hex_quad(digits).ok_or(SnapshotJsonError::InvalidJson)?;
                if code > 0x7f {
                    return Err(SnapshotJsonError::InvalidSnapshotShape);
                }
                decoded.push(char::from(code as u8));
                offset += 5;
                continue;
            }
            let value = match escaped {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{0008}',
                b'f' => '\u{000c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                _ => return Err(SnapshotJsonError::InvalidJson),
            };
            decoded.push(value);
            offset += 1;
        }
        Ok(decoded)
    }

    /// Decodes one complete JSON string including Unicode surrogate pairs.
    fn decoded(self) -> Result<String, SnapshotJsonError> {
        self.decoded_with(UnicodeOutput::Strict)
    }

    /// Preserve strict identities while matching Node's UTF-8 rendering of HTML strings.
    fn decoded_with(self, output: UnicodeOutput) -> Result<String, SnapshotJsonError> {
        let mut decoded = String::with_capacity(self.raw.len());
        let mut offset = 0;
        let mut plain_start = 0;
        // consume every escape while copying plain UTF-8 spans in batches
        while offset < self.raw.len() {
            // defer unescaped UTF-8 until the next escape boundary
            if self.raw[offset] != b'\\' {
                offset += 1;
                continue;
            }
            decoded.push_str(
                std::str::from_utf8(&self.raw[plain_start..offset])
                    .map_err(|_| SnapshotJsonError::InvalidJson)?,
            );
            offset += 1;
            let escaped = *self.raw.get(offset).ok_or(SnapshotJsonError::InvalidJson)?;
            // combine UTF-16 surrogate pairs exactly as JSON.parse does
            if escaped == b'u' {
                let digits = self
                    .raw
                    .get(offset + 1..offset + 5)
                    .ok_or(SnapshotJsonError::InvalidJson)?;
                let code = parse_hex_quad(digits).ok_or(SnapshotJsonError::InvalidJson)?;
                offset += 5;
                let scalar = if (0xd800..=0xdbff).contains(&code) {
                    // consume a second escape only when it completes a scalar
                    let low = self
                        .raw
                        .get(offset..offset + 6)
                        .filter(|sequence| sequence.starts_with(b"\\u"))
                        .and_then(|sequence| parse_hex_quad(&sequence[2..]))
                        .filter(|low| (0xdc00..=0xdfff).contains(low));
                    if let Some(low) = low {
                        offset += 6;
                        0x1_0000 + ((u32::from(code) - 0xd800) << 10) + (u32::from(low) - 0xdc00)
                    } else if output == UnicodeOutput::NodeUtf8 {
                        u32::from(char::REPLACEMENT_CHARACTER)
                    } else {
                        return Err(SnapshotJsonError::InvalidJson);
                    }
                } else if (0xdc00..=0xdfff).contains(&code) {
                    // the Node response normalizes isolated units without relaxing identities
                    if output != UnicodeOutput::NodeUtf8 {
                        return Err(SnapshotJsonError::InvalidJson);
                    }
                    u32::from(char::REPLACEMENT_CHARACTER)
                } else {
                    u32::from(code)
                };
                decoded.push(char::from_u32(scalar).ok_or(SnapshotJsonError::InvalidJson)?);
                plain_start = offset;
                continue;
            }
            let value = match escaped {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{0008}',
                b'f' => '\u{000c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                _ => return Err(SnapshotJsonError::InvalidJson),
            };
            decoded.push(value);
            offset += 1;
            plain_start = offset;
        }
        decoded.push_str(
            std::str::from_utf8(&self.raw[plain_start..])
                .map_err(|_| SnapshotJsonError::InvalidJson)?,
        );
        Ok(decoded)
    }
}

/// Parses four hexadecimal bytes without locale or allocation.
fn parse_hex_quad(input: &[u8]) -> Option<u16> {
    let mut result = 0_u16;
    // fold each reviewed hexadecimal nibble into the code unit
    for byte in input {
        let value = match byte {
            b'0'..=b'9' => u16::from(*byte - b'0'),
            b'a'..=b'f' => u16::from(*byte - b'a' + 10),
            b'A'..=b'F' => u16::from(*byte - b'A' + 10),
            _ => return None,
        };
        result = (result << 4) | value;
    }
    Some(result)
}

/// Marks one exact-object field and rejects duplicate JSON keys.
fn mark_field(seen: &mut u16, bit: u16) -> Result<(), SnapshotJsonError> {
    // duplicate keys cannot be emitted by the canonical serializer
    if *seen & bit != 0 {
        return Err(SnapshotJsonError::InvalidSnapshotShape);
    }
    *seen |= bit;
    Ok(())
}

/// Marks one exact selected-source field with a source-specific failure class.
fn mark_source_field(seen: &mut u16, bit: u16) -> Result<(), SnapshotJsonError> {
    // duplicate source or payload keys cannot be emitted by JSON.stringify
    if *seen & bit != 0 {
        return Err(SnapshotJsonError::InvalidSourceSchema);
    }
    *seen |= bit;
    Ok(())
}

/// Requires one exact selected-source keyset with no optional extras.
fn require_source_fields(seen: u16, required: u16) -> Result<(), SnapshotJsonError> {
    // exact schema objects reject both missing and unreviewed fields
    if seen != required {
        return Err(SnapshotJsonError::InvalidSourceSchema);
    }
    Ok(())
}

/// Requires every mandatory bit while permitting only already-dispatched optional fields.
fn require_source_required_fields(seen: u16, required: u16) -> Result<(), SnapshotJsonError> {
    // dispatchers reject unknown fields, so only missing mandatory bits remain possible
    if seen & required != required {
        return Err(SnapshotJsonError::InvalidSourceSchema);
    }
    Ok(())
}

/// Validates Luxon's deterministic explicit-date, fixed-offset ISO subset.
fn is_iso_timestamp(value: &str) -> bool {
    let bytes = value.as_bytes();
    // require a date rather than Luxon's current-day time-only interpretation
    let Some(separator) = bytes.iter().position(|byte| matches!(byte, b'T' | b't')) else {
        return false;
    };
    let Some(date_days) = parse_explicit_iso_date(&bytes[..separator]) else {
        return false;
    };
    let Some((time, _offset_minutes)) =
        split_explicit_fixed_offset(&bytes[separator.saturating_add(1)..])
    else {
        return false;
    };
    let Some(time_millis) = parse_iso_time_millis(time) else {
        return false;
    };
    let local_millis = date_days
        .checked_mul(86_400_000)
        .and_then(|date| date.checked_add(time_millis));
    // Luxon validates the local civil coordinate before applying its fixed offset
    local_millis.is_some_and(|millis| millis.abs() <= MAX_JAVASCRIPT_DATE_MILLIS)
}

/// Parses Luxon's calendar, ordinal, and ISO-week date alternatives.
fn parse_explicit_iso_date(value: &[u8]) -> Option<i64> {
    // week dates are unambiguous because Luxon requires an uppercase W
    if value.contains(&b'W') {
        return parse_iso_week_date(value);
    }
    // calendar dates take priority over ordinal dates in Luxon's parser
    if let Some(days) = parse_iso_calendar_date(value) {
        return Some(days);
    }
    parse_iso_ordinal_date(value)
}

/// Parses one reduced, basic, extended, or six-digit ISO calendar date.
fn parse_iso_calendar_date(value: &[u8]) -> Option<i64> {
    // read the canonical four or signed six digit year
    let (year, mut offset) = if matches!(value.first(), Some(b'+' | b'-')) {
        let absolute = parse_decimal_digits(value.get(1..7)?)? as i64;
        // apply the expanded year sign without changing negative zero
        let signed = if value.first() == Some(&b'-') {
            -absolute
        } else {
            absolute
        };
        (signed, 7)
    } else {
        (parse_decimal_digits(value.get(..4)?)? as i64, 4)
    };
    // a year alone defaults to the first day of January
    if offset == value.len() {
        return Some(days_from_civil(year, 1, 1));
    }
    // Luxon independently permits the month separator in basic or extended form
    if value.get(offset) == Some(&b'-') {
        offset += 1;
    }
    let month = parse_two_digits(value.get(offset..offset + 2)?)?;
    offset += 2;
    // a year-month defaults to its first calendar day
    if offset == value.len() {
        return valid_calendar_date(year, month, 1);
    }
    // Luxon also independently permits the day separator
    if value.get(offset) == Some(&b'-') {
        offset += 1;
    }
    let day = parse_two_digits(value.get(offset..offset + 2)?)?;
    offset += 2;
    // trailing bytes cannot belong to a calendar date
    if offset != value.len() {
        return None;
    }
    valid_calendar_date(year, month, day)
}

/// Parses one four-digit ISO ordinal date.
fn parse_iso_ordinal_date(value: &[u8]) -> Option<i64> {
    let year = parse_decimal_digits(value.get(..4)?)? as i64;
    // skip the independently optional ordinal separator
    let offset = if value.get(4) == Some(&b'-') { 5 } else { 4 };
    let ordinal = parse_decimal_digits(value.get(offset..)?)?;
    // ordinal syntax requires exactly three digits
    if value.len() != offset + 3 {
        return None;
    }
    // select the leap-aware ordinal bound
    let maximum = if is_gregorian_leap_year(year) {
        366
    } else {
        365
    };
    // ordinal zero and dates beyond the current year are invalid
    if ordinal == 0 || ordinal > maximum {
        return None;
    }
    Some(days_from_civil(year, 1, 1) + i64::from(ordinal - 1))
}

/// Parses one four-digit ISO week date and its optional weekday.
fn parse_iso_week_date(value: &[u8]) -> Option<i64> {
    let year = parse_decimal_digits(value.get(..4)?)? as i64;
    let mut offset = 4;
    // the separator before W is independently optional
    if value.get(offset) == Some(&b'-') {
        offset += 1;
    }
    // lowercase w is not part of Luxon's ISO grammar
    if value.get(offset) != Some(&b'W') {
        return None;
    }
    offset += 1;
    let week = parse_two_digits(value.get(offset..offset + 2)?)?;
    offset += 2;
    // an omitted weekday defaults to Monday
    if offset == value.len() {
        return iso_week_date_days(year, week, 1);
    }
    // the separator before weekday is independently optional
    if value.get(offset) == Some(&b'-') {
        offset += 1;
    }
    let weekday = value.get(offset).and_then(|byte| byte.checked_sub(b'0'))?;
    offset += 1;
    // week dates carry exactly one weekday digit
    if offset != value.len() {
        return None;
    }
    iso_week_date_days(year, week, u32::from(weekday))
}

/// Converts a validated ISO week coordinate to epoch days.
fn iso_week_date_days(year: i64, week: u32, weekday: u32) -> Option<i64> {
    // Luxon accepts only real weeks and weekdays for that week-year
    if week == 0 || week > iso_weeks_in_year(year) || !(1..=7).contains(&weekday) {
        return None;
    }
    let january_fourth = days_from_civil(year, 1, 4);
    let january_fourth_weekday = iso_weekday(january_fourth);
    Some(
        january_fourth - i64::from(january_fourth_weekday - 1)
            + i64::from(week - 1) * 7
            + i64::from(weekday - 1),
    )
}

/// Returns the real ISO week count for one Gregorian year.
fn iso_weeks_in_year(year: i64) -> u32 {
    let january_first = iso_weekday(days_from_civil(year, 1, 1));
    // Thursday starts, plus Wednesday starts in leap years, have week 53
    if january_first == 4 || (january_first == 3 && is_gregorian_leap_year(year)) {
        53
    } else {
        52
    }
}

/// Returns an ISO weekday where Monday is one and Sunday is seven.
fn iso_weekday(epoch_days: i64) -> u32 {
    u32::try_from((epoch_days + 3).rem_euclid(7) + 1).expect("weekday range")
}

/// Returns epoch days for one proleptic Gregorian calendar coordinate.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    // shift March to the first month for era arithmetic
    let adjusted_month = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Validates one calendar coordinate and returns its epoch day.
fn valid_calendar_date(year: i64, month: u32, day: u32) -> Option<i64> {
    // choose the Gregorian month length
    let maximum = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_gregorian_leap_year(year) => 29,
        2 => 28,
        _ => return None,
    };
    // calendar days are one-based and bounded by their month
    if day == 0 || day > maximum {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// Applies proleptic Gregorian leap-year rules to signed years.
fn is_gregorian_leap_year(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

/// Splits a Luxon fixed-offset suffix while rejecting named and system zones.
fn split_explicit_fixed_offset(value: &[u8]) -> Option<(&[u8], i64)> {
    // Z and z are Luxon's fixed zero-offset forms
    if matches!(value.last(), Some(b'Z' | b'z')) {
        return Some((&value[..value.len().checked_sub(1)?], 0));
    }
    let offset = value.iter().rposition(|byte| matches!(byte, b'+' | b'-'))?;
    let zone = value.get(offset + 1..)?;
    // accept Luxon's three numeric offset spellings without range normalization
    let (hours, minutes) = match zone.len() {
        2 => (parse_two_digits(zone)?, 0),
        4 => (
            parse_two_digits(zone.get(..2)?)?,
            parse_two_digits(zone.get(2..)?)?,
        ),
        5 if zone.get(2) == Some(&b':') => (
            parse_two_digits(zone.get(..2)?)?,
            parse_two_digits(zone.get(3..)?)?,
        ),
        _ => return None,
    };
    let magnitude = i64::from(hours) * 60 + i64::from(minutes);
    // apply the fixed offset sign after validating both numeric components
    let signed = if value.get(offset) == Some(&b'-') {
        -magnitude
    } else {
        magnitude
    };
    Some((&value[..offset], signed))
}

/// Parses Luxon's reduced, basic, extended, and fractional ISO time grammar.
fn parse_iso_time_millis(value: &[u8]) -> Option<i64> {
    let hours = parse_two_digits(value.get(..2)?)?;
    let mut offset = 2;
    let mut minutes = 0;
    let mut seconds = 0;
    let mut milliseconds = 0;
    // minutes are optional and may use basic or extended form
    if offset < value.len() {
        // consume the optional extended minute separator
        if value.get(offset) == Some(&b':') {
            offset += 1;
        }
        minutes = parse_two_digits(value.get(offset..offset + 2)?)?;
        offset += 2;
    }
    // seconds are optional after minutes and independently admit a colon
    if offset < value.len() {
        // consume the optional extended second separator
        if value.get(offset) == Some(&b':') {
            offset += 1;
        }
        seconds = parse_two_digits(value.get(offset..offset + 2)?)?;
        offset += 2;
    }
    // fractions are admitted only after seconds and Luxon caps them at 30 digits
    if offset < value.len() {
        // require Luxon's period or comma fraction marker
        if !matches!(value.get(offset), Some(b'.' | b',')) {
            return None;
        }
        offset += 1;
        let fraction = value.get(offset..)?;
        // require one to thirty decimal fraction digits
        if fraction.is_empty()
            || fraction.len() > 30
            || !fraction.iter().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let fraction = std::str::from_utf8(fraction).ok()?;
        let fraction = format!("0.{fraction}").parse::<f64>().ok()?;
        // Luxon floors the JavaScript double, including long-fraction rounding
        milliseconds = (fraction * 1_000.0).floor() as u32;
    }
    // Luxon allows 24:00 only when its parsed subunits remain zero
    if hours > 24
        || minutes > 59
        || seconds > 59
        || milliseconds > 999
        || (hours == 24 && (minutes != 0 || seconds != 0 || milliseconds != 0))
    {
        return None;
    }
    Some(
        i64::from(hours) * 3_600_000
            + i64::from(minutes) * 60_000
            + i64::from(seconds) * 1_000
            + i64::from(milliseconds),
    )
}

/// Validates one Gregorian YYYY-MM-DD calendar date.
fn is_iso_date(value: &[u8]) -> bool {
    // require the canonical four-two-two ASCII shape
    if value.len() != 10
        || value[4] != b'-'
        || value[7] != b'-'
        || !value
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return false;
    }
    let Some(year) = parse_decimal_digits(&value[..4]) else {
        return false;
    };
    let Some(month) = parse_two_digits(&value[5..7]) else {
        return false;
    };
    let Some(day) = parse_two_digits(&value[8..]) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// Parses exactly two ASCII decimal digits.
fn parse_two_digits(value: &[u8]) -> Option<u32> {
    // callers use this only after fixed-width checks
    if value.len() != 2 {
        return None;
    }
    parse_decimal_digits(value)
}

/// Parses one short nonempty ASCII decimal digit slice.
fn parse_decimal_digits(value: &[u8]) -> Option<u32> {
    let mut result = 0_u32;
    // fold each digit with checked arithmetic
    for byte in value {
        if !byte.is_ascii_digit() {
            return None;
        }
        result = result
            .checked_mul(10)?
            .checked_add(u32::from(*byte - b'0'))?;
    }
    (!value.is_empty()).then_some(result)
}

struct MetadataProjection {
    canonical_path: String,
    description: String,
    robots: String,
    title: String,
}

struct NormalizedUrlProjection {
    path: String,
    query: QueryProjection,
}

struct QueryProjection {
    cache_key: String,
    has_date: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SourceOutcome {
    Value,
    Empty,
    StaleUsable,
    AuthoritativelyUnavailable,
    TransientlyUnavailable,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct LeaderboardRouteProjection {
    features_outcome: Option<SourceOutcome>,
    leaderboards_enabled: Option<bool>,
    notices_outcome: Option<SourceOutcome>,
    leaderboard_index_outcome: Option<SourceOutcome>,
    leaderboard_outcome: Option<SourceOutcome>,
    leaderboard: Option<LeaderboardPayloadProjection>,
}

struct SourcesProjection {
    ad: Option<ValidatedAdSnapshot>,
    cacheable: bool,
    keys: Vec<PublicSsrSourceKey>,
    leaderboard: LeaderboardRouteProjection,
}

struct SourceEnvelopeProjection {
    outcome: SourceOutcome,
    payload: SelectedPayloadProjection,
}

enum SelectedPayloadProjection {
    None,
    Ad(ValidatedAdSnapshot),
    Features { leaderboards_enabled: bool },
    Leaderboard(LeaderboardPayloadProjection),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LeaderboardPayloadProjection {
    entity: LeaderboardEntityProjection,
    entity_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct LeaderboardEntityProjection {
    id: String,
    kind: String,
    label: String,
    canonical_order: bool,
}

impl LeaderboardEntityProjection {
    /// Reports the exact sentinel entity serialized by the canonical empty payload.
    fn is_canonical_empty(&self) -> bool {
        self.canonical_order && self.id.is_empty() && self.kind == "system" && self.label.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum NullableTimestamp {
    Iso,
    Null,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PayloadEmptiness {
    CanonicalEmpty,
    NonEmpty,
    Unsupported,
}

struct RouteParamsProjection {
    key_count: usize,
    json: String,
    terminal_id: Option<String>,
    vessel_id: Option<String>,
}

struct JsonCursor<'a> {
    input: &'a [u8],
    offset: usize,
}

impl<'a> JsonCursor<'a> {
    /// Starts a bounded JSON cursor at byte zero.
    const fn new(input: &'a [u8]) -> Self {
        Self { input, offset: 0 }
    }

    /// Reports whether the complete render input was consumed.
    fn is_finished(&self) -> bool {
        self.offset == self.input.len()
    }

    /// Returns the current byte without advancing.
    fn peek(&self) -> Option<u8> {
        self.input.get(self.offset).copied()
    }

    /// Consumes the four insignificant JSON whitespace bytes.
    fn skip_whitespace(&mut self) {
        // JSON permits exactly space, tab, carriage return, and line feed
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.offset += 1;
        }
    }

    /// Consumes one expected structural byte after insignificant whitespace.
    fn expect(&mut self, expected: u8) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // every specialized parser fails closed on another token
        if self.peek() != Some(expected) {
            return Err(SnapshotJsonError::InvalidJson);
        }
        self.offset += 1;
        Ok(())
    }

    /// Consume a comma only when another JSON member or array item follows.
    fn advance_separator(&mut self) -> Result<(), SnapshotJsonError> {
        self.offset += 1;
        let next = self.input[self.offset..]
            .iter()
            .copied()
            .find(|byte| !matches!(byte, b' ' | b'\n' | b'\r' | b'\t'));
        // bounding a validated object must not admit syntax Node would reject
        if matches!(next, None | Some(b'}' | b']')) {
            return Err(SnapshotJsonError::InvalidJson);
        }
        Ok(())
    }

    /// Parses the exact renderer input object and returns its snapshot projection.
    fn parse_render_input(&mut self) -> Result<ValidatedSnapshotIdentity, SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 7) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut snapshot = None;
        // consume every exact renderer input member
        loop {
            self.skip_whitespace();
            // the canonical seven-field input may close only after all fields
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("renderedAt") {
                mark_field(&mut seen, 1 << 0)?;
                self.parse_safe_integer()?;
            } else if key.equals_ascii("requestUrl") {
                mark_field(&mut seen, 1 << 1)?;
                self.parse_string()?;
            } else if key.equals_ascii("seoBaseUrl") {
                mark_field(&mut seen, 1 << 2)?;
                self.parse_string()?;
            } else if key.equals_ascii("seoHost") {
                mark_field(&mut seen, 1 << 3)?;
                self.parse_string()?;
            } else if key.equals_ascii("seoPathname") {
                mark_field(&mut seen, 1 << 4)?;
                self.parse_string()?;
            } else if key.equals_ascii("snapshot") {
                mark_field(&mut seen, 1 << 5)?;
                snapshot = Some(self.parse_snapshot()?);
            } else if key.equals_ascii("template") {
                mark_field(&mut seen, 1 << 6)?;
                self.parse_string()?;
            } else {
                return Err(SnapshotJsonError::InvalidRenderInput);
            }
            self.skip_whitespace();
            // a comma continues the exact object; a brace ends it
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        // missing renderer fields cannot reach the child process
        if seen != REQUIRED {
            return Err(SnapshotJsonError::InvalidRenderInput);
        }
        snapshot.ok_or(SnapshotJsonError::InvalidRenderInput)
    }

    /// Parses the canonical route-independent snapshot outer object.
    fn parse_snapshot(&mut self) -> Result<ValidatedSnapshotIdentity, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut canonical_host = None;
        let mut canonical_path = None;
        let mut host_profile = None;
        let mut indexability = None;
        let mut metadata = None;
        let mut normalized_url = None;
        let mut route_id = None;
        let mut route_params = None;
        let mut source_keys = None;
        // consume every exact public snapshot outer member
        loop {
            self.skip_whitespace();
            // a complete snapshot closes only after its required field set
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            // forbidden names are rejected at the first observed depth
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            self.expect(b':')?;
            if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[0]) {
                mark_field(&mut seen, 1 << 0)?;
                canonical_host = Some(self.parse_host_profile()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[1]) {
                mark_field(&mut seen, 1 << 1)?;
                canonical_path = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[2]) {
                mark_field(&mut seen, 1 << 2)?;
                host_profile = Some(self.parse_host_profile()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[3]) {
                mark_field(&mut seen, 1 << 3)?;
                indexability = Some(self.parse_indexability()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[4]) {
                mark_field(&mut seen, 1 << 4)?;
                metadata = Some(self.parse_metadata()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[5]) {
                mark_field(&mut seen, 1 << 5)?;
                normalized_url = Some(self.parse_normalized_url()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[6]) {
                mark_field(&mut seen, 1 << 6)?;
                self.parse_string()?;
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[7]) {
                mark_field(&mut seen, 1 << 7)?;
                route_id = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[8]) {
                mark_field(&mut seen, 1 << 8)?;
                route_params = Some(self.parse_route_params()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[9]) {
                mark_field(&mut seen, 1 << 9)?;
                source_keys = Some(self.parse_sources()?);
            } else if key.equals_ascii(PUBLIC_SSR_SNAPSHOT_FIELD_NAMES[10]) {
                mark_field(&mut seen, 1 << 10)?;
                self.parse_snapshot_version()?;
            } else {
                return Err(SnapshotJsonError::InvalidSnapshotShape);
            }
            self.skip_whitespace();
            // a comma continues the snapshot object; a brace ends it
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        // the outer snapshot schema is exact and carries no optional fields
        if seen != PUBLIC_SSR_SNAPSHOT_REQUIRED_MASK {
            return Err(SnapshotJsonError::InvalidSnapshotShape);
        }
        let canonical_host = canonical_host.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let canonical_path = canonical_path.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let host_profile = host_profile.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let indexability = indexability.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let metadata = metadata.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let normalized_url = normalized_url.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let route_id = route_id.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let route_params = route_params.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        let sources = source_keys.ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
        // reproduce the route-independent coherence checks from the canonical validator
        if canonical_host != host_profile
            || canonical_path != normalized_url.path
            || canonical_path != metadata.canonical_path
            || (indexability == SnapshotIndexability::Indexable)
                != (metadata.robots == "index,follow")
            || !matches!(metadata.robots.as_str(), "index,follow" | "noindex,follow")
        {
            return Err(SnapshotJsonError::InvalidSnapshotShape);
        }
        Ok(ValidatedSnapshotIdentity {
            ad: sources.ad,
            cacheable: sources.cacheable,
            canonical_host,
            canonical_path,
            host_profile,
            indexability,
            metadata_description: metadata.description,
            metadata_title: metadata.title,
            leaderboard_policy: sources.leaderboard,
            query_has_date: normalized_url.query.has_date,
            query_key: normalized_url.query.cache_key,
            route_id,
            route_param_key_count: route_params.key_count,
            route_params_json: route_params.json,
            route_terminal_id: route_params.terminal_id,
            route_vessel_id: route_params.vessel_id,
            source_keys: sources.keys,
        })
    }

    /// Parses the exact route-independent metadata group.
    fn parse_metadata(&mut self) -> Result<MetadataProjection, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut canonical_path = None;
        let mut description = None;
        let mut robots = None;
        let mut title = None;
        // consume every exact metadata member
        loop {
            self.skip_whitespace();
            // a complete metadata group closes after four required fields
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            // forbidden names remain forbidden inside required groups
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            self.expect(b':')?;
            if key.equals_ascii(PUBLIC_SSR_METADATA_FIELD_NAMES[0]) {
                mark_field(&mut seen, 1 << 0)?;
                canonical_path = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii(PUBLIC_SSR_METADATA_FIELD_NAMES[1]) {
                mark_field(&mut seen, 1 << 1)?;
                description = Some(self.parse_string_value()?);
            } else if key.equals_ascii(PUBLIC_SSR_METADATA_FIELD_NAMES[2]) {
                mark_field(&mut seen, 1 << 2)?;
                robots = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii(PUBLIC_SSR_METADATA_FIELD_NAMES[3]) {
                mark_field(&mut seen, 1 << 3)?;
                title = Some(self.parse_string_value()?);
            } else {
                return Err(SnapshotJsonError::InvalidSnapshotShape);
            }
            self.skip_whitespace();
            // continue or finish this exact object
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        // missing metadata fields invalidate the complete snapshot
        if seen != PUBLIC_SSR_METADATA_REQUIRED_MASK {
            return Err(SnapshotJsonError::InvalidSnapshotShape);
        }
        Ok(MetadataProjection {
            canonical_path: canonical_path.ok_or(SnapshotJsonError::InvalidSnapshotShape)?,
            description: description.ok_or(SnapshotJsonError::InvalidSnapshotShape)?,
            robots: robots.ok_or(SnapshotJsonError::InvalidSnapshotShape)?,
            title: title.ok_or(SnapshotJsonError::InvalidSnapshotShape)?,
        })
    }

    /// Parses normalized path and query as the canonical exact group.
    fn parse_normalized_url(&mut self) -> Result<NormalizedUrlProjection, SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 2) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut path = None;
        let mut query = None;
        // consume both exact normalized URL members
        loop {
            self.skip_whitespace();
            // a complete normalized URL closes after both required fields
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            // forbidden names remain forbidden inside required groups
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            self.expect(b':')?;
            if key.equals_ascii("path") {
                mark_field(&mut seen, 1 << 0)?;
                path = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii("query") {
                mark_field(&mut seen, 1 << 1)?;
                query = Some(self.parse_query()?);
            } else {
                return Err(SnapshotJsonError::InvalidSnapshotShape);
            }
            self.skip_whitespace();
            // continue or finish this exact object
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        // both normalized URL members are mandatory
        if seen != REQUIRED {
            return Err(SnapshotJsonError::InvalidSnapshotShape);
        }
        Ok(NormalizedUrlProjection {
            path: path.ok_or(SnapshotJsonError::InvalidSnapshotShape)?,
            query: query.ok_or(SnapshotJsonError::InvalidSnapshotShape)?,
        })
    }

    /// Parses the finite canonical public query map and derives its cache key.
    fn parse_query(&mut self) -> Result<QueryProjection, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut values = Vec::new();
        // consume every normalized query entry
        loop {
            self.skip_whitespace();
            // an empty or complete query object ends at its closing brace
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?.decoded_ascii()?;
            let name = PublicQueryName::parse_exact(&key)
                .ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
            // duplicate normalized query names cannot survive canonical object creation
            if values
                .iter()
                .any(|candidate: &NormalizedQueryValue| candidate.name == name)
            {
                return Err(SnapshotJsonError::InvalidSnapshotShape);
            }
            self.expect(b':')?;
            values.push(NormalizedQueryValue {
                name,
                value: self.parse_ascii_string()?,
            });
            self.skip_whitespace();
            // continue or finish the query object
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        let has_date = values
            .iter()
            .any(|value| value.name == PublicQueryName::Date);
        Ok(QueryProjection {
            cache_key: public_query_cache_key(&values),
            has_date,
        })
    }

    /// Parses canonical source-group names while leaving nested payloads to Node.
    fn parse_sources(&mut self) -> Result<SourcesProjection, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut sources = Vec::new();
        let mut leaderboard = LeaderboardRouteProjection::default();
        let mut ad = None;
        let mut cacheable = true;
        // consume every route-owned source group
        loop {
            self.skip_whitespace();
            // an empty or complete source object ends at its closing brace
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            // canonical forbidden keys are rejected before source-name narrowing
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            let decoded = key.decoded_ascii()?;
            let source = PublicSsrSourceKey::parse_exact(&decoded)
                .ok_or(SnapshotJsonError::InvalidSnapshotShape)?;
            // duplicate source groups cannot be emitted by the canonical serializer
            if sources.contains(&source) {
                return Err(SnapshotJsonError::InvalidSnapshotShape);
            }
            sources.push(source);
            self.expect(b':')?;
            let projection = self.parse_source_envelope(source)?;
            // stale usable and authoritative absences do not prevent cache publication
            cacheable &= projection.outcome != SourceOutcome::TransientlyUnavailable;
            // retain only source facts that control leaderboard publication policy
            match source {
                PublicSsrSourceKey::Ad => {
                    if let SelectedPayloadProjection::Ad(value) = projection.payload {
                        ad = Some(value);
                    }
                }
                PublicSsrSourceKey::Features => {
                    leaderboard.features_outcome = Some(projection.outcome);
                    if let SelectedPayloadProjection::Features {
                        leaderboards_enabled,
                    } = projection.payload
                    {
                        leaderboard.leaderboards_enabled = Some(leaderboards_enabled);
                    }
                }
                PublicSsrSourceKey::Notices => {
                    leaderboard.notices_outcome = Some(projection.outcome);
                }
                PublicSsrSourceKey::LeaderboardIndex => {
                    leaderboard.leaderboard_index_outcome = Some(projection.outcome);
                }
                PublicSsrSourceKey::Leaderboard => {
                    leaderboard.leaderboard_outcome = Some(projection.outcome);
                    if let SelectedPayloadProjection::Leaderboard(payload) = projection.payload {
                        leaderboard.leaderboard = Some(payload);
                    }
                }
                _ => {}
            }
            self.skip_whitespace();
            // continue or finish the source object
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        Ok(SourcesProjection {
            ad,
            cacheable,
            keys: sources,
            leaderboard,
        })
    }

    /// Parses one selected source outcome envelope and its complete payload schema.
    fn parse_source_envelope(
        &mut self,
        source: PublicSsrSourceKey,
    ) -> Result<SourceEnvelopeProjection, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut observed_at = false;
        let mut outcome = None;
        let mut reason = None;
        let mut source_updated_at = None;
        let mut value_range = None;
        // consume every exact source outcome member before discriminator checks
        loop {
            self.skip_whitespace();
            // a complete source envelope ends at its closing brace
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            // private keys never become valid merely because their source is selected
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            self.expect(b':')?;
            if key.equals_ascii("observedAt") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_iso_timestamp()?;
                observed_at = true;
            } else if key.equals_ascii("outcome") {
                mark_source_field(&mut seen, 1 << 1)?;
                outcome = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii("sourceUpdatedAt") {
                mark_source_field(&mut seen, 1 << 2)?;
                source_updated_at = Some(self.parse_nullable_iso_timestamp()?);
            } else if key.equals_ascii("value") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.skip_whitespace();
                let start = self.offset;
                self.parse_unknown_value(1)?;
                value_range = Some((start, self.offset));
            } else if key.equals_ascii("reason") {
                mark_source_field(&mut seen, 1 << 4)?;
                reason = Some(self.parse_ascii_string()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.skip_whitespace();
            // continue or finish the exact source envelope
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        let outcome = outcome.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
        // every selected outcome carries an observed timestamp
        if !observed_at {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        let (outcome, payload) = match outcome.as_str() {
            "value" => {
                require_source_fields(seen, 0b0_1111)?;
                let range = value_range.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
                (
                    SourceOutcome::Value,
                    self.validate_selected_payload(source, range, false)?,
                )
            }
            "stale-usable" => {
                require_source_fields(seen, 0b0_1111)?;
                // stale usable data must identify its prior source observation
                if source_updated_at != Some(NullableTimestamp::Iso) {
                    return Err(SnapshotJsonError::InvalidSourceSchema);
                }
                let range = value_range.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
                (
                    SourceOutcome::StaleUsable,
                    self.validate_selected_payload(source, range, false)?,
                )
            }
            "empty" => {
                require_source_fields(seen, 0b0_1111)?;
                let range = value_range.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
                (
                    SourceOutcome::Empty,
                    self.validate_selected_payload(source, range, true)?,
                )
            }
            "authoritatively-unavailable" => {
                require_source_fields(seen, 0b1_0111)?;
                // unavailable reasons are a fixed public discriminator set
                if !matches!(
                    reason.as_deref(),
                    Some("not-published" | "not-supported" | "source-unavailable")
                ) {
                    return Err(SnapshotJsonError::InvalidSourceSchema);
                }
                (
                    SourceOutcome::AuthoritativelyUnavailable,
                    SelectedPayloadProjection::None,
                )
            }
            "transiently-unavailable" => {
                require_source_fields(seen, 0b1_0111)?;
                // only schedules and vessels admit warming or refreshing with a null source time
                if !matches!(
                    source,
                    PublicSsrSourceKey::Schedule
                        | PublicSsrSourceKey::NextSchedule
                        | PublicSsrSourceKey::Vessels
                ) || !matches!(reason.as_deref(), Some("refreshing" | "warming"))
                    || source_updated_at != Some(NullableTimestamp::Null)
                {
                    return Err(SnapshotJsonError::InvalidSourceSchema);
                }
                (
                    SourceOutcome::TransientlyUnavailable,
                    SelectedPayloadProjection::None,
                )
            }
            _ => return Err(SnapshotJsonError::InvalidSourceSchema),
        };
        Ok(SourceEnvelopeProjection { outcome, payload })
    }

    /// Re-parses one bounded selected payload through its complete canonical schema.
    fn validate_selected_payload(
        &self,
        source: PublicSsrSourceKey,
        range: (usize, usize),
        require_empty: bool,
    ) -> Result<SelectedPayloadProjection, SnapshotJsonError> {
        let mut payload = JsonCursor::new(&self.input[range.0..range.1]);
        let (emptiness, projection) = match source {
            PublicSsrSourceKey::Ad => (
                PayloadEmptiness::Unsupported,
                SelectedPayloadProjection::Ad(payload.parse_ad_payload()?),
            ),
            PublicSsrSourceKey::AlertGuidance => (
                payload.parse_alert_guidance_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Bulletins => (
                payload.parse_bulletins_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::CameraFrames => (
                payload.parse_camera_frames_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Editorial => (
                payload.parse_editorial_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Fares => (
                payload.parse_fares_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Features => {
                let (emptiness, leaderboards_enabled) = payload.parse_features_payload()?;
                (
                    emptiness,
                    SelectedPayloadProjection::Features {
                        leaderboards_enabled,
                    },
                )
            }
            PublicSsrSourceKey::Leaderboard => {
                let (emptiness, leaderboard) = payload.parse_leaderboard_payload()?;
                (
                    emptiness,
                    SelectedPayloadProjection::Leaderboard(leaderboard),
                )
            }
            PublicSsrSourceKey::LeaderboardIndex => (
                payload.parse_leaderboard_index_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Notices => (
                payload.parse_notices_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::NextSchedule | PublicSsrSourceKey::Schedule => (
                payload.parse_schedule_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Route => (
                payload.parse_route_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Terminals => (
                payload.parse_terminals_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::TicketGuidance => (
                payload.parse_ticket_guidance_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Vessels => (
                payload.parse_vessels_payload()?,
                SelectedPayloadProjection::None,
            ),
            PublicSsrSourceKey::Wsf => (
                payload.parse_wsf_payload()?,
                SelectedPayloadProjection::None,
            ),
        };
        payload.skip_whitespace();
        // the selected payload parser must consume the exact captured JSON value
        if !payload.is_finished() {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        // empty outcomes are allowed only for their exact canonical empty payload
        if require_empty && emptiness != PayloadEmptiness::CanonicalEmpty {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(projection)
    }

    /// Parses the complete public advertising payload schema.
    fn parse_ad_payload(&mut self) -> Result<ValidatedAdSnapshot, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut creative = None;
        let mut placement_key = None;
        // consume both exact advertising fields
        loop {
            self.skip_whitespace();
            // an advertising payload closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("creative") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.skip_whitespace();
                // an absent creative is represented only by JSON null
                if self.peek() == Some(b'n') {
                    self.parse_literal(b"null")?;
                } else {
                    creative = Some(self.parse_ad_creative()?);
                }
            } else if key.equals_ascii("placementKey") {
                mark_source_field(&mut seen, 1 << 1)?;
                placement_key = Some(self.parse_string_value()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        Ok(ValidatedAdSnapshot {
            placement_key: placement_key.ok_or(SnapshotJsonError::InvalidSourceSchema)?,
            creative,
        })
    }

    /// Parses one exact cache-safe advertising creative.
    fn parse_ad_creative(&mut self) -> Result<AdCampaignCreative, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut fields: [Option<String>; 6] = Default::default();
        // consume all six public creative strings
        loop {
            self.skip_whitespace();
            // a creative closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let index = if key.equals_ascii("advertiserName") {
                0
            } else if key.equals_ascii("body") {
                1
            } else if key.equals_ascii("campaignId") {
                2
            } else if key.equals_ascii("headline") {
                3
            } else if key.equals_ascii("placementKey") {
                4
            } else if key.equals_ascii("targetUrl") {
                5
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            };
            mark_source_field(&mut seen, 1 << index)?;
            fields[index] = Some(self.parse_string_value()?);
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11_1111)?;
        let [
            Some(advertiser_name),
            Some(body),
            Some(campaign_id),
            Some(headline),
            Some(placement_key),
            Some(target_url),
        ] = fields
        else {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        };
        Ok(AdCampaignCreative {
            advertiser_name,
            body,
            campaign_id,
            headline,
            placement_key,
            target_url,
        })
    }

    /// Parses the complete release-owned editorial payload.
    fn parse_editorial_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume both exact editorial fields
        loop {
            self.skip_whitespace();
            // an editorial payload closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("contentRevision") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("release") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_editorial_release()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        Ok(PayloadEmptiness::Unsupported)
    }

    /// Parses the exact editorial release subobject.
    fn parse_editorial_release(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume both exact release fields
        loop {
            self.skip_whitespace();
            // a release closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("publishedAt") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_nullable_iso_timestamp()?;
            } else if key.equals_ascii("version") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)
    }

    /// Parses the complete public feature payload.
    fn parse_features_payload(&mut self) -> Result<(PayloadEmptiness, bool), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut leaderboards_enabled = None;
        // consume the sole exact feature flag
        loop {
            self.skip_whitespace();
            // a feature payload closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("leaderboardsEnabled") {
                mark_source_field(&mut seen, 1)?;
                leaderboards_enabled = Some(self.parse_boolean_value()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 1)?;
        Ok((
            PayloadEmptiness::Unsupported,
            leaderboards_enabled.ok_or(SnapshotJsonError::InvalidSourceSchema)?,
        ))
    }

    /// Parses the complete public WSF readiness payload.
    fn parse_wsf_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume the required offline field and two optional readiness flags
        loop {
            self.skip_whitespace();
            // a WSF payload closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let bit = if key.equals_ascii("offline") {
                1 << 0
            } else if key.equals_ascii("coreReady") {
                1 << 1
            } else if key.equals_ascii("warming") {
                1 << 2
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            };
            mark_source_field(&mut seen, bit)?;
            self.parse_boolean()?;
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        // offline is required while readiness fields remain independently optional
        if seen & 1 == 0 {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(PayloadEmptiness::Unsupported)
    }

    /// Parses the complete public notices payload and identifies its canonical empty value.
    fn parse_notices_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut announcement_count = None;
        let mut maintenance = None;
        let mut canonical_order = true;
        // consume both exact notices fields
        loop {
            self.skip_whitespace();
            // a notices payload closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let ordinal = seen.count_ones();
            if key.equals_ascii("announcements") {
                canonical_order &= ordinal == 0;
                mark_source_field(&mut seen, 1 << 0)?;
                announcement_count = Some(self.parse_announcements()?);
            } else if key.equals_ascii("maintenance") {
                canonical_order &= ordinal == 1;
                mark_source_field(&mut seen, 1 << 1)?;
                maintenance = Some(self.parse_maintenance_notice()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        let (enabled, message, maintenance_order) =
            maintenance.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
        let canonical_empty = canonical_order
            && maintenance_order
            && announcement_count == Some(0)
            && !enabled
            && message.is_empty();
        Ok(if canonical_empty {
            PayloadEmptiness::CanonicalEmpty
        } else {
            PayloadEmptiness::NonEmpty
        })
    }

    /// Parses every exact public announcement.
    fn parse_announcements(&mut self) -> Result<usize, SnapshotJsonError> {
        self.expect(b'[')?;
        let mut count = 0_usize;
        self.skip_whitespace();
        // an immediate bracket is the empty announcement list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(0);
        }
        // consume every announcement object
        loop {
            self.parse_announcement()?;
            count += 1;
            self.skip_whitespace();
            // continue or finish the announcement array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(count);
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact public announcement object.
    fn parse_announcement(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all three announcement strings
        loop {
            self.skip_whitespace();
            // an announcement closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let bit = if key.equals_ascii("body") {
                1 << 0
            } else if key.equals_ascii("id") {
                1 << 1
            } else if key.equals_ascii("title") {
                1 << 2
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            };
            mark_source_field(&mut seen, bit)?;
            self.parse_string_value()?;
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111)
    }

    /// Parses the exact public maintenance notice.
    fn parse_maintenance_notice(&mut self) -> Result<(bool, String, bool), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut enabled = None;
        let mut message = None;
        let mut canonical_order = true;
        // consume both exact maintenance fields
        loop {
            self.skip_whitespace();
            // a maintenance notice closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let ordinal = seen.count_ones();
            if key.equals_ascii("enabled") {
                canonical_order &= ordinal == 0;
                mark_source_field(&mut seen, 1 << 0)?;
                enabled = Some(self.parse_boolean_value()?);
            } else if key.equals_ascii("message") {
                canonical_order &= ordinal == 1;
                mark_source_field(&mut seen, 1 << 1)?;
                message = Some(self.parse_string_value()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        Ok((
            enabled.ok_or(SnapshotJsonError::InvalidSourceSchema)?,
            message.ok_or(SnapshotJsonError::InvalidSourceSchema)?,
            canonical_order,
        ))
    }

    /// Parses the complete compact terminal directory payload.
    fn parse_terminals_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'[')?;
        let mut count = 0_usize;
        self.skip_whitespace();
        // an immediate bracket is the canonical empty terminal directory
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(PayloadEmptiness::CanonicalEmpty);
        }
        // consume every compact terminal summary
        loop {
            self.parse_terminal_summary()?;
            count += 1;
            self.skip_whitespace();
            // continue or finish the terminal directory
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
        debug_assert!(count > 0);
        Ok(PayloadEmptiness::NonEmpty)
    }

    /// Parses one exact compact terminal summary.
    fn parse_terminal_summary(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all four terminal summary fields
        loop {
            self.skip_whitespace();
            // a terminal summary closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("abbreviation") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("id") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("location") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_terminal_location()?;
            } else if key.equals_ascii("name") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1111)
    }

    /// Parses one exact public terminal location.
    fn parse_terminal_location(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all four terminal location fields
        loop {
            self.skip_whitespace();
            // a terminal location closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("address") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.skip_whitespace();
                // a missing public address is represented only by JSON null
                if self.peek() == Some(b'n') {
                    self.parse_literal(b"null")?;
                } else {
                    self.parse_terminal_address()?;
                }
            } else if key.equals_ascii("latitude") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("link") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("longitude") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1111)
    }

    /// Parses one exact nullable-field public terminal address.
    fn parse_terminal_address(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all five exact address fields
        loop {
            self.skip_whitespace();
            // a terminal address closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let bit = if key.equals_ascii("city") {
                1 << 0
            } else if key.equals_ascii("line1") {
                1 << 1
            } else if key.equals_ascii("line2") {
                1 << 2
            } else if key.equals_ascii("state") {
                1 << 3
            } else if key.equals_ascii("zip") {
                1 << 4
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            };
            mark_source_field(&mut seen, bit)?;
            self.parse_nullable_string()?;
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1_1111)
    }

    /// Parses the complete public route context containing terminal and mate.
    fn parse_route_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume both exact route-context terminals
        loop {
            self.skip_whitespace();
            // a route context closes after terminal and mate
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("mate") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_public_terminal()?;
            } else if key.equals_ascii("terminal") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_public_terminal()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        Ok(PayloadEmptiness::Unsupported)
    }

    /// Parses the top-level public bulletin list and recognizes its canonical empty value.
    fn parse_bulletins_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        let count = self.parse_bulletins()?;
        Ok(if count == 0 {
            PayloadEmptiness::CanonicalEmpty
        } else {
            PayloadEmptiness::NonEmpty
        })
    }

    /// Parses the complete public camera-frame envelope and recognizes its canonical empty value.
    fn parse_camera_frames_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut frame_count = None;
        let mut source_updated_at_is_null = None;
        let mut canonical_order = true;
        // consume both exact camera-frame envelope fields
        loop {
            self.skip_whitespace();
            // a camera-frame envelope closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let ordinal = seen.count_ones();
            if key.equals_ascii("frames") {
                canonical_order &= ordinal == 0;
                mark_source_field(&mut seen, 1 << 0)?;
                frame_count = Some(self.parse_camera_frame_map()?);
            } else if key.equals_ascii("sourceUpdatedAt") {
                canonical_order &= ordinal == 1;
                mark_source_field(&mut seen, 1 << 1)?;
                self.skip_whitespace();
                source_updated_at_is_null = Some(self.peek() == Some(b'n'));
                self.parse_nullable_number()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        let canonical_empty =
            canonical_order && frame_count == Some(0) && source_updated_at_is_null == Some(true);
        Ok(if canonical_empty {
            PayloadEmptiness::CanonicalEmpty
        } else {
            PayloadEmptiness::NonEmpty
        })
    }

    /// Parses the arbitrary-keyed map of exact public camera-frame statuses.
    fn parse_camera_frame_map(&mut self) -> Result<usize, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut count = 0_usize;
        self.skip_whitespace();
        // an immediate brace is a valid empty frame map
        if self.peek() == Some(b'}') {
            self.offset += 1;
            return Ok(0);
        }
        // consume every keyed public camera-frame status
        loop {
            let key = self.parse_string()?;
            // frame map keys cannot smuggle a forbidden private field name
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            self.expect(b':')?;
            self.parse_camera_frame_status()?;
            count += 1;
            self.skip_whitespace();
            // continue or finish the frame map
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    return Ok(count);
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact privacy-reduced public camera-frame status.
    fn parse_camera_frame_status(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all seven exact public frame fields
        loop {
            self.skip_whitespace();
            // a frame status closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("cameraId") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("checkedAt") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("frameToken") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("frameUpdatedAt") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("imageUrl") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("isStale") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("status") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_one_of(&["available", "unavailable"])?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111_1111)
    }

    /// Parses the complete discriminated public fare payload.
    fn parse_fares_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut state = None;
        // consume the exact fields admitted by either public fare state
        loop {
            self.skip_whitespace();
            // a fare payload closes after one complete discriminator branch
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("state") {
                mark_source_field(&mut seen, 1 << 0)?;
                state = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii("catalog") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_fare_catalog()?;
            } else if key.equals_ascii("noFare") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_no_fare()?;
            } else if key.equals_ascii("defaultRates") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_default_fare_rates()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        // each discriminator admits only its matching result and optional default rates
        match (state.as_deref(), seen) {
            (Some("current"), 0b0011 | 0b1011) | (Some("no-fare"), 0b0101 | 0b1101) => {
                Ok(PayloadEmptiness::Unsupported)
            }
            _ => Err(SnapshotJsonError::InvalidSourceSchema),
        }
    }

    /// Parses one exact current public fare catalog.
    fn parse_fare_catalog(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all five catalog fields
        loop {
            self.skip_whitespace();
            // a catalog closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("collectionDescription") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("fares") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_fare_line_items()?;
            } else if key.equals_ascii("freshness") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_fare_freshness()?;
            } else if key.equals_ascii("kind") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_one_of(&["catalog"])?;
            } else if key.equals_ascii("request") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_fare_request()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1_1111)
    }

    /// Parses every exact line item in one current fare catalog.
    fn parse_fare_line_items(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty fare catalog
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every public fare line item
        loop {
            self.parse_fare_line_item()?;
            self.skip_whitespace();
            // continue or finish the line-item array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact public fare line item.
    fn parse_fare_line_item(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume amount, category, direction flag, id, and label
        loop {
            self.skip_whitespace();
            // a line item closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("amount") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("category") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("directionIndependent") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("id") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("label") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1_1111)
    }

    /// Parses the exact public source freshness retained with fare results.
    fn parse_fare_freshness(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all five fare freshness fields
        loop {
            self.skip_whitespace();
            // freshness closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("fetchedAt") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("policyVersion") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("sourceCacheFlushDate") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("validFrom") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_date_string()?;
            } else if key.equals_ascii("validThrough") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_date_string()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1_1111)
    }

    /// Parses one exact fare route-and-date request.
    fn parse_fare_request(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume both terminal ids, round-trip flag, and trip date
        loop {
            self.skip_whitespace();
            // a fare request closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("arrivingTerminalId") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("departingTerminalId") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("roundTrip") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("tripDate") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_date_string()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1111)
    }

    /// Parses the two fixed public default-fare categories.
    fn parse_default_fare_rates(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume only passenger and standard vehicle comparisons
        loop {
            self.skip_whitespace();
            // default rates close after both fixed categories
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("passenger") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_default_fare_comparison()?;
            } else if key.equals_ascii("standardVehicle") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_default_fare_comparison()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)
    }

    /// Parses one exact one-way and round-trip default fare comparison.
    fn parse_default_fare_comparison(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume both nullable default-rate directions
        loop {
            self.skip_whitespace();
            // a comparison closes after both directional rates
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("oneWay") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_nullable_default_fare_rate()?;
            } else if key.equals_ascii("roundTrip") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_nullable_default_fare_rate()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)
    }

    /// Parses a nullable exact public default fare rate.
    fn parse_nullable_default_fare_rate(&mut self) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // an unavailable directional comparison is represented only by null
        if self.peek() == Some(b'n') {
            self.parse_literal(b"null")
        } else {
            self.parse_default_fare_rate()
        }
    }

    /// Parses one default rate and enforces the no-fare zero-amount invariant.
    fn parse_default_fare_rate(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut amount = None;
        let mut state = None;
        // consume amount, freshness, and independent source state
        loop {
            self.skip_whitespace();
            // a default rate closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("amount") {
                mark_source_field(&mut seen, 1 << 0)?;
                amount = Some(self.parse_number_value()?);
            } else if key.equals_ascii("freshness") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_fare_freshness()?;
            } else if key.equals_ascii("state") {
                mark_source_field(&mut seen, 1 << 2)?;
                state = Some(self.parse_ascii_string()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111)?;
        let amount = amount.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
        // rates are nonnegative and no-fare is represented only by exact zero
        if amount < 0.0
            || !matches!(state.as_deref(), Some("current" | "stale" | "no-fare"))
            || state.as_deref() == Some("no-fare") && amount != 0.0
        {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(())
    }

    /// Parses one exact authoritative public no-fare result.
    fn parse_no_fare(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all five no-fare fields including nullable public copy and URL
        loop {
            self.skip_whitespace();
            // a no-fare result closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("freshness") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_fare_freshness()?;
            } else if key.equals_ascii("kind") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_one_of(&["no-fare"])?;
            } else if key.equals_ascii("message") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("request") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_fare_request()?;
            } else if key.equals_ascii("sourceUrl") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_nullable_string()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1_1111)
    }

    /// Parses the public vessel list and recognizes its canonical empty value.
    fn parse_vessels_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is the canonical empty vessel list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(PayloadEmptiness::CanonicalEmpty);
        }
        // consume every privacy-reduced public vessel
        loop {
            self.parse_public_vessel()?;
            self.skip_whitespace();
            // continue or finish the vessel array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
        Ok(PayloadEmptiness::NonEmpty)
    }

    /// Parses one exact public vessel with only canonical optional live fields.
    fn parse_public_vessel(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 6) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume six required vessel fields and three optional live fields
        loop {
            self.skip_whitespace();
            // a vessel closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("abbreviation") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("id") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("inMaintenance") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("inService") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("name") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("speed") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("heading") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("isAtDock") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("location") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_point()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses the complete anonymous ticket guidance payload.
    fn parse_ticket_guidance_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume capabilities and public guidance copy
        loop {
            self.skip_whitespace();
            // ticket guidance closes after both required groups
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("capabilities") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_ticket_capabilities()?;
            } else if key.equals_ascii("guidance") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_guidance_copy()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        Ok(PayloadEmptiness::Unsupported)
    }

    /// Parses the exact public ticket capability discriminators.
    fn parse_ticket_capabilities(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume scanner availability and both hydration-only capabilities
        loop {
            self.skip_whitespace();
            // capabilities close after their complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("barcodeScanner") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_one_of(&["available", "unavailable"])?;
            } else if key.equals_ascii("savedTickets") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_one_of(&["after-hydration"])?;
            } else if key.equals_ascii("ticketLookup") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_one_of(&["after-hydration"])?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111)
    }

    /// Parses the complete public alert guidance payload.
    fn parse_alert_guidance_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.parse_guidance_copy()?;
        Ok(PayloadEmptiness::Unsupported)
    }

    /// Parses one exact public title-and-body guidance object.
    fn parse_guidance_copy(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume body and title strings
        loop {
            self.skip_whitespace();
            // guidance copy closes after both fields
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("body") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("title") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)
    }

    /// Parses the public leaderboard index and recognizes its canonical empty value.
    fn parse_leaderboard_index_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut default_period = None;
        let mut entity_count = None;
        let mut canonical_order = true;
        // consume the default period and exact entity directory
        loop {
            self.skip_whitespace();
            // a leaderboard index closes after both fields
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let ordinal = seen.count_ones();
            if key.equals_ascii("defaultPeriod") {
                canonical_order &= ordinal == 0;
                mark_source_field(&mut seen, 1 << 0)?;
                default_period = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii("entities") {
                canonical_order &= ordinal == 1;
                mark_source_field(&mut seen, 1 << 1)?;
                entity_count = Some(self.parse_leaderboard_entities()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        // public periods are closed even when a nonempty directory is returned
        if !matches!(default_period.as_deref(), Some("all" | "month" | "week")) {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(
            if canonical_order
                && default_period.as_deref() == Some("all")
                && entity_count == Some(0)
            {
                PayloadEmptiness::CanonicalEmpty
            } else {
                PayloadEmptiness::NonEmpty
            },
        )
    }

    /// Parses every exact public leaderboard entity.
    fn parse_leaderboard_entities(&mut self) -> Result<usize, SnapshotJsonError> {
        self.expect(b'[')?;
        let mut count = 0_usize;
        self.skip_whitespace();
        // an immediate bracket is a valid empty leaderboard directory
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(0);
        }
        // consume every public leaderboard entity
        loop {
            self.parse_leaderboard_entity()?;
            count += 1;
            self.skip_whitespace();
            // continue or finish the entity array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(count);
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact public leaderboard entity for empty and SEO projections.
    fn parse_leaderboard_entity(
        &mut self,
    ) -> Result<LeaderboardEntityProjection, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut id = None;
        let mut kind = None;
        let mut label = None;
        let mut canonical_order = true;
        // consume entity id, kind, and label
        loop {
            self.skip_whitespace();
            // an entity closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let ordinal = seen.count_ones();
            if key.equals_ascii("id") {
                canonical_order &= ordinal == 0;
                mark_source_field(&mut seen, 1 << 0)?;
                id = Some(self.parse_string_value()?);
            } else if key.equals_ascii("kind") {
                canonical_order &= ordinal == 1;
                mark_source_field(&mut seen, 1 << 1)?;
                kind = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii("label") {
                canonical_order &= ordinal == 2;
                mark_source_field(&mut seen, 1 << 2)?;
                label = Some(self.parse_string_value()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111)?;
        // the entity kind is closed independently of whether this is the empty sentinel
        if !matches!(kind.as_deref(), Some("system" | "terminal" | "vessel")) {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(LeaderboardEntityProjection {
            id: id.ok_or(SnapshotJsonError::InvalidSourceSchema)?,
            kind: kind.ok_or(SnapshotJsonError::InvalidSourceSchema)?,
            label: label.ok_or(SnapshotJsonError::InvalidSourceSchema)?,
            canonical_order,
        })
    }

    /// Parses one public leaderboard and recognizes its exact canonical empty value.
    fn parse_leaderboard_payload(
        &mut self,
    ) -> Result<(PayloadEmptiness, LeaderboardPayloadProjection), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut entity = None;
        let mut entity_id = None;
        let mut period = None;
        let mut rank_count = None;
        let mut canonical_order = true;
        // consume entity identity, selected period, and public ranks
        loop {
            self.skip_whitespace();
            // a leaderboard closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let ordinal = seen.count_ones();
            if key.equals_ascii("entity") {
                canonical_order &= ordinal == 0;
                mark_source_field(&mut seen, 1 << 0)?;
                entity = Some(self.parse_leaderboard_entity()?);
            } else if key.equals_ascii("entityId") {
                canonical_order &= ordinal == 1;
                mark_source_field(&mut seen, 1 << 1)?;
                entity_id = Some(self.parse_string_value()?);
            } else if key.equals_ascii("period") {
                canonical_order &= ordinal == 2;
                mark_source_field(&mut seen, 1 << 2)?;
                period = Some(self.parse_ascii_string()?);
            } else if key.equals_ascii("ranks") {
                canonical_order &= ordinal == 3;
                mark_source_field(&mut seen, 1 << 3)?;
                rank_count = Some(self.parse_leaderboard_ranks()?);
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1111)?;
        // the selected period remains closed for both value and empty outcomes
        if !matches!(period.as_deref(), Some("all" | "month" | "week")) {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        let entity = entity.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
        let entity_id = entity_id.ok_or(SnapshotJsonError::InvalidSourceSchema)?;
        let emptiness = if canonical_order
            && entity.is_canonical_empty()
            && entity_id.is_empty()
            && period.as_deref() == Some("all")
            && rank_count == Some(0)
        {
            PayloadEmptiness::CanonicalEmpty
        } else {
            PayloadEmptiness::NonEmpty
        };
        Ok((
            emptiness,
            LeaderboardPayloadProjection { entity, entity_id },
        ))
    }

    /// Parses every exact public leaderboard rank.
    fn parse_leaderboard_ranks(&mut self) -> Result<usize, SnapshotJsonError> {
        self.expect(b'[')?;
        let mut count = 0_usize;
        self.skip_whitespace();
        // an immediate bracket is a valid empty rank list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(0);
        }
        // consume every public rank
        loop {
            self.parse_leaderboard_rank()?;
            count += 1;
            self.skip_whitespace();
            // continue or finish the rank array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(count);
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one public rank with an optional boolean supporter badge.
    fn parse_leaderboard_rank(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 3) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume label, rank, score, and the optional public badge
        loop {
            self.skip_whitespace();
            // a rank closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("label") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("rank") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("score") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("supporterBadge") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_boolean()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses one complete nonrecursive public terminal projection.
    fn parse_public_terminal(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut tail_seen = 0_u16;
        // consume all eighteen exact terminal fields
        loop {
            self.skip_whitespace();
            // a public terminal closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("abbreviation") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("bulletins") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_bulletins()?;
            } else if key.equals_ascii("cameras") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_cameras()?;
            } else if key.equals_ascii("hasElevator") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("hasFood") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("hasOverheadLoading") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("hasRestroom") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("hasWaitingRoom") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("id") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("info") {
                mark_source_field(&mut seen, 1 << 9)?;
                self.parse_terminal_info()?;
            } else if key.equals_ascii("location") {
                mark_source_field(&mut seen, 1 << 10)?;
                self.parse_terminal_location()?;
            } else if key.equals_ascii("mates") {
                mark_source_field(&mut seen, 1 << 11)?;
                self.parse_terminal_identities()?;
            } else if key.equals_ascii("name") {
                mark_source_field(&mut seen, 1 << 12)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("popularity") {
                mark_source_field(&mut seen, 1 << 13)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("routes") {
                mark_source_field(&mut seen, 1 << 14)?;
                self.parse_terminal_routes()?;
            } else if key.equals_ascii("terminalUrl") {
                mark_source_field(&mut seen, 1 << 15)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("vesselWatchUrl") {
                mark_source_field(&mut tail_seen, 1 << 0)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("waitTimes") {
                mark_source_field(&mut tail_seen, 1 << 1)?;
                self.parse_wait_times()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, u16::MAX)?;
        require_source_fields(tail_seen, 0b11)
    }

    /// Parses the optional-only terminal information object.
    fn parse_terminal_info(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume any subset of the eleven canonical information strings
        loop {
            self.skip_whitespace();
            // an empty information object is valid
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let bit = if key.equals_ascii("ada") {
                1 << 0
            } else if key.equals_ascii("airport") {
                1 << 1
            } else if key.equals_ascii("bicycle") {
                1 << 2
            } else if key.equals_ascii("construction") {
                1 << 3
            } else if key.equals_ascii("food") {
                1 << 4
            } else if key.equals_ascii("lost") {
                1 << 5
            } else if key.equals_ascii("motorcycle") {
                1 << 6
            } else if key.equals_ascii("parking") {
                1 << 7
            } else if key.equals_ascii("security") {
                1 << 8
            } else if key.equals_ascii("train") {
                1 << 9
            } else if key.equals_ascii("truck") {
                1 << 10
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            };
            mark_source_field(&mut seen, bit)?;
            self.parse_string_value()?;
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        Ok(())
    }

    /// Parses the nonrecursive terminal mate identities.
    fn parse_terminal_identities(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty mate list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every compact mate identity
        loop {
            self.parse_terminal_identity()?;
            self.skip_whitespace();
            // continue or finish the mate array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact terminal identity.
    fn parse_terminal_identity(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume abbreviation, id, and name
        loop {
            self.skip_whitespace();
            // a terminal identity closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let bit = if key.equals_ascii("abbreviation") {
                1 << 0
            } else if key.equals_ascii("id") {
                1 << 1
            } else if key.equals_ascii("name") {
                1 << 2
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            };
            mark_source_field(&mut seen, bit)?;
            self.parse_string_value()?;
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111)
    }

    /// Parses every exact public terminal bulletin.
    fn parse_bulletins(&mut self) -> Result<usize, SnapshotJsonError> {
        self.expect(b'[')?;
        let mut count = 0_usize;
        self.skip_whitespace();
        // an immediate bracket is a valid empty bulletin list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(0);
        }
        // consume every bulletin object
        loop {
            self.parse_bulletin()?;
            count += 1;
            self.skip_whitespace();
            // continue or finish the bulletin array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(count);
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one complete public bulletin.
    fn parse_bulletin(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 7) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume seven required bulletin fields and its optional URL
        loop {
            self.skip_whitespace();
            // a bulletin closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("bodyHTML") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("bodyText") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("date") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("level") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_one_of(&["low", "info", "high"])?;
            } else if key.equals_ascii("routePrefix") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("terminalId") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("title") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("url") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses every exact public terminal camera.
    fn parse_cameras(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty camera list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every camera object
        loop {
            self.parse_camera()?;
            self.skip_whitespace();
            // continue or finish the camera array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one complete public terminal camera.
    fn parse_camera(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 10) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all ten exact camera fields
        loop {
            self.skip_whitespace();
            // a camera closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("carCapacity") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("carsToBoat") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("id") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("image") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_camera_image()?;
            } else if key.equals_ascii("isActive") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("location") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_point()?;
            } else if key.equals_ascii("orderFromTerminal") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("owner") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_camera_owner()?;
            } else if key.equals_ascii("terminalId") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("title") {
                mark_source_field(&mut seen, 1 << 9)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, REQUIRED)
    }

    /// Parses one exact camera image projection.
    fn parse_camera_image(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume image height, URL, and width
        loop {
            self.skip_whitespace();
            // an image closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("height") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("url") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("width") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111)
    }

    /// Parses a nullable exact camera owner.
    fn parse_camera_owner(&mut self) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // absent ownership is represented only by JSON null
        if self.peek() == Some(b'n') {
            return self.parse_literal(b"null");
        }
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume owner name and URL
        loop {
            self.skip_whitespace();
            // an owner closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("name") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("url") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)
    }

    /// Parses one exact latitude-longitude point.
    fn parse_point(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume both finite coordinates
        loop {
            self.skip_whitespace();
            // a point closes after both coordinates
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("latitude") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("longitude") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)
    }

    /// Parses the string-keyed finite route topology map.
    fn parse_terminal_routes(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        self.skip_whitespace();
        // an immediate brace is a valid terminal with no route entries
        if self.peek() == Some(b'}') {
            self.offset += 1;
            return Ok(());
        }
        // consume every keyed public route without interpreting its map key
        loop {
            let key = self.parse_string()?;
            // route map keys cannot smuggle a forbidden private field name
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            self.expect(b':')?;
            self.parse_public_route()?;
            self.skip_whitespace();
            // continue or finish the route map
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one complete finite public terminal route.
    fn parse_public_route(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 6) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume six required route fields and four optional capacity details
        loop {
            self.skip_whitespace();
            // a public route closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("abbreviation") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("crossingTime") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("date") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_date_string()?;
            } else if key.equals_ascii("description") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("id") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("terminalIds") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_string_array()?;
            } else if key.equals_ascii("averageVehicleCapacity") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("galleyHours") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_galley_hours()?;
            } else if key.equals_ascii("normalVehicleCapacity") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("normalVehicleMaxCapacity") {
                mark_source_field(&mut seen, 1 << 9)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses every exact public galley-hours record.
    fn parse_galley_hours(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty hours list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every galley-hours record
        loop {
            self.parse_galley_hours_record()?;
            self.skip_whitespace();
            // continue or finish the hours array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact public galley-hours record.
    fn parse_galley_hours_record(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume days, end time, start time, and vessel position
        loop {
            self.skip_whitespace();
            // a galley-hours record closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("days") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_number_array()?;
            } else if key.equals_ascii("endTime") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("startTime") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("vesselPosition") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b1111)
    }

    /// Parses every exact terminal wait-time record.
    fn parse_wait_times(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty wait-time list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every wait-time record
        loop {
            self.parse_wait_time()?;
            self.skip_whitespace();
            // continue or finish the wait-time array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact terminal wait-time record.
    fn parse_wait_time(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 2) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume description and time plus an optional title
        loop {
            self.skip_whitespace();
            // a wait-time record closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("description") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("time") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("title") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses the complete public schedule response payload.
    fn parse_schedule_payload(&mut self) -> Result<PayloadEmptiness, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume the schedule document and its observation timestamp
        loop {
            self.skip_whitespace();
            // a schedule response closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("schedule") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_schedule_document()?;
            } else if key.equals_ascii("timestamp") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)?;
        Ok(PayloadEmptiness::Unsupported)
    }

    /// Parses one complete public schedule document.
    fn parse_schedule_document(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 6) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume six required fields and the optional source timestamp
        loop {
            self.skip_whitespace();
            // a schedule document closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("date") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_date_string()?;
            } else if key.equals_ascii("key") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("mateId") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("slots") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_schedule_slots()?;
            } else if key.equals_ascii("terminalId") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("validRange") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_valid_range()?;
            } else if key.equals_ascii("sourceUpdatedAt") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_nullable_number()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses a nullable exact schedule validity range.
    fn parse_valid_range(&mut self) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // unavailable ranges are represented only by JSON null
        if self.peek() == Some(b'n') {
            return self.parse_literal(b"null");
        }
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume both finite range endpoints
        loop {
            self.skip_whitespace();
            // a validity range closes after both endpoints
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("from") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("to") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11)
    }

    /// Parses every public schedule slot.
    fn parse_schedule_slots(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty schedule
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every complete schedule slot
        loop {
            self.parse_schedule_slot()?;
            self.skip_whitespace();
            // continue or finish the slot array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one complete public schedule slot.
    fn parse_schedule_slot(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 7) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume every required and optional slot field
        loop {
            self.skip_whitespace();
            // a slot closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("allowsPassengers") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("allowsVehicles") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("hasPassed") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("mateId") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("time") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("vessel") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_schedule_vessel()?;
            } else if key.equals_ascii("wuid") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("arrivalTime") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("cancellationReason") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_exact_string("tidal")?;
            } else if key.equals_ascii("crossing") {
                mark_source_field(&mut seen, 1 << 9)?;
                self.parse_crossing()?;
            } else if key.equals_ascii("estimate") {
                mark_source_field(&mut seen, 1 << 10)?;
                self.parse_crossing_estimate()?;
            } else if key.equals_ascii("tide") {
                mark_source_field(&mut seen, 1 << 11)?;
                self.parse_slot_tide()?;
            } else if key.equals_ascii("vesselPosition") {
                mark_source_field(&mut seen, 1 << 12)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("weather") {
                mark_source_field(&mut seen, 1 << 13)?;
                self.parse_slot_weather()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses the exact vessel projection embedded in a schedule slot.
    fn parse_schedule_vessel(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 7) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume seven required vessel fields and two optional observations
        loop {
            self.skip_whitespace();
            // a schedule vessel closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("abbreviation") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("id") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("name") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("speed") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("tallVehicleCapacity") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("vehicleCapacity") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("vesselWatchUrl") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("isAtDock") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("scheduledDepartureTime") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_number_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses one complete public crossing observation.
    fn parse_crossing(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 10) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume ten required crossing fields and three optional observations
        loop {
            self.skip_whitespace();
            // a crossing closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("arrivalId") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("departureDelta") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("departureId") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("departureTime") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("driveUpCapacity") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("hasDriveUp") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("hasReservations") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("isCancelled") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_boolean()?;
            } else if key.equals_ascii("reservableCapacity") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("totalCapacity") {
                mark_source_field(&mut seen, 1 << 9)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("capacityReportUpdatedAt") {
                mark_source_field(&mut seen, 1 << 10)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("vesselId") {
                mark_source_field(&mut seen, 1 << 11)?;
                self.parse_nullable_string()?;
            } else if key.equals_ascii("vesselName") {
                mark_source_field(&mut seen, 1 << 12)?;
                self.parse_nullable_string()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses one complete public crossing estimate.
    fn parse_crossing_estimate(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 2) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume two required estimate fields and all optional forecast details
        loop {
            self.skip_whitespace();
            // an estimate closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("driveUpCapacity") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("reservableCapacity") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("confidence") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_one_of(&["low", "medium", "high"])?;
            } else if key.equals_ascii("factors") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_forecast_factors()?;
            } else if key.equals_ascii("fullProbability") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("fullRisk") {
                mark_source_field(&mut seen, 1 << 5)?;
                self.parse_one_of(&["low", "unlikely", "likely", "high"])?;
            } else if key.equals_ascii("routeClass") {
                mark_source_field(&mut seen, 1 << 6)?;
                self.parse_one_of(&["high-variance", "reservation", "standard"])?;
            } else if key.equals_ascii("sampleSize") {
                mark_source_field(&mut seen, 1 << 7)?;
                self.parse_number_value()?;
            } else if key.equals_ascii("source") {
                mark_source_field(&mut seen, 1 << 8)?;
                self.parse_one_of(&["blended", "disruption", "historical", "live"])?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses every exact public forecast factor.
    fn parse_forecast_factors(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty factor list
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every forecast factor object
        loop {
            self.parse_forecast_factor()?;
            self.skip_whitespace();
            // continue or finish the factor array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact public forecast factor.
    fn parse_forecast_factor(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume the factor detail, impact discriminator, and label
        loop {
            self.skip_whitespace();
            // a factor closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("detail") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("impact") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_one_of(&["higher", "lower", "neutral"])?;
            } else if key.equals_ascii("label") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b111)
    }

    /// Parses one exact public slot tide payload.
    fn parse_slot_tide(&mut self) -> Result<(), SnapshotJsonError> {
        const REQUIRED: u16 = (1 << 2) - 1;
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume two required tide fields and three optional arrival details
        loop {
            self.skip_whitespace();
            // a tide payload closes after its admitted keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            if key.equals_ascii("stationId") {
                mark_source_field(&mut seen, 1 << 0)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("waterLevelM") {
                mark_source_field(&mut seen, 1 << 1)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("arrivalStationId") {
                mark_source_field(&mut seen, 1 << 2)?;
                self.parse_string_value()?;
            } else if key.equals_ascii("arrivalWaterLevelM") {
                mark_source_field(&mut seen, 1 << 3)?;
                self.parse_nullable_number()?;
            } else if key.equals_ascii("lowestWaterLevelM") {
                mark_source_field(&mut seen, 1 << 4)?;
                self.parse_nullable_number()?;
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            }
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_required_fields(seen, REQUIRED)
    }

    /// Parses one exact public slot weather payload.
    fn parse_slot_weather(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        // consume all six nullable weather measurements
        loop {
            self.skip_whitespace();
            // a weather payload closes after its complete keyset
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?;
            self.expect(b':')?;
            let bit = if key.equals_ascii("cloudCoverPercent") {
                1 << 0
            } else if key.equals_ascii("highTemperatureC") {
                1 << 1
            } else if key.equals_ascii("precipitationMm") {
                1 << 2
            } else if key.equals_ascii("temperatureC") {
                1 << 3
            } else if key.equals_ascii("windGustKmh") {
                1 << 4
            } else if key.equals_ascii("windSpeedKmh") {
                1 << 5
            } else {
                return Err(SnapshotJsonError::InvalidSourceSchema);
            };
            mark_source_field(&mut seen, bit)?;
            self.parse_nullable_number()?;
            self.finish_object_member()?;
            // stop after finish_object_member consumes the closing brace
            if self.input[self.offset - 1] == b'}' {
                break;
            }
        }
        require_source_fields(seen, 0b11_1111)
    }

    /// Parses the finite optional route-param object in observed insertion order.
    fn parse_route_params(&mut self) -> Result<RouteParamsProjection, SnapshotJsonError> {
        self.expect(b'{')?;
        let mut seen = 0_u16;
        let mut key_count = 0_usize;
        let mut json = String::from("{");
        let mut terminal_id = None;
        let mut vessel_id = None;
        // consume every permitted route-param member
        loop {
            self.skip_whitespace();
            // an empty or complete params object ends at its closing brace
            if self.peek() == Some(b'}') {
                self.offset += 1;
                break;
            }
            let key = self.parse_string()?.decoded_ascii()?;
            let bit = match key.as_str() {
                "mateSlug" => 1 << 0,
                "terminalId" => 1 << 1,
                "terminalSlug" => 1 << 2,
                "vesselId" => 1 << 3,
                _ => return Err(SnapshotJsonError::InvalidSnapshotShape),
            };
            mark_field(&mut seen, bit)?;
            self.expect(b':')?;
            let value = self.parse_ascii_string()?;
            // canonical route matching permits only decoded segment characters
            if value.is_empty()
                || !value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return Err(SnapshotJsonError::InvalidSnapshotShape);
            }
            // retain insertion order because TypeScript compares JSON.stringify output
            if key_count > 0 {
                json.push(',');
            }
            json.push('"');
            json.push_str(&key);
            json.push_str("\":\"");
            json.push_str(&value);
            json.push('"');
            // retain only entity ids needed by source-dependent leaderboard SEO checks
            if key == "terminalId" {
                terminal_id = Some(value.clone());
            } else if key == "vesselId" {
                vessel_id = Some(value.clone());
            }
            key_count += 1;
            self.skip_whitespace();
            // continue or finish the params object
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    break;
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
        json.push('}');
        Ok(RouteParamsProjection {
            key_count,
            json,
            terminal_id,
            vessel_id,
        })
    }

    /// Parses one supported public host profile.
    fn parse_host_profile(&mut self) -> Result<HostProfile, SnapshotJsonError> {
        let value = self.parse_ascii_string()?;
        match value.as_str() {
            "ferry.fyi" => Ok(HostProfile::FerryFyi),
            "howmanyboats.today" => Ok(HostProfile::HowManyBoatsToday),
            _ => Err(SnapshotJsonError::InvalidSnapshotShape),
        }
    }

    /// Parses one exact public snapshot indexability value.
    fn parse_indexability(&mut self) -> Result<SnapshotIndexability, SnapshotJsonError> {
        let value = self.parse_ascii_string()?;
        match value.as_str() {
            "indexable" => Ok(SnapshotIndexability::Indexable),
            "noindex" => Ok(SnapshotIndexability::NoIndex),
            _ => Err(SnapshotJsonError::InvalidSnapshotShape),
        }
    }

    /// Parses one JSON string required to remain ASCII at the identity boundary.
    fn parse_ascii_string(&mut self) -> Result<String, SnapshotJsonError> {
        self.parse_string()?.decoded_ascii()
    }

    /// Parses one arbitrary valid Unicode JSON string value.
    fn parse_string_value(&mut self) -> Result<String, SnapshotJsonError> {
        self.parse_string()?.decoded()
    }

    /// Parses one exact JSON boolean and discards its value.
    fn parse_boolean(&mut self) -> Result<(), SnapshotJsonError> {
        self.parse_boolean_value().map(|_| ())
    }

    /// Parses one exact JSON boolean value.
    fn parse_boolean_value(&mut self) -> Result<bool, SnapshotJsonError> {
        self.skip_whitespace();
        // true and false are the only admitted boolean tokens
        if self.input[self.offset..].starts_with(b"true") {
            self.offset += 4;
            Ok(true)
        } else if self.input[self.offset..].starts_with(b"false") {
            self.offset += 5;
            Ok(false)
        } else {
            Err(SnapshotJsonError::InvalidSourceSchema)
        }
    }

    /// Parses a string or the exact JSON null token.
    fn parse_nullable_string(&mut self) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // canonical nullable strings use only null or a JSON string
        if self.peek() == Some(b'n') {
            self.parse_literal(b"null")
        } else {
            self.parse_string_value().map(|_| ())
        }
    }

    /// Parses a finite JSON number or the exact null token.
    fn parse_nullable_number(&mut self) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // unavailable numeric observations are represented only by JSON null
        if self.peek() == Some(b'n') {
            self.parse_literal(b"null")
        } else {
            self.parse_number_value().map(|_| ())
        }
    }

    /// Parses an array containing only JSON strings.
    fn parse_string_array(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty string array
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every string element
        loop {
            self.parse_string_value()?;
            self.skip_whitespace();
            // continue or finish the string array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses an array containing only finite JSON numbers.
    fn parse_number_array(&mut self) -> Result<(), SnapshotJsonError> {
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is a valid empty number array
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every finite number element
        loop {
            self.parse_number_value()?;
            self.skip_whitespace();
            // continue or finish the number array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidSourceSchema),
            }
        }
    }

    /// Parses one exact canonical date string.
    fn parse_date_string(&mut self) -> Result<(), SnapshotJsonError> {
        let value = self.parse_ascii_string()?;
        // schedule dates use the Gregorian YYYY-MM-DD contract
        if !is_iso_date(value.as_bytes()) {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(())
    }

    /// Parses one exact string discriminator.
    fn parse_exact_string(&mut self, expected: &str) -> Result<(), SnapshotJsonError> {
        let value = self.parse_string_value()?;
        // a different string is never a compatibility alias
        if value != expected {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(())
    }

    /// Parses one string from a finite canonical discriminator set.
    fn parse_one_of(&mut self, expected: &[&str]) -> Result<(), SnapshotJsonError> {
        let value = self.parse_string_value()?;
        // source enums reject unreviewed values rather than passing them to React
        if !expected.contains(&value.as_str()) {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(())
    }

    /// Parses one canonical public source ISO timestamp.
    fn parse_iso_timestamp(&mut self) -> Result<(), SnapshotJsonError> {
        let value = self.parse_ascii_string()?;
        // current public snapshots emit a finite ISO date-time with an explicit zone
        if !is_iso_timestamp(&value) {
            return Err(SnapshotJsonError::InvalidSourceSchema);
        }
        Ok(())
    }

    /// Parses one nullable canonical public source timestamp.
    fn parse_nullable_iso_timestamp(&mut self) -> Result<NullableTimestamp, SnapshotJsonError> {
        self.skip_whitespace();
        // null means the upstream source supplied no timestamp
        if self.peek() == Some(b'n') {
            self.parse_literal(b"null")?;
            return Ok(NullableTimestamp::Null);
        }
        self.parse_iso_timestamp()?;
        Ok(NullableTimestamp::Iso)
    }

    /// Consumes one comma or closing brace after an object member.
    fn finish_object_member(&mut self) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // callers inspect the consumed token to continue or stop their exact loop
        match self.peek() {
            Some(b',') => self.advance_separator(),
            Some(b'}') => {
                self.offset += 1;
                Ok(())
            }
            _ => Err(SnapshotJsonError::InvalidJson),
        }
    }

    /// Parses the generated exact snapshot version with JavaScript number semantics.
    fn parse_snapshot_version(&mut self) -> Result<(), SnapshotJsonError> {
        let number = self.parse_number_value()?;
        // strict JavaScript number equality accepts equivalent finite JSON spellings
        if number != PUBLIC_SSR_SNAPSHOT_VERSION as f64 {
            return Err(SnapshotJsonError::InvalidSnapshotShape);
        }
        Ok(())
    }

    /// Parses the renderer's nonnegative JavaScript-safe integer timestamp.
    fn parse_safe_integer(&mut self) -> Result<(), SnapshotJsonError> {
        let number = self
            .parse_number_value()
            .map_err(|_| SnapshotJsonError::InvalidRenderInput)?;
        // mirror Number.isSafeInteger and the canonical nonnegative constraint
        if !number.is_finite()
            || !(0.0..=MAX_SAFE_INTEGER).contains(&number)
            || number.fract() != 0.0
        {
            return Err(SnapshotJsonError::InvalidRenderInput);
        }
        Ok(())
    }

    /// Parses a complete finite JSON number and returns its runtime numeric value.
    fn parse_number_value(&mut self) -> Result<f64, SnapshotJsonError> {
        self.skip_whitespace();
        let start = self.offset;
        self.parse_number_syntax()?;
        let value = std::str::from_utf8(&self.input[start..self.offset])
            .map_err(|_| SnapshotJsonError::InvalidJson)?
            .parse::<f64>()
            .map_err(|_| SnapshotJsonError::InvalidJson)?;
        // JSON.parse never produces an infinite number from admitted canonical data
        if !value.is_finite() {
            return Err(SnapshotJsonError::InvalidJson);
        }
        Ok(value)
    }

    /// Parses one complete JSON string and returns its still-borrowed contents.
    fn parse_string(&mut self) -> Result<JsonString<'a>, SnapshotJsonError> {
        self.skip_whitespace();
        // every JSON string begins with one quote
        if self.peek() != Some(b'"') {
            return Err(SnapshotJsonError::InvalidJson);
        }
        self.offset += 1;
        let start = self.offset;
        // scan until the matching unescaped quote
        while let Some(byte) = self.peek() {
            match byte {
                b'"' => {
                    let raw = &self.input[start..self.offset];
                    self.offset += 1;
                    return Ok(JsonString { raw });
                }
                b'\\' => {
                    self.offset += 1;
                    let escaped = self.peek().ok_or(SnapshotJsonError::InvalidJson)?;
                    // Unicode escapes carry exactly four hexadecimal digits
                    if escaped == b'u' {
                        let digits = self
                            .input
                            .get(self.offset + 1..self.offset + 5)
                            .ok_or(SnapshotJsonError::InvalidJson)?;
                        if parse_hex_quad(digits).is_none() {
                            return Err(SnapshotJsonError::InvalidJson);
                        }
                        self.offset += 5;
                    } else if matches!(
                        escaped,
                        b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't'
                    ) {
                        self.offset += 1;
                    } else {
                        return Err(SnapshotJsonError::InvalidJson);
                    }
                }
                0..=0x1f => return Err(SnapshotJsonError::InvalidJson),
                _ => self.offset += 1,
            }
        }
        Err(SnapshotJsonError::InvalidJson)
    }

    /// Parses one arbitrary nested JSON object while scanning every key.
    fn parse_unknown_object(&mut self, depth: usize) -> Result<(), SnapshotJsonError> {
        // nesting beyond the reviewed ceiling is never admitted
        if depth > MAX_JSON_DEPTH {
            return Err(SnapshotJsonError::InvalidJson);
        }
        self.expect(b'{')?;
        self.skip_whitespace();
        // an immediate brace is the empty object
        if self.peek() == Some(b'}') {
            self.offset += 1;
            return Ok(());
        }
        // consume every nested member and scan its key before its value
        loop {
            let key = self.parse_string()?;
            if is_forbidden(key) {
                return Err(SnapshotJsonError::ForbiddenField);
            }
            self.expect(b':')?;
            self.parse_unknown_value(depth)?;
            self.skip_whitespace();
            // continue or finish this nested object
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b'}') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
    }

    /// Parses one arbitrary nested JSON value while preserving forbidden-key scans.
    fn parse_unknown_value(&mut self, depth: usize) -> Result<(), SnapshotJsonError> {
        // nesting beyond the reviewed ceiling is never admitted
        if depth > MAX_JSON_DEPTH {
            return Err(SnapshotJsonError::InvalidJson);
        }
        self.skip_whitespace();
        match self.peek() {
            Some(b'{') => self.parse_unknown_object(depth + 1),
            Some(b'[') => self.parse_unknown_array(depth + 1),
            Some(b'"') => self.parse_string().map(|_| ()),
            Some(b't') => self.parse_literal(b"true"),
            Some(b'f') => self.parse_literal(b"false"),
            Some(b'n') => self.parse_literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.parse_number_syntax(),
            _ => Err(SnapshotJsonError::InvalidJson),
        }
    }

    /// Parses one arbitrary nested JSON array with the same depth ceiling.
    fn parse_unknown_array(&mut self, depth: usize) -> Result<(), SnapshotJsonError> {
        // nesting beyond the reviewed ceiling is never admitted
        if depth > MAX_JSON_DEPTH {
            return Err(SnapshotJsonError::InvalidJson);
        }
        self.expect(b'[')?;
        self.skip_whitespace();
        // an immediate bracket is the empty array
        if self.peek() == Some(b']') {
            self.offset += 1;
            return Ok(());
        }
        // consume every nested array value
        loop {
            self.parse_unknown_value(depth)?;
            self.skip_whitespace();
            // continue or finish this nested array
            match self.peek() {
                Some(b',') => self.advance_separator()?,
                Some(b']') => {
                    self.offset += 1;
                    return Ok(());
                }
                _ => return Err(SnapshotJsonError::InvalidJson),
            }
        }
    }

    /// Parses the RFC 8259 finite decimal grammar without conversion.
    fn parse_number_syntax(&mut self) -> Result<(), SnapshotJsonError> {
        self.skip_whitespace();
        // consume an optional sign
        if self.peek() == Some(b'-') {
            self.offset += 1;
        }
        match self.peek() {
            Some(b'0') => self.offset += 1,
            Some(b'1'..=b'9') => {
                self.offset += 1;
                // consume the remaining integer digits
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.offset += 1;
                }
            }
            _ => return Err(SnapshotJsonError::InvalidJson),
        }
        // consume an optional nonempty fraction
        if self.peek() == Some(b'.') {
            self.offset += 1;
            self.consume_digits()?;
        }
        // consume an optional nonempty exponent
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.offset += 1;
            // accept one optional exponent sign
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.offset += 1;
            }
            self.consume_digits()?;
        }
        Ok(())
    }

    /// Consumes one exact JSON literal at the current offset.
    fn parse_literal(&mut self, literal: &[u8]) -> Result<(), SnapshotJsonError> {
        // a truncated or different literal is invalid JSON
        if !self.input[self.offset..].starts_with(literal) {
            return Err(SnapshotJsonError::InvalidJson);
        }
        self.offset += literal.len();
        Ok(())
    }

    /// Consumes one or more decimal digits.
    fn consume_digits(&mut self) -> Result<(), SnapshotJsonError> {
        let start = self.offset;
        // consume the maximal digit run
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.offset += 1;
        }
        // an empty fraction or exponent digit run is invalid
        if self.offset == start {
            return Err(SnapshotJsonError::InvalidJson);
        }
        Ok(())
    }
}

/// Checks one decoded key against the generated canonical forbidden-key set.
fn is_forbidden(key: JsonString<'_>) -> bool {
    // compare unescaped keys in place and decode escaped keys exactly once
    if !key.raw.contains(&b'\\') {
        return PUBLIC_SSR_FORBIDDEN_KEYS
            .iter()
            .any(|candidate| key.raw == candidate.as_bytes());
    }
    key.decoded_ascii()
        .is_ok_and(|value| PUBLIC_SSR_FORBIDDEN_KEYS.contains(&value.as_str()))
}

#[cfg(test)]
mod generated_schema_key_tests {
    use super::*;

    /// preserve the exact comparison behavior for both borrowed and escaped schema keys
    #[test]
    fn ascii_key_comparison_preserves_canonical_decoding() {
        assert!(
            JsonString {
                raw: b"canonicalHost"
            }
            .equals_ascii("canonicalHost")
        );
        assert!(
            JsonString {
                raw: br"canonical\u0048ost"
            }
            .equals_ascii("canonicalHost")
        );
        assert!(
            !JsonString {
                raw: b"canonicalhost"
            }
            .equals_ascii("canonicalHost")
        );
        assert!(
            !JsonString {
                raw: "é".as_bytes()
            }
            .equals_ascii("é")
        );
        assert!(!JsonString { raw: br"\u00e9" }.equals_ascii("é"));
    }

    /// preserve every generated forbidden key and its canonical escaped spelling
    #[test]
    fn forbidden_key_comparison_matches_generated_contract() {
        // exercise each canonical key and an equivalent escaped first byte
        for key in PUBLIC_SSR_FORBIDDEN_KEYS {
            assert!(is_forbidden(JsonString {
                raw: key.as_bytes()
            }));
            let escaped = format!("\\u{:04x}{}", key.as_bytes()[0], &key[1..]);
            assert!(is_forbidden(JsonString {
                raw: escaped.as_bytes()
            }));
        }
        assert!(!is_forbidden(JsonString {
            raw: b"canonicalHost"
        }));
        assert!(!is_forbidden(JsonString {
            raw: br"canonical\u0048ost"
        }));
    }

    /// preserve outer and metadata required-field slots from compiler-generated schema
    #[test]
    fn generated_required_slots_match_exact_validator_shape() {
        assert_eq!(
            PUBLIC_SSR_SNAPSHOT_FIELD_NAMES,
            [
                "canonicalHost",
                "canonicalPath",
                "hostProfile",
                "indexability",
                "metadata",
                "normalizedUrl",
                "renderedAt",
                "routeId",
                "routeParams",
                "sources",
                "version"
            ]
        );
        assert_eq!(
            PUBLIC_SSR_METADATA_FIELD_NAMES,
            ["canonicalPath", "description", "robots", "title"]
        );
        assert_eq!(
            PUBLIC_SSR_SNAPSHOT_REQUIRED_MASK,
            (1 << PUBLIC_SSR_SNAPSHOT_FIELD_NAMES.len()) - 1
        );
        assert_eq!(
            PUBLIC_SSR_METADATA_REQUIRED_MASK,
            (1 << PUBLIC_SSR_METADATA_FIELD_NAMES.len()) - 1
        );
    }
}
