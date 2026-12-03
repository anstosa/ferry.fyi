//! Canonical home snapshot production from already selected public inputs.

use super::{
    document_cache::HostProfile,
    protocol::SSR_RENDERER_MAX_FRAME_BYTES,
    route_match::{FixedMetadata, PublicSsrSourceKey, ROUTES, RouteDefinition},
    snapshot_json::{
        AdCampaignCreative, OwnedValidatedSnapshot,
        scalars::{ecmascript_iso, js_number_text, push_json_string},
    },
};
use std::cmp::Ordering;
use std::collections::HashSet;

type OrderedTerminal<'a> = (Option<u32>, usize, &'a HomeTerminalSummary<'a>);

/// narrow public address projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeAddress<'a> {
    pub city: Option<&'a str>,
    pub line1: Option<&'a str>,
    pub line2: Option<&'a str>,
    pub state: Option<&'a str>,
    pub zip: Option<&'a str>,
}

/// narrow public terminal location projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeTerminalLocation<'a> {
    pub address: Option<HomeAddress<'a>>,
    pub latitude: f64,
    pub link: Option<&'a str>,
    pub longitude: f64,
}

/// sanitized terminal summary with its original property key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeTerminalSummary<'a> {
    pub abbreviation: &'a str,
    pub id: &'a str,
    pub location: HomeTerminalLocation<'a>,
    pub name: &'a str,
    pub source_key: &'a str,
}

/// narrow public announcement projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HomeAnnouncement<'a> {
    pub body: &'a str,
    pub id: &'a str,
    pub title: &'a str,
}

/// selected public notices without crawler controls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HomeNotices<'a> {
    pub announcements: &'a [HomeAnnouncement<'a>],
    pub maintenance_enabled: bool,
    pub maintenance_message: &'a str,
}

/// trusted effective creative selected before loading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeSelectedAd<'a> {
    pub creative: Option<&'a AdCampaignCreative>,
    pub placement_key: &'a str,
}

/// complete owner-supplied home inputs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HomeSnapshotInput<'a> {
    pub ad: HomeSelectedAd<'a>,
    pub leaderboards_enabled: bool,
    pub notices: HomeNotices<'a>,
    pub terminals: &'a [HomeTerminalSummary<'a>],
}

/// retain validated home bytes and identity.
#[derive(Debug, PartialEq)]
pub struct HomeSnapshot {
    validated_snapshot: OwnedValidatedSnapshot,
}

impl HomeSnapshot {
    /// borrow validated snapshot bytes.
    pub fn snapshot_json(&self) -> &[u8] {
        self.validated_snapshot.json()
    }

    /// transfer validated snapshot bytes.
    pub fn into_snapshot_json(self) -> Vec<u8> {
        self.validated_snapshot.into_json()
    }

    /// transfer the validation token and bytes.
    pub fn into_validated_snapshot(self) -> OwnedValidatedSnapshot {
        self.validated_snapshot
    }
}

/// fail closed on unsupported home inputs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HomeSnapshotError {
    ClockOutOfRange,
    DuplicateTerminalKey,
    GeneratedSnapshotInvalid,
    InputTooLarge,
    InvalidAdBinding,
    InvalidCoordinate,
    InvalidRoutePolicy,
    NumberFormatting,
    UnsupportedHost,
    UnsupportedSources,
}

/// produce one validated home snapshot without effects.
pub fn produce_home_snapshot(
    route: &RouteDefinition,
    host: HostProfile,
    fixed_clock_millis: i64,
    input: HomeSnapshotInput<'_>,
) -> Result<HomeSnapshot, HomeSnapshotError> {
    let metadata = validate_home_policy(route, host)?;
    validate_ad(input.ad)?;
    let rendered_at =
        ecmascript_iso(fixed_clock_millis).ok_or(HomeSnapshotError::ClockOutOfRange)?;
    let capacity = snapshot_capacity(input)?;
    let terminals = ordered_terminals(input.terminals)?;
    let mut output = Vec::with_capacity(capacity);
    push_snapshot_prefix(&mut output, metadata, &rendered_at);
    push_ad_source(&mut output, &rendered_at, input.ad);
    push_terminal_source(&mut output, &rendered_at, &terminals)?;
    push_feature_source(&mut output, &rendered_at, input.leaderboards_enabled);
    push_notice_source(&mut output, &rendered_at, input.notices);
    output.extend_from_slice(br#"},"version":6}"#);
    let validated_snapshot = OwnedValidatedSnapshot::from_json(output)
        .map_err(|_| HomeSnapshotError::GeneratedSnapshotInvalid)?;
    Ok(HomeSnapshot { validated_snapshot })
}

/// validate the generated home route boundary.
fn validate_home_policy(
    route: &RouteDefinition,
    host: HostProfile,
) -> Result<FixedMetadata, HomeSnapshotError> {
    // the status host maps its root to today
    if host != HostProfile::FerryFyi {
        return Err(HomeSnapshotError::UnsupportedHost);
    }
    const SOURCES: &[PublicSsrSourceKey] = &[
        PublicSsrSourceKey::Ad,
        PublicSsrSourceKey::Terminals,
        PublicSsrSourceKey::Features,
        PublicSsrSourceKey::Notices,
    ];
    // source order controls object insertion order
    if route.required_sources != SOURCES {
        return Err(HomeSnapshotError::UnsupportedSources);
    }
    let canonical = ROUTES
        .iter()
        .find(|candidate| candidate.id == "home")
        .ok_or(HomeSnapshotError::InvalidRoutePolicy)?;
    // every generated route and metadata field is identity-bearing
    if route != canonical {
        return Err(HomeSnapshotError::InvalidRoutePolicy);
    }
    canonical
        .ferry_metadata
        .ok_or(HomeSnapshotError::InvalidRoutePolicy)
}

/// validate the selected home ad identity.
fn validate_ad(ad: HomeSelectedAd<'_>) -> Result<(), HomeSnapshotError> {
    // home accepts only its site-wide placement
    if ad.placement_key != "home"
        || ad
            .creative
            .is_some_and(|creative| creative.placement_key != ad.placement_key)
    {
        return Err(HomeSnapshotError::InvalidAdBinding);
    }
    Ok(())
}

/// reproduce object-values ordering.
fn ordered_terminals<'a>(
    terminals: &'a [HomeTerminalSummary<'a>],
) -> Result<Vec<OrderedTerminal<'a>>, HomeSnapshotError> {
    let mut keys = HashSet::with_capacity(terminals.len());
    let mut ordered = Vec::with_capacity(terminals.len());
    // validate each property and retain insertion order
    for (position, terminal) in terminals.iter().enumerate() {
        // duplicate source keys cannot coexist
        if !keys.insert(terminal.source_key) {
            return Err(HomeSnapshotError::DuplicateTerminalKey);
        }
        // public terminal coordinates must remain finite
        if !terminal.location.latitude.is_finite() || !terminal.location.longitude.is_finite() {
            return Err(HomeSnapshotError::InvalidCoordinate);
        }
        ordered.push((
            javascript_array_index(terminal.source_key),
            position,
            terminal,
        ));
    }
    // integer keys precede ordinary strings
    ordered.sort_by(|left, right| match (left.0, right.0) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => left.1.cmp(&right.1),
    });
    Ok(ordered)
}

/// parse one ecmascript array-index name.
fn javascript_array_index(value: &str) -> Option<u32> {
    let bytes = value.as_bytes();
    // signed and leading-zero names stay strings
    if bytes.is_empty() || (bytes.len() > 1 && bytes.first() == Some(&b'0')) {
        return None;
    }
    let mut result = 0u64;
    // accept only unsigned decimal spelling
    for byte in bytes {
        // non-decimal bytes stay string keys
        if !byte.is_ascii_digit() {
            return None;
        }
        result = result * 10 + u64::from(byte - b'0');
        // the maximum u32 is not an array index
        if result >= u64::from(u32::MAX) {
            return None;
        }
    }
    u32::try_from(result).ok()
}

/// reserve bounded output capacity.
fn snapshot_capacity(input: HomeSnapshotInput<'_>) -> Result<usize, HomeSnapshotError> {
    let mut capacity = 4_096usize;
    capacity = capacity
        .checked_add(input.terminals.len().saturating_mul(256))
        .and_then(|value| value.checked_add(input.notices.announcements.len().saturating_mul(96)))
        .ok_or(HomeSnapshotError::InputTooLarge)?;
    // count selected creative strings
    if let Some(creative) = input.ad.creative {
        for value in [
            creative.advertiser_name.as_str(),
            creative.body.as_str(),
            creative.campaign_id.as_str(),
            creative.headline.as_str(),
            creative.placement_key.as_str(),
            creative.target_url.as_str(),
        ] {
            capacity = add_string_capacity(capacity, value)?;
        }
    }
    capacity = add_string_capacity(capacity, input.ad.placement_key)?;
    // count sanitized terminal strings
    for terminal in input.terminals {
        for value in [terminal.abbreviation, terminal.id, terminal.name] {
            capacity = add_string_capacity(capacity, value)?;
        }
        // count only present address strings
        if let Some(address) = terminal.location.address {
            for value in [
                address.city,
                address.line1,
                address.line2,
                address.state,
                address.zip,
            ]
            .into_iter()
            .flatten()
            {
                capacity = add_string_capacity(capacity, value)?;
            }
        }
        // count the optional public link
        if let Some(link) = terminal.location.link {
            capacity = add_string_capacity(capacity, link)?;
        }
    }
    // count projected notice strings
    for announcement in input.notices.announcements {
        for value in [announcement.body, announcement.id, announcement.title] {
            capacity = add_string_capacity(capacity, value)?;
        }
    }
    capacity = add_string_capacity(capacity, input.notices.maintenance_message)?;
    // renderer frames own the output ceiling
    if capacity > SSR_RENDERER_MAX_FRAME_BYTES {
        return Err(HomeSnapshotError::InputTooLarge);
    }
    Ok(capacity)
}

/// add one escaped string size.
fn add_string_capacity(capacity: usize, value: &str) -> Result<usize, HomeSnapshotError> {
    capacity
        .checked_add(json_string_length(value)?)
        .ok_or(HomeSnapshotError::InputTooLarge)
}

/// count one json string.
fn json_string_length(value: &str) -> Result<usize, HomeSnapshotError> {
    value.bytes().try_fold(2usize, |count, byte| {
        let width = match byte {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0..=31 => 6,
            _ => 1,
        };
        count
            .checked_add(width)
            .ok_or(HomeSnapshotError::InputTooLarge)
    })
}

/// append fixed home identity fields.
fn push_snapshot_prefix(output: &mut Vec<u8>, metadata: FixedMetadata, rendered_at: &str) {
    output.extend_from_slice(br#"{"canonicalHost":"ferry.fyi","canonicalPath":"/","hostProfile":"ferry.fyi","indexability":"indexable","metadata":{"canonicalPath":"/","description":"#);
    push_json_string(output, metadata.description);
    output.extend_from_slice(br#","robots":"index,follow","title":"#);
    push_json_string(output, metadata.title);
    output.extend_from_slice(br#"},"normalizedUrl":{"path":"/","query":{}},"renderedAt":"#);
    push_json_string(output, rendered_at);
    output.extend_from_slice(
        br#","routeId":"home","routeParams":{},"sources":{"ad":{"outcome":"value","observedAt":"#,
    );
}

/// append the selected ad source.
fn push_ad_source(output: &mut Vec<u8>, rendered_at: &str, ad: HomeSelectedAd<'_>) {
    push_json_string(output, rendered_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"creative":"#);
    match ad.creative {
        Some(creative) => {
            output.extend_from_slice(br#"{"advertiserName":"#);
            push_json_string(output, &creative.advertiser_name);
            output.extend_from_slice(br#","body":"#);
            push_json_string(output, &creative.body);
            output.extend_from_slice(br#","campaignId":"#);
            push_json_string(output, &creative.campaign_id);
            output.extend_from_slice(br#","headline":"#);
            push_json_string(output, &creative.headline);
            output.extend_from_slice(br#","placementKey":"#);
            push_json_string(output, &creative.placement_key);
            output.extend_from_slice(br#","targetUrl":"#);
            push_json_string(output, &creative.target_url);
            output.push(b'}');
        }
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","placementKey":"#);
    push_json_string(output, ad.placement_key);
    output.extend_from_slice(br#"}},"terminals":{"outcome":"#);
}

/// append terminals or canonical empty data.
fn push_terminal_source(
    output: &mut Vec<u8>,
    rendered_at: &str,
    terminals: &[OrderedTerminal<'_>],
) -> Result<(), HomeSnapshotError> {
    push_json_string(
        output,
        match terminals.is_empty() {
            true => "empty",
            false => "value",
        },
    );
    output.extend_from_slice(br#","observedAt":"#);
    push_json_string(output, rendered_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":["#);
    // retain ecmascript property enumeration
    for (index, (_, _, terminal)) in terminals.iter().enumerate() {
        // delimit summaries after the first
        if index > 0 {
            output.push(b',');
        }
        push_terminal(output, terminal)?;
    }
    output.extend_from_slice(br#"]},"features":{"outcome":"value","observedAt":"#);
    Ok(())
}

/// append one sanitized terminal summary.
fn push_terminal(
    output: &mut Vec<u8>,
    terminal: &HomeTerminalSummary<'_>,
) -> Result<(), HomeSnapshotError> {
    output.extend_from_slice(br#"{"abbreviation":"#);
    push_json_string(output, terminal.abbreviation);
    output.extend_from_slice(br#","id":"#);
    push_json_string(output, terminal.id);
    output.extend_from_slice(br#","location":{"address":"#);
    match terminal.location.address {
        Some(address) => push_address(output, address),
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","latitude":"#);
    push_coordinate(output, terminal.location.latitude)?;
    output.extend_from_slice(br#","link":"#);
    push_nullable_string(output, terminal.location.link);
    output.extend_from_slice(br#","longitude":"#);
    push_coordinate(output, terminal.location.longitude)?;
    output.extend_from_slice(br#"},"name":"#);
    push_json_string(output, terminal.name);
    output.push(b'}');
    Ok(())
}

/// append one address object.
fn push_address(output: &mut Vec<u8>, address: HomeAddress<'_>) {
    output.extend_from_slice(br#"{"city":"#);
    push_nullable_string(output, address.city);
    output.extend_from_slice(br#","line1":"#);
    push_nullable_string(output, address.line1);
    output.extend_from_slice(br#","line2":"#);
    push_nullable_string(output, address.line2);
    output.extend_from_slice(br#","state":"#);
    push_nullable_string(output, address.state);
    output.extend_from_slice(br#","zip":"#);
    push_nullable_string(output, address.zip);
    output.push(b'}');
}

/// append the feature source.
fn push_feature_source(output: &mut Vec<u8>, rendered_at: &str, enabled: bool) {
    push_json_string(output, rendered_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"leaderboardsEnabled":"#);
    output.extend_from_slice(bool_text(enabled));
    output.extend_from_slice(br#"}},"notices":{"outcome":"#);
}

/// append empty or value notices.
pub(super) fn push_notice_source(
    output: &mut Vec<u8>,
    rendered_at: &str,
    notices: HomeNotices<'_>,
) {
    let empty = notices.announcements.is_empty()
        && !notices.maintenance_enabled
        && notices.maintenance_message.is_empty();
    push_json_string(
        output,
        match empty {
            true => "empty",
            false => "value",
        },
    );
    output.extend_from_slice(br#","observedAt":"#);
    push_json_string(output, rendered_at);
    output.extend_from_slice(br#","sourceUpdatedAt":null,"value":{"announcements":["#);
    // retain persisted announcement order
    for (index, announcement) in notices.announcements.iter().enumerate() {
        // delimit announcements after the first
        if index > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"body":"#);
        push_json_string(output, announcement.body);
        output.extend_from_slice(br#","id":"#);
        push_json_string(output, announcement.id);
        output.extend_from_slice(br#","title":"#);
        push_json_string(output, announcement.title);
        output.push(b'}');
    }
    output.extend_from_slice(br#"],"maintenance":{"enabled":"#);
    output.extend_from_slice(bool_text(notices.maintenance_enabled));
    output.extend_from_slice(br#","message":"#);
    push_json_string(output, notices.maintenance_message);
    output.extend_from_slice(b"}}}");
}

/// borrow one json boolean spelling.
const fn bool_text(value: bool) -> &'static [u8] {
    match value {
        true => b"true",
        false => b"false",
    }
}

/// append one nullable json string.
fn push_nullable_string(output: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(value) => push_json_string(output, value),
        None => output.extend_from_slice(b"null"),
    }
}

/// append one exact ecmascript number.
fn push_coordinate(output: &mut Vec<u8>, value: f64) -> Result<(), HomeSnapshotError> {
    let text =
        js_number_text::number_to_string(value).map_err(|_| HomeSnapshotError::NumberFormatting)?;
    output.extend_from_slice(text.as_str().as_bytes());
    Ok(())
}
