//! Select the privacy-reduced vessel source for one already-held map schedule.

use std::collections::{BTreeMap, BTreeSet};

use super::snapshot_scalars::{ecmascript_iso, js_number_text, push_json_string};

/// Preserve the schedule outcomes consumed by the TypeScript map branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteMapSchedule<'a> {
    Available { assigned_vessel_ids: &'a [&'a str] },
    NotFound,
    Refreshing,
    Warming,
}

/// Retain only the optional public point copied from one vessel record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteMapPoint {
    pub latitude: f64,
    pub longitude: f64,
}

/// Hold exactly the public vessel fields read by `toPublicSsrVessel`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteMapVesselInput<'a> {
    pub abbreviation: &'a str,
    pub heading: Option<f64>,
    pub id: &'a str,
    pub in_maintenance: bool,
    pub in_service: bool,
    pub is_at_dock: Option<bool>,
    pub location: Option<RouteMapPoint>,
    pub name: &'a str,
    pub speed: f64,
}

/// Carry one enumerable own directory property in its source insertion order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouteMapVesselDirectoryEntry<'a> {
    pub directory_key: &'a str,
    pub vessel: RouteMapVesselInput<'a>,
}

/// Keep one selected value detached from its private directory key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProjectedRouteMapVessel<'a> {
    pub abbreviation: &'a str,
    pub heading: Option<f64>,
    pub id: &'a str,
    pub in_maintenance: bool,
    pub in_service: bool,
    pub is_at_dock: Option<bool>,
    pub location: Option<RouteMapPoint>,
    pub name: &'a str,
    pub speed: f64,
}

/// Preserve the four public vessel source outcomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteMapVesselsOutcome {
    AuthoritativelyUnavailable,
    Empty,
    Refreshing,
    Value,
    Warming,
}

/// Keep the selected public values attached to their exact source outcome.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedRouteMapVesselsSource<'a> {
    observed_at: String,
    outcome: RouteMapVesselsOutcome,
    vessels: Vec<ProjectedRouteMapVessel<'a>>,
}

impl<'a> ProjectedRouteMapVesselsSource<'a> {
    /// Return the exact public source outcome.
    pub const fn outcome(&self) -> RouteMapVesselsOutcome {
        self.outcome
    }

    /// Borrow the fixed request observation timestamp.
    pub fn observed_at(&self) -> &str {
        &self.observed_at
    }

    /// Borrow selected values in JavaScript `Object.values` order.
    pub fn vessels(&self) -> &[ProjectedRouteMapVessel<'a>] {
        &self.vessels
    }
}

/// Identify a selected public number that cannot cross snapshot validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteMapVesselNumberField {
    Heading,
    Latitude,
    Longitude,
    Speed,
}

/// Reject malformed directory state without fabricating a public outcome.
#[derive(Clone, Debug, PartialEq)]
pub enum RouteMapVesselsError<E> {
    Directory(E),
    DuplicateDirectoryKey {
        first_index: usize,
        duplicate_index: usize,
    },
    InvalidObservedAt,
    InvalidVesselNumber {
        directory_index: usize,
        field: RouteMapVesselNumberField,
    },
}

/// Report impossible scalar drift after validated projection custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteMapVesselsEncodingError {
    InvalidNumber(RouteMapVesselNumberField),
    NumberFormatting(RouteMapVesselNumberField),
}

/// Select one source while calling the held directory reader at most once.
pub fn project_route_map_vessels<'a, E>(
    schedule: RouteMapSchedule<'a>,
    observed_at_millis: i64,
    read_directory: impl FnOnce() -> Result<&'a [RouteMapVesselDirectoryEntry<'a>], E>,
) -> Result<ProjectedRouteMapVesselsSource<'a>, RouteMapVesselsError<E>> {
    let observed_at =
        ecmascript_iso(observed_at_millis).ok_or(RouteMapVesselsError::InvalidObservedAt)?;
    // unavailable schedule states never authorize a vessel-directory read
    match schedule {
        RouteMapSchedule::NotFound => {
            return Ok(source(
                observed_at,
                RouteMapVesselsOutcome::AuthoritativelyUnavailable,
                Vec::new(),
            ));
        }
        RouteMapSchedule::Refreshing => {
            return Ok(source(
                observed_at,
                RouteMapVesselsOutcome::Refreshing,
                Vec::new(),
            ));
        }
        RouteMapSchedule::Warming => {
            return Ok(source(
                observed_at,
                RouteMapVesselsOutcome::Warming,
                Vec::new(),
            ));
        }
        RouteMapSchedule::Available { .. } => {}
    }
    let RouteMapSchedule::Available {
        assigned_vessel_ids,
    } = schedule
    else {
        unreachable!("unavailable schedules return before directory admission")
    };
    let assigned = assigned_vessel_ids
        .iter()
        .copied()
        .filter(|id| !id.is_empty())
        .collect::<BTreeSet<_>>();
    // an available schedule with no truthy vessel ID produces empty without the directory
    if assigned.is_empty() {
        return Ok(source(
            observed_at,
            RouteMapVesselsOutcome::Empty,
            Vec::new(),
        ));
    }
    let directory = read_directory().map_err(RouteMapVesselsError::Directory)?;
    let ordered = object_values_order(directory)?;
    let mut vessels = Vec::new();
    // filter on the record value ID rather than its directory property key
    for (directory_index, entry) in ordered {
        // unrelated records never enter the public projection or its finite-number checks
        if !assigned.contains(entry.vessel.id) {
            continue;
        }
        validate_vessel_numbers(directory_index, entry.vessel)?;
        vessels.push(ProjectedRouteMapVessel {
            abbreviation: entry.vessel.abbreviation,
            heading: entry.vessel.heading,
            id: entry.vessel.id,
            in_maintenance: entry.vessel.in_maintenance,
            in_service: entry.vessel.in_service,
            is_at_dock: entry.vessel.is_at_dock,
            location: entry.vessel.location,
            name: entry.vessel.name,
            speed: entry.vessel.speed,
        });
    }
    // only an available schedule with selected values receives the value outcome
    let outcome = if vessels.is_empty() {
        RouteMapVesselsOutcome::Empty
    } else {
        RouteMapVesselsOutcome::Value
    };
    Ok(source(observed_at, outcome, vessels))
}

/// Serialize the complete source envelope in the TypeScript property order.
pub fn route_map_vessels_source_json(
    source: &ProjectedRouteMapVesselsSource<'_>,
) -> Result<Vec<u8>, RouteMapVesselsEncodingError> {
    let mut output = Vec::new();
    // unavailable outcomes carry no canonical empty value
    match source.outcome {
        RouteMapVesselsOutcome::AuthoritativelyUnavailable => {
            output.extend_from_slice(br#"{"outcome":"authoritatively-unavailable","observedAt":"#);
            push_json_string(&mut output, &source.observed_at);
            output.extend_from_slice(br#","reason":"source-unavailable","sourceUpdatedAt":null}"#);
        }
        RouteMapVesselsOutcome::Refreshing | RouteMapVesselsOutcome::Warming => {
            output.extend_from_slice(br#"{"outcome":"transiently-unavailable","observedAt":"#);
            push_json_string(&mut output, &source.observed_at);
            output.extend_from_slice(br#","reason":"#);
            let reason = match source.outcome {
                RouteMapVesselsOutcome::Refreshing => "refreshing",
                RouteMapVesselsOutcome::Warming => "warming",
                _ => unreachable!("transient match arm owns only transient outcomes"),
            };
            push_json_string(&mut output, reason);
            output.extend_from_slice(br#","sourceUpdatedAt":null}"#);
        }
        RouteMapVesselsOutcome::Empty | RouteMapVesselsOutcome::Value => {
            output.extend_from_slice(br#"{"outcome":"#);
            let discriminator = match source.outcome {
                RouteMapVesselsOutcome::Empty => "empty",
                RouteMapVesselsOutcome::Value => "value",
                _ => unreachable!("payload match arm owns only payload outcomes"),
            };
            push_json_string(&mut output, discriminator);
            output.extend_from_slice(br#","observedAt":"#);
            push_json_string(&mut output, &source.observed_at);
            output.extend_from_slice(br#","sourceUpdatedAt":null,"value":["#);
            // selected values retain JavaScript directory enumeration order
            for (index, vessel) in source.vessels.iter().enumerate() {
                // every value after the first needs one array separator
                if index != 0 {
                    output.push(b',');
                }
                push_vessel(&mut output, vessel)?;
            }
            output.extend_from_slice(b"]}");
        }
    }
    Ok(output)
}

/// Construct one internal source value without widening its public state.
fn source<'a>(
    observed_at: String,
    outcome: RouteMapVesselsOutcome,
    vessels: Vec<ProjectedRouteMapVessel<'a>>,
) -> ProjectedRouteMapVesselsSource<'a> {
    ProjectedRouteMapVesselsSource {
        observed_at,
        outcome,
        vessels,
    }
}

/// Reproduce `Object.values` ordering for a unique enumerable own-property list.
fn object_values_order<'a, E>(
    directory: &'a [RouteMapVesselDirectoryEntry<'a>],
) -> Result<Vec<(usize, &'a RouteMapVesselDirectoryEntry<'a>)>, RouteMapVesselsError<E>> {
    let mut seen = BTreeMap::new();
    let mut indexed = Vec::new();
    let mut ordinary = Vec::new();
    // validate unique object-state keys and divide index keys from insertion keys
    for (position, entry) in directory.iter().enumerate() {
        // a duplicate key cannot describe a final JavaScript object state unambiguously
        if let Some(first_index) = seen.insert(entry.directory_key, position) {
            return Err(RouteMapVesselsError::DuplicateDirectoryKey {
                first_index,
                duplicate_index: position,
            });
        }
        // canonical array-index keys enumerate numerically before ordinary strings
        if let Some(index) = javascript_array_index(entry.directory_key) {
            indexed.push((index, position, entry));
        } else {
            ordinary.push((position, entry));
        }
    }
    indexed.sort_by_key(|(index, _, _)| *index);
    let mut ordered = Vec::with_capacity(directory.len());
    ordered.extend(
        indexed
            .into_iter()
            .map(|(_, position, entry)| (position, entry)),
    );
    ordered.extend(ordinary);
    Ok(ordered)
}

/// Parse one canonical ECMAScript array-index property name.
fn javascript_array_index(key: &str) -> Option<u32> {
    let bytes = key.as_bytes();
    // empty, signed, non-ASCII and leading-zero strings are ordinary properties
    if bytes.is_empty()
        || (bytes.len() > 1 && bytes[0] == b'0')
        || !bytes.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let mut value = 0_u64;
    // parse without accepting values outside the array-index domain
    for byte in bytes {
        value = value
            .checked_mul(10)?
            .checked_add(u64::from(*byte - b'0'))?;
    }
    (value < u64::from(u32::MAX)).then_some(value as u32)
}

/// Reject numeric values that the final finite public schema cannot admit.
fn validate_vessel_numbers<E>(
    directory_index: usize,
    vessel: RouteMapVesselInput<'_>,
) -> Result<(), RouteMapVesselsError<E>> {
    // required speed must remain a public JSON number
    if !vessel.speed.is_finite() {
        return Err(RouteMapVesselsError::InvalidVesselNumber {
            directory_index,
            field: RouteMapVesselNumberField::Speed,
        });
    }
    // optional heading is validated only when present
    if vessel.heading.is_some_and(|value| !value.is_finite()) {
        return Err(RouteMapVesselsError::InvalidVesselNumber {
            directory_index,
            field: RouteMapVesselNumberField::Heading,
        });
    }
    // optional location retains both finite coordinates or neither
    if let Some(location) = vessel.location {
        // latitude is reported before longitude like the public point validator
        if !location.latitude.is_finite() {
            return Err(RouteMapVesselsError::InvalidVesselNumber {
                directory_index,
                field: RouteMapVesselNumberField::Latitude,
            });
        }
        // longitude completes the admitted point
        if !location.longitude.is_finite() {
            return Err(RouteMapVesselsError::InvalidVesselNumber {
                directory_index,
                field: RouteMapVesselNumberField::Longitude,
            });
        }
    }
    Ok(())
}

/// Append one privacy-reduced vessel using `toPublicSsrVessel` key order.
fn push_vessel(
    output: &mut Vec<u8>,
    vessel: &ProjectedRouteMapVessel<'_>,
) -> Result<(), RouteMapVesselsEncodingError> {
    output.extend_from_slice(br#"{"abbreviation":"#);
    push_json_string(output, vessel.abbreviation);
    output.extend_from_slice(br#","id":"#);
    push_json_string(output, vessel.id);
    output.extend_from_slice(br#","inMaintenance":"#);
    push_bool(output, vessel.in_maintenance);
    output.extend_from_slice(br#","inService":"#);
    push_bool(output, vessel.in_service);
    output.extend_from_slice(br#","name":"#);
    push_json_string(output, vessel.name);
    output.extend_from_slice(br#","speed":"#);
    push_finite_number(output, vessel.speed, RouteMapVesselNumberField::Speed)?;
    // optional live fields retain explicit zero and false values
    if let Some(heading) = vessel.heading {
        output.extend_from_slice(br#","heading":"#);
        push_finite_number(output, heading, RouteMapVesselNumberField::Heading)?;
    }
    // false is a present live state rather than absence
    if let Some(is_at_dock) = vessel.is_at_dock {
        output.extend_from_slice(br#","isAtDock":"#);
        push_bool(output, is_at_dock);
    }
    // a location is emitted only when the source property exists
    if let Some(location) = vessel.location {
        output.extend_from_slice(br#","location":{"latitude":"#);
        push_finite_number(
            output,
            location.latitude,
            RouteMapVesselNumberField::Latitude,
        )?;
        output.extend_from_slice(br#","longitude":"#);
        push_finite_number(
            output,
            location.longitude,
            RouteMapVesselNumberField::Longitude,
        )?;
        output.push(b'}');
    }
    output.push(b'}');
    Ok(())
}

/// Append one JSON boolean literal without widening its domain.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    match value {
        true => output.extend_from_slice(b"true"),
        false => output.extend_from_slice(b"false"),
    }
}

/// Append one finite number using the shared ECMAScript formatter.
fn push_finite_number(
    output: &mut Vec<u8>,
    value: f64,
    field: RouteMapVesselNumberField,
) -> Result<(), RouteMapVesselsEncodingError> {
    // projection custody guarantees finite values before serialization
    if !value.is_finite() {
        return Err(RouteMapVesselsEncodingError::InvalidNumber(field));
    }
    let text = js_number_text::number_to_string(value)
        .map_err(|_| RouteMapVesselsEncodingError::NumberFormatting(field))?;
    output.extend_from_slice(text.as_str().as_bytes());
    Ok(())
}
