use super::*;
use crate::contract::{
    FareCatalog, FareCatalogKind, FareFreshness, FareNoFare, FareNoFareKind, FareTripRequest,
};
use std::sync::Arc;

/// Construct one canonical trip for borrowed-result assertions.
fn request() -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: "21".into(),
        departing_terminal_id: "16".into(),
        round_trip: false,
        trip_date: "2026-01-20".into(),
    }
}

/// Construct one canonical freshness value without provider detail.
fn freshness() -> FareFreshness {
    FareFreshness {
        fetched_at: 1_768_824_000.0,
        policy_version: "policy-1".into(),
        source_cache_flush_date: Some("generation-1".into()),
        valid_from: "2026-01-01".into(),
        valid_through: "2026-12-31".into(),
    }
}

/// Catalog and no-fare results borrow their owned producer without cloning.
#[test]
fn borrows_both_complete_producer_shapes() {
    let catalog = EnrichedPublicFareCatalog {
        default_rates: Arc::new(None),
        outcome: Arc::new(PublicFareCatalogOutcome::Catalog(Box::new(FareCatalog {
            collection_description: None,
            fares: Vec::new(),
            freshness: freshness(),
            kind: FareCatalogKind::Catalog,
            request: request(),
        }))),
    };
    let DirectionalFareRead::Catalog {
        catalog: borrowed,
        default_rates,
    } = catalog.value()
    else {
        panic!("catalog result");
    };
    assert!(default_rates.is_none());
    assert_eq!(borrowed.request, request());

    let no_fare = EnrichedPublicFareCatalog {
        default_rates: Arc::new(None),
        outcome: Arc::new(PublicFareCatalogOutcome::NoFare(Box::new(FareNoFare {
            freshness: freshness(),
            kind: FareNoFareKind::NoFare,
            message: None,
            request: request(),
            source_url: None,
        }))),
    };
    let DirectionalFareRead::NoFare {
        no_fare: borrowed,
        default_rates,
    } = no_fare.value()
    else {
        panic!("no-fare result");
    };
    assert!(default_rates.is_none());
    assert_eq!(borrowed.request, request());
}

/// Every provider reason remains distinct at the SSR publication boundary.
#[test]
fn preserves_all_unavailable_reasons() {
    for (source, expected) in [
        (
            FareProviderUnavailableReason::GenerationRace,
            DirectionalFareUnavailableReason::GenerationRace,
        ),
        (
            FareProviderUnavailableReason::InvalidRequest,
            DirectionalFareUnavailableReason::InvalidRequest,
        ),
        (
            FareProviderUnavailableReason::InvalidSource,
            DirectionalFareUnavailableReason::InvalidSource,
        ),
        (
            FareProviderUnavailableReason::Policy,
            DirectionalFareUnavailableReason::Policy,
        ),
        (
            FareProviderUnavailableReason::UpstreamUnavailable,
            DirectionalFareUnavailableReason::UpstreamUnavailable,
        ),
    ] {
        let value = EnrichedPublicFareCatalog {
            default_rates: Arc::new(None),
            outcome: Arc::new(PublicFareCatalogOutcome::Unavailable(source)),
        };
        let DirectionalFareRead::Unavailable(actual) = value.value() else {
            panic!("unavailable result");
        };
        assert_eq!(actual, expected);
    }
}
