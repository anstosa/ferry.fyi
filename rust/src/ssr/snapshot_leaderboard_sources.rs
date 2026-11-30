//! Assemble exact held public sources for the three leaderboard SSR routes.

use crate::contract::{Leaderboard, LeaderboardPeriod};

use super::{
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{
        CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, PublicSsrSourceKey,
        classify_public_route_pure,
    },
    snapshot_home::{HomeNotices, push_notice_source},
    snapshot_scalars::{ecmascript_iso, js_number_text, push_json_string},
};
use std::collections::HashSet;

const INDEX_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Features,
    PublicSsrSourceKey::Notices,
    PublicSsrSourceKey::LeaderboardIndex,
];
const DETAIL_SOURCES: &[PublicSsrSourceKey] = &[
    PublicSsrSourceKey::Features,
    PublicSsrSourceKey::Notices,
    PublicSsrSourceKey::Leaderboard,
];

/// Preserve one terminal label and its original object property key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardTerminalSummary<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub source_key: &'a str,
}

/// Preserve one vessel label and its original object property key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSummary<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub source_key: &'a str,
}

/// Closed entity kinds selected by the two detail route families.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardEntityKind {
    Terminal,
    Vessel,
}

impl LeaderboardEntityKind {
    /// Return the exact public kind literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Vessel => "vessel",
        }
    }
}

/// Hold the canonical selected entity label beside its route-derived kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectedLeaderboardEntity<'a> {
    pub id: &'a str,
    pub kind: LeaderboardEntityKind,
    pub label: &'a str,
}

/// Hold public content fields consumed by source bytes and later metadata policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardPublicContent<'a> {
    pub leaderboard_indexing_enabled: bool,
    pub notices: HomeNotices<'a>,
}

/// Distinguish the zero-read disabled branch from the two enabled data shapes.
#[derive(Clone, Copy, Debug)]
pub enum HeldLeaderboardSources<'a> {
    Disabled,
    Index {
        content: LeaderboardPublicContent<'a>,
        terminals: &'a [LeaderboardTerminalSummary<'a>],
        vessels: &'a [LeaderboardVesselSummary<'a>],
    },
    Detail {
        content: LeaderboardPublicContent<'a>,
        entity: SelectedLeaderboardEntity<'a>,
        leaderboard: &'a Leaderboard,
    },
}

/// Complete source-only input after every enabled branch effect has settled.
#[derive(Clone, Copy, Debug)]
pub struct LeaderboardSourcesInput<'a> {
    pub held: HeldLeaderboardSources<'a>,
    pub matched: &'a PublicRouteMatch,
    pub observed_at_millis: i64,
}

/// Retain exact bytes plus the content-owned indexing policy needed by metadata later.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectedLeaderboardSources {
    json: Vec<u8>,
    leaderboard_indexing_enabled: bool,
}

impl ProjectedLeaderboardSources {
    /// Borrow the exact source object bytes in loader insertion order.
    pub fn json(&self) -> &[u8] {
        &self.json
    }

    /// Return the held content policy without embedding it in source bytes.
    pub const fn leaderboard_indexing_enabled(&self) -> bool {
        self.leaderboard_indexing_enabled
    }

    /// Release the exact source bytes after higher snapshot assembly takes custody.
    pub fn into_json(self) -> Vec<u8> {
        self.json
    }
}

/// Reject missing held sources, detached identity, invalid numbers or ambiguous maps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardSourcesError {
    DuplicateSourceKey,
    InvalidEntity,
    InvalidNumber,
    InvalidObservedAt,
    InvalidRoute,
    MissingSource,
    NumberFormatting,
    TooLarge,
}

/// Build features, notices and route data without performing any source read.
pub fn project_leaderboard_sources(
    input: LeaderboardSourcesInput<'_>,
) -> Result<ProjectedLeaderboardSources, LeaderboardSourcesError> {
    validate_route(input.matched)?;
    let observed_at = ecmascript_iso(input.observed_at_millis)
        .ok_or(LeaderboardSourcesError::InvalidObservedAt)?;
    let enabled = !matches!(input.held, HeldLeaderboardSources::Disabled);
    let mut output = Vec::with_capacity(2_048);
    push_features(&mut output, &observed_at, enabled);
    let leaderboard_indexing_enabled = match input.held {
        HeldLeaderboardSources::Disabled => {
            push_notices(&mut output, &observed_at, empty_notices());
            push_empty_route_data(&mut output, input.matched, &observed_at)?;
            false
        }
        HeldLeaderboardSources::Index {
            content,
            terminals,
            vessels,
        } => {
            // the index route is the only route allowed to consume collection records
            if input.matched.route.id != "leaderboards" {
                return Err(LeaderboardSourcesError::MissingSource);
            }
            push_notices(&mut output, &observed_at, content.notices);
            push_index(&mut output, &observed_at, terminals, vessels)?;
            content.leaderboard_indexing_enabled
        }
        HeldLeaderboardSources::Detail {
            content,
            entity,
            leaderboard,
        } => {
            validate_detail(input.matched, entity, leaderboard)?;
            push_notices(&mut output, &observed_at, content.notices);
            push_detail(&mut output, &observed_at, entity, leaderboard)?;
            content.leaderboard_indexing_enabled
        }
    };
    output.push(b'}');
    // one source set cannot already exceed the complete renderer frame bound
    if output.len() > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(LeaderboardSourcesError::TooLarge);
    }
    Ok(ProjectedLeaderboardSources {
        json: output,
        leaderboard_indexing_enabled,
    })
}

/// Validate exact route family, source inventory, paths and parameter serialization.
fn validate_route(matched: &PublicRouteMatch) -> Result<(), LeaderboardSourcesError> {
    let resolution = classify_public_route_pure(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: &matched.route_path,
            raw_search: "",
        },
        None,
    );
    // only an exact canonical eligible match can own source projection
    let exact =
        matches!(resolution, CanonicalResolution::Eligible(expected) if &expected == matched);
    let valid = match matched.route.id {
        "leaderboards" => matched.route.required_sources == INDEX_SOURCES,
        "leaderboards-terminal" | "leaderboards-vessel" => {
            matched.route.required_sources == DETAIL_SOURCES
        }
        _ => false,
    };
    // detached route definitions or query-bearing variants cannot own these source bytes
    if !exact || !valid {
        return Err(LeaderboardSourcesError::InvalidRoute);
    }
    Ok(())
}

/// Validate the selected entity and privacy-filtered generated leaderboard.
fn validate_detail(
    matched: &PublicRouteMatch,
    entity: SelectedLeaderboardEntity<'_>,
    leaderboard: &Leaderboard,
) -> Result<(), LeaderboardSourcesError> {
    let expected = match entity.kind {
        LeaderboardEntityKind::Terminal => (
            "leaderboards-terminal",
            matched.params.terminal_id.as_deref(),
        ),
        LeaderboardEntityKind::Vessel => {
            ("leaderboards-vessel", matched.params.vessel_id.as_deref())
        }
    };
    // route kind, request id and returned leaderboard id must stay identical
    if matched.route.id != expected.0
        || expected.1 != Some(entity.id)
        || leaderboard.entity_id != entity.id
        || leaderboard.period != LeaderboardPeriod::All
    {
        return Err(LeaderboardSourcesError::InvalidEntity);
    }
    Ok(())
}

/// Append the always-first public feature source.
fn push_features(output: &mut Vec<u8>, observed_at: &str, enabled: bool) {
    output.extend_from_slice(br#"{"features":{"outcome":"value","observedAt":"#);
    push_json_string(output, observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"leaderboardsEnabled":"#);
    push_bool(output, enabled);
    output.extend_from_slice(br#"}},"notices":{"outcome":"#);
}

/// Append actual content notices after the feature source.
fn push_notices(output: &mut Vec<u8>, observed_at: &str, notices: HomeNotices<'_>) {
    push_notice_source(output, observed_at, notices);
}

/// Return the canonical disabled notice payload without reading content.
const fn empty_notices() -> HomeNotices<'static> {
    HomeNotices {
        announcements: &[],
        maintenance_enabled: false,
        maintenance_message: "",
    }
}

/// Append the exact canonical empty payload selected by the disabled route.
fn push_empty_route_data(
    output: &mut Vec<u8>,
    matched: &PublicRouteMatch,
    observed_at: &str,
) -> Result<(), LeaderboardSourcesError> {
    match matched.route.id {
        "leaderboards" => {
            output.extend_from_slice(br#","leaderboardIndex":{"outcome":"empty","observedAt":"#);
            push_json_string(output, observed_at);
            output.extend_from_slice(
                br#","sourceUpdatedAt":null,"value":{"defaultPeriod":"all","entities":[]}}"#,
            );
        }
        "leaderboards-terminal" | "leaderboards-vessel" => {
            output.extend_from_slice(br#","leaderboard":{"outcome":"empty","observedAt":"#);
            push_json_string(output, observed_at);
            output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"entity":{"id":"","kind":"system","label":""},"entityId":"","period":"all","ranks":[]}}"#);
        }
        _ => return Err(LeaderboardSourcesError::InvalidRoute),
    }
    Ok(())
}

/// Append the enabled index outcome after ordering both held object collections.
fn push_index(
    output: &mut Vec<u8>,
    observed_at: &str,
    terminals: &[LeaderboardTerminalSummary<'_>],
    vessels: &[LeaderboardVesselSummary<'_>],
) -> Result<(), LeaderboardSourcesError> {
    let terminals = ordered_records(terminals, |record| record.source_key)?;
    let vessels = ordered_records(vessels, |record| record.source_key)?;
    output.extend_from_slice(br#","leaderboardIndex":{"outcome":"#);
    let empty = terminals.is_empty() && vessels.is_empty();
    // only an index with no entities receives the canonical empty outcome
    push_json_string(output, if empty { "empty" } else { "value" });
    output.extend_from_slice(br#","observedAt":"#);
    push_json_string(output, observed_at);
    output.extend_from_slice(
        br#","sourceUpdatedAt":null,"value":{"defaultPeriod":"all","entities":["#,
    );
    let mut position = 0_usize;
    // terminal object values always precede vessel object values
    for terminal in terminals {
        push_entity(
            output,
            &mut position,
            terminal.id,
            LeaderboardEntityKind::Terminal,
            terminal.name,
        );
    }
    // preserve the vessel object's independent JavaScript property order
    for vessel in vessels {
        push_entity(
            output,
            &mut position,
            vessel.id,
            LeaderboardEntityKind::Vessel,
            vessel.name,
        );
    }
    output.extend_from_slice(b"]}}");
    Ok(())
}

/// Append one selected leaderboard with service-owned rank order unchanged.
fn push_detail(
    output: &mut Vec<u8>,
    observed_at: &str,
    entity: SelectedLeaderboardEntity<'_>,
    leaderboard: &Leaderboard,
) -> Result<(), LeaderboardSourcesError> {
    output.extend_from_slice(br#","leaderboard":{"outcome":"value","observedAt":"#);
    push_json_string(output, observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"entityId":"#);
    push_json_string(output, &leaderboard.entity_id);
    output.extend_from_slice(br#","period":"#);
    push_json_string(output, leaderboard.period.as_str());
    output.extend_from_slice(br#","ranks":["#);
    // the privacy-filtered service already owns rank order
    for (position, rank) in leaderboard.ranks.iter().enumerate() {
        // delimit rank objects after the first
        if position > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"label":"#);
        push_json_string(output, &rank.label);
        output.extend_from_slice(br#","score":"#);
        push_number(output, rank.score)?;
        output.extend_from_slice(br#","supporterBadge":"#);
        push_bool(output, rank.supporter_badge);
        output.extend_from_slice(br#","rank":"#);
        push_number(output, rank.rank)?;
        output.push(b'}');
    }
    output.extend_from_slice(br#"],"entity":{"id":"#);
    push_json_string(output, entity.id);
    output.extend_from_slice(br#","kind":"#);
    push_json_string(output, entity.kind.as_str());
    output.extend_from_slice(br#","label":"#);
    push_json_string(output, entity.label);
    output.extend_from_slice(b"}}}");
    Ok(())
}

/// Append one index entity with exact id, kind and label property order.
fn push_entity(
    output: &mut Vec<u8>,
    position: &mut usize,
    id: &str,
    kind: LeaderboardEntityKind,
    label: &str,
) {
    // delimit entity objects after the first
    if *position > 0 {
        output.push(b',');
    }
    *position += 1;
    output.extend_from_slice(br#"{"id":"#);
    push_json_string(output, id);
    output.extend_from_slice(br#","kind":"#);
    push_json_string(output, kind.as_str());
    output.extend_from_slice(br#","label":"#);
    push_json_string(output, label);
    output.push(b'}');
}

/// Order one held object map using JavaScript `Object.values` property rules.
fn ordered_records<T>(
    records: &[T],
    source_key: impl Fn(&T) -> &str,
) -> Result<Vec<&T>, LeaderboardSourcesError> {
    let mut keys = HashSet::with_capacity(records.len());
    let mut indices = Vec::new();
    let mut strings = Vec::new();
    // separate canonical array indices from insertion-ordered string properties
    for record in records {
        let key = source_key(record);
        // one object cannot enumerate the same own property twice
        if !keys.insert(key) {
            return Err(LeaderboardSourcesError::DuplicateSourceKey);
        }
        match array_index(key) {
            Some(index) => indices.push((index, record)),
            None => strings.push(record),
        }
    }
    indices.sort_by_key(|(index, _)| *index);
    Ok(indices
        .into_iter()
        .map(|(_, record)| record)
        .chain(strings)
        .collect())
}

/// Parse the exact JavaScript array-index property-name range.
fn array_index(key: &str) -> Option<u32> {
    let bytes = key.as_bytes();
    // reject empty, nondecimal and noncanonical leading-zero spellings
    if bytes.is_empty()
        || (bytes.len() > 1 && bytes[0] == b'0')
        || bytes.iter().any(|byte| !byte.is_ascii_digit())
    {
        return None;
    }
    let mut value = 0_u32;
    // accumulate only values representable by JavaScript uint32 conversion
    for byte in bytes {
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(*byte - b'0'))?;
    }
    // uint32 max is the sentinel excluded from array-index property names
    (value != u32::MAX).then_some(value)
}

/// Append one finite ECMAScript number spelling.
fn push_number(output: &mut Vec<u8>, value: f64) -> Result<(), LeaderboardSourcesError> {
    // the public source validator rejects nonfinite rank values
    if !value.is_finite() {
        return Err(LeaderboardSourcesError::InvalidNumber);
    }
    let text = js_number_text::number_to_string(value)
        .map_err(|_| LeaderboardSourcesError::NumberFormatting)?;
    output.extend_from_slice(text.as_str().as_bytes());
    Ok(())
}

/// Append one JSON boolean literal.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    // JSON boolean spelling is fixed by the held value
    output.extend_from_slice(if value { b"true" } else { b"false" });
}
