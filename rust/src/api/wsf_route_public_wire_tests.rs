use super::*;
use crate::jobs::wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection};

const DAYS: &[f64] = &[1.0, 2.0, 7.0];
const GALLEY: &[WsfRouteStaticGalleyRule] = &[WsfRouteStaticGalleyRule {
    vessel_position: 1.0,
    days: DAYS,
    start_time: "07:35",
    end_time: "17:10",
}];

/// Construct one retained Route publication from provider and partial static fields.
fn route(
    route_id: &str,
    crossing_time: f64,
    static_data: WsfRouteStaticMetadata,
) -> WsfRouteHandle<WsfRouteStaticMetadata> {
    let mut cache = WsfRouteModelCache::new();
    cache
        .get_or_create(
            WsfRouteProjection {
                details: WsfRouteDetails {
                    abbreviation: "sea-bi".to_owned(),
                    crossing_time,
                    description: "Seattle / Bainbridge \"Island\"".to_owned(),
                    route_id: route_id.to_owned(),
                },
                static_data,
            },
            vec!["3".to_owned(), "7".to_owned()],
        )
        .route
}

/// Encode one retained Route handle without any completeness predicate.
fn wire(route: &WsfRouteHandle<WsfRouteStaticMetadata>) -> String {
    String::from_utf8(encode_wsf_route_public_wire(route).unwrap()).unwrap()
}

/// Match actual Route.serialize bytes for full static data, missing metadata and nonfinite values.
#[test]
fn emits_actual_route_serialize_oracle() {
    let complete = wire(&route(
        "5",
        35.0,
        WsfRouteStaticMetadata {
            date: Some(""),
            average_vehicle_capacity: Some(270.0),
            galley_hours: Some(GALLEY),
            normal_vehicle_capacity: Some(0.0),
            normal_vehicle_max_capacity: Some(300.0),
        },
    ));
    let partial = wire(&route("partial", 0.0, WsfRouteStaticMetadata::default()));
    let nonfinite = wire(&route(
        "nan",
        f64::NAN,
        WsfRouteStaticMetadata {
            average_vehicle_capacity: Some(f64::INFINITY),
            ..WsfRouteStaticMetadata::default()
        },
    ));
    assert_eq!(
        complete,
        "{\"id\":\"5\",\"abbreviation\":\"sea-bi\",\"date\":\"\",\"description\":\"Seattle / Bainbridge \\\"Island\\\"\",\"crossingTime\":35,\"terminalIds\":[\"3\",\"7\"],\"averageVehicleCapacity\":270,\"galleyHours\":[{\"vesselPosition\":1,\"days\":[1,2,7],\"startTime\":\"07:35\",\"endTime\":\"17:10\"}],\"normalVehicleCapacity\":0,\"normalVehicleMaxCapacity\":300}"
    );
    assert_eq!(
        partial,
        "{\"id\":\"partial\",\"abbreviation\":\"sea-bi\",\"description\":\"Seattle / Bainbridge \\\"Island\\\"\",\"crossingTime\":0,\"terminalIds\":[\"3\",\"7\"]}"
    );
    assert_eq!(
        nonfinite,
        "{\"id\":\"nan\",\"abbreviation\":\"sea-bi\",\"description\":\"Seattle / Bainbridge \\\"Island\\\"\",\"crossingTime\":null,\"terminalIds\":[\"3\",\"7\"],\"averageVehicleCapacity\":null}"
    );
    println!("wsf route public wire oracle begin");
    println!("case;complete;{complete}");
    println!("case;partial;{partial}");
    println!("case;nonfinite;{nonfinite}");
    println!("wsf route public wire oracle end");
}

/// Exercise actual public service lookup, missing route, and terminal-specific model order.
#[test]
fn reads_actual_cached_route_service_oracle() {
    let mut cache = WsfRouteModelCache::new();
    let partial = route("partial", 0.0, WsfRouteStaticMetadata::default());
    let complete = route(
        "5",
        35.0,
        WsfRouteStaticMetadata {
            date: Some(""),
            average_vehicle_capacity: Some(270.0),
            galley_hours: Some(GALLEY),
            normal_vehicle_capacity: Some(0.0),
            normal_vehicle_max_capacity: Some(300.0),
        },
    );
    let nonfinite = route(
        "nan",
        f64::NAN,
        WsfRouteStaticMetadata {
            average_vehicle_capacity: Some(f64::INFINITY),
            ..WsfRouteStaticMetadata::default()
        },
    );
    cache.save(&partial);
    cache.save(&complete);
    cache.save(&nonfinite);
    let hit = String::from_utf8(read_wsf_public_route_wire(&cache, "5").unwrap().unwrap()).unwrap();
    assert_eq!(hit, wire(&complete));
    let miss = read_wsf_public_route_wire(&cache, "missing").unwrap();
    assert_eq!(miss, None);
    let terminal =
        String::from_utf8(encode_wsf_routes_for_terminal_wire(&cache, "7").unwrap()).unwrap();
    assert_eq!(
        terminal,
        format!(
            "{{\"5\":{},\"partial\":{},\"nan\":{}}}",
            wire(&complete),
            wire(&partial),
            wire(&nonfinite)
        )
    );
    let empty =
        String::from_utf8(encode_wsf_routes_for_terminal_wire(&cache, "missing").unwrap()).unwrap();
    assert_eq!(empty, "{}");
    println!("wsf route public read oracle begin");
    println!("case;route-hit;{hit}");
    println!("case;route-miss;null");
    println!("case;terminal-routes;{terminal}");
    println!("case;terminal-empty;{empty}");
}
