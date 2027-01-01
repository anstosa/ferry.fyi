//! Apply the held TypeScript terminal catalog through the existing model-cache authority.

use std::{convert::Infallible, rc::Rc};

use super::{
    wsf_terminal_model_cache::{
        WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection, WsfTerminalStaticOverride,
    },
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalCacheRecord, WsfTerminalCoordinatePresence,
        WsfTerminalLocationOrder, WsfTerminalTextPresence,
    },
};

/// Retain one complete configured location because `Object.assign` replaces it as a unit.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GeneratedTerminalLocation {
    latitude: f64,
    longitude: f64,
    link: &'static str,
    line_one: Option<&'static str>,
    line_two: Option<&'static str>,
    city: Option<&'static str>,
    state: Option<&'static str>,
    zip: Option<&'static str>,
}

/// Preserve every static field owned by one canonical TypeScript terminal entry.
#[derive(Clone, Copy, Debug, PartialEq)]
struct GeneratedTerminalOverride {
    id: &'static str,
    abbreviation: &'static str,
    aliases: &'static [&'static str],
    name: &'static str,
    popularity: f64,
    slug: &'static str,
    vessel_watch_url: &'static str,
    location: Option<GeneratedTerminalLocation>,
}

include!("wsf_terminal_static_authority_data.rs");

/// Supply exact held terminal overrides without owning locale or provider clocks.
#[derive(Clone, Copy, Debug, Default)]
pub struct WsfTerminalStaticAuthority;

impl WsfTerminalStaticAuthority {
    // recognize a provider route token without reading the live terminal cache
    pub(super) fn has_alias(&self, alias: &str) -> bool {
        GENERATED_TERMINAL_OVERRIDES.iter().any(|terminal| {
            terminal
                .aliases
                .iter()
                .any(|known| known.eq_ignore_ascii_case(alias))
        })
    }

    /// Return the canonical public slug for an exact terminal ID.
    pub fn public_terminal_slug(&self, terminal_id: &str) -> Option<&'static str> {
        terminal_override(terminal_id).map(|terminal| terminal.slug)
    }

    /// Return the number of held canonical terminal entries.
    pub const fn len(&self) -> usize {
        GENERATED_TERMINAL_OVERRIDES.len()
    }

    /// Report whether the held canonical catalog is empty.
    pub const fn is_empty(&self) -> bool {
        GENERATED_TERMINAL_OVERRIDES.is_empty()
    }
}

impl<B: Clone, C: Clone> WsfTerminalOverrideAuthority<B, C> for WsfTerminalStaticAuthority {
    type Error = Infallible;

    /// Apply Terminal.save's top-level Object.assign fields to a new publication revision.
    fn terminal_override(
        &mut self,
        terminal_id: &str,
        record: Rc<TerminalCacheRecord<B, C>>,
    ) -> Result<Option<WsfTerminalOverrideProjection<B, C>>, Self::Error> {
        let Some(terminal) = terminal_override(terminal_id) else {
            return Ok(None);
        };
        // repeated saves retain the same model record when Object.assign changes no field
        let record = if record_matches(&record, terminal) {
            record
        } else {
            let mut overridden = record.as_ref().clone();
            overridden.abbreviation = terminal.abbreviation.to_owned();
            overridden.name = terminal.name.to_owned();
            // a configured location replaces all location fields while absence preserves provider data
            if let Some(location) = terminal.location {
                overridden.latitude = WsfTerminalCoordinatePresence::Value(location.latitude);
                overridden.longitude = WsfTerminalCoordinatePresence::Value(location.longitude);
                overridden.location_link = WsfTerminalTextPresence::Value(location.link.to_owned());
                overridden.location_order = WsfTerminalLocationOrder::Static;
                overridden.location_address = TerminalAddressRecord {
                    city: configured_text(location.city),
                    line_one: configured_text(location.line_one),
                    line_two: configured_text(location.line_two),
                    state: configured_text(location.state),
                    zip: configured_text(location.zip),
                };
            }
            Rc::new(overridden)
        };
        Ok(Some(WsfTerminalOverrideProjection {
            record,
            static_data: WsfTerminalStaticOverride {
                aliases: terminal
                    .aliases
                    .iter()
                    .map(|alias| (*alias).to_owned())
                    .collect(),
                popularity: terminal.popularity,
                slug: terminal.slug.to_owned(),
                vessel_watch_url: terminal.vessel_watch_url.to_owned(),
            },
        }))
    }
}

/// Find one exact ID without accepting numeric coercion or alias lookup.
fn terminal_override(terminal_id: &str) -> Option<&'static GeneratedTerminalOverride> {
    GENERATED_TERMINAL_OVERRIDES
        .iter()
        .find(|terminal| terminal.id == terminal_id)
}

/// Compare only fields that the top-level static object would assign on this save.
fn record_matches<B, C>(
    record: &TerminalCacheRecord<B, C>,
    terminal: &GeneratedTerminalOverride,
) -> bool {
    // name and abbreviation exist in every canonical entry
    if record.abbreviation != terminal.abbreviation || record.name != terminal.name {
        return false;
    }
    let Some(location) = terminal.location else {
        return true;
    };
    record.latitude == WsfTerminalCoordinatePresence::Value(location.latitude)
        && record.longitude == WsfTerminalCoordinatePresence::Value(location.longitude)
        && record.location_order == WsfTerminalLocationOrder::Static
        && configured_text_matches(&record.location_link, Some(location.link))
        && configured_text_matches(&record.location_address.line_one, location.line_one)
        && configured_text_matches(&record.location_address.line_two, location.line_two)
        && configured_text_matches(&record.location_address.city, location.city)
        && configured_text_matches(&record.location_address.state, location.state)
        && configured_text_matches(&record.location_address.zip, location.zip)
}

/// Static address keys are required by the generator, so None means explicit JSON null.
fn configured_text(value: Option<&str>) -> WsfTerminalTextPresence {
    match value {
        Some(value) => WsfTerminalTextPresence::Value(value.to_owned()),
        None => WsfTerminalTextPresence::Null,
    }
}

/// Compare presence and content without allocating on repeated source saves.
fn configured_text_matches(actual: &WsfTerminalTextPresence, configured: Option<&str>) -> bool {
    match (actual, configured) {
        (WsfTerminalTextPresence::Value(actual), Some(configured)) => actual == configured,
        (WsfTerminalTextPresence::Null, None) => true,
        _ => false,
    }
}

#[cfg(test)]
#[path = "wsf_terminal_static_authority_tests.rs"]
mod tests;
