//! Typed public SSR terminal projection with injected HTML-to-plain-text custody.

use super::snapshot_scalars::{js_number_text, push_json_string};

/// Exact conversion options used by the current TypeScript projector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HtmlToPlainTextOptions {
    pub preserve_newlines: bool,
    pub wordwrap: bool,
}

pub const TERMINAL_HTML_OPTIONS: HtmlToPlainTextOptions = HtmlToPlainTextOptions {
    preserve_newlines: true,
    wordwrap: false,
};

/// Preserve JavaScript missing, null, string, and non-string guard states.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GuardedString<'a> {
    Missing,
    Null,
    String(&'a str),
    NonString,
}

/// Preserve one required null-or-number terminal scalar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NullableNumber {
    Null,
    Number(f64),
}

/// Exact terminal-information keys from the shared contract.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalInfoKey {
    Ada,
    Airport,
    Bicycle,
    Construction,
    Food,
    Lost,
    Motorcycle,
    Parking,
    Security,
    Train,
    Truck,
}

/// One enumerated terminal-information source property.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalInfoEntry<'a> {
    pub key: TerminalInfoKey,
    pub value: GuardedString<'a>,
}

/// Nonrecursive terminal identity used for the terminal and its mates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalIdentity<'a> {
    pub abbreviation: &'a str,
    pub id: &'a str,
    pub name: &'a str,
}

/// Exact optional terminal address source fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalAddressInput<'a> {
    pub city: Option<&'a str>,
    pub line1: Option<&'a str>,
    pub line2: Option<&'a str>,
    pub state: Option<&'a str>,
    pub zip: Option<&'a str>,
}

/// Exact terminal location source fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalLocationInput<'a> {
    pub address: Option<TerminalAddressInput<'a>>,
    pub latitude: f64,
    pub link: Option<&'a str>,
    pub longitude: f64,
}

/// Exact public bulletin levels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BulletinLevel {
    Low,
    Info,
    High,
}

/// Exact typed bulletin passed through by the terminal projector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalBulletin<'a> {
    pub body_html: &'a str,
    pub body_text: &'a str,
    pub date: f64,
    pub level: BulletinLevel,
    pub route_prefix: &'a str,
    pub terminal_id: &'a str,
    pub title: &'a str,
    pub url: Option<&'a str>,
}

/// Exact camera point fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalCameraPoint {
    pub latitude: f64,
    pub longitude: f64,
}

/// Exact camera image fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalCameraImage<'a> {
    pub height: f64,
    pub url: &'a str,
    pub width: f64,
}

/// Exact optional camera owner fields.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalCameraOwner<'a> {
    pub name: &'a str,
    pub url: &'a str,
}

/// Exact typed camera passed through by the terminal projector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalCamera<'a> {
    pub car_capacity: NullableNumber,
    pub cars_to_boat: NullableNumber,
    pub id: &'a str,
    pub image: TerminalCameraImage<'a>,
    pub is_active: bool,
    pub location: TerminalCameraPoint,
    pub order_from_terminal: f64,
    pub owner: Option<TerminalCameraOwner<'a>>,
    pub terminal_id: &'a str,
    pub title: &'a str,
}

/// Exact typed galley-hours rule passed through by the route projector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GalleyHoursRule<'a> {
    pub vessel_position: f64,
    pub days: &'a [f64],
    pub start_time: &'a str,
    pub end_time: &'a str,
}

/// Exact typed terminal route source fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalRouteInput<'a> {
    pub abbreviation: &'a str,
    pub average_vehicle_capacity: Option<f64>,
    pub crossing_time: f64,
    pub date: &'a str,
    pub description: &'a str,
    pub galley_hours: Option<&'a [GalleyHoursRule<'a>]>,
    pub id: &'a str,
    pub normal_vehicle_capacity: Option<f64>,
    pub normal_vehicle_max_capacity: Option<f64>,
    pub terminal_ids: &'a [&'a str],
}

/// One enumerated route-map source property.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalRouteEntry<'a> {
    pub key: &'a str,
    pub route: TerminalRouteInput<'a>,
}

/// Exact typed wait-time source fields with runtime string guards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalWaitTimeInput<'a> {
    pub description: GuardedString<'a>,
    pub time: f64,
    pub title: GuardedString<'a>,
}

/// Complete typed input allow-list for one terminal projection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerminalProjectionInput<'a> {
    pub identity: TerminalIdentity<'a>,
    pub bulletins: &'a [TerminalBulletin<'a>],
    pub cameras: &'a [TerminalCamera<'a>],
    pub has_elevator: bool,
    pub has_food: bool,
    pub has_overhead_loading: bool,
    pub has_restroom: bool,
    pub has_waiting_room: bool,
    pub info: &'a [TerminalInfoEntry<'a>],
    pub location: TerminalLocationInput<'a>,
    pub mates: Option<&'a [TerminalIdentity<'a>]>,
    pub popularity: f64,
    pub routes: Option<&'a [TerminalRouteEntry<'a>]>,
    pub terminal_url: Option<&'a str>,
    pub vessel_watch_url: Option<&'a str>,
    pub wait_times: &'a [TerminalWaitTimeInput<'a>],
}

/// Retain only real fields whose source work precedes final terminal validation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeferredTerminalProjectionInput<'a> {
    pub camera_ids: &'a [&'a str],
    pub identity: TerminalIdentity<'a>,
    pub info: &'a [TerminalInfoEntry<'a>],
    pub mates: Option<&'a [TerminalIdentity<'a>]>,
    pub routes: Option<&'a [TerminalRouteEntry<'a>]>,
    pub wait_times: &'a [TerminalWaitTimeInput<'a>],
}

/// Separate complete public shape from a malformed shape retained until final validation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TerminalProjectionSource<'a> {
    Complete(TerminalProjectionInput<'a>),
    DeferredIntegrity(DeferredTerminalProjectionInput<'a>),
}

impl<'a> TerminalProjectionSource<'a> {
    /// Borrow the exact raw identity needed by route selection and source requests.
    pub const fn identity(&self) -> TerminalIdentity<'a> {
        match self {
            Self::Complete(input) => input.identity,
            Self::DeferredIntegrity(input) => input.identity,
        }
    }

    /// Borrow raw camera IDs even when a different public terminal field is malformed.
    pub fn with_camera_ids<T>(&self, use_ids: impl FnOnce(&[&str]) -> T) -> T {
        match self {
            Self::Complete(input) => {
                let ids = input
                    .cameras
                    .iter()
                    .map(|camera| camera.id)
                    .collect::<Vec<_>>();
                use_ids(&ids)
            }
            Self::DeferredIntegrity(input) => use_ids(input.camera_ids),
        }
    }

    /// Borrow the exact raw mate identities needed by direction and cardinality checks.
    pub const fn mates(&self) -> Option<&'a [TerminalIdentity<'a>]> {
        match self {
            Self::Complete(input) => input.mates,
            Self::DeferredIntegrity(input) => input.mates,
        }
    }
}

/// Projected terminal information after HTML conversion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectedTerminalInfoEntry {
    pub key: TerminalInfoKey,
    pub value: String,
}

/// Exact public terminal location.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedTerminalLocation<'a> {
    pub address: Option<TerminalAddressInput<'a>>,
    pub latitude: f64,
    pub link: Option<&'a str>,
    pub longitude: f64,
}

/// Exact projected public route fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedTerminalRoute<'a> {
    pub abbreviation: &'a str,
    pub average_vehicle_capacity: Option<f64>,
    pub crossing_time: f64,
    pub date: &'a str,
    pub description: &'a str,
    pub galley_hours: Option<&'a [GalleyHoursRule<'a>]>,
    pub id: &'a str,
    pub normal_vehicle_capacity: Option<f64>,
    pub normal_vehicle_max_capacity: Option<f64>,
    pub terminal_ids: &'a [&'a str],
}

/// One projected route-map property.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedTerminalRouteEntry<'a> {
    pub key: &'a str,
    pub route: ProjectedTerminalRoute<'a>,
}

/// Exact projected public wait-time fields.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedTerminalWaitTime<'a> {
    pub description: String,
    pub time: f64,
    pub title: Option<&'a str>,
}

/// Complete public terminal projection required by Today and route snapshots.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedTerminal<'a> {
    pub identity: TerminalIdentity<'a>,
    pub bulletins: &'a [TerminalBulletin<'a>],
    pub cameras: &'a [TerminalCamera<'a>],
    pub has_elevator: bool,
    pub has_food: bool,
    pub has_overhead_loading: bool,
    pub has_restroom: bool,
    pub has_waiting_room: bool,
    pub info: Vec<ProjectedTerminalInfoEntry>,
    pub location: ProjectedTerminalLocation<'a>,
    pub mates: &'a [TerminalIdentity<'a>],
    pub popularity: f64,
    pub routes: Vec<ProjectedTerminalRouteEntry<'a>>,
    pub terminal_url: Option<&'a str>,
    pub vessel_watch_url: Option<&'a str>,
    pub wait_times: Vec<ProjectedTerminalWaitTime<'a>>,
}

/// Retain optional complete output while structural rejection remains deferred to the document.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalProjectionOutcome<'a> {
    projected: Option<ProjectedTerminal<'a>>,
}

impl<'a> TerminalProjectionOutcome<'a> {
    /// Construct the explicit deferred-integrity state without a fabricated terminal.
    pub const fn deferred_integrity() -> Self {
        Self { projected: None }
    }

    /// Consume one outcome at the final validation boundary.
    pub fn into_projected(self) -> Option<ProjectedTerminal<'a>> {
        self.projected
    }
}

/// Fail closed on conversion errors or impossible duplicate record properties.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalProjectionError<E> {
    HtmlToPlainText(E),
    DuplicateInfoKey,
    DuplicateRouteKey,
    NumberFormatting,
}

/// Project one complete terminal with explicit fallible HTML conversion.
pub fn project_terminal<'a, E>(
    terminal: TerminalProjectionInput<'a>,
    route_date: &'a str,
    mut html_to_plain_text: impl FnMut(&str, HtmlToPlainTextOptions) -> Result<String, E>,
) -> Result<ProjectedTerminal<'a>, TerminalProjectionError<E>> {
    let (info, routes, wait_times) = project_terminal_effects(
        terminal.info,
        terminal.routes,
        terminal.wait_times,
        route_date,
        &mut html_to_plain_text,
    )?;
    Ok(ProjectedTerminal {
        identity: terminal.identity,
        bulletins: terminal.bulletins,
        cameras: terminal.cameras,
        has_elevator: terminal.has_elevator,
        has_food: terminal.has_food,
        has_overhead_loading: terminal.has_overhead_loading,
        has_restroom: terminal.has_restroom,
        has_waiting_room: terminal.has_waiting_room,
        info,
        location: ProjectedTerminalLocation {
            address: terminal.location.address,
            latitude: terminal.location.latitude,
            link: terminal.location.link,
            longitude: terminal.location.longitude,
        },
        mates: terminal.mates.unwrap_or(&[]),
        popularity: terminal.popularity,
        routes,
        terminal_url: terminal.terminal_url,
        vessel_watch_url: terminal.vessel_watch_url,
        wait_times,
    })
}

/// Run exact `toTerminal` conversion work while retaining malformed shape until final validation.
pub fn project_terminal_source<'a, E>(
    source: TerminalProjectionSource<'a>,
    route_date: &'a str,
    mut html_to_plain_text: impl FnMut(&str, HtmlToPlainTextOptions) -> Result<String, E>,
) -> Result<TerminalProjectionOutcome<'a>, TerminalProjectionError<E>> {
    match source {
        TerminalProjectionSource::Complete(input) => {
            project_terminal(input, route_date, html_to_plain_text).map(|projected| {
                TerminalProjectionOutcome {
                    projected: Some(projected),
                }
            })
        }
        TerminalProjectionSource::DeferredIntegrity(input) => {
            project_terminal_effects(
                input.info,
                input.routes,
                input.wait_times,
                route_date,
                &mut html_to_plain_text,
            )?;
            Ok(TerminalProjectionOutcome::deferred_integrity())
        }
    }
}

type ProjectedTerminalEffects<'a> = (
    Vec<ProjectedTerminalInfoEntry>,
    Vec<ProjectedTerminalRouteEntry<'a>>,
    Vec<ProjectedTerminalWaitTime<'a>>,
);

/// Share exact information, route, and wait-time work across complete and deferred sources.
fn project_terminal_effects<'a, E>(
    terminal_info: &'a [TerminalInfoEntry<'a>],
    terminal_routes: Option<&'a [TerminalRouteEntry<'a>]>,
    terminal_wait_times: &'a [TerminalWaitTimeInput<'a>],
    route_date: &'a str,
    html_to_plain_text: &mut impl FnMut(&str, HtmlToPlainTextOptions) -> Result<String, E>,
) -> Result<ProjectedTerminalEffects<'a>, TerminalProjectionError<E>> {
    let mut info_keys = [false; 11];
    let mut info = Vec::with_capacity(terminal_info.len());
    // preserve Object.entries order while rejecting impossible duplicate properties
    for entry in terminal_info {
        // a typed record cannot enumerate the same property twice
        let key_index = terminal_info_key_index(entry.key);
        if std::mem::replace(&mut info_keys[key_index], true) {
            return Err(TerminalProjectionError::DuplicateInfoKey);
        }
        // the current source filters every non-string information value
        if let GuardedString::String(html) = entry.value {
            let text = html_to_plain_text(html, TERMINAL_HTML_OPTIONS)
                .map_err(TerminalProjectionError::HtmlToPlainText)?;
            info.push(ProjectedTerminalInfoEntry {
                key: entry.key,
                value: trim_ecmascript(&text).to_owned(),
            });
        }
    }
    let mut routes = Vec::with_capacity(terminal_routes.map_or(0, <[_]>::len));
    // missing and null route records both project as an empty object
    for entry in terminal_routes.unwrap_or(&[]) {
        // a typed record cannot enumerate the same property twice
        if routes
            .iter()
            .any(|projected: &ProjectedTerminalRouteEntry<'_>| projected.key == entry.key)
        {
            return Err(TerminalProjectionError::DuplicateRouteKey);
        }
        routes.push(ProjectedTerminalRouteEntry {
            key: entry.key,
            route: project_route(entry.route, route_date),
        });
    }
    let mut wait_times = Vec::with_capacity(terminal_wait_times.len());
    // preserve wait-time array order and convert only string descriptions
    for wait_time in terminal_wait_times {
        let description = match wait_time.description {
            GuardedString::String(html) => {
                let text = html_to_plain_text(html, TERMINAL_HTML_OPTIONS)
                    .map_err(TerminalProjectionError::HtmlToPlainText)?;
                trim_ecmascript(&text).to_owned()
            }
            GuardedString::Missing | GuardedString::Null | GuardedString::NonString => {
                String::new()
            }
        };
        let title = match wait_time.title {
            GuardedString::String(value) => Some(value),
            GuardedString::Missing | GuardedString::Null | GuardedString::NonString => None,
        };
        wait_times.push(ProjectedTerminalWaitTime {
            description,
            time: wait_time.time,
            title,
        });
    }
    Ok((info, routes, wait_times))
}

/// Project one terminal route with exact date and optional-field guards.
fn project_route<'a>(
    route: TerminalRouteInput<'a>,
    route_date: &'a str,
) -> ProjectedTerminalRoute<'a> {
    ProjectedTerminalRoute {
        abbreviation: route.abbreviation,
        average_vehicle_capacity: finite(route.average_vehicle_capacity),
        crossing_time: route.crossing_time,
        date: if valid_iso_date(route.date) {
            route.date
        } else {
            route_date
        },
        description: route.description,
        galley_hours: route.galley_hours,
        id: route.id,
        normal_vehicle_capacity: finite(route.normal_vehicle_capacity),
        normal_vehicle_max_capacity: finite(route.normal_vehicle_max_capacity),
        terminal_ids: route.terminal_ids,
    }
}

/// Retain one optional numeric route field only when finite.
const fn finite(value: Option<f64>) -> Option<f64> {
    // Number.isFinite rejects missing, null, NaN and infinities
    match value {
        Some(value) if value.is_finite() => Some(value),
        Some(_) | None => None,
    }
}

/// Validate the exact four-digit UTC calendar-date shape used by Luxon.
fn valid_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    // reject every shape outside the source regular expression
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return false;
    }
    let year = decimal(&bytes[0..4]);
    let month = decimal(&bytes[5..7]);
    let day = decimal(&bytes[8..10]);
    let maximum = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => return false,
    };
    (1..=maximum).contains(&day)
}

/// Decode one already-validated ASCII decimal slice.
fn decimal(bytes: &[u8]) -> u32 {
    // accumulate the fixed date component without allocation
    bytes
        .iter()
        .fold(0, |value, byte| value * 10 + u32::from(byte - b'0'))
}

/// Apply proleptic Gregorian leap-year rules, including year zero.
const fn is_leap_year(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// Apply ECMAScript `String.prototype.trim` to converted text.
fn trim_ecmascript(value: &str) -> &str {
    value.trim_matches(is_ecmascript_whitespace)
}

/// Match the ECMAScript WhiteSpace and LineTerminator code points.
const fn is_ecmascript_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'
            | '\u{000a}'
            | '\u{000b}'
            | '\u{000c}'
            | '\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'
            | '\u{2001}'
            | '\u{2002}'
            | '\u{2003}'
            | '\u{2004}'
            | '\u{2005}'
            | '\u{2006}'
            | '\u{2007}'
            | '\u{2008}'
            | '\u{2009}'
            | '\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// Serialize one complete projected terminal in current TypeScript insertion order.
pub fn projected_terminal_json(
    terminal: &ProjectedTerminal<'_>,
) -> Result<Vec<u8>, TerminalProjectionError<std::convert::Infallible>> {
    let mut bytes = Vec::new();
    push_projected_terminal(&mut bytes, terminal)?;
    Ok(bytes)
}

/// Append one terminal directly into a containing snapshot writer.
pub(super) fn push_projected_terminal(
    output: &mut Vec<u8>,
    terminal: &ProjectedTerminal<'_>,
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    output.extend_from_slice(br#"{"abbreviation":"#);
    push_json_string(output, terminal.identity.abbreviation);
    output.extend_from_slice(br#","id":"#);
    push_json_string(output, terminal.identity.id);
    output.extend_from_slice(br#","name":"#);
    push_json_string(output, terminal.identity.name);
    output.extend_from_slice(br#","bulletins":"#);
    push_bulletins(output, terminal.bulletins)?;
    output.extend_from_slice(br#","cameras":"#);
    push_cameras(output, terminal.cameras)?;
    output.extend_from_slice(br#","hasElevator":"#);
    push_bool(output, terminal.has_elevator);
    output.extend_from_slice(br#","hasFood":"#);
    push_bool(output, terminal.has_food);
    output.extend_from_slice(br#","hasOverheadLoading":"#);
    push_bool(output, terminal.has_overhead_loading);
    output.extend_from_slice(br#","hasRestroom":"#);
    push_bool(output, terminal.has_restroom);
    output.extend_from_slice(br#","hasWaitingRoom":"#);
    push_bool(output, terminal.has_waiting_room);
    output.extend_from_slice(br#","info":"#);
    push_info(output, &terminal.info);
    output.extend_from_slice(br#","location":"#);
    push_location(output, terminal.location)?;
    output.extend_from_slice(br#","mates":"#);
    push_identities(output, terminal.mates);
    output.extend_from_slice(br#","popularity":"#);
    push_json_number(output, terminal.popularity)?;
    output.extend_from_slice(br#","routes":"#);
    push_routes(output, &terminal.routes)?;
    output.extend_from_slice(br#","terminalUrl":"#);
    push_nullable_string(output, terminal.terminal_url);
    output.extend_from_slice(br#","vesselWatchUrl":"#);
    push_nullable_string(output, terminal.vessel_watch_url);
    output.extend_from_slice(br#","waitTimes":"#);
    push_wait_times(output, &terminal.wait_times)?;
    output.push(b'}');
    Ok(())
}

/// Append all typed bulletins without changing their values.
pub(super) fn push_bulletins(
    output: &mut Vec<u8>,
    bulletins: &[TerminalBulletin<'_>],
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    output.push(b'[');
    // preserve bulletin array order
    for (index, bulletin) in bulletins.iter().enumerate() {
        // delimit bulletins after the first item
        if index > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"bodyHTML":"#);
        push_json_string(output, bulletin.body_html);
        output.extend_from_slice(br#","bodyText":"#);
        push_json_string(output, bulletin.body_text);
        output.extend_from_slice(br#","date":"#);
        push_json_number(output, bulletin.date)?;
        output.extend_from_slice(br#","level":"#);
        push_json_string(output, bulletin_level_name(bulletin.level));
        output.extend_from_slice(br#","routePrefix":"#);
        push_json_string(output, bulletin.route_prefix);
        output.extend_from_slice(br#","terminalId":"#);
        push_json_string(output, bulletin.terminal_id);
        output.extend_from_slice(br#","title":"#);
        push_json_string(output, bulletin.title);
        // optional bulletin URL remains absent when missing
        if let Some(url) = bulletin.url {
            output.extend_from_slice(br#","url":"#);
            push_json_string(output, url);
        }
        output.push(b'}');
    }
    output.push(b']');
    Ok(())
}

/// Append all typed cameras in actual `Camera.serialize` property order.
fn push_cameras(
    output: &mut Vec<u8>,
    cameras: &[TerminalCamera<'_>],
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    output.push(b'[');
    // preserve camera array order
    for (index, camera) in cameras.iter().enumerate() {
        // delimit cameras after the first item
        if index > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"carCapacity":"#);
        push_nullable_number(output, camera.car_capacity)?;
        output.extend_from_slice(br#","carsToBoat":"#);
        push_nullable_number(output, camera.cars_to_boat)?;
        output.extend_from_slice(br#","id":"#);
        push_json_string(output, camera.id);
        output.extend_from_slice(br#","image":{"url":"#);
        push_json_string(output, camera.image.url);
        output.extend_from_slice(br#","width":"#);
        push_json_number(output, camera.image.width)?;
        output.extend_from_slice(br#","height":"#);
        push_json_number(output, camera.image.height)?;
        output.extend_from_slice(br#"},"isActive":"#);
        push_bool(output, camera.is_active);
        output.extend_from_slice(br#","location":{"latitude":"#);
        push_json_number(output, camera.location.latitude)?;
        output.extend_from_slice(br#","longitude":"#);
        push_json_number(output, camera.location.longitude)?;
        output.extend_from_slice(br#"},"orderFromTerminal":"#);
        push_json_number(output, camera.order_from_terminal)?;
        output.extend_from_slice(br#","owner":"#);
        // camera ownership remains explicitly null when absent
        match camera.owner {
            Some(owner) => {
                output.extend_from_slice(br#"{"name":"#);
                push_json_string(output, owner.name);
                output.extend_from_slice(br#","url":"#);
                push_json_string(output, owner.url);
                output.push(b'}');
            }
            None => output.extend_from_slice(b"null"),
        }
        output.extend_from_slice(br#","terminalId":"#);
        push_json_string(output, camera.terminal_id);
        output.extend_from_slice(br#","title":"#);
        push_json_string(output, camera.title);
        output.push(b'}');
    }
    output.push(b']');
    Ok(())
}

/// Append converted terminal information in source property order.
fn push_info(output: &mut Vec<u8>, info: &[ProjectedTerminalInfoEntry]) {
    output.push(b'{');
    // preserve Object.entries order after non-string filtering
    for (index, entry) in info.iter().enumerate() {
        // delimit information properties after the first item
        if index > 0 {
            output.push(b',');
        }
        push_json_string(output, terminal_info_key_name(entry.key));
        output.push(b':');
        push_json_string(output, &entry.value);
    }
    output.push(b'}');
}

/// Append the exact public terminal location.
fn push_location(
    output: &mut Vec<u8>,
    location: ProjectedTerminalLocation<'_>,
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    output.extend_from_slice(br#"{"address":"#);
    // missing and null source addresses both become JSON null
    match location.address {
        Some(address) => {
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
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","latitude":"#);
    push_json_number(output, location.latitude)?;
    output.extend_from_slice(br#","link":"#);
    push_nullable_string(output, location.link);
    output.extend_from_slice(br#","longitude":"#);
    push_json_number(output, location.longitude)?;
    output.push(b'}');
    Ok(())
}

/// Append all compact terminal identities.
fn push_identities(output: &mut Vec<u8>, identities: &[TerminalIdentity<'_>]) {
    output.push(b'[');
    // preserve mate array order
    for (index, identity) in identities.iter().enumerate() {
        // delimit mates after the first item
        if index > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"abbreviation":"#);
        push_json_string(output, identity.abbreviation);
        output.extend_from_slice(br#","id":"#);
        push_json_string(output, identity.id);
        output.extend_from_slice(br#","name":"#);
        push_json_string(output, identity.name);
        output.push(b'}');
    }
    output.push(b']');
}

/// Append the intentionally keyed public route map.
fn push_routes(
    output: &mut Vec<u8>,
    routes: &[ProjectedTerminalRouteEntry<'_>],
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    output.push(b'{');
    // preserve Object.entries route order
    for (index, entry) in routes.iter().enumerate() {
        // delimit route properties after the first item
        if index > 0 {
            output.push(b',');
        }
        push_json_string(output, entry.key);
        output.extend_from_slice(br#":{"abbreviation":"#);
        push_json_string(output, entry.route.abbreviation);
        output.extend_from_slice(br#","crossingTime":"#);
        push_json_number(output, entry.route.crossing_time)?;
        output.extend_from_slice(br#","date":"#);
        push_json_string(output, entry.route.date);
        output.extend_from_slice(br#","description":"#);
        push_json_string(output, entry.route.description);
        output.extend_from_slice(br#","id":"#);
        push_json_string(output, entry.route.id);
        output.extend_from_slice(br#","terminalIds":["#);
        // preserve terminal ID array order
        for (terminal_index, terminal_id) in entry.route.terminal_ids.iter().enumerate() {
            // delimit terminal IDs after the first item
            if terminal_index > 0 {
                output.push(b',');
            }
            push_json_string(output, terminal_id);
        }
        output.push(b']');
        // optional average capacity requires finite evidence
        if let Some(capacity) = entry.route.average_vehicle_capacity {
            output.extend_from_slice(br#","averageVehicleCapacity":"#);
            push_json_number(output, capacity)?;
        }
        // an explicitly present empty galley-hours array remains observable
        if let Some(hours) = entry.route.galley_hours {
            output.extend_from_slice(br#","galleyHours":"#);
            push_galley_hours(output, hours)?;
        }
        // optional normal capacity requires finite evidence
        if let Some(capacity) = entry.route.normal_vehicle_capacity {
            output.extend_from_slice(br#","normalVehicleCapacity":"#);
            push_json_number(output, capacity)?;
        }
        // optional maximum capacity requires finite evidence
        if let Some(capacity) = entry.route.normal_vehicle_max_capacity {
            output.extend_from_slice(br#","normalVehicleMaxCapacity":"#);
            push_json_number(output, capacity)?;
        }
        output.push(b'}');
    }
    output.push(b'}');
    Ok(())
}

/// Append all typed galley-hours rules without changing their values.
fn push_galley_hours(
    output: &mut Vec<u8>,
    hours: &[GalleyHoursRule<'_>],
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    output.push(b'[');
    // preserve galley-hours rule order
    for (index, rule) in hours.iter().enumerate() {
        // delimit rules after the first item
        if index > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"vesselPosition":"#);
        push_json_number(output, rule.vessel_position)?;
        output.extend_from_slice(br#","days":["#);
        // preserve day array order
        for (day_index, day) in rule.days.iter().enumerate() {
            // delimit days after the first item
            if day_index > 0 {
                output.push(b',');
            }
            push_json_number(output, *day)?;
        }
        output.extend_from_slice(br#"],"startTime":"#);
        push_json_string(output, rule.start_time);
        output.extend_from_slice(br#","endTime":"#);
        push_json_string(output, rule.end_time);
        output.push(b'}');
    }
    output.push(b']');
    Ok(())
}

/// Append all converted terminal wait times.
fn push_wait_times(
    output: &mut Vec<u8>,
    wait_times: &[ProjectedTerminalWaitTime<'_>],
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    output.push(b'[');
    // preserve wait-time array order
    for (index, wait_time) in wait_times.iter().enumerate() {
        // delimit wait times after the first item
        if index > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"description":"#);
        push_json_string(output, &wait_time.description);
        output.extend_from_slice(br#","time":"#);
        push_json_number(output, wait_time.time)?;
        // title remains absent unless the source value is a string
        if let Some(title) = wait_time.title {
            output.extend_from_slice(br#","title":"#);
            push_json_string(output, title);
        }
        output.push(b'}');
    }
    output.push(b']');
    Ok(())
}

/// Append one JSON boolean literal.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    output.extend_from_slice(if value { b"true" } else { b"false" });
}

/// Append one number with `JSON.stringify` nonfinite handling.
fn push_json_number(
    output: &mut Vec<u8>,
    value: f64,
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    // JSON.stringify replaces nonfinite object values with null
    if !value.is_finite() {
        output.extend_from_slice(b"null");
        return Ok(());
    }
    let text = js_number_text::number_to_string(value)
        .map_err(|_| TerminalProjectionError::NumberFormatting)?;
    output.extend_from_slice(text.as_str().as_bytes());
    Ok(())
}

/// Append one required nullable number.
fn push_nullable_number(
    output: &mut Vec<u8>,
    value: NullableNumber,
) -> Result<(), TerminalProjectionError<std::convert::Infallible>> {
    // explicit null remains distinct from numeric zero
    match value {
        NullableNumber::Null => output.extend_from_slice(b"null"),
        NullableNumber::Number(value) => push_json_number(output, value)?,
    }
    Ok(())
}

/// Append one nullable string property value.
fn push_nullable_string(output: &mut Vec<u8>, value: Option<&str>) {
    // missing and null typed inputs share the source nullish result
    match value {
        Some(value) => push_json_string(output, value),
        None => output.extend_from_slice(b"null"),
    }
}

/// Name one exact bulletin level.
const fn bulletin_level_name(level: BulletinLevel) -> &'static str {
    match level {
        BulletinLevel::Low => "low",
        BulletinLevel::Info => "info",
        BulletinLevel::High => "high",
    }
}

/// Name one exact terminal-information key.
const fn terminal_info_key_name(key: TerminalInfoKey) -> &'static str {
    match key {
        TerminalInfoKey::Ada => "ada",
        TerminalInfoKey::Airport => "airport",
        TerminalInfoKey::Bicycle => "bicycle",
        TerminalInfoKey::Construction => "construction",
        TerminalInfoKey::Food => "food",
        TerminalInfoKey::Lost => "lost",
        TerminalInfoKey::Motorcycle => "motorcycle",
        TerminalInfoKey::Parking => "parking",
        TerminalInfoKey::Security => "security",
        TerminalInfoKey::Train => "train",
        TerminalInfoKey::Truck => "truck",
    }
}

/// Index one terminal-information key in the fixed duplicate bitmap.
const fn terminal_info_key_index(key: TerminalInfoKey) -> usize {
    match key {
        TerminalInfoKey::Ada => 0,
        TerminalInfoKey::Airport => 1,
        TerminalInfoKey::Bicycle => 2,
        TerminalInfoKey::Construction => 3,
        TerminalInfoKey::Food => 4,
        TerminalInfoKey::Lost => 5,
        TerminalInfoKey::Motorcycle => 6,
        TerminalInfoKey::Parking => 7,
        TerminalInfoKey::Security => 8,
        TerminalInfoKey::Train => 9,
        TerminalInfoKey::Truck => 10,
    }
}
