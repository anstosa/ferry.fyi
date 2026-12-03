use super::*;
use crate::jobs::{
    wsf_route_model_cache::WsfRouteModelCache,
    wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection},
};

/// Emit one present JavaScript number or the absent-observation marker.
fn number(value: Option<f64>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

/// Emit the source's string fields as JSON text for the exact current catalog.
fn string(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| format!("{value:?}"))
}

/// Emit retained static metadata and nested ordered galley rules.
fn observation(id: &str, data: WsfRouteStaticMetadata) -> String {
    let galley = data.galley_hours.map_or_else(
        || "null".to_owned(),
        |rules| {
            let rules = rules
                .iter()
                .map(|rule| {
                    format!(
                        "[{},{:?},{:?},{:?}]",
                        rule.vessel_position, rule.days, rule.start_time, rule.end_time
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("[{rules}]")
        },
    );
    format!(
        "[{id:?},{},{},{galley},{},{}]",
        string(data.date),
        number(data.average_vehicle_capacity),
        number(data.normal_vehicle_capacity),
        number(data.normal_vehicle_max_capacity)
    )
}

/// Compare every actual catalog row and one unknown route to the executed Node oracle.
#[test]
fn every_static_route_emits_exact_source_observations() {
    let mut authority = WsfRouteStaticAuthority;
    let ids = authority.ordered_route_ids().collect::<Vec<_>>();
    assert_eq!(ids.len(), 10);
    assert_eq!(
        ids.iter()
            .copied()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        ids.len()
    );
    let observations = ids
        .into_iter()
        .chain(["999999"])
        .map(|id| observation(id, authority.static_route_data(id)))
        .collect::<Vec<_>>()
        .join(",");
    println!("TRACE [\"wsf-route-static\",[{observations}]]");
}

/// Unknown IDs never receive another route's data or fabricated defaults.
#[test]
fn missing_static_route_has_absent_fields() {
    let mut authority = WsfRouteStaticAuthority;
    assert_eq!(
        authority.static_route_data("999999"),
        WsfRouteStaticMetadata::default()
    );
    assert_eq!(
        authority.static_route_data("01"),
        WsfRouteStaticMetadata::default()
    );
}

/// Exercise resource-free static metadata through the actual route model updates.
#[test]
fn provider_route_updates_retain_static_fields_and_source_pair_order() {
    let mut authority = WsfRouteStaticAuthority;
    let mut cache = WsfRouteModelCache::new();
    let static_data = authority.static_route_data("7");
    let created = cache.get_or_create(
        WsfRouteProjection {
            details: WsfRouteDetails {
                route_id: "7".to_owned(),
                abbreviation: "live-abbrev".to_owned(),
                crossing_time: 22.0,
                description: "live description".to_owned(),
            },
            static_data,
        },
        vec!["14".to_owned(), "5".to_owned()],
    );
    let first = created.route.publication();
    assert!(created.was_created);
    assert_eq!(first.projection.details.abbreviation, "live-abbrev");
    assert_eq!(first.projection.static_data.date, Some(""));
    assert_eq!(
        first.projection.static_data.average_vehicle_capacity,
        Some(178.0)
    );
    let rules = first.projection.static_data.galley_hours.unwrap();
    assert!(!rules.is_empty());
    cache
        .update_pair(
            &created.route,
            WsfRouteProjection {
                details: WsfRouteDetails {
                    route_id: "7".to_owned(),
                    abbreviation: "new-abbrev".to_owned(),
                    crossing_time: 23.0,
                    description: "new description".to_owned(),
                },
                static_data: authority.static_route_data("7"),
            },
            "5",
            "14",
        )
        .unwrap();
    let next = created.route.publication();
    assert_eq!(next.projection.details.crossing_time, 23.0);
    assert_eq!(next.terminal_ids.as_ref(), ["14", "5"]);
    assert!(std::ptr::eq(
        rules,
        next.projection.static_data.galley_hours.unwrap()
    ));
    assert_eq!(first.projection.details.crossing_time, 22.0);
    assert!(created.route.same_object(&cache.get("7").unwrap()));
}
