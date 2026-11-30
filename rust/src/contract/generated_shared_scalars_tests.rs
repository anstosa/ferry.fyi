use super::*;

/// Preserve the exact source array order and shared local-clock constants.
#[test]
fn canonical_scalar_literals_and_hours() {
    assert_eq!(Order::Desc.as_str(), "desc");
    assert_eq!(Order::Asc.as_str(), "asc");
    assert_eq!(EARLY_DEPARTURE_TOLERANCE_SECONDS, 300.0);
    assert_eq!(SAILING_DAY_ZONE, "America/Los_Angeles");
    assert_eq!(SAILING_DAY_BOUNDARY_HOUR, 3);
    assert_eq!(SSR_REFRESH_WINDOW_ZONE, SAILING_DAY_ZONE);
    assert_eq!(SSR_REFRESH_WINDOW_HOURS, [3, 15]);
}

/// Preserve required nullable fields and the raw fare total's distinct literal domains.
#[test]
fn retains_nullable_and_mixed_literal_domains() {
    let risk = TidalCancellationRisk {
        explanation: "fixture".into(),
        tide_level_m: None,
        title: "fixture".into(),
    };
    assert_eq!(risk.tide_level_m, None);
    let variants = [
        WsdotFareTotalType::Depart,
        WsdotFareTotalType::Either,
        WsdotFareTotalType::Return,
        WsdotFareTotalType::Total,
        WsdotFareTotalType::Number1,
        WsdotFareTotalType::Number2,
        WsdotFareTotalType::Number3,
        WsdotFareTotalType::Number4,
    ];
    // preserve text and numeric alternatives without coercion
    for (index, variant) in variants.into_iter().enumerate() {
        if index < 4 {
            assert_eq!(
                variant.as_text(),
                Some(["Depart", "Either", "Return", "Total"][index])
            );
            assert_eq!(variant.as_number(), None);
        } else {
            assert_eq!(variant.as_text(), None);
            assert_eq!(variant.as_number(), Some((index - 3) as u8));
        }
    }
    let valid = FareSourceValidation::Valid { value: 7_u8 };
    let invalid = FareSourceValidation::<u8>::Invalid {
        errors: vec!["fixture".into()],
    };
    assert!(matches!(valid, FareSourceValidation::Valid { value: 7 }));
    assert!(matches!(invalid, FareSourceValidation::Invalid { errors } if errors == ["fixture"]));
}

/// Generated fare metadata exposes only reviewed configuration identifiers and endpoint policy.
#[test]
fn canonical_fare_capability_metadata() {
    let capability = WSDOT_FARE_API_CAPABILITIES;
    assert_eq!(
        capability.credential.environment_key.as_str(),
        "WSDOT_API_KEY"
    );
    assert_eq!(capability.credential.exposure.as_str(), "server-only");
    assert_eq!(
        capability.credential.query_parameter.as_str(),
        "apiaccesscode"
    );
    assert_eq!(capability.source.as_str(), "wsdot-fares-rest");
    assert_eq!(
        WSDOT_FARE_SERVER_ENV_KEYS,
        [capability.credential.environment_key]
    );
    assert!(
        !capability
            .endpoints
            .cache_flush_date
            .requires_api_access_code
    );
    assert!(
        capability
            .endpoints
            .fare_line_items
            .requires_api_access_code
    );
    assert!(capability.endpoints.fare_totals.requires_api_access_code);
    assert_eq!(
        capability.endpoints.cache_flush_date.response.as_str(),
        "date"
    );
    assert_eq!(
        capability.endpoints.fare_line_items.response.as_str(),
        "fare-line-items"
    );
    assert_eq!(
        capability.endpoints.fare_totals.response.as_str(),
        "fare-totals"
    );
}
