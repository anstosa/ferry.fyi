//! Project stored fare JSONB into the generated fare contracts.

use ferry_application::contract::{
    FareCatalog, FareCatalogKind, FareCatalogResult, FareFreshness, FareLineItem,
    FareLineItemSelection, FareNoFare, FareNoFareKind, FareQuote, FareQuoteKind, FareQuoteRequest,
    FareTotal, FareTotalType, FareTripRequest,
};
use serde_json::Value;

/// read an exact required string field
fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

/// preserve required nullable fields without coercing malformed values
fn nullable(value: &Value, key: &str) -> Option<Option<String>> {
    match value.get(key)? {
        Value::Null => Some(None),
        Value::String(text) => Some(Some(text.clone())),
        _ => None,
    }
}

/// project source acquisition, reviewed generation, and bounds together
fn freshness(value: &Value) -> Option<FareFreshness> {
    let value = value.get("freshness")?;
    Some(FareFreshness {
        fetched_at: value.get("fetchedAt")?.as_f64()?,
        source_cache_flush_date: nullable(value, "sourceCacheFlushDate")?,
        valid_from: text(value, "validFrom")?,
        valid_through: text(value, "validThrough")?,
        policy_version: text(value, "policyVersion")?,
    })
}

/// read the normalized request echoed in either result
fn trip(value: &Value) -> Option<FareTripRequest> {
    Some(FareTripRequest {
        arriving_terminal_id: text(value, "arrivingTerminalId")?,
        departing_terminal_id: text(value, "departingTerminalId")?,
        round_trip: value.get("roundTrip")?.as_bool()?,
        trip_date: text(value, "tripDate")?,
    })
}

/// decode both canonical catalog result variants
pub(super) fn catalog(value: &Value) -> Option<FareCatalogResult> {
    let request = trip(value.get("request")?)?;
    let freshness = freshness(value)?;
    match value.get("kind")?.as_str()? {
        "no-fare" => Some(FareCatalogResult::NoFare(Box::new(FareNoFare {
            freshness,
            kind: FareNoFareKind::NoFare,
            message: nullable(value, "message")?,
            request,
            source_url: nullable(value, "sourceUrl")?,
        }))),
        "catalog" => Some(FareCatalogResult::Catalog(Box::new(FareCatalog {
            collection_description: nullable(value, "collectionDescription")?,
            fares: value
                .get("fares")?
                .as_array()?
                .iter()
                .map(line_item)
                .collect::<Option<_>>()?,
            freshness,
            kind: FareCatalogKind::Catalog,
            request,
        }))),
        _ => None,
    }
}

/// require all normalized line-item fields
fn line_item(value: &Value) -> Option<FareLineItem> {
    Some(FareLineItem {
        amount: value.get("amount")?.as_f64()?,
        category: text(value, "category")?,
        direction_independent: value.get("directionIndependent")?.as_bool()?,
        id: value.get("id")?.as_f64()?,
        label: text(value, "label")?,
    })
}

/// decode a stored quote together with its original selection
pub(super) fn quote(value: &Value) -> Option<FareQuote> {
    let kind = FareQuoteKind::parse(value.get("kind")?.as_str()?)?;
    let request = value.get("request")?;
    let route = trip(request)?;
    let line_items = request
        .get("lineItems")?
        .as_array()?
        .iter()
        .map(selection)
        .collect::<Option<_>>()?;
    Some(FareQuote {
        freshness: freshness(value)?,
        kind,
        request: FareQuoteRequest {
            arriving_terminal_id: route.arriving_terminal_id,
            departing_terminal_id: route.departing_terminal_id,
            round_trip: route.round_trip,
            trip_date: route.trip_date,
            line_items,
        },
        totals: value
            .get("totals")?
            .as_array()?
            .iter()
            .map(total)
            .collect::<Option<_>>()?,
    })
}

/// decode a controller-normalized selected item without numeric coercion
fn selection(value: &Value) -> Option<FareLineItemSelection> {
    Some(FareLineItemSelection {
        fare_line_item_id: value.get("fareLineItemId")?.as_f64()?,
        quantity: value.get("quantity")?.as_f64()?,
    })
}

/// decode only known total type tags
fn total(value: &Value) -> Option<FareTotal> {
    Some(FareTotal {
        amount: value.get("amount")?.as_f64()?,
        brief_description: text(value, "briefDescription")?,
        description: text(value, "description")?,
        r#type: FareTotalType::parse(value.get("type")?.as_str()?)?,
    })
}
