use super::*;
use AuthorityJson::{Array, Boolean, Null, Number, Object, String as JsonString};

/// Construct one decoded JSON object while retaining insertion order.
fn object(fields: Vec<(&str, AuthorityJson)>) -> AuthorityJson {
    Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Construct one decoded JSON string.
fn text(value: &str) -> AuthorityJson {
    JsonString(value.to_owned())
}

/// Construct the smallest source-valid event and apply caller fields last.
fn body(extra: Vec<(&str, AuthorityJson)>) -> AuthorityJson {
    let mut event = vec![
        ("id", text("event")),
        ("type", text("TEST")),
        ("event_timestamp_ms", Number(123.9)),
    ];
    event.extend(extra);
    object(vec![("event", object(event))])
}

#[derive(Default)]
struct Runtime {
    trace: Vec<String>,
    fail_lowercase: bool,
}

impl RevenueCatWebhookScalarRuntime for Runtime {
    type Error = &'static str;

    /// Implement only the exact decoded scalar cases selected by these fixtures.
    fn js_number(&mut self, value: Option<&AuthorityJson>) -> Result<f64, Self::Error> {
        let number = match value {
            None => f64::NAN,
            Some(Null) => 0.0,
            Some(Boolean(value)) => u8::from(*value).into(),
            Some(Number(value)) => *value,
            Some(JsonString(value)) if value == "123.9" => 123.9,
            Some(JsonString(value)) if value == "8640000000000001" => 8_640_000_000_000_001.0,
            Some(Array(values)) if values.is_empty() => 0.0,
            Some(Array(values)) if values == &[text("123.9")] => 123.9,
            Some(JsonString(_)) | Some(Array(_)) | Some(Object(_)) => f64::NAN,
        };
        self.trace.push(format!("number:{number}"));
        Ok(number)
    }

    /// Preserve the source nullish default and exact tested String/lowercase cases.
    fn js_string_lowercase(&mut self, value: &AuthorityJson) -> Result<String, Self::Error> {
        if self.fail_lowercase {
            return Err("lowercase");
        }
        let value = match value {
            JsonString(value) => value.clone(),
            Boolean(value) => value.to_string(),
            Number(value) => value.to_string(),
            Array(values) if values.is_empty() => String::new(),
            Object(_) => "[object Object]".into(),
            Null | Array(_) => panic!("unexpected nullish or complex fixture scalar"),
        }
        .to_lowercase();
        self.trace.push(format!("string:{value}"));
        Ok(value)
    }
}

/// Malformed JSON and structural guards return null without scalar coercion.
#[test]
fn malformed_and_structurally_invalid_inputs_stop_before_scalars() {
    let mut runtime = Runtime::default();
    assert!(
        parse_revenuecat_webhook_envelope(
            &mut runtime,
            DecodedRevenueCatWebhook::InvalidJson,
            WebhookEnvironment::Production,
        )
        .unwrap()
        .is_none()
    );
    for value in [Null, Array(vec![]), object(vec![("event", Null)])] {
        assert!(
            parse_revenuecat_webhook_envelope(
                &mut runtime,
                DecodedRevenueCatWebhook::Json(&value),
                WebhookEnvironment::Production,
            )
            .unwrap()
            .is_none()
        );
    }
    assert!(runtime.trace.is_empty());
}

/// Collect all five source alias positions, filter UUID v4, deduplicate and sort.
#[test]
fn full_envelope_preserves_alias_set_and_utf16_fields() {
    let a = "00000000-0000-4000-8000-00000000000A";
    let b = "00000000-0000-4000-B000-00000000000b";
    let invalid_version = "00000000-0000-5000-8000-00000000000c";
    let decoded = body(vec![
        ("app_id", text("app")),
        ("environment", text("PRODUCTION")),
        ("app_user_id", text(b)),
        ("original_app_user_id", text(a)),
        (
            "aliases",
            Array(vec![text(a), text(invalid_version), Number(1.0)]),
        ),
        ("transferred_from", Array(vec![text(b)])),
        ("transferred_to", Array(vec![text(a)])),
    ]);
    let mut runtime = Runtime::default();
    let envelope = parse_revenuecat_webhook_envelope(
        &mut runtime,
        DecodedRevenueCatWebhook::Json(&decoded),
        WebhookEnvironment::Production,
    )
    .unwrap()
    .unwrap();
    assert_eq!(envelope.app_id.as_deref(), Some("app"));
    assert_eq!(
        envelope.app_user_ids,
        [a.to_ascii_lowercase(), b.to_ascii_lowercase()]
    );
    assert_eq!(envelope.environment, WebhookEnvironment::Production);
    assert_eq!(envelope.event_id, "event");
    assert_eq!(envelope.event_timestamp_ms, 123);
    assert_eq!(envelope.event_type, "TEST");
    assert_eq!(runtime.trace, ["number:123.9", "string:production"]);
}

/// A provider environment mismatch rejects after both scalar operations.
#[test]
fn explicit_environment_is_route_bound_but_other_scalars_fall_back() {
    let mismatch = body(vec![("environment", text("sandbox"))]);
    let mut runtime = Runtime::default();
    assert!(
        parse_revenuecat_webhook_envelope(
            &mut runtime,
            DecodedRevenueCatWebhook::Json(&mismatch),
            WebhookEnvironment::Production,
        )
        .unwrap()
        .is_none()
    );
    let fallback = body(vec![("environment", Boolean(true))]);
    let envelope = parse_revenuecat_webhook_envelope(
        &mut runtime,
        DecodedRevenueCatWebhook::Json(&fallback),
        WebhookEnvironment::Sandbox,
    )
    .unwrap()
    .unwrap();
    assert_eq!(envelope.environment, WebhookEnvironment::Sandbox);
    assert_eq!(
        runtime.trace,
        [
            "number:123.9",
            "string:sandbox",
            "number:123.9",
            "string:true",
        ]
    );
}

/// Identifier guards use UTF-16 width but still evaluate timestamp and environment first.
#[test]
fn invalid_identifier_retains_source_scalar_order() {
    let decoded = body(vec![
        ("id", JsonString("😀".repeat(257))),
        ("environment", Null),
    ]);
    let mut runtime = Runtime::default();
    assert!(
        parse_revenuecat_webhook_envelope(
            &mut runtime,
            DecodedRevenueCatWebhook::Json(&decoded),
            WebhookEnvironment::Production,
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(runtime.trace, ["number:123.9", "string:"]);
}

/// Number coercion is held while local TimeClip preserves exact Date validity.
#[test]
fn timestamp_coercion_and_time_clip_match_source_date() {
    for (value, expected) in [
        (Null, Some(0)),
        (text("123.9"), Some(123)),
        (Array(vec![]), Some(0)),
        (Array(vec![text("123.9")]), Some(123)),
        (text("8640000000000001"), None),
    ] {
        let decoded = body(vec![("event_timestamp_ms", value)]);
        let mut runtime = Runtime::default();
        let result = parse_revenuecat_webhook_envelope(
            &mut runtime,
            DecodedRevenueCatWebhook::Json(&decoded),
            WebhookEnvironment::Production,
        )
        .unwrap();
        assert_eq!(result.map(|value| value.event_timestamp_ms), expected);
    }
}

/// Adapter failure remains typed rather than being mistaken for invalid provider input.
#[test]
fn scalar_adapter_failure_is_not_swallowed() {
    let decoded = body(vec![]);
    let mut runtime = Runtime {
        fail_lowercase: true,
        ..Runtime::default()
    };
    assert!(matches!(
        parse_revenuecat_webhook_envelope(
            &mut runtime,
            DecodedRevenueCatWebhook::Json(&decoded),
            WebhookEnvironment::Production,
        ),
        Err("lowercase")
    ));
    assert_eq!(runtime.trace, ["number:123.9"]);
}
