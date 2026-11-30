//! Actual RevenueCat privacy-minimal envelope projection after held JSON decoding.

use crate::persistence::supporter_runtime_read::AuthorityJson;

use super::revenue_cat_webhook::{WebhookEnvelope, WebhookEnvironment};

const MAX_DATE_MILLIS: f64 = 8_640_000_000_000_000.0;

/// Distinguish malformed UTF-8/JSON from one successfully decoded JSON value.
pub enum DecodedRevenueCatWebhook<'a> {
    InvalidJson,
    Json(&'a AuthorityJson),
}

/// Retain the exact JavaScript scalar operations selected by the source parser.
pub trait RevenueCatWebhookScalarRuntime {
    type Error;

    /// Apply source `Number` to one decoded value, including a missing property.
    fn js_number(&mut self, value: Option<&AuthorityJson>) -> Result<f64, Self::Error>;

    /// Apply source `String(...).toLowerCase()` after the nullish empty default.
    fn js_string_lowercase(&mut self, value: &AuthorityJson) -> Result<String, Self::Error>;
}

/// Read the final decoded own property, matching JSON duplicate-key replacement.
fn field<'a>(value: Option<&'a AuthorityJson>, name: &str) -> Option<&'a AuthorityJson> {
    match value {
        Some(AuthorityJson::Object(fields)) => fields
            .iter()
            .rev()
            .find_map(|(key, value)| (key == name).then_some(value)),
        _ => None,
    }
}

/// Match the shared source object guard, which also accepts JSON arrays.
fn object(value: Option<&AuthorityJson>) -> bool {
    matches!(
        value,
        Some(AuthorityJson::Object(_) | AuthorityJson::Array(_))
    )
}

/// Apply the source nonempty 512 UTF-16-code-unit identifier boundary.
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

/// Apply the JavaScript Date constructor's TimeClip range and truncation.
fn time_clip(value: f64) -> Option<i64> {
    // nonfinite and out-of-range values produce an invalid source Date
    if !value.is_finite() || value.abs() > MAX_DATE_MILLIS {
        return None;
    }
    Some(value.trunc() as i64)
}

/// Recognize only the source UUID-v4 alias shape and canonicalize its ASCII case.
fn app_user_id(value: Option<&AuthorityJson>) -> Option<String> {
    let value = identifier(value)?;
    let bytes = value.as_bytes();
    // enforce the exact fixed-width ASCII regular-expression structure
    if bytes.len() != 36
        || bytes[8] != b'-'
        || bytes[13] != b'-'
        || bytes[18] != b'-'
        || bytes[23] != b'-'
        || bytes[14] != b'4'
        || !matches!(bytes[19].to_ascii_lowercase(), b'8'..=b'b')
    {
        return None;
    }
    // every remaining byte belongs to the case-insensitive hexadecimal class
    if bytes
        .iter()
        .enumerate()
        .any(|(index, byte)| !matches!(index, 8 | 13 | 18 | 23) && !byte.is_ascii_hexdigit())
    {
        return None;
    }
    Some(value.to_ascii_lowercase())
}

/// Insert one source alias into the canonical sorted-set projection.
fn add_app_user_id(target: &mut Vec<String>, value: Option<&AuthorityJson>) {
    // invalid aliases have no observable source effect
    if let Some(value) = app_user_id(value) {
        target.push(value);
    }
}

/// Add every alias only when the decoded property is an actual JSON array.
fn add_array_aliases(target: &mut Vec<String>, value: Option<&AuthorityJson>) {
    let Some(AuthorityJson::Array(values)) = value else {
        return;
    };
    // preserve source array iteration before final set sorting
    for value in values {
        add_app_user_id(target, Some(value));
    }
}

/// Project the actual parser after decoding without retaining or reserializing raw bytes.
pub fn parse_revenuecat_webhook_envelope<R: RevenueCatWebhookScalarRuntime>(
    runtime: &mut R,
    input: DecodedRevenueCatWebhook<'_>,
    route_environment: WebhookEnvironment,
) -> Result<Option<WebhookEnvelope>, R::Error> {
    let DecodedRevenueCatWebhook::Json(input) = input else {
        return Ok(None);
    };
    let event = field(Some(input), "event");
    // the shared source guard accepts arrays but rejects all other JSON values
    if !object(Some(input)) || !object(event) {
        return Ok(None);
    }
    let event_id = identifier(field(event, "id"));
    let event_type = identifier(field(event, "type"));
    let timestamp = runtime.js_number(field(event, "event_timestamp_ms"))?;
    let event_timestamp_ms = time_clip(timestamp);
    let empty = AuthorityJson::String(String::new());
    let provider_input = match field(event, "environment") {
        Some(AuthorityJson::Null) | None => &empty,
        Some(value) => value,
    };
    let provider_environment = runtime.js_string_lowercase(provider_input)?;
    let environment = match provider_environment.as_str() {
        "production" => WebhookEnvironment::Production,
        "sandbox" => WebhookEnvironment::Sandbox,
        _ => route_environment,
    };
    // evaluate all source scalars before applying the combined fixed-route guard
    let (Some(event_id), Some(event_type), Some(event_timestamp_ms)) =
        (event_id, event_type, event_timestamp_ms)
    else {
        return Ok(None);
    };
    if environment != route_environment {
        return Ok(None);
    }
    let mut app_user_ids = Vec::new();
    add_app_user_id(&mut app_user_ids, field(event, "app_user_id"));
    add_app_user_id(&mut app_user_ids, field(event, "original_app_user_id"));
    add_array_aliases(&mut app_user_ids, field(event, "aliases"));
    add_array_aliases(&mut app_user_ids, field(event, "transferred_from"));
    add_array_aliases(&mut app_user_ids, field(event, "transferred_to"));
    // JavaScript's default string ordering compares UTF-16 code units
    app_user_ids.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    app_user_ids.dedup();
    Ok(Some(WebhookEnvelope {
        app_id: identifier(field(event, "app_id")).map(str::to_owned),
        app_user_ids,
        environment,
        event_id: event_id.to_owned(),
        event_timestamp_ms,
        event_type: event_type.to_owned(),
    }))
}

#[cfg(test)]
#[path = "revenuecat_webhook_envelope_tests.rs"]
mod tests;
