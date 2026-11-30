//! Project the reviewed TypeScript vessel override catalog without hard-coded vessel IDs.

#[derive(Clone, Copy)]
struct WsfVesselStaticEntry {
    key: &'static str,
    has_wifi: Option<bool>,
}

include!("wsf_vessel_static_catalog.generated.rs");

/// Serve the generated vessel override catalog without mutable process state.
#[derive(Default)]
pub struct WsfVesselStaticAuthority;

impl WsfVesselStaticAuthority {
    /// Construct the zero-state reviewed vessel authority.
    pub const fn new() -> Self {
        Self
    }

    /// Return a present Wi-Fi override while preserving explicit false.
    pub fn wifi_override(&self, vessel_id: &str) -> Option<bool> {
        let Ok(position) = WSF_VESSEL_STATIC_LOOKUP.binary_search_by_key(&vessel_id, |row| row.0)
        else {
            return None;
        };
        WSF_VESSEL_STATIC_ENTRIES[WSF_VESSEL_STATIC_LOOKUP[position].1].has_wifi
    }

    /// Return every catalog key in JavaScript Object.keys own-key order.
    pub fn ordered_vessel_ids(&self) -> impl ExactSizeIterator<Item = &'static str> {
        WSF_VESSEL_STATIC_ENTRIES.iter().map(|entry| entry.key)
    }

    /// Return the number of exact source entries represented by the generated catalog.
    pub const fn len(&self) -> usize {
        WSF_VESSEL_STATIC_ENTRIES.len()
    }

    /// Report whether the generated source catalog is empty.
    pub const fn is_empty(&self) -> bool {
        WSF_VESSEL_STATIC_ENTRIES.is_empty()
    }
}

#[cfg(test)]
#[path = "wsf_vessel_static_authority_tests.rs"]
mod tests;
