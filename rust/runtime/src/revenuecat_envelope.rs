//! Decode verified raw bytes for the privacy-minimal RevenueCat source projection.

use ferry_application::{
    http::{
        revenue_cat_webhook::{WebhookEnvelope, WebhookEnvironment},
        revenuecat_webhook_envelope::{
            DecodedRevenueCatWebhook, RevenueCatWebhookScalarRuntime,
            parse_revenuecat_webhook_envelope,
        },
    },
    js_json_text::{self, Json, Kind, Limits},
    js_string_number,
    persistence::supporter_runtime_read::AuthorityJson,
};
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    marker::PhantomData,
};

const MAX_BODY: usize = 256 * 1024;
const COERCION_LIMIT: Limits = Limits {
    bytes: 4 * MAX_BODY,
    depth: 128,
    visits: MAX_BODY,
};

struct DecodedView<'a>(PhantomData<&'a AuthorityJson>);

impl<'a> Json for DecodedView<'a> {
    type Node = &'a AuthorityJson;

    /// Lend a scalar or identify the original decoded container.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            AuthorityJson::Null => Kind::Null,
            AuthorityJson::Boolean(value) => Kind::Bool(*value),
            AuthorityJson::Number(value) => Kind::Number(*value),
            AuthorityJson::String(value) => Kind::String(value),
            AuthorityJson::Array(_) => Kind::Array,
            AuthorityJson::Object(_) => Kind::Object,
        }
    }

    /// Match own enumerable object fields without evaluating prototype properties.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match node {
            AuthorityJson::Object(fields) => fields
                .iter()
                .rev()
                .find_map(|(key, value)| (key == name).then_some(value)),
            _ => None,
        }
    }

    /// Preserve the decoded dense array length for JavaScript string coercion.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match node {
            AuthorityJson::Array(values) => Some(values.len()),
            _ => None,
        }
    }

    /// Borrow one element without copying the raw request into a string.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match node {
            AuthorityJson::Array(values) => values.get(index),
            _ => None,
        }
    }
}

struct Scalars;

impl RevenueCatWebhookScalarRuntime for Scalars {
    type Error = io::Error;

    /// Select the source numeric coercion instead of treating strings as numbers.
    fn js_number(&mut self, value: Option<&AuthorityJson>) -> io::Result<f64> {
        match value {
            None => Ok(f64::NAN),
            Some(AuthorityJson::Null | AuthorityJson::Boolean(false)) => Ok(0.0),
            Some(AuthorityJson::Boolean(true)) => Ok(1.0),
            Some(AuthorityJson::Number(value)) => Ok(*value),
            Some(value) => {
                let view = DecodedView(PhantomData);
                let text = js_json_text::coerce(&view, Some(value), COERCION_LIMIT)
                    .map_err(|_| io::Error::other("unsupported webhook numeric coercion"))?;
                js_string_number::coerce(text.as_str(), COERCION_LIMIT.bytes)
                    .map_err(|_| io::Error::other("unsupported webhook numeric input"))
            }
        }
    }

    /// Match String and lowercase for the environment discriminator.
    fn js_string_lowercase(&mut self, value: &AuthorityJson) -> io::Result<String> {
        let view = DecodedView(PhantomData);
        let text = js_json_text::coerce(&view, Some(value), COERCION_LIMIT)
            .map_err(|_| io::Error::other("unsupported webhook environment coercion"))?;
        Ok(text.as_str().to_lowercase())
    }
}

/// Move the decoder's bounded JSON tree into the held source boundary.
fn authority(value: Value) -> AuthorityJson {
    match value {
        Value::Null => AuthorityJson::Null,
        Value::Bool(value) => AuthorityJson::Boolean(value),
        Value::Number(value) => AuthorityJson::Number(value.as_f64().unwrap_or(f64::NAN)),
        Value::String(value) => AuthorityJson::String(value),
        Value::Array(values) => AuthorityJson::Array(values.into_iter().map(authority).collect()),
        Value::Object(fields) => AuthorityJson::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, authority(value)))
                .collect(),
        ),
    }
}

/// Decode Node Buffer UTF-8 replacement, then project only durable routing fields.
pub(super) fn parse(
    body: &[u8],
    environment: WebhookEnvironment,
) -> io::Result<Option<WebhookEnvelope>> {
    // keep the candidate boundary at the existing raw body budget
    if body.len() > MAX_BODY {
        return Ok(None);
    }
    let utf8 = String::from_utf8_lossy(body);
    let decoded = serde_json::from_str(&utf8).ok().map(authority);
    let projected = decoded.as_ref().map_or(
        DecodedRevenueCatWebhook::InvalidJson,
        DecodedRevenueCatWebhook::Json,
    );
    parse_revenuecat_webhook_envelope(&mut Scalars, projected, environment)
}

/// Print the isolated synthetic projection for direct comparison with Node.
pub(super) fn verify_fixture() -> io::Result<()> {
    let mut body = Vec::new();
    io::stdin()
        .lock()
        .take((MAX_BODY + 1) as u64)
        .read_to_end(&mut body)?;
    let output = parse(&body, WebhookEnvironment::Sandbox)?.map(|envelope| {
        json!({
            "appId": envelope.app_id,
            "appUserIds": envelope.app_user_ids,
            "environment": "sandbox",
            "eventId": envelope.event_id,
            "eventTimestampMs": envelope.event_timestamp_ms,
            "eventType": envelope.event_type,
        })
    });
    serde_json::to_writer(io::stdout().lock(), &output)?;
    Ok(())
}
