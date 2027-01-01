//! Project high-priority terminal bulletins through shared recipient matching and detached queue custody.

use std::borrow::Cow;

use super::{
    alert_subscription_rules::{AlertRuleCurrentTime, AlertSubscriptionChannel},
    wsf_notification_recipients::{
        NotificationRecipientData, NotificationRecipientPushMessage, NotificationRecipientQuery,
        WsfNotificationRecipients, WsfNotificationRecipientsError, WsfNotificationRecipientsPort,
    },
};

#[allow(
    clippy::duplicate_mod,
    reason = "held modules share the accepted dependency-free ECMAScript formatter"
)]
#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

/// Preserve the canonical TypeScript-derived bulletin level.
pub use crate::contract::Level as WsfBulletinLevel;

/// Carry the already-normalized Bulletin model fields read by `sendPushes`.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfBulletinNotification {
    pub body_html: String,
    pub body_text: String,
    pub date: f64,
    pub ignore_all: bool,
    pub level: WsfBulletinLevel,
    pub route_prefix: String,
    pub terminal_id: String,
    pub title: String,
    pub url: Option<String>,
}

/// Prove only that the runtime captured detached queue custody, never delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfBulletinDetachedPushCustody {
    _private: (),
}

impl WsfBulletinDetachedPushCustody {
    /// Acknowledge that the runtime retained the detached queue work.
    pub const fn captured() -> Self {
        Self { _private: () }
    }
}

/// Extend the shared recipient runtime with the source's non-awaited queue launch.
pub trait WsfBulletinNotificationPort: WsfNotificationRecipientsPort {
    /// Transfer one message into runtime-owned detached queue custody.
    fn enqueue_bulletin_push(
        &mut self,
        message: NotificationRecipientPushMessage,
    ) -> Result<WsfBulletinDetachedPushCustody, Self::RuntimeError>;
}

/// Identify the first source guard that prevented a scan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBulletinNotificationSkip {
    Old,
    NonHighPriority,
    AppManaged,
}

/// Report held control flow without claiming provider acceptance or delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBulletinNotificationReport {
    Skipped(WsfBulletinNotificationSkip),
    DetachedQueueCustody { messages_started: usize },
}

/// Preserve recipient rejection or the exact detached enqueue index.
#[derive(Debug, PartialEq)]
pub enum WsfBulletinNotificationError<E> {
    Date(WsfBulletinDateError),
    Recipients(WsfNotificationRecipientsError<E>),
    Enqueue { message_index: usize, source: E },
}

/// Fail closed when an injected timestamp cannot preserve source number text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfBulletinDateError {
    NonFiniteDate,
    NonFiniteStartup,
    Projection,
}

/// Apply model guards, query shared recipients, and launch source-order detached pushes.
pub async fn send_wsf_bulletin_pushes<P>(
    bulletin: &WsfBulletinNotification,
    startup_time_seconds: f64,
    recipients: &mut WsfNotificationRecipients<P>,
) -> Result<WsfBulletinNotificationReport, WsfBulletinNotificationError<P::RuntimeError>>
where
    P: WsfBulletinNotificationPort,
{
    let (channel, data) = match project_wsf_bulletin(bulletin, startup_time_seconds)
        .map_err(WsfBulletinNotificationError::Date)?
    {
        Ok(candidate) => candidate,
        Err(reason) => return Ok(WsfBulletinNotificationReport::Skipped(reason)),
    };
    let terminal_ids = [bulletin.terminal_id.clone()];
    let messages = recipients
        .query_notification_recipients(NotificationRecipientQuery {
            channel: Some(channel),
            current_time: AlertRuleCurrentTime::Omitted,
            data: &data,
            departure_terminal_id: None,
            departure_times: None,
            one_time_only: false,
            terminal_ids: &terminal_ids,
        })
        .await
        .map_err(WsfBulletinNotificationError::Recipients)?;
    let messages_started = messages.len();
    // transfer every source-ordered message without awaiting provider or queue completion
    for (message_index, message) in messages.into_iter().enumerate() {
        let _custody = recipients
            .port_mut()
            .enqueue_bulletin_push(message)
            .map_err(|source| WsfBulletinNotificationError::Enqueue {
                message_index,
                source,
            })?;
    }
    Ok(WsfBulletinNotificationReport::DetachedQueueCustody { messages_started })
}

/// Project an inert candidate with the original bulletin guard and matching rules.
pub fn project_wsf_bulletin(
    bulletin: &WsfBulletinNotification,
    startup_time_seconds: f64,
) -> Result<
    Result<(AlertSubscriptionChannel, NotificationRecipientData), WsfBulletinNotificationSkip>,
    WsfBulletinDateError,
> {
    // the real captured startup clock is always a finite Luxon number
    if !startup_time_seconds.is_finite() {
        return Err(WsfBulletinDateError::NonFiniteStartup);
    }
    // old bulletins stop before recipient storage access
    if bulletin.date < startup_time_seconds {
        return Ok(Err(WsfBulletinNotificationSkip::Old));
    }
    // only the exact high level reaches subscription matching
    if bulletin.level != WsfBulletinLevel::High {
        return Ok(Err(WsfBulletinNotificationSkip::NonHighPriority));
    }
    // app-managed bulletins remain suppressed after the level guard
    if bulletin.ignore_all {
        return Ok(Err(WsfBulletinNotificationSkip::AppManaged));
    }
    // provider dates outside finite binary64 cannot be represented by the held formatter
    if !bulletin.date.is_finite() {
        return Err(WsfBulletinDateError::NonFiniteDate);
    }
    let date = js_number_text::number_to_string(bulletin.date)
        .map_err(|_| WsfBulletinDateError::Projection)?;
    // wait labels select the dedicated channel; every other bulletin uses service alerts
    let channel = if is_wait_time_bulletin(bulletin) {
        AlertSubscriptionChannel::WaitTimes
    } else {
        AlertSubscriptionChannel::ServiceAlerts
    };
    // the exact All label suppresses only the bracketed route prefix
    let title_prefix = if bulletin.route_prefix == "All" {
        String::new()
    } else {
        format!("[{}] ", bulletin.route_prefix)
    };
    let data = NotificationRecipientData {
        body: bulletin.body_text.clone(),
        date: date.as_str().to_owned(),
        terminal_id: bulletin.terminal_id.clone(),
        title: format!("{title_prefix}{}", bulletin.title),
        url: bulletin.url.as_ref().filter(|url| !url.is_empty()).cloned(),
    };
    Ok(Ok((channel, data)))
}

const PARTICIPATION_PHRASES: &[&str] = &[
    "survey",
    "surveys",
    "call center",
    "feedback",
    "opinion group",
    "outreach",
];
pub(super) const EVENT_PHRASES: &[&str] = &[
    "community meeting",
    "open house",
    "public meeting",
    "public comment",
    "festival",
    "parade",
    "bicycle event",
    "bike event",
    "color classic",
];
const EVENT_INTRO_MODIFIERS: &[&str] = &["a", "an", "the", "our", "upcoming", "next", "this"];
pub(super) const CANCELLATION_ACTIONS: &[&str] = &[
    "cancel",
    "cancels",
    "canceled",
    "cancelled",
    "canceling",
    "cancelling",
];
const CANCELLATION_NOUNS: &[&str] = &[
    "cancelation",
    "cancelations",
    "cancellation",
    "cancellations",
];
pub(super) const ASSERTED_SUSPENSIONS: &[&str] = &[
    "route out of service",
    "route is out of service",
    "route may be out of service",
    "route remains out of service",
    "route will be out of service",
    "route will go out of service",
    "route is suspended",
    "route remains suspended",
    "route suspended",
    "route closed",
    "route will close",
    "service suspended",
    "service is suspended",
    "service will be suspended",
    "no ferry service",
    "no sailings",
];
pub(super) const NOMINAL_SUSPENSIONS: &[&str] =
    &["route closure", "route closures", "suspension of service"];
pub(super) const ASSERTED_TERMINAL_CLOSURES: &[&str] = &[
    "terminal closed",
    "terminal is closed",
    "terminal closing early",
    "terminal closes early",
    "terminal to close",
    "terminal will close",
];
pub(super) const NOMINAL_TERMINAL_CLOSURES: &[&str] = &["terminal closure", "terminal closures"];
pub(super) const ASSERTED_DELAYS: &[&str] = &[
    "behind schedule",
    "behind sched",
    "running late",
    "sailing delayed",
    "sailings delayed",
    "departure delayed",
    "departures delayed",
    "departing early",
    "left early",
];
pub(super) const NOMINAL_DELAYS: &[&str] = &["early departure", "early departures"];
pub(super) const PASSENGER_LOADING_PHRASES: &[&str] = &[
    "passenger loading",
    "passenger load",
    "passenger boarding",
    "passengers will load",
    "passengers load",
    "overhead loading",
    "passenger overhead",
    "overhead passenger",
    "use the car deck",
    "via the car deck",
    "passenger loading ramp",
    "boarding ramp",
];
pub(super) const AMENITY_PHRASES: &[&str] = &[
    "restroom",
    "restrooms",
    "washroom",
    "washrooms",
    "parking",
    "website",
    "information booth",
    "network outage",
    "network maintenance",
    "wi fi",
    "wifi",
    "galley",
    "concessions",
    "waiting room",
    "amenities",
];
pub(super) const CONDITIONAL_WORDS: &[&str] = &["if", "unless", "whether"];
const QUEUE_PHRASES: &[&str] = &[
    "hour wait",
    "hours wait",
    "hr wait",
    "hrs wait",
    "min wait",
    "mins wait",
    "minute wait",
    "minutes wait",
    "vehicle wait",
    "driver wait",
    "traffic wait",
    "vehicle queue",
    "standby",
    "stand by",
];
const CLEARED_QUEUE_PHRASES: &[&str] = &["cleared", "resolved", "ended", "dissipated"];
pub(super) const NO_WAIT_PHRASES: &[&str] = &["no extended wait", "no extended traffic wait"];
const VEHICLE_QUEUE_SUBJECTS: &[&str] = &[
    "vehicle queue",
    "traffic wait",
    "vehicle wait",
    "driver wait",
    "for drivers",
    "for vehicles",
    "for cars",
    "for motorists",
    "for vehicle traffic",
];
const OTHER_WAIT_SUBJECTS: &[&str] = &[
    "shuttle",
    "shuttles",
    "ticketing",
    "ticket",
    "tickets",
    "ticket purchase",
    "ticket purchases",
    "ticket purchasing",
    "foot passengers",
    "walk on passengers",
    "pedestrians",
    "boarding passes",
];
pub(super) const NEGATION_PHRASES: &[&str] = &[
    "not",
    "never",
    "cannot",
    "can t",
    "won t",
    "doesn t",
    "aren t",
    "unable to",
    "no longer",
];

// normalize ascii words across spaces and punctuation
pub(super) fn impact_words(text: &str) -> String {
    let mut words = String::with_capacity(text.len().saturating_add(2));
    words.push(' ');
    let mut previous_letter = false;
    // collapse separators and split joined times or vessel numbers
    for byte in text.bytes() {
        // split a digit immediately after an ascii letter
        if previous_letter && byte.is_ascii_digit() {
            words.push(' ');
        }
        // retain only the same ascii letters and digits as typescript
        if byte.is_ascii_alphanumeric() {
            words.push(char::from(byte.to_ascii_lowercase()));
        } else if !words.ends_with(' ') {
            words.push(' ');
        }
        previous_letter = byte.is_ascii_alphabetic();
    }
    // finish with a boundary even when the last character is a word
    if !words.ends_with(' ') {
        words.push(' ');
    }
    words
}

// find an exact phrase inside space-delimited impact words
pub(super) fn has_impact_phrase(words: &str, phrases: &[&str]) -> bool {
    let bytes = words.as_bytes();
    phrases.iter().any(|phrase| {
        words.match_indices(phrase).any(|(start, part)| {
            start.checked_sub(1).and_then(|index| bytes.get(index)) == Some(&b' ')
                && bytes.get(start + part.len()) == Some(&b' ')
        })
    })
}

// recognize a qualifying phrase near the status it modifies
fn qualifies_impact(words: &str, phrases: &[&str], qualifiers: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        let pattern = format!(" {phrase} ");
        let mut segments = words.split(&pattern).peekable();
        // match the five words before each occurrence in the same clause
        while let Some(before) = segments.next() {
            if segments.peek().is_none() {
                break;
            }
            let start = before
                .rmatch_indices(' ')
                .nth(4)
                .map_or(0, |(index, _)| index + 1);
            if has_impact_phrase(&format!(" {} ", &before[start..]), qualifiers) {
                return true;
            }
        }
        false
    })
}

// recognize a negation near the status it modifies
pub(super) fn negates_impact(words: &str, phrases: &[&str]) -> bool {
    qualifies_impact(words, phrases, NEGATION_PHRASES)
}

// separate shuttle or ticketing waits from vehicle queues
pub(super) fn is_non_vehicle_wait(words: &str) -> bool {
    !has_impact_phrase(words, VEHICLE_QUEUE_SUBJECTS)
        && (non_vehicle_wait_destination(words)
            || OTHER_WAIT_SUBJECTS.iter().any(|subject| {
                has_impact_phrase(
                    words,
                    &[
                        &format!("{subject} wait"),
                        &format!("{subject} service wait"),
                    ],
                )
            }))
}

// allow up to five words between a wait and its immediate destination
fn non_vehicle_wait_destination(words: &str) -> bool {
    [" wait ", " waits ", " waiting "].iter().any(|wait| {
        words.match_indices(wait).any(|(index, _)| {
            let mut after = &words[index + wait.len()..];
            // find a destination preposition without scanning a different clause
            for _ in 0..=5 {
                let Some((word, rest)) = after.split_once(' ') else {
                    break;
                };
                // test each preposition because one may be incidental
                if matches!(word, "for" | "to") && names_wait_destination(rest) {
                    return true;
                }
                after = rest;
            }
            false
        })
    })
}

// recognize a passenger or ticketing wait after optional action words
fn names_wait_destination(words: &str) -> bool {
    let article = ["a ", "an ", "the "];
    let action = ["buy ", "purchase ", "get ", "board ", "take "];
    let access = ["accessible ", "accessibility "];
    let subject = strip_wait_prefix(words, &article);
    let remainder = strip_wait_prefix(subject, &action);
    let subject = if remainder.len() < subject.len() {
        strip_wait_prefix(remainder, &article)
    } else {
        subject
    };
    let subject = strip_wait_prefix(subject, &access);
    OTHER_WAIT_SUBJECTS.iter().any(|candidate| {
        subject
            .strip_prefix(candidate)
            .is_some_and(|after| after.starts_with(' '))
    })
}

// consume one optional whole-word piece of a wait destination
fn strip_wait_prefix<'a>(words: &'a str, prefixes: &[&str]) -> &'a str {
    prefixes
        .iter()
        .find_map(|prefix| words.strip_prefix(prefix))
        .unwrap_or(words)
}

// recognize an explicitly cleared queue or a notice that the wait is over
pub(super) fn queue_has_cleared(words: &str) -> bool {
    has_impact_phrase(words, NO_WAIT_PHRASES)
        || qualifies_impact(words, QUEUE_PHRASES, &["no longer"])
        || (has_impact_phrase(words, QUEUE_PHRASES)
            && has_impact_phrase(words, CLEARED_QUEUE_PHRASES)
            && !negates_impact(words, CLEARED_QUEUE_PHRASES))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum WaitSubject {
    Vehicle,
    Other,
}

#[derive(Clone, Copy)]
pub(super) struct WaitImpact {
    queue: bool,
    measured: bool,
    subject: Option<WaitSubject>,
    cleared: bool,
}

impl WaitImpact {
    // only current vehicle queues qualify as high priority
    pub(super) fn current_vehicle_queue(self) -> bool {
        self.queue && self.subject != Some(WaitSubject::Other) && !self.cleared
    }

    // show other active queues as rider advisories
    pub(super) fn current_other_queue(self) -> bool {
        self.queue && self.subject == Some(WaitSubject::Other) && !self.cleared
    }
}

const WAIT_UNITS: &[&str] = &[
    "hour", "hours", "hr", "hrs", "minute", "minutes", "min", "mins",
];
const HOUR_WAIT_UNITS: &[&str] = &["hour", "hours", "hr", "hrs"];

// recognize a current vehicle wait in a title or its visible body
pub fn is_wait_time_bulletin(bulletin: &WsfBulletinNotification) -> bool {
    let body = impact_body_text(&bulletin.body_text, &bulletin.body_html);
    wait_impacts(&bulletin.title)
        .chain(wait_impacts(&body))
        .any(|wait| wait.measured && wait.current_vehicle_queue())
}

// bind each wait amount to its own riders and current status
pub(super) fn wait_impacts(text: &str) -> impl Iterator<Item = WaitImpact> + '_ {
    impact_units(text).flat_map(wait_impacts_in_unit)
}

// share the wait noun within coordinated measurements in the same unit
fn wait_impacts_in_unit(chunk: &str) -> Vec<WaitImpact> {
    let parts: Vec<_> = impact_coordinators(chunk)
        .chain(std::iter::once((chunk.len(), 0)))
        .scan(0, |start, (end, width)| {
            let part = trim_ecmascript(&chunk[*start..end]);
            *start = end + width;
            Some(part)
        })
        .collect();
    let explicit: Vec<_> = parts.iter().map(|part| assess_wait(part)).collect();
    let Some(anchor) = explicit.iter().find(|wait| wait.queue && wait.measured) else {
        return vec![assess_wait(trim_ecmascript(chunk))];
    };
    let elliptical: Vec<_> = parts
        .iter()
        .map(|part| assess_elliptical_wait(part))
        .collect();
    // retain the whole clause unless it contains an abbreviated measurement
    if !elliptical.iter().any(Option::is_some) {
        return vec![assess_wait(trim_ecmascript(chunk))];
    }
    let mut subject = Some(anchor.subject.unwrap_or(WaitSubject::Vehicle));
    explicit
        .into_iter()
        .zip(elliptical)
        .map(|(explicit, elliptical)| {
            let mut wait = elliptical.unwrap_or(explicit);
            // a new named subject takes precedence and can be shared by the next amount
            if wait.queue && wait.measured {
                subject = wait.subject.or(subject);
            }
            wait.subject = subject;
            wait
        })
        .collect()
}

// assess the raw amount and the meaning before any outreach topic
fn assess_wait(text: &str) -> WaitImpact {
    let lower = text.to_ascii_lowercase();
    assess_wait_words(
        &preceding_impact_words(impact_words(text)),
        is_numeric_wait(&lower) || is_spelled_hour_wait(&lower),
    )
}

// assess a wait after the amount and subject have been separated
fn assess_wait_words(words: &str, measured: bool) -> WaitImpact {
    let other = is_non_vehicle_wait(words);
    let subject = if has_impact_phrase(words, VEHICLE_QUEUE_SUBJECTS) {
        Some(WaitSubject::Vehicle)
    } else {
        other.then_some(WaitSubject::Other)
    };
    WaitImpact {
        queue: other || has_impact_phrase(words, QUEUE_PHRASES),
        measured,
        subject,
        cleared: queue_has_cleared(words),
    }
}

// accept an abbreviated duration with a valid subject or clearance suffix
fn assess_elliptical_wait(text: &str) -> Option<WaitImpact> {
    let words = preceding_impact_words(impact_words(text));
    let mut duration = &words[1..];
    // consume the optional words before an inherited wait amount
    while let Some(after) = [
        "no longer",
        "now",
        "currently",
        "still",
        "a",
        "an",
        "about",
        "up to",
    ]
    .iter()
    .find_map(|prefix| after_impact_prefix(duration, prefix))
    {
        duration = after;
    }
    let (amount, after) = duration.split_once(' ')?;
    let (unit, suffix) = after.split_once(' ')?;
    // the inherited unit must complete a real amount before a subject or clearance
    if amount.is_empty()
        || !amount.bytes().all(|byte| byte.is_ascii_digit())
        || !WAIT_UNITS.contains(&unit)
    {
        return None;
    }
    let amount_end = words.len() - suffix.len() - 1;
    let wait = assess_wait_words(&format!("{} wait {suffix}", &words[..amount_end]), true);
    let subject =
        (suffix.starts_with("for ") || suffix.starts_with("to ")) && wait.subject.is_some();
    let clearance = ["has ", "is ", "now "]
        .iter()
        .find_map(|prefix| suffix.strip_prefix(prefix))
        .unwrap_or(suffix)
        .trim_end();
    (suffix.is_empty() || subject || CLEARED_QUEUE_PHRASES.contains(&clearance)).then_some(wait)
}

// match the first numeric amount and its explicit wait label
fn is_numeric_wait(chunk: &str) -> bool {
    let Some(start) = chunk.bytes().position(|byte| byte.is_ascii_digit()) else {
        return false;
    };
    let digit_count = chunk.as_bytes()[start..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    has_wait_unit(&chunk[start + digit_count..], WAIT_UNITS)
}

// match whole spelled hour counts and the optional exact half-hour fraction
fn is_spelled_hour_wait(chunk: &str) -> bool {
    ["one", "two", "three", "four", "five", "six"]
        .iter()
        .any(|count| {
            chunk.match_indices(count).any(|(start, _)| {
                let after = &chunk[start + count.len()..];
                is_word_boundary_at(chunk, start)
                    && has_wait_unit(after.strip_prefix(" 1/2").unwrap_or(after), HOUR_WAIT_UNITS)
            })
        })
}

// require a separated unit and the complete wait word
fn has_wait_unit(input: &str, units: &[&str]) -> bool {
    let after = input.trim_start_matches([' ', '-']);
    after.len() < input.len()
        && units.iter().any(|unit| {
            after_impact_prefix(after, unit)
                .and_then(|tail| tail.strip_prefix("wait"))
                .is_some_and(|tail| {
                    tail.as_bytes()
                        .first()
                        .is_none_or(|byte| !is_ascii_word(*byte))
                })
        })
}

/// Apply the exact ECMAScript whitespace set used by JavaScript trim.
pub(super) fn trim_ecmascript(input: &str) -> &str {
    input.trim_matches(is_ecmascript_trim_character)
}

/// Identify one ECMAScript trim character without locale behavior.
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

// read canonical text or recover the legacy html-only body
pub(super) fn impact_body_text<'a>(body_text: &'a str, body_html: &str) -> Cow<'a, str> {
    // prefer the provider's normalized body text
    if trim_ecmascript(body_text).is_empty() {
        Cow::Owned(visible_impact_html(body_html))
    } else {
        Cow::Borrowed(body_text)
    }
}

// recover legacy bulletin text when the canonical converter returned none
fn visible_impact_html(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut remainder = html;
    // discard markup and preserve visible block boundaries
    while let Some(index) = remainder.find('<') {
        text.push_str(&remainder[..index].replace(['\r', '\n', '\t'], " "));
        remainder = &remainder[index..];
        // comments contain no visible text
        if let Some(comment) = remainder.strip_prefix("<!--") {
            remainder = comment.split_once("-->").map_or("", |(_, tail)| tail);
            continue;
        }
        let Some((name, end)) = visible_html_tag(remainder) else {
            text.push('<');
            remainder = &remainder[1..];
            continue;
        };
        let closing = remainder.starts_with("</");
        remainder = &remainder[end..];
        let name = name.to_ascii_lowercase();
        // script and style contents never become alert language
        if !closing && matches!(name.as_str(), "script" | "style") {
            let lower = remainder.to_ascii_lowercase();
            let prefix = format!("</{name}");
            remainder = lower
                .match_indices(&prefix)
                .find_map(|(start, prefix)| {
                    let end = consume_ecmascript_whitespace(remainder, start + prefix.len());
                    remainder
                        .as_bytes()
                        .get(end)
                        .filter(|byte| **byte == b'>')?;
                    Some(&remainder[end + 1..])
                })
                .unwrap_or("");
        }
        // inline markup can divide a word without adding whitespace
        if matches!(
            name.as_str(),
            "br" | "p"
                | "div"
                | "li"
                | "ul"
                | "ol"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "section"
                | "article"
                | "tr"
                | "td"
                | "hr"
        ) {
            text.push('\n');
        }
    }
    text.push_str(&remainder.replace(['\r', '\n', '\t'], " "));
    trim_ecmascript(&decode_impact_entities(&text)).to_owned()
}

// find a tag boundary without interpreting a greater-than sign inside quotes
fn visible_html_tag(input: &str) -> Option<(&str, usize)> {
    let start = if input.starts_with("</") { 2 } else { 1 };
    let bytes = input.as_bytes();
    // the fallback only strips markup starting with an ascii tag name
    if !bytes.get(start)?.is_ascii_alphabetic() {
        return None;
    }
    let name_end = start
        + bytes[start..]
            .iter()
            .take_while(|byte| is_ascii_word(**byte) || matches!(byte, b':' | b'-'))
            .count();
    let mut quote = None;
    // stop at the first unquoted closing bracket
    for (offset, byte) in bytes[name_end..].iter().copied().enumerate() {
        match quote {
            Some(active) if byte == active => quote = None,
            None if matches!(byte, b'\'' | b'"') => quote = Some(byte),
            None if byte == b'>' => return Some((&input[start..name_end], name_end + offset + 1)),
            _ => {}
        }
    }
    None
}

// decode the bounded entity repertoire used by the browser fallback
fn decode_impact_entities(text: &str) -> String {
    let mut decoded = String::with_capacity(text.len());
    let mut remainder = text;
    // retain unknown references as literal text
    while let Some(start) = remainder.find('&') {
        decoded.push_str(&remainder[..start]);
        remainder = &remainder[start + 1..];
        // a numeric reference ends at its last digit even without a semicolon
        if let Some((length, consumed)) = impact_entity_span(remainder)
            && let Some(entity) = decode_impact_entity(&remainder[..length])
        {
            decoded.push_str(&entity);
            remainder = &remainder[consumed..];
        } else {
            decoded.push('&');
        }
    }
    decoded.push_str(remainder);
    decoded
}

// locate the legacy numeric or terminated named reference
fn impact_entity_span(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let (length, numeric) = match bytes {
        [b'#', b'x' | b'X', tail @ ..] if tail.first().is_some_and(u8::is_ascii_hexdigit) => (
            2 + tail
                .iter()
                .take_while(|byte| byte.is_ascii_hexdigit())
                .count(),
            true,
        ),
        [b'#', tail @ ..] if tail.first().is_some_and(u8::is_ascii_digit) => (
            1 + tail.iter().take_while(|byte| byte.is_ascii_digit()).count(),
            true,
        ),
        [first, ..] if first.is_ascii_alphabetic() => (
            bytes
                .iter()
                .take_while(|byte| byte.is_ascii_alphanumeric())
                .count(),
            false,
        ),
        _ => return None,
    };
    let terminated = bytes.get(length) == Some(&b';');
    (numeric || terminated).then_some((length, length + usize::from(terminated)))
}

// map common named references and valid numeric code points
fn decode_impact_entity(entity: &str) -> Option<Cow<'static, str>> {
    let lower = entity.to_ascii_lowercase();
    // numeric references use the same unicode scalar bounds as javascript
    if let Some(code) = lower.strip_prefix('#') {
        let value = if let Some(hexadecimal) = code.strip_prefix('x') {
            u32::from_str_radix(hexadecimal, 16).ok()?
        } else {
            code.parse::<u32>().ok()?
        };
        return char::from_u32(value)
            .filter(|character| *character != '\0')
            .map(|character| match character {
                '\n' | '\r' | '\t' | '\u{000c}' => Cow::Borrowed(" "),
                _ => Cow::Owned(character.to_string()),
            });
    }
    Some(Cow::Borrowed(match lower.as_str() {
        "amp" => "&",
        "apos" => "'",
        "quot" => "\"",
        "lt" => "<",
        "gt" => ">",
        "nbsp" => "\u{00a0}",
        "nonbreakingspace" => "\u{00a0}",
        "ensp" => "\u{2002}",
        "emsp" => "\u{2003}",
        "emsp13" => "\u{2004}",
        "emsp14" => "\u{2005}",
        "numsp" => "\u{2007}",
        "puncsp" => "\u{2008}",
        "thinsp" => "\u{2009}",
        "thinspace" => "\u{2009}",
        "hairsp" => "\u{200a}",
        "verythinspace" => "\u{200a}",
        "mediumspace" => "\u{205f}",
        "thickspace" => "\u{205f}\u{200a}",
        "zerowidthspace" => "\u{200b}",
        "negativemediumspace" => "\u{200b}",
        "negativethickspace" => "\u{200b}",
        "negativethinspace" => "\u{200b}",
        "negativeverythinspace" => "\u{200b}",
        "nobreak" => "\u{2060}",
        // inline whitespace does not create the boundaries produced by tags
        "tab" | "newline" => " ",
        "zwj" => "\u{200d}",
        "zwnj" => "\u{200c}",
        "lrm" => "\u{200e}",
        "rlm" => "\u{200f}",
        "ndash" => "–",
        "mdash" => "—",
        "horbar" => "―",
        "dash" => "‐",
        "hyphen" => "‐",
        "shy" => "\u{00ad}",
        "period" => ".",
        "colon" => ":",
        "semi" => ";",
        "comma" => ",",
        "excl" => "!",
        "quest" => "?",
        "hellip" => "…",
        "mldr" => "…",
        "sol" => "/",
        "bsol" => "\\",
        "lsquo" => "‘",
        "opencurlyquote" => "‘",
        "rsquo" => "’",
        "closecurlyquote" => "’",
        "ldquo" => "“",
        "opencurlydoublequote" => "“",
        "rdquo" => "”",
        "closecurlydoublequote" => "”",
        "lpar" => "(",
        "rpar" => ")",
        "lbrack" => "[",
        "rbrack" => "]",
        "frac12" => "½",
        _ => return None,
    }))
}

// reuse the same impact spans for priority and the wait channel
pub(super) fn impact_units(value: &str) -> impl Iterator<Item = &str> + '_ {
    impact_clause_chunks(value).flat_map(split_joined_impacts)
}

// find the first whole-word outreach, invitation, or event topic cue
pub(super) fn participation_cue_start(words: &str) -> Option<usize> {
    words.match_indices(' ').find_map(|(index, _)| {
        let start = index + 1;
        let rest = &words[start..];
        (PARTICIPATION_PHRASES
            .iter()
            .any(|phrase| after_impact_prefix(rest, phrase).is_some())
            || starts_event_invitation(rest)
            || EVENT_PHRASES.iter().any(|event| {
                after_impact_prefix(rest, event).is_some_and(|topic| {
                    ["on", "about", "regarding", "to discuss"]
                        .iter()
                        .any(|prefix| after_impact_prefix(topic, prefix).is_some())
                })
            }))
        .then_some(start)
    })
}

// keep the asserted prefix before outreach changes the subject
pub(super) fn preceding_impact_words(mut words: String) -> String {
    // topic words after the first participation cue do not assert a disruption
    if let Some(start) = participation_cue_start(&words) {
        words.truncate(words[..start].trim_end().len());
        words.push(' ');
    }
    words
}

// skip a bounded number of event modifiers after an invitation
fn starts_event_invitation(words: &str) -> bool {
    [
        "join",
        "join us for",
        "attend",
        "invited to",
        "register for",
        "participate in",
    ]
    .iter()
    .filter_map(|lead| after_impact_prefix(words, lead))
    .any(|mut rest| {
        // accept the event label directly or after up to three modifiers
        for _ in 0..=3 {
            if EVENT_PHRASES
                .iter()
                .any(|event| after_impact_prefix(rest, event).is_some())
            {
                return true;
            }
            let Some(after) = EVENT_INTRO_MODIFIERS
                .iter()
                .find_map(|modifier| after_impact_prefix(rest, modifier))
            else {
                break;
            };
            rest = after;
        }
        false
    })
}

// remove a whole phrase from the start of normalized impact text
pub(super) fn after_impact_prefix<'a>(words: &'a str, phrase: &str) -> Option<&'a str> {
    words.strip_prefix(phrase)?.strip_prefix(' ')
}

// match current or prior passive cancellation language
pub(super) fn is_canceled_status(words: &[&str]) -> bool {
    let after = match words {
        [
            "is" | "are" | "was" | "were" | "remain" | "remains" | "stay" | "stays",
            after @ ..,
        ]
        | ["will", "be", after @ ..]
        | ["has" | "have", "been", after @ ..] => after,
        _ => return false,
    };
    let after = after.strip_prefix(&["still"]).unwrap_or(after);
    matches!(after.first(), Some(&("canceled" | "cancelled")))
}

// consume the trip noun from a coordinated subject or passive predicate
pub(super) fn trip_noun_remainder<'a, 'b>(words: &'a [&'b str]) -> Option<&'a [&'b str]> {
    match words {
        [
            "sailing" | "sailings" | "departure" | "departures" | "roundtrip" | "roundtrips",
            after @ ..,
        ]
        | ["round", "trip" | "trips", after @ ..] => Some(after),
        _ => None,
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum TerminalClosureScope {
    Vehicles,
    Full,
}

// resolve the affected travelers across terminal closures in one unit
pub(super) fn terminal_closure_scope(words: &str) -> Option<TerminalClosureScope> {
    let mut scope = None;
    // inspect each closure on its own subject and qualifier
    for phrase in ASSERTED_TERMINAL_CLOSURES
        .iter()
        .chain(NOMINAL_TERMINAL_CLOSURES)
    {
        let marker = format!(" {phrase} ");
        for (index, _) in words.match_indices(&marker) {
            let before = format!("{} ", &words[..index]);
            let after = &words[index + marker.len()..];
            let facility_location = before
                .split_ascii_whitespace()
                .rev()
                .take(6)
                .take_while(|word| !matches!(*word, "and" | "or"))
                .any(|word| matches!(word, "at" | "inside" | "in" | "near" | "within"));
            let facility_subject = facility_location
                && (has_impact_phrase(&before, AMENITY_PHRASES)
                    || has_impact_phrase(&before, PASSENGER_LOADING_PHRASES));
            // a facility at the terminal may have closed independently
            if facility_subject {
                continue;
            }
            // a closure covering more than vehicles has the broadest scope
            if !is_vehicle_only_closure(after) {
                return Some(TerminalClosureScope::Full);
            }
            scope = Some(TerminalClosureScope::Vehicles);
        }
    }
    scope
}

// exclude a vehicle restriction only when the same closure spares passengers
fn is_vehicle_only_closure(qualifier: &str) -> bool {
    let qualifier = qualifier.strip_prefix("early ").unwrap_or(qualifier);
    let Some(subject) = qualifier.strip_prefix("to ") else {
        return false;
    };
    let subject = strip_access_quantifiers(subject.strip_prefix("only ").unwrap_or(subject));
    let Some(tail) = vehicle_qualifier_remainder(subject) else {
        return false;
    };
    !passenger_access_unresolved(tail)
}

// allow quantifiers for either affected traveler group
fn strip_access_quantifiers(words: &str) -> &str {
    let words = ["all", "any", "both", "the"]
        .iter()
        .find_map(|prefix| after_impact_prefix(words, prefix))
        .unwrap_or(words);
    ["other", "remaining"]
        .iter()
        .find_map(|prefix| after_impact_prefix(words, prefix))
        .unwrap_or(words)
}

// recognize vehicle scope with bounded modifiers and retain the passenger qualifier
fn vehicle_qualifier_remainder(mut words: &str) -> Option<&str> {
    let mut remainder = None;
    // allow up to three modifiers without consuming a conjunction or traveler noun
    for _ in 0..=3 {
        let vehicle = ["vehicle traffic", "vehicles", "vehicle"]
            .iter()
            .find_map(|noun| after_impact_prefix(words, noun));
        remainder = vehicle.or(remainder);
        let Some((word, after)) = words.split_once(' ') else {
            break;
        };
        if matches!(
            word,
            "and"
                | "or"
                | "as"
                | "to"
                | "for"
                | "in"
                | "on"
                | "with"
                | "passenger"
                | "passengers"
                | "rider"
                | "riders"
                | "pedestrian"
                | "pedestrians"
        ) {
            break;
        }
        words = after;
    }
    remainder
}

const PASSENGER_CLOSURE_SUBJECTS: &[&str] = &[
    "foot passengers",
    "foot passenger",
    "walk on passengers",
    "walk on passenger",
    "walk on riders",
    "walk on rider",
    "walk ons",
    "walk on",
    "passengers",
    "pedestrians",
    "pedestrian",
];
const PASSENGER_ACCESS_ACTIONS: &[&str] = &["enter", "board", "access", "load", "walk on"];
const PASSENGER_ACCESS_LABELS: &[&str] = &["access", "entry", "boarding"];
const PASSENGER_ACCESS_ADVERBS: &[&str] =
    &["still", "also", "now", "currently", "freely", "normally"];

// find a complete passenger-group subject after optional access qualifiers
fn after_passenger_subject(words: &str) -> Option<&str> {
    let words = strip_access_quantifiers(words.strip_prefix("to ").unwrap_or(words));
    after_any_impact_prefix(words, PASSENGER_CLOSURE_SUBJECTS)
}

// recognize passenger access whether the label or the traveler comes first
fn after_passenger_access_label(words: &str) -> Option<&str> {
    after_any_impact_prefix(
        words,
        &[
            "foot passenger",
            "foot",
            "pedestrian",
            "walk on",
            "passenger",
        ],
    )
    .and_then(|after| after_any_impact_prefix(after, PASSENGER_ACCESS_LABELS))
    .or_else(|| {
        after_any_impact_prefix(words, PASSENGER_ACCESS_LABELS)
            .and_then(|after| after.strip_prefix("for "))
            .and_then(|after| {
                after_any_impact_prefix(strip_access_quantifiers(after), PASSENGER_CLOSURE_SUBJECTS)
            })
    })
}

// find explicit passenger access statements independently of noun order
fn discusses_passenger_access(words: &str) -> bool {
    if after_passenger_subject(words.trim_start_matches(' ')).is_some() {
        return true;
    }
    let access_language = has_impact_phrase(words, &["access", "entry", "enter", "board", "load"]);
    words.match_indices(' ').any(|(index, _)| {
        let rest = &words[index + 1..];
        after_passenger_access_label(rest).is_some()
            || (access_language
                && after_any_impact_prefix(rest, PASSENGER_CLOSURE_SUBJECTS).is_some())
    })
}

// retain vehicle-only scope only when every passenger statement affirms access
fn passenger_access_unresolved(tail: &str) -> bool {
    let tail = format!(" {tail}");
    let mut start = 0;
    // interpret coordinated passenger statements separately from vehicle scope
    for (index, _) in tail.match_indices(' ') {
        if index >= start
            && let Some(after) = after_any_impact_prefix(
                &tail[index + 1..],
                &["and", "or", "as well as", "but", "while", "then"],
            )
        {
            if passenger_statement_unresolved(&tail[start..index]) {
                return true;
            }
            start = tail.len() - after.len();
        }
    }
    passenger_statement_unresolved(&tail[start..])
}

// require a positive entry statement or an affirmative boarding instruction
fn passenger_statement_unresolved(statement: &str) -> bool {
    let words = format!(" {} ", statement.trim());
    if !discusses_passenger_access(&words) || affirms_passenger_access(&words[1..]) {
        return false;
    }
    let status = after_passenger_subject(words[1..].trim_start_matches(' ')).unwrap_or("");
    !permits_passenger_entry(status) && !gives_passenger_instructions(status)
}

// recognize that a labeled passenger access point remains available
fn affirms_passenger_access(words: &str) -> bool {
    let existential = after_any_impact_prefix(words, &["there is", "there remains"])
        .and_then(|after| after_passenger_access_label(skip_passenger_access_adverbs(after)));
    existential.is_some()
        || after_passenger_access_label(words)
            .and_then(|after| after_any_impact_prefix(after, &["is", "remains", "stays"]))
            .and_then(|after| {
                after_any_impact_prefix(
                    skip_passenger_access_adverbs(after),
                    &["available", "open", "unaffected", "permitted"],
                )
            })
            .is_some()
}

// recognize explicit permission for passenger entry or boarding
fn permits_passenger_entry(words: &str) -> bool {
    if let Some(after) = after_any_impact_prefix(words, &["can", "may", "will"]) {
        let after = skip_passenger_access_adverbs(after);
        let after = after.strip_prefix("continue to ").unwrap_or(after);
        return after_any_impact_prefix(after, PASSENGER_ACCESS_ACTIONS).is_some();
    }
    after_any_impact_prefix(words, &["are", "remain"])
        .and_then(|after| {
            after_any_impact_prefix(
                skip_passenger_access_adverbs(after),
                &["allowed", "permitted", "able"],
            )
        })
        .is_some_and(|after| {
            after.is_empty()
                || after.strip_prefix("to ").is_some_and(|after| {
                    after_any_impact_prefix(after, PASSENGER_ACCESS_ACTIONS).is_some()
                })
        })
}

// boarding instructions can affirm permission without an access verb
fn gives_passenger_instructions(words: &str) -> bool {
    words.starts_with("are not required to ")
        || after_any_impact_prefix(words, &["must", "should", "are required to"])
            .and_then(|after| {
                after_any_impact_prefix(after, &["show", "bring", "carry", "present"])
            })
            .is_some()
}

// consume only the adverbs used in affirmative passenger access statements
fn skip_passenger_access_adverbs(mut words: &str) -> &str {
    while let Some(after) = after_any_impact_prefix(words, PASSENGER_ACCESS_ADVERBS) {
        words = after;
    }
    words
}

// consume the first matching whole-phrase prefix
fn after_any_impact_prefix<'a>(words: &'a str, phrases: &[&str]) -> Option<&'a str> {
    phrases
        .iter()
        .find_map(|phrase| after_impact_prefix(words, phrase))
}

// scope status cues to the affected clause without splitting departure times
fn impact_clause_chunks(value: &str) -> impl Iterator<Item = &str> + '_ {
    let bytes = value.as_bytes();
    let mut start = 0;
    let mut cursor = 0;
    std::iter::from_fn(move || {
        // the ascii punctuation and word boundaries match the shared splitter
        while let Some(&byte) = bytes.get(cursor) {
            let delimiter = match byte {
                b';' | b'!' | b'?' | b'\r' | b'\n' => 1,
                b'.' if value[cursor + 1..]
                    .chars()
                    .next()
                    .is_none_or(is_ecmascript_trim_character)
                    && !after_meridiem(value, cursor) =>
                {
                    1
                }
                _ => 0,
            };
            // leave unpaired punctuation and abbreviations in the current clause
            if delimiter == 0 {
                cursor += 1;
                continue;
            }
            let clause = &value[start..cursor];
            cursor += delimiter;
            start = cursor;
            return Some(clause);
        }
        // produce the terminal clause once
        if start <= value.len() {
            let clause = &value[start..];
            start = value.len() + 1;
            return Some(clause);
        }
        None
    })
}

// find impact statements that each carry a cancellation, wait or closure
fn has_impact_predicate(text: &str) -> bool {
    let words = impact_words(text);
    [
        CANCELLATION_ACTIONS,
        CANCELLATION_NOUNS,
        QUEUE_PHRASES,
        ASSERTED_SUSPENSIONS,
        NOMINAL_SUSPENSIONS,
        ASSERTED_TERMINAL_CLOSURES,
        NOMINAL_TERMINAL_CLOSURES,
    ]
    .iter()
    .any(|phrases| has_impact_phrase(&words, phrases))
}

// check any complete action or noun for a cancellation
pub(super) fn has_cancellation_word(words: &str) -> bool {
    has_impact_phrase(words, CANCELLATION_ACTIONS) || has_impact_phrase(words, CANCELLATION_NOUNS)
}

// identify an independent assertion before separating it from outreach topics
pub(super) fn has_asserted_disruption(words: &str) -> bool {
    if has_impact_phrase(words, ASSERTED_TERMINAL_CLOSURES)
        || has_impact_phrase(words, ASSERTED_SUSPENSIONS)
        || has_impact_phrase(words, ASSERTED_DELAYS)
    {
        return true;
    }
    let tokens: Vec<_> = words.split_ascii_whitespace().collect();
    let wait = tokens.strip_prefix(&["now"]).unwrap_or(&tokens);
    let wait = wait.strip_prefix(&["a"]).unwrap_or(wait);
    // recognize an independently stated wait amount
    if let [amount, unit, "wait", ..] = wait
        && amount.bytes().all(|byte| byte.is_ascii_digit())
        && WAIT_UNITS.contains(unit)
    {
        return true;
    }
    (0..tokens.len()).any(|index| {
        let tail = &tokens[index..];
        trip_noun_remainder(tail).is_some_and(|after| {
            is_canceled_status(after) || matches!(after.first(), Some(&("canceled" | "cancelled")))
        }) || asserts_operator_cancellation(tail)
    })
}

// require an action from an identified ferry operator when it states a cancellation
fn asserts_operator_cancellation(words: &[&str]) -> bool {
    let ["we" | "wsf", tail @ ..] = words else {
        return false;
    };
    let tail = match tail {
        ["are" | "is" | "will" | "have" | "has", after @ ..] => after,
        _ => tail,
    };
    tail.first()
        .is_some_and(|action| CANCELLATION_ACTIONS.contains(action))
}

// preserve noun and time lists while separating their complete impact statements
fn split_joined_impacts(clause: &str) -> Vec<&str> {
    let coordinators: Vec<_> = impact_coordinators(clause).collect();
    let Some(&(first, _)) = coordinators.first() else {
        return vec![clause];
    };
    let mut units = Vec::new();
    let mut unit_start = 0;
    let mut complete = has_impact_predicate(&clause[..first]);
    // find completed predicates once so a new timeline can carry several times
    let following: Vec<_> = coordinators
        .iter()
        .enumerate()
        .map(|(index, &(start, length))| {
            let end = coordinators
                .get(index + 1)
                .map_or(clause.len(), |next| next.0);
            let text = &clause[start + length..end];
            (start, start + length, text, has_impact_predicate(text))
        })
        .collect();
    let mut remaining = following
        .iter()
        .filter(|(_, _, _, complete)| *complete)
        .count();
    // keep coordinators inside time lists and separate independent predicates
    for (index, &(start, after, text, next_complete)) in following.iter().enumerate() {
        let following_words = impact_words(text);
        let unit_words = impact_words(&clause[unit_start..start]);
        let topic = participation_cue_start(&unit_words).is_some();
        let coordinator = &clause[start..after];
        let contrast = coordinator.eq_ignore_ascii_case("but");
        let conditional = opens_condition(&following_words);
        let comma = coordinator.starts_with(',') && !starts_condition(unit_words.trim_start());
        // a comma can be followed immediately by another connector before the qualifier
        let next_access_words = if trim_ecmascript(text).is_empty() {
            following.get(index + 1).map(|part| impact_words(part.2))
        } else {
            None
        };
        let access_words = next_access_words.as_deref().unwrap_or(&following_words);
        let closure_qualifier = discusses_passenger_access(access_words)
            && terminal_closure_scope(&unit_words) == Some(TerminalClosureScope::Vehicles);
        remaining -= usize::from(next_complete);
        // retain qualifying passenger and conditional statements with the initial impact
        let split = !closure_qualifier
            && !conditional
            && (contrast
                || if topic {
                    has_asserted_disruption(&following_words)
                } else {
                    comma
                        || (complete
                            && (next_complete
                                || (remaining > 0 && opens_impact_timeline(&following_words))))
                });
        if split {
            units.push(&clause[unit_start..start]);
            unit_start = after;
            complete = next_complete;
        } else {
            complete |= next_complete;
        }
    }
    units.push(&clause[unit_start..]);
    units
}

// recognize a condition that follows the current operation in its own unit
fn opens_condition(words: &str) -> bool {
    let words = words.trim_start();
    let words = words.strip_prefix("only ").unwrap_or(words);
    starts_condition(words)
}

// recognize a leading conditional connective
fn starts_condition(words: &str) -> bool {
    CONDITIONAL_WORDS
        .iter()
        .any(|keyword| after_impact_prefix(words, keyword).is_some())
}

// identify a new explicitly dated or current impact
fn opens_impact_timeline(words: &str) -> bool {
    [
        "yesterday ",
        "last night ",
        "previously ",
        "today ",
        "tonight ",
        "tomorrow ",
        "this morning ",
        "this afternoon ",
        "now ",
        "no longer ",
    ]
    .iter()
    .any(|prefix| words[1..].starts_with(prefix))
}

// locate coordinators without losing their original text spans
fn impact_coordinators(clause: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    clause
        .char_indices()
        .filter_map(|(start, _)| impact_coordinator(clause, start).map(|len| (start, len)))
}

// recognize a coordinating word only at both ascii word boundaries
fn impact_coordinator(clause: &str, start: usize) -> Option<usize> {
    let bytes = clause.as_bytes();
    // a run of commas counts as one coordinator
    if bytes[start] == b','
        && start.checked_sub(1).and_then(|prior| bytes.get(prior)) != Some(&b',')
    {
        return Some(
            bytes[start..]
                .iter()
                .take_while(|byte| **byte == b',')
                .count(),
        );
    }
    ["and", "or", "while", "then", "but"]
        .iter()
        .find_map(|word| {
            let length = word.len();
            (bytes
                .get(start..start + length)
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(word.as_bytes()))
                && word_boundaries(clause, start, length))
            .then_some(length)
        })
}

// preserve the period at the end of a meridiem abbreviation
fn after_meridiem(value: &str, period: usize) -> bool {
    period.checked_sub(3).is_some_and(|start| {
        let bytes = &value.as_bytes()[start..period];
        (bytes.eq_ignore_ascii_case(b"a.m") || bytes.eq_ignore_ascii_case(b"p.m"))
            && is_word_boundary_at(value, start)
    })
}

/// Check both JavaScript ASCII-word boundaries around one literal match.
pub(super) fn word_boundaries(input: &str, start: usize, length: usize) -> bool {
    is_word_boundary_at(input, start) && is_word_boundary_at(input, start + length)
}

/// Check whether adjacent bytes change between ASCII word and non-word classes.
pub(super) fn is_word_boundary_at(input: &str, index: usize) -> bool {
    let before = index
        .checked_sub(1)
        .and_then(|position| input.as_bytes().get(position))
        .is_some_and(|byte| is_ascii_word(*byte));
    let after = input
        .as_bytes()
        .get(index)
        .is_some_and(|byte| is_ascii_word(*byte));
    before != after
}

/// Identify the source regex's ASCII `\w` byte class.
pub(super) const fn is_ascii_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Consume the exact ECMAScript whitespace set used by `\s`.
pub(super) fn consume_ecmascript_whitespace(input: &str, mut index: usize) -> usize {
    // advance only along valid UTF-8 character boundaries
    while let Some(character) = input[index..].chars().next() {
        // the regex stops at the first non-whitespace character
        if !is_ecmascript_trim_character(character) {
            break;
        }
        index += character.len_utf8();
    }
    index
}

#[cfg(test)]
#[path = "wsf_bulletin_notifications_tests.rs"]
mod tests;
