//! Project high-priority terminal bulletins through shared recipient matching and detached queue custody.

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

/// Match the installed wait-time helper over title, body text, and stripped HTML chunks.
pub fn is_wait_time_bulletin(bulletin: &WsfBulletinNotification) -> bool {
    let stripped_html = strip_html_tags(&bulletin.body_html);
    let combined = format!(
        "{}. {}. {}",
        bulletin.title, bulletin.body_text, stripped_html
    );
    combined
        .split(['.', '!', '?', '\n'])
        .map(trim_ecmascript)
        .filter(|chunk| !chunk.is_empty())
        .any(is_wait_time_chunk)
}

/// Remove only complete `<...>` spans like the source global expression.
fn strip_html_tags(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut remainder = input;
    // consume complete tag spans while retaining unmatched opening brackets
    while let Some(start) = remainder.find('<') {
        output.push_str(&remainder[..start]);
        let after_start = &remainder[start + 1..];
        let Some(end) = after_start.find('>') else {
            output.push_str(&remainder[start..]);
            return output;
        };
        output.push(' ');
        remainder = &after_start[end + 1..];
    }
    output.push_str(remainder);
    output
}

/// Match the three exact case-insensitive wait label grammars.
fn is_wait_time_chunk(chunk: &str) -> bool {
    let lower = chunk.to_ascii_lowercase();
    is_numeric_wait(&lower, &[" hour wait", " hr wait"])
        || is_numeric_wait(&lower, &[" minute wait", " min wait"])
        || is_spelled_hour_wait(&lower)
}

/// Match one ASCII digit prefix followed by an exact source unit label.
fn is_numeric_wait(chunk: &str, suffixes: &[&str]) -> bool {
    let Some(start) = chunk.bytes().position(|byte| byte.is_ascii_digit()) else {
        return false;
    };
    let digit_count = chunk.as_bytes()[start..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let suffix = &chunk[start + digit_count..];
    suffixes.iter().any(|candidate| {
        suffix
            .strip_prefix(candidate)
            .is_some_and(js_dot_suffix_matches)
    })
}

/// Match the six spelled hour counts with the optional exact half-hour text.
fn is_spelled_hour_wait(chunk: &str) -> bool {
    const COUNTS: [&str; 6] = ["one", "two", "three", "four", "five", "six"];
    const UNITS: [&str; 2] = ["hour", "hr"];
    // test every finite source keyword and unit combination
    for count in COUNTS {
        // retain the exact optional ` 1/2` source spelling
        for half in ["", " 1/2"] {
            // preserve the two accepted hour unit labels
            for unit in UNITS {
                let label = format!("{count}{half} {unit} wait");
                let first_line_end = chunk.find(is_js_line_terminator).unwrap_or(chunk.len());
                let first_line = &chunk[..first_line_end];
                // leading dot-star cannot cross a JavaScript line terminator
                if first_line
                    .match_indices(&label)
                    .any(|(start, _)| js_dot_suffix_matches(&chunk[start + label.len()..]))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Match JavaScript dot-star through end or immediately before one final line terminator.
fn js_dot_suffix_matches(input: &str) -> bool {
    let Some(start) = input.find(is_js_line_terminator) else {
        return true;
    };
    matches!(
        &input[start..],
        "\n" | "\r" | "\r\n" | "\u{2028}" | "\u{2029}"
    )
}

/// Identify the four JavaScript line terminators excluded by dot without dotAll.
const fn is_js_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Apply the exact ECMAScript whitespace set used by JavaScript trim.
fn trim_ecmascript(input: &str) -> &str {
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

#[cfg(test)]
#[path = "wsf_bulletin_notifications_tests.rs"]
mod tests;
