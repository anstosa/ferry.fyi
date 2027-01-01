use super::*;

/// preserve exact literal domains from the canonical source types.
#[test]
fn public_api_literal_domains_are_exact() {
    assert_eq!(PublicApiAuthClass::Bearer.as_str(), "bearer");
    assert_eq!(PublicApiAuthClass::SensitiveId.as_str(), "sensitive-id");
    assert_eq!(PublicApiCacheClass::LiveNoStore.as_str(), "live-no-store");
    assert_eq!(
        PublicApiRateClass::UpstreamRefresh.as_str(),
        "upstream-refresh"
    );
    assert_eq!(PublicApiMethod::Delete.as_str(), "DELETE");
    assert_eq!(PublicApiResponseClass::Collection.as_str(), "collection");
}

/// preserve the exact source-derived collection membership and order.
#[test]
fn filtered_operation_collections_are_exact() {
    assert_eq!(PUBLIC_API_OPERATIONS.len(), 25);
    assert_eq!(ADVERTISED_PUBLIC_API_OPERATIONS.len(), 21);
    assert_eq!(DATA_SOURCES_PUBLIC_API_OPERATIONS.len(), 7);
    assert_eq!(OPEN_API_OPERATIONS.len(), 24);
    assert!(
        ADVERTISED_PUBLIC_API_OPERATIONS
            .iter()
            .all(|operation| operation.advertise_in_llms)
    );
    assert!(
        DATA_SOURCES_PUBLIC_API_OPERATIONS
            .iter()
            .all(|operation| operation.document_in_data_sources)
    );
    assert!(
        OPEN_API_OPERATIONS
            .iter()
            .all(|operation| operation.include_in_open_api)
    );
    assert_eq!(
        ADVERTISED_PUBLIC_API_OPERATIONS[0].operation_id,
        "getRouteWeatherAdvisories"
    );
    assert_eq!(
        ADVERTISED_PUBLIC_API_OPERATIONS[1].operation_id,
        "listTerminals"
    );
    assert_eq!(OPEN_API_OPERATIONS[23].operation_id, "getPublicFeatures");
    assert!(
        OPEN_API_OPERATIONS
            .iter()
            .all(|operation| operation.operation_id != "refreshVesselsInternal")
    );
}

/// preserve nested request examples as recursive typed static values.
#[test]
fn request_examples_are_typed_objects() {
    let recommend = OPEN_API_OPERATIONS
        .iter()
        .find(|operation| operation.operation_id == "recommendSailing")
        .expect("recommendSailing must remain in OpenAPI");
    let request = recommend
        .request_example
        .expect("recommendSailing must retain its request example");
    assert_eq!(request.fields.len(), 5);
    assert_eq!(request.fields[1].key, "bufferMinutes");
    assert_eq!(request.fields[1].value, PublicApiJsonValue::Number(5.0));
    let PublicApiJsonValue::Object(origin) = request.fields[4].value else {
        panic!("origin must remain a typed object");
    };
    assert_eq!(origin.fields.len(), 2);
    assert_eq!(origin.fields[0].key, "address");
    assert_eq!(
        origin.fields[0].value,
        PublicApiJsonValue::String("Mukilteo, WA")
    );
}
