//! Serve held static Route data from the canonical TypeScript-imported source catalog.

use super::wsf_route_refresh_async::WsfRouteStaticDataAuthority;

/// Keep the original finite JavaScript number fields and source array order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfRouteStaticGalleyRule {
    pub vessel_position: f64,
    pub days: &'static [f64],
    pub start_time: &'static str,
    pub end_time: &'static str,
}

/// Retain only fields not replaced by updateRoutePair's provider data or pair list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WsfRouteStaticMetadata {
    pub date: Option<&'static str>,
    pub average_vehicle_capacity: Option<f64>,
    pub galley_hours: Option<&'static [WsfRouteStaticGalleyRule]>,
    pub normal_vehicle_capacity: Option<f64>,
    pub normal_vehicle_max_capacity: Option<f64>,
}

include!("wsf_route_static_catalog.generated.rs");

/// Reuse the immutable generated catalog without allocating per-route metadata.
#[derive(Clone, Copy, Debug, Default)]
pub struct WsfRouteStaticAuthority;

impl WsfRouteStaticAuthority {
    /// Return exact source keys in JavaScript property order.
    pub fn ordered_route_ids(&self) -> impl ExactSizeIterator<Item = &'static str> {
        WSF_ROUTE_STATIC_ENTRIES.iter().map(|(id, _)| *id)
    }
}

impl WsfRouteStaticDataAuthority for WsfRouteStaticAuthority {
    type StaticData = WsfRouteStaticMetadata;

    /// Match the source's absent static route as an empty partial object.
    fn static_route_data(&mut self, route_id: &str) -> Self::StaticData {
        WSF_ROUTE_STATIC_ENTRIES
            .iter()
            .find_map(|(id, data)| (*id == route_id).then_some(*data))
            .unwrap_or_default()
    }

    /// Preserve fields absent from the partial static object, including inferred daily capacity.
    fn merge_existing_static_data(
        &self,
        previous: &Self::StaticData,
        incoming: Self::StaticData,
    ) -> Self::StaticData {
        WsfRouteStaticMetadata {
            date: incoming.date.or(previous.date),
            average_vehicle_capacity: incoming
                .average_vehicle_capacity
                .or(previous.average_vehicle_capacity),
            galley_hours: incoming.galley_hours.or(previous.galley_hours),
            normal_vehicle_capacity: incoming
                .normal_vehicle_capacity
                .or(previous.normal_vehicle_capacity),
            normal_vehicle_max_capacity: incoming
                .normal_vehicle_max_capacity
                .or(previous.normal_vehicle_max_capacity),
        }
    }
}

#[cfg(test)]
#[path = "wsf_route_static_authority_tests.rs"]
mod tests;
