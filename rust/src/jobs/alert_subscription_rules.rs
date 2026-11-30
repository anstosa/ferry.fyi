//! Validate, normalize, and match the shared alert-subscription rule contract.

use std::cmp::Ordering;

pub use crate::contract::generated_alert_subscriptions;
pub use generated_alert_subscriptions::ALERT_SUBSCRIPTION_CHANNEL_IDS as ALERT_SUBSCRIPTION_CHANNELS;
pub use generated_alert_subscriptions::{
    AlertSubscriptionChannel, EVERY_DAY_DAYS, ONE_TIME_SAILING_ALERT_CHANNELS, WEEKDAY_DAYS,
    WEEKEND_DAYS,
};

const FULL_DAY_START_TIME: &str = "00:00";
const FULL_DAY_END_TIME: &str = "24:00";
const MAX_SECONDS_IN_DAY: u32 = 24 * 60 * 60;

/// Preserve normalized legacy route-subscription entry order.
pub type AlertSubscriptions = Vec<(String, Vec<AlertSubscriptionChannel>)>;

/// Preserve decoded JSON values and source array order without a runtime parser dependency.
#[derive(Clone, Debug, PartialEq)]
pub enum AlertRuleJsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<AlertRuleJsonValue>),
    Object(AlertRuleJsonObject),
}

/// Own JavaScript `Object.entries` order with unique own string keys.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlertRuleJsonObject {
    entries: Vec<(String, AlertRuleJsonValue)>,
}

impl AlertRuleJsonObject {
    /// Collapse duplicate assignments and apply JavaScript integer-key enumeration order.
    pub fn new(entries: Vec<(String, AlertRuleJsonValue)>) -> Self {
        let mut unique = Vec::<(String, AlertRuleJsonValue)>::new();
        // assignment overwrites a duplicate without moving its first insertion slot
        for (key, value) in entries {
            // update an existing own property at its original position
            if let Some((_, current)) = unique.iter_mut().find(|(current, _)| current == &key) {
                *current = value;
            } else {
                unique.push((key, value));
            }
        }
        order_javascript_object_entries(&mut unique);
        Self { entries: unique }
    }

    /// Borrow own fields in exact `Object.entries` order.
    pub fn entries(&self) -> &[(String, AlertRuleJsonValue)] {
        &self.entries
    }

    /// Borrow one own property value without prototype lookup.
    pub fn get(&self, name: &str) -> Option<&AlertRuleJsonValue> {
        self.entries
            .iter()
            .find_map(|(key, value)| (key == name).then_some(value))
    }

    /// Delete one own property while preserving every remaining position.
    pub fn delete(&mut self, name: &str) {
        self.entries.retain(|(key, _)| key != name);
    }

    /// Assign one own property without moving an existing key.
    pub fn set(&mut self, name: &str, value: AlertRuleJsonValue) {
        // overwrite an existing property at its original insertion position
        if let Some((_, current)) = self.entries.iter_mut().find(|(key, _)| key == name) {
            *current = value;
            return;
        }
        self.entries.push((name.to_owned(), value));
        order_javascript_object_entries(&mut self.entries);
    }

    /// Move own fields in exact `Object.entries` order.
    pub fn into_entries(self) -> Vec<(String, AlertRuleJsonValue)> {
        self.entries
    }
}

/// Own one normalized shared alert rule without recipient or provider data.
#[derive(Clone, Debug, PartialEq)]
pub struct AlertRule {
    pub channels: Vec<AlertSubscriptionChannel>,
    pub date: Option<String>,
    pub days_of_week: Vec<f64>,
    pub enabled: Option<bool>,
    pub end_time: String,
    pub id: String,
    pub nickname: Option<String>,
    pub route_key: String,
    pub start_time: String,
    pub terminal_ids: Vec<String>,
}

/// Keep normalized ordered JSON together with its matching-safe typed projection.
#[derive(Clone, Debug, PartialEq)]
pub struct NormalizedAlertRule {
    raw: AlertRuleJsonValue,
    rule: AlertRule,
}

impl NormalizedAlertRule {
    /// Borrow the typed rule used by recipient and cleanup predicates.
    pub const fn rule(&self) -> &AlertRule {
        &self.rule
    }

    /// Borrow the ordered normalized JSON written back to metadata.
    pub const fn raw(&self) -> &AlertRuleJsonValue {
        &self.raw
    }

    /// Move both representations to their respective owners.
    pub fn into_parts(self) -> (AlertRuleJsonValue, AlertRule) {
        (self.raw, self.rule)
    }
}

/// Seal source civil fields together with their separately projected Pacific date.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AlertRuleSourceTime {
    pacific_date: String,
    hour: u8,
    minute: u8,
    second: u8,
    weekday: u8,
}

impl AlertRuleSourceTime {
    /// Admit only fields that valid source-zone and Pacific DateTimes can expose.
    pub fn new(
        pacific_date: String,
        weekday: u8,
        hour: u8,
        minute: u8,
        second: u8,
    ) -> Option<Self> {
        // reject invalid calendar or clock projections instead of inventing fields
        if !is_valid_gregorian_date(&pacific_date)
            || !(1..=7).contains(&weekday)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }
        Some(Self {
            pacific_date,
            hour,
            minute,
            second,
            weekday,
        })
    }

    /// Return the exact `HH:mm` label used by one-time sailing rules.
    pub fn time_label(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// Retain the accepted name for call sites whose civil fields are also Pacific.
pub type AlertRulePacificTime = AlertRuleSourceTime;

/// Distinguish an omitted current time from a supplied invalid Luxon DateTime.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AlertRuleCurrentTime<'a> {
    #[default]
    Omitted,
    SuppliedValid(&'a AlertRuleSourceTime),
    SuppliedInvalid,
}

/// Carry the source fields used to match one recipient rule.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AlertRuleMatchInput<'a> {
    pub channel: Option<AlertSubscriptionChannel>,
    pub current_time: AlertRuleCurrentTime<'a>,
    pub departure_terminal_id: Option<&'a str>,
    pub departure_times: Option<&'a [f64]>,
    pub one_time_only: bool,
    pub terminal_ids: &'a [String],
}

/// Supply the three distinct Luxon timezone paths used by source matching.
pub trait AlertRulePacificClock {
    type Error;

    /// Project one departure or sailing instant entirely in Pacific time.
    fn project_pacific_time(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Option<AlertRuleSourceTime>, Self::Error>;

    /// Sample runtime-local civil fields and project only their Pacific date.
    fn current_local_time(&mut self) -> Result<Option<AlertRuleSourceTime>, Self::Error>;
}

/// Preserve the source candidate index for a rejected timezone authority call.
#[derive(Debug, PartialEq)]
pub enum AlertRuleMatchError<E> {
    DepartureTime { index: usize, source: E },
    DefaultCurrentTime(E),
}

/// Carry the inputs for one source one-time sailing rule builder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SailingAlertRuleInput<'a> {
    pub channels: Option<&'a [AlertSubscriptionChannel]>,
    pub id: &'a str,
    pub route_key: &'a str,
    pub sailing_time_seconds: f64,
    pub terminal_ids: &'a [String],
}

/// Parse one exact shared channel literal.
pub fn alert_subscription_channel(input: &str) -> Option<AlertSubscriptionChannel> {
    AlertSubscriptionChannel::from_wire(input)
}

/// Sort a copied route list by JavaScript UTF-16 string order and join it.
pub fn get_route_subscription_key(terminal_ids: &[String]) -> String {
    let mut terminal_ids = terminal_ids.to_vec();
    terminal_ids.sort_by(|left, right| compare_javascript_strings(left, right));
    terminal_ids.join(":")
}

/// Check one normalized legacy route subscription by its canonical key.
pub fn has_route_subscription(
    alert_subscriptions: Option<&AlertSubscriptions>,
    terminal_ids: &[String],
) -> bool {
    let route_key = get_route_subscription_key(terminal_ids);
    alert_subscriptions.is_some_and(|subscriptions| {
        subscriptions
            .iter()
            .find_map(|(key, channels)| (key == &route_key).then_some(channels))
            .is_some_and(|channels| !channels.is_empty())
    })
}

/// Validate the exact `HH:mm` grammar and source 24:00 exception.
pub fn is_alert_rule_time(input: &str) -> bool {
    let bytes = input.as_bytes();
    // require two ASCII digits on each side of one colon
    if bytes.len() != 5
        || !bytes[0].is_ascii_digit()
        || !bytes[1].is_ascii_digit()
        || bytes[2] != b':'
        || !bytes[3].is_ascii_digit()
        || !bytes[4].is_ascii_digit()
    {
        return false;
    }
    let hour = u32::from(bytes[0] - b'0') * 10 + u32::from(bytes[1] - b'0');
    let minute = u32::from(bytes[3] - b'0') * 10 + u32::from(bytes[4] - b'0');
    // 24 is valid only at the exact end-of-day boundary
    if hour == 24 {
        return minute == 0;
    }
    hour <= 23 && minute <= 59
}

/// Convert one already validated time label to seconds after midnight.
pub fn get_alert_rule_time_seconds(time: &str) -> u32 {
    let bytes = time.as_bytes();
    let hour = u32::from(bytes[0] - b'0') * 10 + u32::from(bytes[1] - b'0');
    let minute = u32::from(bytes[3] - b'0') * 10 + u32::from(bytes[4] - b'0');
    hour * 60 * 60 + minute * 60
}

/// Validate the source's format-only date guard without calendar interpretation.
pub fn is_alert_rule_date(input: &str) -> bool {
    let bytes = input.as_bytes();
    bytes.len() == 10
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
}

/// Validate a sealed source projection against the proleptic Gregorian calendar.
fn is_valid_gregorian_date(input: &str) -> bool {
    // preserve the source rule sanitizer's format-only behavior outside this sealed boundary
    if !is_alert_rule_date(input) {
        return false;
    }
    let bytes = input.as_bytes();
    let year = u32::from(bytes[0] - b'0') * 1_000
        + u32::from(bytes[1] - b'0') * 100
        + u32::from(bytes[2] - b'0') * 10
        + u32::from(bytes[3] - b'0');
    let month = u32::from(bytes[5] - b'0') * 10 + u32::from(bytes[6] - b'0');
    let day = u32::from(bytes[8] - b'0') * 10 + u32::from(bytes[9] - b'0');
    let maximum_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        _ => return false,
    };
    (1..=maximum_day).contains(&day)
}

/// Validate one decoded JSON value with the shared runtime guards.
pub fn is_alert_rule(input: &AlertRuleJsonValue) -> bool {
    validated_alert_rule(input).is_some()
}

/// Validate and normalize one decoded rule while preserving unknown own fields.
pub fn normalize_alert_rule(input: &AlertRuleJsonValue) -> Option<NormalizedAlertRule> {
    let rule = normalize_typed_alert_rule(validated_alert_rule(input)?);
    let AlertRuleJsonValue::Object(mut raw) = input.clone() else {
        return None;
    };
    raw.delete("nickname");
    raw.set("channels", channels_json(&rule.channels));
    // a validated date is retained at its existing property position
    if let Some(date) = rule.date.as_ref() {
        raw.set("date", AlertRuleJsonValue::String(date.clone()));
    }
    raw.set("daysOfWeek", numbers_json(&rule.days_of_week));
    // delete then conditionally re-add moves a nonempty nickname to the end
    if let Some(nickname) = rule.nickname.as_ref() {
        raw.set("nickname", AlertRuleJsonValue::String(nickname.clone()));
    }
    raw.set(
        "routeKey",
        AlertRuleJsonValue::String(rule.route_key.clone()),
    );
    raw.set("terminalIds", strings_json(&rule.terminal_ids));
    Some(NormalizedAlertRule {
        raw: AlertRuleJsonValue::Object(raw),
        rule,
    })
}

/// Normalize one typed rule while preserving Set insertion and UTF-16 sort behavior.
pub fn normalize_typed_alert_rule(mut rule: AlertRule) -> AlertRule {
    deduplicate(&mut rule.channels);
    let date = rule.date.filter(|date| is_alert_rule_date(date));
    // append missing compatibility channels only for one-time sailing-shaped rules
    if date.is_some() && rule.start_time == rule.end_time {
        for channel in ONE_TIME_SAILING_ALERT_CHANNELS {
            // retain the existing channel's original position
            if !rule.channels.contains(&channel) {
                rule.channels.push(channel);
            }
        }
    }
    let mut days_of_week = rule.days_of_week;
    deduplicate(&mut days_of_week);
    days_of_week.retain(|day| number_is_integer(*day) && (1.0..=7.0).contains(day));
    days_of_week.sort_by(f64::total_cmp);
    let route_terminal_ids = rule
        .route_key
        .split(':')
        .map(String::from)
        .collect::<Vec<_>>();
    let route_key = get_route_subscription_key(&route_terminal_ids);
    let mut terminal_ids = rule.terminal_ids;
    deduplicate(&mut terminal_ids);
    terminal_ids.retain(|terminal_id| route_terminal_ids.contains(terminal_id));
    let nickname = rule
        .nickname
        .as_deref()
        .map(trim_ecmascript)
        .filter(|nickname| !nickname.is_empty())
        .map(String::from);
    AlertRule {
        channels: rule.channels,
        date,
        days_of_week,
        enabled: rule.enabled,
        end_time: rule.end_time,
        id: rule.id,
        nickname,
        route_key,
        start_time: rule.start_time,
        terminal_ids,
    }
}

/// Compare one normalized rule with one exact terminal route.
pub fn is_rule_for_route(rule: &AlertRule, terminal_ids: &[String]) -> bool {
    rule.route_key == get_route_subscription_key(terminal_ids)
}

/// Match any rule in source order, observing clocks only after scalar guards pass.
pub fn has_alert_rule_subscription<C: AlertRulePacificClock>(
    alert_rules: Option<&[AlertRule]>,
    input: AlertRuleMatchInput<'_>,
    clock: &mut C,
) -> Result<bool, AlertRuleMatchError<C::Error>> {
    let Some(alert_rules) = alert_rules else {
        return Ok(false);
    };
    // short-circuit after the first matching source rule
    for rule in alert_rules {
        // retain clock and timezone errors from the exact candidate rule
        if is_matching_alert_rule(rule, input, clock)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Match one rule using source channel, route, direction, date, day, and time guards.
pub fn is_matching_alert_rule<C: AlertRulePacificClock>(
    rule: &AlertRule,
    input: AlertRuleMatchInput<'_>,
    clock: &mut C,
) -> Result<bool, AlertRuleMatchError<C::Error>> {
    // disabled rules stop before every other read
    if rule.enabled == Some(false) {
        return Ok(false);
    }
    let Some(channel) = input.channel else {
        return Ok(false);
    };
    // require exact source channel membership
    if !rule.channels.contains(&channel) {
        return Ok(false);
    }
    // one-time-only queries reject every recurring rule
    if input.one_time_only && !is_one_time_alert_rule(rule) {
        return Ok(false);
    }
    let input_route_key = get_route_subscription_key(input.terminal_ids);
    let route_match = if input.terminal_ids.len() > 1 {
        get_route_subscription_key(
            &rule
                .route_key
                .split(':')
                .map(String::from)
                .collect::<Vec<_>>(),
        ) == input_route_key
    } else {
        input.terminal_ids.first().is_some_and(|terminal_id| {
            rule.route_key
                .split(':')
                .any(|route_terminal_id| route_terminal_id == terminal_id)
        })
    };
    // stop before direction and time reads for another route
    if !route_match {
        return Ok(false);
    }
    let departure_terminal_id = input
        .departure_terminal_id
        .or_else(|| input.terminal_ids.first().map(String::as_str));
    // an absent or unselected departure direction cannot match
    if departure_terminal_id
        .is_none_or(|terminal_id| !rule.terminal_ids.iter().any(|id| id == terminal_id))
    {
        return Ok(false);
    }
    let candidate_times = candidate_times(input, clock)?;
    Ok(candidate_times
        .iter()
        .flatten()
        .any(|time| time_matches_rule(time, rule)))
}

/// Build the exact recurring full-day rule shape.
pub fn create_full_day_alert_rule(
    channels: Vec<AlertSubscriptionChannel>,
    id: String,
    route_key: String,
    terminal_ids: Vec<String>,
) -> NormalizedAlertRule {
    let rule = AlertRule {
        channels,
        date: None,
        days_of_week: EVERY_DAY_DAYS.to_vec(),
        enabled: None,
        end_time: FULL_DAY_END_TIME.to_owned(),
        id,
        nickname: None,
        route_key,
        start_time: FULL_DAY_START_TIME.to_owned(),
        terminal_ids,
    };
    let raw = AlertRuleJsonValue::Object(AlertRuleJsonObject::new(vec![
        ("channels".to_owned(), channels_json(&rule.channels)),
        ("daysOfWeek".to_owned(), numbers_json(&rule.days_of_week)),
        (
            "endTime".to_owned(),
            AlertRuleJsonValue::String(rule.end_time.clone()),
        ),
        ("id".to_owned(), AlertRuleJsonValue::String(rule.id.clone())),
        (
            "routeKey".to_owned(),
            AlertRuleJsonValue::String(rule.route_key.clone()),
        ),
        (
            "startTime".to_owned(),
            AlertRuleJsonValue::String(rule.start_time.clone()),
        ),
        ("terminalIds".to_owned(), strings_json(&rule.terminal_ids)),
    ]));
    NormalizedAlertRule { raw, rule }
}

/// Build one Pacific one-time sailing rule with the source default channels.
pub fn create_one_time_sailing_alert_rule<C: AlertRulePacificClock>(
    input: SailingAlertRuleInput<'_>,
    clock: &mut C,
) -> Result<Option<NormalizedAlertRule>, C::Error> {
    let Some(time) = clock.project_pacific_time(input.sailing_time_seconds)? else {
        return Ok(None);
    };
    let time_label = time.time_label();
    let rule = AlertRule {
        channels: input
            .channels
            .unwrap_or(&ONE_TIME_SAILING_ALERT_CHANNELS)
            .to_vec(),
        date: Some(time.pacific_date.clone()),
        days_of_week: vec![f64::from(time.weekday)],
        enabled: None,
        end_time: time_label.clone(),
        id: input.id.to_owned(),
        nickname: None,
        route_key: input.route_key.to_owned(),
        start_time: time_label,
        terminal_ids: input.terminal_ids.to_vec(),
    };
    let raw = AlertRuleJsonValue::Object(AlertRuleJsonObject::new(vec![
        ("channels".to_owned(), channels_json(&rule.channels)),
        (
            "date".to_owned(),
            AlertRuleJsonValue::String(rule.date.clone().expect("builder assigns date")),
        ),
        ("daysOfWeek".to_owned(), numbers_json(&rule.days_of_week)),
        (
            "endTime".to_owned(),
            AlertRuleJsonValue::String(rule.end_time.clone()),
        ),
        ("id".to_owned(), AlertRuleJsonValue::String(rule.id.clone())),
        (
            "routeKey".to_owned(),
            AlertRuleJsonValue::String(rule.route_key.clone()),
        ),
        (
            "startTime".to_owned(),
            AlertRuleJsonValue::String(rule.start_time.clone()),
        ),
        ("terminalIds".to_owned(), strings_json(&rule.terminal_ids)),
    ]));
    Ok(Some(NormalizedAlertRule { raw, rule }))
}

/// Match the exact predicate used to remove one completed one-time sailing rule.
pub fn is_one_time_sailing_alert_rule_for_sailing<C: AlertRulePacificClock>(
    rule: &AlertRule,
    route_key: &str,
    sailing_time_seconds: f64,
    terminal_id: &str,
    clock: &mut C,
) -> Result<bool, C::Error> {
    // recurring rules never reach timezone authority
    if !is_one_time_alert_rule(rule) {
        return Ok(false);
    }
    let Some(time) = clock.project_pacific_time(sailing_time_seconds)? else {
        return Ok(false);
    };
    let time_label = time.time_label();
    Ok(rule.route_key == route_key
        && rule.date.as_deref() == Some(time.pacific_date.as_str())
        && rule.start_time == time_label
        && rule.end_time == rule.start_time
        && rule.terminal_ids.iter().any(|id| id == terminal_id))
}

/// Identify the exact shared full-day window.
pub fn is_full_day_alert_rule(rule: &AlertRule) -> bool {
    rule.start_time == FULL_DAY_START_TIME && rule.end_time == FULL_DAY_END_TIME
}

/// Identify a one-time rule by its format-only date property.
pub fn is_one_time_alert_rule(rule: &AlertRule) -> bool {
    rule.date.as_deref().is_some_and(is_alert_rule_date)
}

/// Parse every field admitted by the source runtime validator.
fn validated_alert_rule(input: &AlertRuleJsonValue) -> Option<AlertRule> {
    let AlertRuleJsonValue::Object(object) = input else {
        return None;
    };
    let id = required_string_field(object, "id")?.to_owned();
    let route_key = required_string_field(object, "routeKey")?.to_owned();
    let start_time = required_string_field(object, "startTime")?.to_owned();
    let end_time = required_string_field(object, "endTime")?.to_owned();
    let enabled = optional_bool_field(object, "enabled")?;
    let nickname = optional_string_field(object, "nickname")?;
    let date = optional_date_field(object)?;
    // reject invalid time grammar or an inverted range
    if !is_alert_rule_time(&start_time)
        || !is_alert_rule_time(&end_time)
        || get_alert_rule_time_seconds(&start_time) > get_alert_rule_time_seconds(&end_time)
    {
        return None;
    }
    let AlertRuleJsonValue::Array(channel_values) = object.get("channels")? else {
        return None;
    };
    let mut channels = Vec::new();
    let mut has_valid_channel = false;
    // retain valid channel order while allowing invalid neighbors during validation
    for value in channel_values {
        // normalize only recognized string literals
        if let AlertRuleJsonValue::String(value) = value
            && let Some(channel) = alert_subscription_channel(value)
        {
            has_valid_channel = true;
            channels.push(channel);
        }
    }
    // require at least one recognized source channel
    if !has_valid_channel {
        return None;
    }
    let AlertRuleJsonValue::Array(day_values) = object.get("daysOfWeek")? else {
        return None;
    };
    // reject the source's empty weekday array
    if day_values.is_empty() {
        return None;
    }
    let mut days_of_week = Vec::with_capacity(day_values.len());
    // every weekday must be an integral number from one through seven
    for value in day_values {
        let AlertRuleJsonValue::Number(day) = value else {
            return None;
        };
        // reject a noninteger or out-of-range weekday
        if !number_is_integer(*day) || !(1.0..=7.0).contains(day) {
            return None;
        }
        days_of_week.push(*day);
    }
    let AlertRuleJsonValue::Array(terminal_values) = object.get("terminalIds")? else {
        return None;
    };
    // reject the source's empty terminal array
    if terminal_values.is_empty() {
        return None;
    }
    let mut terminal_ids = Vec::with_capacity(terminal_values.len());
    // every terminal ID must already be a string
    for value in terminal_values {
        let AlertRuleJsonValue::String(terminal_id) = value else {
            return None;
        };
        terminal_ids.push(terminal_id.to_owned());
    }
    Some(AlertRule {
        channels,
        date,
        days_of_week,
        enabled,
        end_time,
        id,
        nickname,
        route_key,
        start_time,
        terminal_ids,
    })
}

/// Materialize the source candidate DateTimes before applying `.some` matching.
fn candidate_times<C: AlertRulePacificClock>(
    input: AlertRuleMatchInput<'_>,
    clock: &mut C,
) -> Result<Vec<Option<AlertRulePacificTime>>, AlertRuleMatchError<C::Error>> {
    // a nonempty departure list takes precedence over current time
    if let Some(departure_times) = input.departure_times.filter(|times| !times.is_empty()) {
        let mut projected = Vec::with_capacity(departure_times.len());
        // DateTime.fromSeconds is invoked for every candidate before `.some`
        for (index, departure_time) in departure_times.iter().copied().enumerate() {
            projected.push(
                clock
                    .project_pacific_time(departure_time)
                    .map_err(|source| AlertRuleMatchError::DepartureTime { index, source })?,
            );
        }
        return Ok(projected);
    }
    // a supplied DateTime never falls back to runtime-local time
    match input.current_time {
        AlertRuleCurrentTime::SuppliedValid(current_time) => {
            return Ok(vec![Some(current_time.clone())]);
        }
        AlertRuleCurrentTime::SuppliedInvalid => return Ok(vec![None]),
        AlertRuleCurrentTime::Omitted => {}
    }
    clock
        .current_local_time()
        .map(|time| vec![time])
        .map_err(AlertRuleMatchError::DefaultCurrentTime)
}

/// Apply date, weekday, and inclusive second-level time window guards.
fn time_matches_rule(time: &AlertRulePacificTime, rule: &AlertRule) -> bool {
    // a dated rule must match the projected Pacific date
    if is_one_time_alert_rule(rule) && rule.date.as_deref() != Some(time.pacific_date.as_str()) {
        return false;
    }
    // retain only configured ISO weekdays
    if !rule.days_of_week.contains(&f64::from(time.weekday)) {
        return false;
    }
    let seconds =
        u32::from(time.hour) * 60 * 60 + u32::from(time.minute) * 60 + u32::from(time.second);
    let start_seconds = get_alert_rule_time_seconds(&rule.start_time);
    let end_seconds = get_alert_rule_time_seconds(&rule.end_time).min(MAX_SECONDS_IN_DAY);
    seconds >= start_seconds && seconds <= end_seconds
}

/// Read one required string own field without coercion.
fn required_string_field<'a>(object: &'a AlertRuleJsonObject, name: &str) -> Option<&'a str> {
    let value = object.get(name)?;
    // preserve only a decoded JSON string
    match value {
        AlertRuleJsonValue::String(value) => Some(value),
        _ => None,
    }
}

/// Read one absent-or-boolean own field while rejecting null and other types.
fn optional_bool_field(object: &AlertRuleJsonObject, name: &str) -> Option<Option<bool>> {
    let Some(value) = object.get(name) else {
        return Some(None);
    };
    // preserve only the optional boolean shape
    match value {
        AlertRuleJsonValue::Bool(value) => Some(Some(*value)),
        _ => None,
    }
}

/// Read one absent-or-string own field while rejecting null and other types.
fn optional_string_field(object: &AlertRuleJsonObject, name: &str) -> Option<Option<String>> {
    let Some(value) = object.get(name) else {
        return Some(None);
    };
    // preserve only the optional string shape
    match value {
        AlertRuleJsonValue::String(value) => Some(Some(value.clone())),
        _ => None,
    }
}

/// Read and format-validate the optional date own field.
fn optional_date_field(object: &AlertRuleJsonObject) -> Option<Option<String>> {
    let Some(value) = object.get("date") else {
        return Some(None);
    };
    let AlertRuleJsonValue::String(value) = value else {
        return None;
    };
    is_alert_rule_date(value).then(|| Some(value.to_owned()))
}

/// Reproduce JavaScript `Number.isInteger` for decoded binary64 values.
fn number_is_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0
}

/// Project typed channels to their exact ordered JSON literals.
fn channels_json(channels: &[AlertSubscriptionChannel]) -> AlertRuleJsonValue {
    AlertRuleJsonValue::Array(
        channels
            .iter()
            .map(|channel| AlertRuleJsonValue::String(channel.as_str().to_owned()))
            .collect(),
    )
}

/// Project source numbers without changing binary64 values or order.
fn numbers_json(numbers: &[f64]) -> AlertRuleJsonValue {
    AlertRuleJsonValue::Array(
        numbers
            .iter()
            .copied()
            .map(AlertRuleJsonValue::Number)
            .collect(),
    )
}

/// Project source strings without sorting or deduplication.
fn strings_json(strings: &[String]) -> AlertRuleJsonValue {
    AlertRuleJsonValue::Array(
        strings
            .iter()
            .cloned()
            .map(AlertRuleJsonValue::String)
            .collect(),
    )
}

/// Deduplicate one source array while preserving first insertion order.
fn deduplicate<T: PartialEq>(values: &mut Vec<T>) {
    let mut unique = Vec::with_capacity(values.len());
    // Set retains the first occurrence of each admitted value
    for value in values.drain(..) {
        // append only a value not already retained
        if !unique.contains(&value) {
            unique.push(value);
        }
    }
    *values = unique;
}

/// Reproduce JavaScript's default UTF-16 string array ordering.
fn compare_javascript_strings(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// Apply JavaScript own-property enumeration order to one unique entry list.
fn order_javascript_object_entries(entries: &mut [(String, AlertRuleJsonValue)]) {
    let mut decorated = entries
        .iter()
        .cloned()
        .enumerate()
        .map(|(position, (key, value))| (array_index(&key), position, key, value))
        .collect::<Vec<_>>();
    decorated.sort_by(|left, right| {
        // integer properties precede string properties regardless of insertion
        match (left.0, right.0) {
            (Some(left_index), Some(right_index)) => left_index.cmp(&right_index),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => left.1.cmp(&right.1),
        }
    });
    // write the reordered owned properties back without reallocating the caller slice
    for (slot, (_, _, key, value)) in entries.iter_mut().zip(decorated) {
        *slot = (key, value);
    }
}

/// Parse one canonical ECMAScript array-index property name.
fn array_index(value: &str) -> Option<u32> {
    let index = value.parse::<u32>().ok()?;
    // exclude the reserved maximum and noncanonical decimal spellings
    if index == u32::MAX || index.to_string() != value {
        return None;
    }
    Some(index)
}

/// Trim exactly ECMAScript WhiteSpace and LineTerminator code points.
fn trim_ecmascript(value: &str) -> &str {
    value.trim_matches(is_ecmascript_trim_character)
}

/// Identify the exact ECMAScript trim set, including BOM but excluding NEL.
const fn is_ecmascript_trim_character(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

#[cfg(test)]
#[path = "alert_subscription_rules_tests.rs"]
mod tests;
