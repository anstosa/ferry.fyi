//! Normalize persisted alert metadata without losing JavaScript object order.

use std::cmp::Ordering;

use super::alert_subscription_rules::{
    ALERT_SUBSCRIPTION_CHANNELS, AlertRule, AlertRuleJsonObject, AlertRuleJsonValue,
    AlertSubscriptionChannel, NormalizedAlertRule, alert_subscription_channel,
    create_full_day_alert_rule, get_route_subscription_key, is_alert_rule, normalize_alert_rule,
};

#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

pub use super::alert_subscription_rules::{
    AlertRuleJsonObject as AlertMetadataJsonObject, AlertRuleJsonValue as AlertMetadataJsonValue,
};

/// Distinguish an omitted token from the explicit null and string source values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlertMetadataFcmToken<'a> {
    Missing,
    Null,
    String(&'a str),
}

/// Preserve the normalized ordered wire object with paired matching-safe rules.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalizedAppMetadata {
    raw: AlertRuleJsonObject,
    alert_rules: Option<Vec<NormalizedAlertRule>>,
    typed_alert_rules: Option<Vec<AlertRule>>,
}

impl NormalizedAppMetadata {
    /// Borrow the exact ordered object written back to persistent metadata.
    pub const fn raw(&self) -> &AlertRuleJsonObject {
        &self.raw
    }

    /// Move the exact ordered object to the persistence adapter.
    pub fn into_raw(self) -> AlertRuleJsonObject {
        self.raw
    }

    /// Borrow paired raw and typed rules when the normalized field is present.
    pub fn alert_rules(&self) -> Option<&[NormalizedAlertRule]> {
        self.alert_rules.as_deref()
    }

    /// Borrow the typed rule slice used by recipient matching.
    pub fn typed_alert_rules(&self) -> Option<&[AlertRule]> {
        self.typed_alert_rules.as_deref()
    }

    /// Read the normalized token with omission and null kept distinct.
    pub fn fcm_token(&self) -> AlertMetadataFcmToken<'_> {
        match self.raw.get("fcmToken") {
            Some(AlertRuleJsonValue::Null) => AlertMetadataFcmToken::Null,
            Some(AlertRuleJsonValue::String(token)) => {
                AlertMetadataFcmToken::String(token.as_str())
            }
            _ => AlertMetadataFcmToken::Missing,
        }
    }

    /// Replace the rule array without moving its existing root property position.
    pub fn with_alert_rules(mut self, rules: Vec<NormalizedAlertRule>) -> Self {
        let mut raw_rules = Vec::with_capacity(rules.len());
        let mut typed_rules = Vec::with_capacity(rules.len());
        // retain each paired rule in the caller's filter order
        for rule in &rules {
            raw_rules.push(rule.raw().clone());
            typed_rules.push(rule.rule().clone());
        }
        self.raw
            .set("alertRules", AlertRuleJsonValue::Array(raw_rules));
        self.alert_rules = Some(rules);
        self.typed_alert_rules = Some(typed_rules);
        self
    }
}

/// Name the only scalar serialization failure reachable from an owned JSON value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AlertMetadataNormalizationError {
    Number(js_number_text::Error),
}

/// Normalize current fields and merge sanitized legacy rules in source order.
pub fn normalize_app_metadata(
    input: &AlertRuleJsonObject,
    route_terminal_groups: &[Vec<String>],
) -> Result<NormalizedAppMetadata, AlertMetadataNormalizationError> {
    let alert_rules_input = input.get("alertRules");
    let mut rules = get_alert_rules(alert_rules_input);
    rules.extend(get_route_subscription_rules(
        input.get("alertSubscriptions"),
    ));
    rules.extend(get_terminal_subscription_rules(
        get_string_list(input.get("subscribedTerminals")),
        route_terminal_groups,
    ));
    let alert_rules = merge_alert_rules(rules)?;
    let include_alert_rules =
        !alert_rules.is_empty() || matches!(alert_rules_input, Some(AlertRuleJsonValue::Array(_)));
    let mut metadata = Vec::new();
    // normalized metadata emits alertRules before every later supported field
    if include_alert_rules {
        metadata.push((
            "alertRules".to_owned(),
            AlertRuleJsonValue::Array(alert_rules.iter().map(|rule| rule.raw().clone()).collect()),
        ));
    }
    // an array-shaped ticket field survives while invalid members are removed
    if let Some(AlertRuleJsonValue::Array(tickets)) = input.get("tickets") {
        metadata.push((
            "tickets".to_owned(),
            AlertRuleJsonValue::Array(
                tickets
                    .iter()
                    .filter_map(|ticket| match ticket {
                        AlertRuleJsonValue::String(ticket) => {
                            Some(AlertRuleJsonValue::String(ticket.clone()))
                        }
                        _ => None,
                    })
                    .collect(),
            ),
        ));
    }
    // retain server-owned receipt provenance on settings reads
    if let Some(AlertRuleJsonValue::Array(tickets)) = input.get("emailImportedTickets") {
        metadata.push((
            "emailImportedTickets".to_owned(),
            AlertRuleJsonValue::Array(
                tickets
                    .iter()
                    .filter(|ticket| matches!(ticket, AlertRuleJsonValue::String(_)))
                    .cloned()
                    .collect(),
            ),
        ));
    }
    // preserve only the installed string-or-null token contract
    match input.get("fcmToken") {
        Some(AlertRuleJsonValue::String(token)) => metadata.push((
            "fcmToken".to_owned(),
            AlertRuleJsonValue::String(token.clone()),
        )),
        Some(AlertRuleJsonValue::Null) => {
            metadata.push(("fcmToken".to_owned(), AlertRuleJsonValue::Null));
        }
        _ => {}
    }
    let typed_alert_rules =
        include_alert_rules.then(|| alert_rules.iter().map(|rule| rule.rule().clone()).collect());
    Ok(NormalizedAppMetadata {
        raw: AlertRuleJsonObject::new(metadata),
        alert_rules: include_alert_rules.then_some(alert_rules),
        typed_alert_rules,
    })
}

/// Compare exact `JSON.stringify` bytes, including root property order.
pub fn has_app_metadata_changed(
    current: &AlertRuleJsonObject,
    next: &AlertRuleJsonObject,
) -> Result<bool, AlertMetadataNormalizationError> {
    Ok(stringify_app_metadata(current)? != stringify_app_metadata(next)?)
}

/// Serialize one persisted object with JavaScript JSON scalar and property order.
pub fn stringify_app_metadata(
    metadata: &AlertRuleJsonObject,
) -> Result<String, AlertMetadataNormalizationError> {
    let mut output = String::new();
    append_object(&mut output, metadata)?;
    Ok(output)
}

/// Accept an array only when every member is already a string.
fn get_string_list(input: Option<&AlertRuleJsonValue>) -> Option<Vec<String>> {
    let Some(AlertRuleJsonValue::Array(values)) = input else {
        return None;
    };
    let mut strings = Vec::with_capacity(values.len());
    // one invalid member rejects the complete legacy list
    for value in values {
        let AlertRuleJsonValue::String(value) = value else {
            return None;
        };
        strings.push(value.clone());
    }
    Some(strings)
}

/// Sanitize one legacy channel array with Set first-occurrence behavior.
fn legacy_channels(input: &AlertRuleJsonValue) -> Option<Vec<AlertSubscriptionChannel>> {
    let AlertRuleJsonValue::Array(values) = input else {
        return None;
    };
    let mut channels = Vec::new();
    // retain only recognized channel strings in their original order
    for value in values {
        let AlertRuleJsonValue::String(value) = value else {
            continue;
        };
        let Some(channel) = alert_subscription_channel(value) else {
            continue;
        };
        // Set keeps the first occurrence of each valid channel
        if !channels.contains(&channel) {
            channels.push(channel);
        }
    }
    (!channels.is_empty()).then_some(channels)
}

/// Normalize and revalidate every rule in one array-shaped source field.
fn get_alert_rules(input: Option<&AlertRuleJsonValue>) -> Vec<NormalizedAlertRule> {
    let Some(AlertRuleJsonValue::Array(values)) = input else {
        return Vec::new();
    };
    let mut rules = Vec::new();
    // invalid source and post-normalization shapes are both removed
    for value in values {
        let Some(rule) = normalize_alert_rule(value) else {
            continue;
        };
        // terminal filtering can make a formerly valid rule invalid
        if is_alert_rule(rule.raw()) {
            rules.push(rule);
        }
    }
    rules
}

/// Convert legacy route subscriptions from object or dense-array entries.
fn get_route_subscription_rules(input: Option<&AlertRuleJsonValue>) -> Vec<NormalizedAlertRule> {
    let mut subscriptions = Vec::new();
    match input {
        Some(AlertRuleJsonValue::Object(object)) => {
            // Object.entries observes the object's established JavaScript order
            for (route_key, channels) in object.entries() {
                // assigning __proto__ to a plain object does not create an own field
                if route_key == "__proto__" {
                    continue;
                }
                let Some(channels) = legacy_channels(channels) else {
                    continue;
                };
                subscriptions.push((route_key.clone(), channels));
            }
        }
        Some(AlertRuleJsonValue::Array(entries)) => {
            // dense array Object.entries exposes decimal index keys in ascending order
            for (index, channels) in entries.iter().enumerate() {
                let Some(channels) = legacy_channels(channels) else {
                    continue;
                };
                subscriptions.push((index.to_string(), channels));
            }
        }
        _ => {}
    }
    subscriptions
        .into_iter()
        .map(|(route_key, channels)| {
            let terminal_ids = route_key.split(':').map(String::from).collect::<Vec<_>>();
            let normalized_route_key = get_route_subscription_key(&terminal_ids);
            create_full_day_alert_rule(
                channels,
                format!("route-alert:{normalized_route_key}"),
                normalized_route_key,
                terminal_ids,
            )
        })
        .collect()
}

/// Expand one terminal through the real route groups or its singleton fallback.
fn terminal_pair_groups(
    terminal_id: &str,
    route_terminal_groups: &[Vec<String>],
) -> Vec<Vec<String>> {
    let mut pairs = Vec::new();
    // preserve route group and mate order from wsf-core
    for terminal_ids in route_terminal_groups {
        // another physical group contributes no pairs
        if !terminal_ids.iter().any(|id| id == terminal_id) {
            continue;
        }
        // each other group member becomes one directional legacy pair
        for mate_id in terminal_ids {
            if mate_id != terminal_id {
                pairs.push(vec![terminal_id.to_owned(), mate_id.clone()]);
            }
        }
    }
    // unknown terminals retain the source singleton fallback
    if pairs.is_empty() {
        pairs.push(vec![terminal_id.to_owned()]);
    }
    pairs
}

/// Convert legacy terminal subscriptions in terminal, route, and mate order.
fn get_terminal_subscription_rules(
    subscribed_terminals: Option<Vec<String>>,
    route_terminal_groups: &[Vec<String>],
) -> Vec<NormalizedAlertRule> {
    let mut rules = Vec::new();
    // preserve duplicate legacy terminals until signature merging
    for terminal_id in subscribed_terminals.unwrap_or_default() {
        // emit each real pair before advancing to the next source terminal
        for terminal_ids in terminal_pair_groups(&terminal_id, route_terminal_groups) {
            let route_key = get_route_subscription_key(&terminal_ids);
            rules.push(create_full_day_alert_rule(
                ALERT_SUBSCRIPTION_CHANNELS.to_vec(),
                format!("terminal-alert:{terminal_id}:{route_key}"),
                route_key,
                vec![terminal_id.clone()],
            ));
        }
    }
    rules
}

/// Build the exact fixed-property rule signature used for duplicate cleanup.
fn rule_signature(rule: &AlertRule) -> Result<String, AlertMetadataNormalizationError> {
    let mut channels = rule
        .channels
        .iter()
        .map(|channel| channel.as_str().to_owned())
        .collect::<Vec<_>>();
    channels.sort_by(|left, right| compare_javascript_strings(left, right));
    let mut days_of_week = rule.days_of_week.clone();
    days_of_week.sort_by(f64::total_cmp);
    let mut terminal_ids = rule.terminal_ids.clone();
    terminal_ids.sort_by(|left, right| compare_javascript_strings(left, right));
    let signature = AlertRuleJsonObject::new(vec![
        ("channels".to_owned(), strings_json(channels)),
        (
            "date".to_owned(),
            rule.date.as_ref().map_or(AlertRuleJsonValue::Null, |date| {
                AlertRuleJsonValue::String(date.clone())
            }),
        ),
        (
            "daysOfWeek".to_owned(),
            AlertRuleJsonValue::Array(
                days_of_week
                    .into_iter()
                    .map(AlertRuleJsonValue::Number)
                    .collect(),
            ),
        ),
        (
            "endTime".to_owned(),
            AlertRuleJsonValue::String(rule.end_time.clone()),
        ),
        (
            "routeKey".to_owned(),
            AlertRuleJsonValue::String(rule.route_key.clone()),
        ),
        (
            "startTime".to_owned(),
            AlertRuleJsonValue::String(rule.start_time.clone()),
        ),
        ("terminalIds".to_owned(), strings_json(terminal_ids)),
    ]);
    stringify_app_metadata(&signature)
}

/// Merge by signature first, then replace duplicate IDs without moving them.
fn merge_alert_rules(
    rules: Vec<NormalizedAlertRule>,
) -> Result<Vec<NormalizedAlertRule>, AlertMetadataNormalizationError> {
    let mut signatures = Vec::new();
    let mut rules_by_id = Vec::<NormalizedAlertRule>::new();
    // process explicit, route, and terminal rules in their concatenated order
    for input in rules {
        let Some(rule) = normalize_alert_rule(input.raw()) else {
            continue;
        };
        // normalized invalid shapes are removed by the source's second filter
        if !is_alert_rule(rule.raw()) {
            continue;
        }
        let signature = rule_signature(rule.rule())?;
        // an earlier semantic duplicate wins even when the later ID differs
        if signatures.contains(&signature) {
            continue;
        }
        signatures.push(signature);
        // Map.set replaces a duplicate ID at its first insertion position
        if let Some(current) = rules_by_id
            .iter_mut()
            .find(|current| current.rule().id == rule.rule().id)
        {
            *current = rule;
        } else {
            rules_by_id.push(rule);
        }
    }
    Ok(rules_by_id)
}

/// Convert owned strings into one JSON string array.
fn strings_json(values: Vec<String>) -> AlertRuleJsonValue {
    AlertRuleJsonValue::Array(values.into_iter().map(AlertRuleJsonValue::String).collect())
}

/// Compare strings with JavaScript's default UTF-16 sort order.
fn compare_javascript_strings(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// Append one complete JSON value with JavaScript scalar spelling.
fn append_json(
    output: &mut String,
    value: &AlertRuleJsonValue,
) -> Result<(), AlertMetadataNormalizationError> {
    match value {
        AlertRuleJsonValue::Null => output.push_str("null"),
        AlertRuleJsonValue::Bool(value) => output.push_str(if *value { "true" } else { "false" }),
        AlertRuleJsonValue::Number(value) if !value.is_finite() => output.push_str("null"),
        AlertRuleJsonValue::Number(value) => output.push_str(
            js_number_text::number_to_string(*value)
                .map_err(AlertMetadataNormalizationError::Number)?
                .as_str(),
        ),
        AlertRuleJsonValue::String(value) => append_json_string(output, value),
        AlertRuleJsonValue::Array(values) => {
            output.push('[');
            // emit dense array members in their retained order
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    output.push(',');
                }
                append_json(output, value)?;
            }
            output.push(']');
        }
        AlertRuleJsonValue::Object(object) => append_object(output, object)?,
    }
    Ok(())
}

/// Append one ordered JSON object without re-sorting its established keys.
fn append_object(
    output: &mut String,
    object: &AlertRuleJsonObject,
) -> Result<(), AlertMetadataNormalizationError> {
    output.push('{');
    // Object.entries already exposes JavaScript integer and insertion order
    for (index, (key, value)) in object.entries().iter().enumerate() {
        if index > 0 {
            output.push(',');
        }
        append_json_string(output, key);
        output.push(':');
        append_json(output, value)?;
    }
    output.push('}');
    Ok(())
}

/// Append a well-formed Rust string with JSON.stringify-compatible escapes.
fn append_json_string(output: &mut String, value: &str) {
    output.push('"');
    // valid UTF-8 needs escaping only for JSON syntax and control scalars
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{8}' => output.push_str("\\b"),
            '\u{c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            '\u{0}'..='\u{1f}' => append_control_escape(output, character as u8),
            character => output.push(character),
        }
    }
    output.push('"');
}

/// Append the lowercase four-digit escape used by JSON.stringify for controls.
fn append_control_escape(output: &mut String, value: u8) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    output.push_str("\\u00");
    output.push(char::from(HEX[usize::from(value >> 4)]));
    output.push(char::from(HEX[usize::from(value & 0x0f)]));
}

#[cfg(test)]
#[path = "alert_metadata_normalization_tests.rs"]
mod tests;
