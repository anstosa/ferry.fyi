//! Borrow the owned public fare service result at the directional SSR boundary.

use crate::api::{
    fares::{FareProviderUnavailableReason, PublicFareCatalogOutcome},
    public_fare_catalog_service::EnrichedPublicFareCatalog,
};

use super::{
    snapshot_directional_fare_loader::{DirectionalFareRead, DirectionalFareResultRead},
    snapshot_directional_fare_source::DirectionalFareUnavailableReason,
};

impl DirectionalFareResultRead for EnrichedPublicFareCatalog {
    /// Expose the owned producer and enrichment by reference without cloning either value.
    fn value(&self) -> DirectionalFareRead<'_> {
        match self.outcome.as_ref() {
            PublicFareCatalogOutcome::Catalog(catalog) => DirectionalFareRead::Catalog {
                catalog,
                default_rates: self.default_rates.as_ref().as_ref(),
            },
            PublicFareCatalogOutcome::NoFare(no_fare) => DirectionalFareRead::NoFare {
                default_rates: self.default_rates.as_ref().as_ref(),
                no_fare,
            },
            PublicFareCatalogOutcome::Unavailable(reason) => {
                DirectionalFareRead::Unavailable(unavailable_reason(*reason))
            }
        }
    }
}

/// Preserve every private provider reason for the SSR publication policy boundary.
const fn unavailable_reason(
    reason: FareProviderUnavailableReason,
) -> DirectionalFareUnavailableReason {
    match reason {
        FareProviderUnavailableReason::GenerationRace => {
            DirectionalFareUnavailableReason::GenerationRace
        }
        FareProviderUnavailableReason::InvalidRequest => {
            DirectionalFareUnavailableReason::InvalidRequest
        }
        FareProviderUnavailableReason::InvalidSource => {
            DirectionalFareUnavailableReason::InvalidSource
        }
        FareProviderUnavailableReason::Policy => DirectionalFareUnavailableReason::Policy,
        FareProviderUnavailableReason::UpstreamUnavailable => {
            DirectionalFareUnavailableReason::UpstreamUnavailable
        }
    }
}

#[cfg(test)]
#[path = "snapshot_public_fare_catalog_read_tests.rs"]
mod tests;
