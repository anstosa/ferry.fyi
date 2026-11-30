//! Actual decoded RevenueCat subscription normalization, independent of provider transport.

use super::{
    supporter_reconcile_projection::ReconcileSubscription, supporter_runtime_read::AuthorityJson,
};
use crate::contract::generated_supporter::{
    SupporterLifecycleState, SupporterPlanInterval, SupporterStore,
};

const MAX_DATE: f64 = 8_640_000_000_000_000.0;

/// Hold the original scalar authority for JavaScript coercion and nonnumeric Date.parse.
pub trait RevenueCatScalarRuntime {
    type Error;
    /// Convert the exact decoded value using JavaScript String, including missing and malformed objects.
    fn js_string(&mut self, value: Option<&AuthorityJson>) -> Result<String, Self::Error>;
    /// Return the exact JavaScript Date.parse result, or None for invalid dates.
    fn date_parse_millis(&mut self, value: &str) -> Option<i64>;
}

/// Read a decoded object's final own named provider property; JSON arrays have none of these fields.
fn field<'a>(value: Option<&'a AuthorityJson>, name: &str) -> Option<&'a AuthorityJson> {
    match value {
        Some(AuthorityJson::Object(entries)) => entries
            .iter()
            .rev()
            .find_map(|(key, value)| (key == name).then_some(value)),
        _ => None,
    }
}

/// Match the source isObject guard, which includes decoded arrays.
fn object(value: Option<&AuthorityJson>) -> bool {
    matches!(
        value,
        Some(AuthorityJson::Object(_) | AuthorityJson::Array(_))
    )
}

/// Preserve nullish fallback rather than truthiness.
fn nonnull(value: Option<&AuthorityJson>) -> Option<&AuthorityJson> {
    value.filter(|value| !matches!(value, AuthorityJson::Null))
}

/// Return dense JSON items only for actual arrays.
fn items(value: Option<&AuthorityJson>) -> &[AuthorityJson] {
    match field(value, "items") {
        Some(AuthorityJson::Array(values)) => values,
        _ => &[],
    }
}

/// Apply the source bounded identifier check in UTF-16 code units.
fn identifier(value: Option<&AuthorityJson>) -> Option<&str> {
    match value {
        Some(AuthorityJson::String(value))
            if !value.is_empty() && value.encode_utf16().count() <= 512 =>
        {
            Some(value)
        }
        _ => None,
    }
}

/// Distinguish missing association state from every nonactive supplied value.
fn active_association(value: &AuthorityJson) -> bool {
    match field(Some(value), "state") {
        None => true,
        Some(AuthorityJson::String(state)) => state == "active",
        _ => false,
    }
}

/// Apply the source JavaScript Date constructor TimeClip.
fn clip_date(value: f64) -> Option<i64> {
    // invalid or out-of-range numeric values become null
    if !value.is_finite() || value.abs() > MAX_DATE {
        return None;
    }
    Some(value.trunc() as i64)
}

/// Normalize numeric timestamps and numeric strings before invoking Date.parse.
fn parse_date<R: RevenueCatScalarRuntime>(
    runtime: &mut R,
    value: Option<&AuthorityJson>,
) -> Option<i64> {
    match value {
        Some(AuthorityJson::Number(value)) => clip_date(*value),
        Some(AuthorityJson::String(value)) => {
            // only all-digit nonempty strings use Number(value) in the source
            if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
                value.parse::<f64>().ok().and_then(clip_date)
            } else {
                runtime
                    .date_parse_millis(value)
                    .and_then(|value| clip_date(value as f64))
            }
        }
        _ => None,
    }
}

/// Preserve source nullish empty-string defaults before String coercion and lowercase.
fn coerced_lower<R: RevenueCatScalarRuntime>(
    runtime: &mut R,
    value: Option<&AuthorityJson>,
    empty_default: bool,
) -> Result<String, R::Error> {
    let empty = AuthorityJson::String(String::new());
    let input = if empty_default {
        nonnull(value).or(Some(&empty))
    } else {
        value
    };
    runtime.js_string(input).map(|value| value.to_lowercase())
}

/// Normalize the exact storefront aliases used by the provider source.
fn normalize_store(value: &str) -> SupporterStore {
    match value {
        "app_store" | "appstore" => SupporterStore::AppStore,
        "play_store" | "playstore" => SupporterStore::PlayStore,
        "rc_billing" | "revenuecat_billing" | "stripe" => SupporterStore::RcBilling,
        _ => SupporterStore::Unknown,
    }
}

/// Prefer annual tokens before monthly tokens across the product and duration.
fn normalize_interval(product: &str, duration: &str) -> SupporterPlanInterval {
    let text = format!("{product} {duration}").to_lowercase();
    // source annual substring guard has priority over monthly
    if ["annual", "year", "p1y"]
        .iter()
        .any(|need| text.contains(need))
    {
        SupporterPlanInterval::Year
    } else if ["month", "p1m"].iter().any(|need| text.contains(need)) {
        SupporterPlanInterval::Month
    } else {
        SupporterPlanInterval::Unknown
    }
}

/// Resolve lifecycle priorities exactly before checking access and renewal.
fn normalize_lifecycle(
    status: &str,
    gives_access: bool,
    will_renew: bool,
) -> SupporterLifecycleState {
    use SupporterLifecycleState::*;
    // provider status substrings use this exact priority
    if status.contains("revok") {
        Revoked
    } else if status.contains("refund") {
        Refunded
    } else if status.contains("grace") {
        Grace
    } else if status.contains("billing") || status.contains("past_due") {
        BillingIssue
    } else if gives_access {
        if will_renew { Active } else { CancelledActive }
    } else if status.contains("expir") || status.contains("cancel") {
        Expired
    } else {
        UnknownInactive
    }
}

/// Retain exactly the active association identifiers, sorted in JavaScript UTF-16 order.
fn entitlement_identifiers(entitlements: Option<&AuthorityJson>) -> Vec<String> {
    let mut identifiers = Vec::new();
    // source ignores malformed or inactive entitlement associations
    for item in items(entitlements) {
        if !object(Some(item)) || !active_association(item) {
            continue;
        }
        let value = nonnull(field(Some(item), "lookup_key")).or_else(|| field(Some(item), "id"));
        // reject empty or oversized identifiers instead of falling back through truthiness
        if let Some(value) = identifier(value) {
            identifiers.push(value.to_owned());
        }
    }
    identifiers.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    identifiers.dedup();
    identifiers
}

/// Return the first matching active nested storefront product and its optional duration.
fn storefront_product<'a>(
    entitlements: Option<&'a AuthorityJson>,
    product_id: &str,
) -> Option<(&'a str, Option<&'a AuthorityJson>)> {
    // traverse the source array order to preserve the first matching association
    for entitlement in items(entitlements) {
        if !object(Some(entitlement)) || !active_association(entitlement) {
            continue;
        }
        let products = field(Some(entitlement), "products");
        // only an actual product collection object participates
        if !object(products) {
            continue;
        }
        for product in items(products) {
            // use exact product ID and present active-state guard
            if !object(Some(product))
                || !matches!(field(Some(product),"id"),Some(AuthorityJson::String(id)) if id==product_id)
                || !active_association(product)
            {
                continue;
            }
            if let Some(value) = identifier(field(Some(product), "store_identifier")) {
                return Some((
                    value,
                    field(field(Some(product), "subscription"), "duration"),
                ));
            }
        }
    }
    None
}

/// Normalize one decoded provider row exactly in source evaluation order.
pub fn normalize_revenuecat_subscription<R: RevenueCatScalarRuntime>(
    runtime: &mut R,
    input: &AuthorityJson,
) -> Result<Option<ReconcileSubscription>, R::Error> {
    let input = Some(input);
    // array, null, malformed ID and product ID rows do not invoke scalar effects
    if !object(input) {
        return Ok(None);
    }
    let (Some(id), Some(product_id)) = (
        identifier(field(input, "id")),
        identifier(field(input, "product_id")),
    ) else {
        return Ok(None);
    };
    let entitlements = field(input, "entitlements");
    let product = storefront_product(entitlements, product_id);
    let product_identifier = product.map_or(product_id, |(identifier, _)| identifier);
    let gives_access = matches!(
        field(input, "gives_access"),
        Some(AuthorityJson::Boolean(true))
    );
    let renewal = coerced_lower(runtime, field(input, "auto_renewal_status"), false)?;
    let will_renew = matches!(
        renewal.as_str(),
        "has_already_renewed" | "will_change_product" | "will_renew"
    );
    let status = coerced_lower(runtime, field(input, "status"), true)?;
    let lifecycle_state = normalize_lifecycle(&status, gives_access, will_renew);
    let updated = field(input, "updated_at");
    let active_until_ms = parse_date(
        runtime,
        nonnull(field(input, "ends_at")).or_else(|| field(input, "current_period_ends_at")),
    );
    // source parses each independently named timestamp at its evaluation point
    let billing_issue_at_ms = if lifecycle_state == SupporterLifecycleState::BillingIssue {
        parse_date(runtime, updated)
    } else {
        None
    };
    let entitlement_identifiers = entitlement_identifiers(entitlements);
    let duration =
        nonnull(product.and_then(|(_, duration)| duration)).or_else(|| field(input, "duration"));
    let duration = coerced_lower(runtime, duration, true)?;
    let plan_interval = normalize_interval(product_identifier, &duration);
    let provider_updated_at_ms = parse_date(runtime, updated);
    let refunded_at_ms = if lifecycle_state == SupporterLifecycleState::Refunded {
        parse_date(runtime, updated)
    } else {
        None
    };
    let revoked_at_ms = if lifecycle_state == SupporterLifecycleState::Revoked {
        parse_date(runtime, updated)
    } else {
        None
    };
    let starts_at_ms = parse_date(runtime, field(input, "starts_at"));
    let store = normalize_store(&coerced_lower(runtime, field(input, "store"), true)?);
    Ok(Some(ReconcileSubscription {
        active_until_ms,
        billing_issue_at_ms,
        entitlement_identifiers,
        gives_access,
        id: id.into(),
        lifecycle_state,
        plan_interval,
        product_identifier: product_identifier.into(),
        provider_updated_at_ms,
        refunded_at_ms,
        revoked_at_ms,
        starts_at_ms,
        store,
        will_renew,
    }))
}

#[cfg(test)]
#[path = "revenuecat_subscription_normalization_tests.rs"]
mod tests;
