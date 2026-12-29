//! Normalize and retain WSF bulletins with the source model's stable cache identity.

use std::{cell::RefCell, cmp::Ordering, collections::HashMap, rc::Rc};

use super::wsf_bulletin_notifications::{
    WsfBulletinDateError, WsfBulletinLevel, WsfBulletinNotification, WsfBulletinNotificationSkip,
};

/// Match the canonical TypeScript-derived public bulletin contract.
pub use crate::contract::Bulletin as WsfSerializedBulletin;

#[allow(
    clippy::duplicate_mod,
    reason = "held modules share the accepted dependency-free ECMAScript formatter"
)]
#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

/// Supply the reviewed external semantics that this dependency-free cache cannot reproduce.
pub trait WsfBulletinNormalizationAuthority {
    type HtmlError;
    type ParsedUrl;

    /// Convert provider HTML with the installed `html-to-text` word-wrap-disabled policy.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError>;

    /// Resolve one route-title alias through the current Terminal cache.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String>;

    /// Resolve one terminal ID through the canonical static public SSR manifest.
    fn static_terminal_slug(&mut self, terminal_id: &str) -> Option<String>;

    /// Parse one URL against the exact Ferry FYI base with a reviewed WHATWG implementation.
    fn parse_whatwg_url(&mut self, url: &str, base: &str) -> Option<Self::ParsedUrl>;

    /// Read the parsed hostname without reinterpreting URL authority syntax.
    fn whatwg_hostname(&self, parsed: &Self::ParsedUrl) -> String;

    /// Read the parsed pathname without normalizing it in this actor.
    fn whatwg_pathname(&self, parsed: &Self::ParsedUrl) -> String;

    /// Read the parsed query including its optional leading question mark.
    fn whatwg_search(&self, parsed: &Self::ParsedUrl) -> String;

    /// Read the parsed fragment including its optional leading hash.
    fn whatwg_hash(&self, parsed: &Self::ParsedUrl) -> String;

    /// Replace only the parsed pathname through the reviewed WHATWG implementation.
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str);

    /// Serialize the complete parsed URL after pathname replacement.
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String;

    /// Apply the canonical public SSR host-profile authority to a parsed hostname.
    fn is_ferry_fyi_public_host(&mut self, hostname: &str) -> bool;
}

/// Preserve the optional fields accepted by the TypeScript Bulletin constructor.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfBulletinInput {
    pub body_html: String,
    pub body_text: Option<String>,
    pub date: f64,
    pub terminal_id: String,
    pub title: String,
    pub url: Option<String>,
}

/// Retain every normalized model field, including persistence-only source evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCachedBulletin {
    pub body_html: String,
    pub body_text: String,
    pub date: f64,
    pub id: String,
    pub ignore_all: bool,
    pub level: WsfBulletinLevel,
    pub raw_title: String,
    pub terminal_id: String,
    pub title: String,
    pub url: Option<String>,
}

impl WsfCachedBulletin {
    /// Resolve the source's public route prefix from this exact retained revision.
    pub fn public_route_prefix<A>(&self, authority: &mut A) -> String
    where
        A: WsfBulletinNormalizationAuthority,
    {
        route_prefix(&self.raw_title, authority)
    }
}

/// Keep one same-object cache reference across in-place source updates.
#[derive(Clone)]
pub struct WsfBulletinHandle(Rc<RefCell<Rc<WsfCachedBulletin>>>);

impl WsfBulletinHandle {
    /// Retain the current immutable publication without cloning bulletin payload strings.
    pub fn publication(&self) -> Rc<WsfCachedBulletin> {
        self.0.borrow().clone()
    }

    /// Copy the current value without exposing mutable cache ownership.
    pub fn snapshot(&self) -> WsfCachedBulletin {
        self.0.borrow().as_ref().clone()
    }

    /// Re-observe a public revision whose send admission may still be pending.
    pub fn prepare_notification<A>(
        &self,
        startup_time_seconds: f64,
        authority: &mut A,
    ) -> Result<WsfBulletinCreationPreparation, WsfBulletinDateError>
    where
        A: WsfBulletinNormalizationAuthority,
    {
        WsfBulletinCreationNotification { bulletin: self.publication() }
            .prepare(startup_time_seconds, authority)
    }

    /// Compare the retained JavaScript-model identity rather than value equality.
    pub fn same_object(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Serialize only public fields and omit the source's falsey optional URL.
    pub fn serialize<A>(&self, authority: &mut A) -> WsfSerializedBulletin
    where
        A: WsfBulletinNormalizationAuthority,
    {
        let publication = self.0.borrow();
        let bulletin = publication.as_ref();
        WsfSerializedBulletin {
            body_html: bulletin.body_html.clone(),
            body_text: bulletin.body_text.clone(),
            date: bulletin.date,
            level: bulletin.level,
            route_prefix: bulletin.public_route_prefix(authority),
            terminal_id: bulletin.terminal_id.clone(),
            title: bulletin.title.clone(),
            url: bulletin.url.as_ref().filter(|url| !url.is_empty()).cloned(),
        }
    }
}

/// Defer route alias lookup until the notification actor passes its source guards.
#[must_use = "new Bulletin construction must transfer its detached notification handoff"]
pub struct WsfBulletinCreationNotification {
    bulletin: Rc<WsfCachedBulletin>,
}

/// Preserve the existing notification guard result before recipient access begins.
#[derive(Debug, PartialEq)]
pub enum WsfBulletinCreationPreparation {
    Ready(WsfBulletinNotification),
    Skipped(WsfBulletinNotificationSkip),
}

impl WsfBulletinCreationNotification {
    /// Apply source guards before resolving the route prefix for recipient query data.
    pub fn prepare<A>(
        self,
        startup_time_seconds: f64,
        authority: &mut A,
    ) -> Result<WsfBulletinCreationPreparation, WsfBulletinDateError>
    where
        A: WsfBulletinNormalizationAuthority,
    {
        // the captured startup clock must retain the accepted finite-domain contract
        if !startup_time_seconds.is_finite() {
            return Err(WsfBulletinDateError::NonFiniteStartup);
        }
        let bulletin = self.bulletin.as_ref();
        // old construction stops before route alias and recipient access
        if bulletin.date < startup_time_seconds {
            return Ok(WsfBulletinCreationPreparation::Skipped(
                WsfBulletinNotificationSkip::Old,
            ));
        }
        // non-high construction stops before route alias and recipient access
        if bulletin.level != WsfBulletinLevel::High {
            return Ok(WsfBulletinCreationPreparation::Skipped(
                WsfBulletinNotificationSkip::NonHighPriority,
            ));
        }
        // suppressed construction stops before route alias and recipient access
        if bulletin.ignore_all {
            return Ok(WsfBulletinCreationPreparation::Skipped(
                WsfBulletinNotificationSkip::AppManaged,
            ));
        }
        // date validation follows all three source guards
        if !bulletin.date.is_finite() {
            return Err(WsfBulletinDateError::NonFiniteDate);
        }
        Ok(WsfBulletinCreationPreparation::Ready(
            WsfBulletinNotification {
                body_html: bulletin.body_html.clone(),
                body_text: bulletin.body_text.clone(),
                date: bulletin.date,
                ignore_all: bulletin.ignore_all,
                level: bulletin.level,
                route_prefix: route_prefix(&bulletin.raw_title, authority),
                terminal_id: bulletin.terminal_id.clone(),
                title: bulletin.title.clone(),
                url: bulletin.url.clone(),
            },
        ))
    }
}

/// Return the retained model and the constructor-only notification handoff.
#[must_use = "cache updates retain constructor notification custody"]
pub struct WsfBulletinCacheUpdate {
    pub bulletin: WsfBulletinHandle,
    pub creation_notification: Option<WsfBulletinCreationNotification>,
    pub was_created: bool,
}

/// Separate external conversion failure from the bounded number-text contract.
#[derive(Debug, PartialEq)]
pub enum WsfBulletinCacheError<E> {
    HtmlToText(E),
    IndexProjection,
}

/// Own Bulletin's process-local ID index and source creation order.
#[derive(Default)]
pub struct WsfBulletinCache {
    bulletins: HashMap<String, WsfBulletinHandle>,
    ordered: Vec<WsfBulletinHandle>,
}

impl WsfBulletinCache {
    /// Retain a cached bulletin without changing model state.
    pub fn get(&self, id: &str) -> Option<WsfBulletinHandle> {
        self.bulletins.get(id).cloned()
    }

    /// Clone handles in JavaScript object-property creation order.
    pub fn ordered_handles(&self) -> Vec<WsfBulletinHandle> {
        self.ordered.clone()
    }

    /// Clear the complete process-local model cache.
    pub fn purge(&mut self) {
        self.bulletins.clear();
        self.ordered.clear();
    }

    /// Normalize before atomically creating or updating one stable cached object.
    pub fn get_or_update<A>(
        &mut self,
        input: &WsfBulletinInput,
        authority: &mut A,
    ) -> Result<WsfBulletinCacheUpdate, WsfBulletinCacheError<A::HtmlError>>
    where
        A: WsfBulletinNormalizationAuthority,
    {
        let normalized = normalize_input(input, authority)?;
        // existing models update in place and never repeat constructor notification work
        if let Some(bulletin) = self.bulletins.get(&normalized.id) {
            *bulletin.0.borrow_mut() = Rc::new(normalized);
            return Ok(WsfBulletinCacheUpdate {
                bulletin: bulletin.clone(),
                creation_notification: None,
                was_created: false,
            });
        }
        let id = normalized.id.clone();
        let publication = Rc::new(normalized);
        let bulletin = WsfBulletinHandle(Rc::new(RefCell::new(publication.clone())));
        self.ordered.push(bulletin.clone());
        self.bulletins.insert(id, bulletin.clone());
        let creation_notification = Some(WsfBulletinCreationNotification {
            bulletin: publication,
        });
        Ok(WsfBulletinCacheUpdate {
            bulletin,
            creation_notification,
            was_created: true,
        })
    }
}

/// Sort the supplied active bulletin handles exactly like Bulletin.sort.
pub fn sort_wsf_bulletins(bulletins: &mut [WsfBulletinHandle]) {
    bulletins.sort_by(|left, right| {
        let left = left.0.borrow();
        let right = right.0.borrow();
        let left = left.as_ref();
        let right = right.as_ref();
        // equal levels use descending date and JavaScript's stable zero/NaN comparison
        if left.level == right.level {
            return partial_descending(right.date - left.date);
        }
        level_rank(right.level).cmp(&level_rank(left.level))
    });
}

/// Normalize a bundled seed without adding it to process-local cache state.
pub fn serialize_wsf_bulletin_input<A>(
    input: &WsfBulletinInput,
    authority: &mut A,
) -> Result<WsfSerializedBulletin, WsfBulletinCacheError<A::HtmlError>>
where
    A: WsfBulletinNormalizationAuthority,
{
    let normalized = normalize_input(input, authority)?;
    Ok(WsfSerializedBulletin {
        body_html: normalized.body_html,
        body_text: normalized.body_text,
        date: normalized.date,
        level: normalized.level,
        route_prefix: route_prefix(&input.title, authority),
        terminal_id: normalized.terminal_id,
        title: normalized.title,
        url: normalized.url.filter(|url| !url.is_empty()),
    })
}

/// Apply Bulletin.normalizeInput in its exact source field order.
fn normalize_input<A>(
    input: &WsfBulletinInput,
    authority: &mut A,
) -> Result<WsfCachedBulletin, WsfBulletinCacheError<A::HtmlError>>
where
    A: WsfBulletinNormalizationAuthority,
{
    let id = generate_index(input)?;
    let body_text = match input.body_text.as_ref() {
        // an empty JavaScript string falls through to html-to-text
        Some(body_text) if !body_text.is_empty() => body_text.clone(),
        _ => authority
            .html_to_text(&input.body_html)
            .map_err(WsfBulletinCacheError::HtmlToText)?,
    };
    let title = normalize_title(&input.title);
    let level = bulletin_level(&input.title);
    let ignore_all = is_suppressed_bulletin(&title, &body_text, &input.body_html);
    let url = normalize_url(input, authority);
    Ok(WsfCachedBulletin {
        body_html: input.body_html.clone(),
        body_text,
        date: input.date,
        id,
        ignore_all,
        level,
        raw_title: input.title.clone(),
        terminal_id: input.terminal_id.clone(),
        title,
        url,
    })
}

/// Preserve JavaScript template interpolation for the Bulletin cache index.
fn generate_index<E>(input: &WsfBulletinInput) -> Result<String, WsfBulletinCacheError<E>> {
    let date = js_number_text::number_to_string(input.date)
        .map_err(|_| WsfBulletinCacheError::IndexProjection)?;
    Ok(format!(
        "{}-{}-{}",
        input.terminal_id,
        date.as_str(),
        input.title
    ))
}

/// Preserve absent, empty, unknown-terminal, provider, malformed, and repaired URL shapes.
fn normalize_url<A>(input: &WsfBulletinInput, authority: &mut A) -> Option<String>
where
    A: WsfBulletinNormalizationAuthority,
{
    let slug = authority.static_terminal_slug(&input.terminal_id);
    // source returns before URL parsing when either the static slug or truthy URL is absent
    let (Some(slug), Some(url)) = (slug, input.url.as_ref().filter(|url| !url.is_empty())) else {
        return input.url.clone();
    };
    let Some(mut parsed) = authority.parse_whatwg_url(url, "https://ferry.fyi") else {
        return Some(url.clone());
    };
    let hostname = authority.whatwg_hostname(&parsed);
    let pathname = authority.whatwg_pathname(&parsed);
    // provider links and paths outside the exact numeric alert landing remain untouched
    if !authority.is_ferry_fyi_public_host(&hostname)
        || pathname != format!("/{}/alerts", input.terminal_id)
    {
        return Some(url.clone());
    }
    let repaired_pathname = format!("/{slug}/alerts");
    authority.set_whatwg_pathname(&mut parsed, &repaired_pathname);
    // source preserves a single-slash root-relative shape, query and fragment
    if url.starts_with('/') && !url.starts_with("//") {
        return Some(format!(
            "{}{}{}",
            authority.whatwg_pathname(&parsed),
            authority.whatwg_search(&parsed),
            authority.whatwg_hash(&parsed)
        ));
    }
    Some(authority.whatwg_href(&parsed))
}

/// Strip the route and optional source type prefixes from one raw title.
fn normalize_title(title: &str) -> String {
    let Some((_, route_end)) = route_match(title) else {
        return title.to_owned();
    };
    let without_route = &title[route_end..];
    // source removes one additional ASCII-word type prefix only after a route match
    if let Some(type_end) = type_match_end(without_route) {
        without_route[type_end..].to_owned()
    } else {
        without_route.to_owned()
    }
}

/// Resolve the raw route segments while filtering missing terminal aliases.
fn route_prefix<A>(raw_title: &str, authority: &mut A) -> String
where
    A: WsfBulletinNormalizationAuthority,
{
    let Some((raw_route, _)) = route_match(raw_title) else {
        return "All".to_owned();
    };
    let mut abbreviations = Vec::new();
    // source performs a lookup for every slash-delimited segment before filtering empties
    for alias in raw_route.split('/') {
        // only resolved abbreviations survive the Boolean filter
        if let Some(abbreviation) = authority
            .terminal_abbreviation(alias)
            .filter(|abbreviation| !abbreviation.is_empty())
        {
            abbreviations.push(abbreviation);
        }
    }
    abbreviations.join("/")
}

/// Match the source's case-sensitive typo and case-insensitive low-priority terms.
fn bulletin_level(title: &str) -> WsfBulletinLevel {
    let lower = title.to_ascii_lowercase();
    // only the low-priority expression has the case-insensitive flag
    if lower.contains("survey") || lower.contains("call center") {
        return WsfBulletinLevel::Low;
    }
    // preserve the installed `restoom` typo and lowercase-only expression
    if ["restoom", "elevator", "parking", "website"]
        .iter()
        .any(|term| title.contains(term))
    {
        return WsfBulletinLevel::Info;
    }
    WsfBulletinLevel::High
}

/// Reproduce shared suppression over normalized title/text and stripped source HTML.
fn is_suppressed_bulletin(title: &str, body_text: &str, body_html: &str) -> bool {
    let chunks = searchable_chunks(title, body_text, body_html);
    let joined = chunks.join(" ");
    contains_whitespace_word_sequence(&joined, &["ferry", "riders", "opinion", "group"])
        || chunks.iter().any(|chunk| is_delay_chunk(chunk))
        || chunks
            .iter()
            .any(|chunk| is_tidal_cancellation_chunk(chunk))
}

/// Produce the same punctuation-delimited, ECMAScript-trimmed searchable chunks.
fn searchable_chunks(title: &str, body_text: &str, body_html: &str) -> Vec<String> {
    let combined = format!("{title}. {body_text}. {}", strip_html_tags(body_html));
    combined
        .split(['.', '!', '?', '\n'])
        .map(trim_ecmascript)
        .filter(|chunk| !chunk.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Remove every complete less-than/greater-than span like the shared global expression.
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

/// Match either direct running-late text or delay plus sailing context in one chunk.
fn is_delay_chunk(chunk: &str) -> bool {
    let lower = chunk.to_ascii_lowercase();
    if ordered_words(&lower, "running", "late") {
        return true;
    }
    [
        "delay",
        "delayed",
        "delays",
        "late",
        "behind schedule",
        "running behind",
    ]
    .iter()
    .any(|term| contains_word_phrase(&lower, term))
        && [
            "arrival",
            "arrivals",
            "boat",
            "departure",
            "departures",
            "ferry",
            "sailing",
            "sailings",
            "service",
            "vessel",
        ]
        .iter()
        .any(|term| contains_word_phrase(&lower, term))
}

/// Match cancellation spelling variants together with exact tide context.
fn is_tidal_cancellation_chunk(chunk: &str) -> bool {
    let lower = chunk.to_ascii_lowercase();
    [
        "canceled",
        "cancelled",
        "cancelation",
        "cancelations",
        "cancellation",
        "cancellations",
        "cancel",
    ]
    .iter()
    .any(|term| contains_word_phrase(&lower, term))
        && (contains_with_leading_word_boundary(&lower, "extreme low tide")
            || lower.contains("low tide")
            || lower.contains("tidal")
            || contains_with_trailing_word_boundary(&lower, "tide"))
}

/// Match two bounded words in order within the already single-line source chunk.
fn ordered_words(input: &str, first: &str, second: &str) -> bool {
    // every first-word occurrence may begin the source dot-star match
    for (start, _) in input.match_indices(first) {
        // only a complete ASCII word can begin the expression
        if !word_boundaries(input, start, first.len()) {
            continue;
        }
        let tail = &input[start + first.len()..];
        let line_end = tail.find(is_js_line_terminator).unwrap_or(tail.len());
        let same_line = &tail[..line_end];
        // the second complete word may appear anywhere after the first
        if same_line
            .match_indices(second)
            .any(|(offset, _)| word_boundaries(same_line, offset, second.len()))
        {
            return true;
        }
    }
    false
}

/// Match one literal ASCII phrase with JavaScript ASCII word boundaries.
fn contains_word_phrase(input: &str, phrase: &str) -> bool {
    input
        .match_indices(phrase)
        .any(|(start, _)| word_boundaries(input, start, phrase.len()))
}

/// Match only the leading boundary applied to the first tide alternative.
fn contains_with_leading_word_boundary(input: &str, phrase: &str) -> bool {
    input
        .match_indices(phrase)
        .any(|(start, _)| is_word_boundary_at(input, start))
}

/// Match only the trailing boundary applied to the final tide alternative.
fn contains_with_trailing_word_boundary(input: &str, phrase: &str) -> bool {
    input
        .match_indices(phrase)
        .any(|(start, _)| is_word_boundary_at(input, start + phrase.len()))
}

/// Match a finite word sequence separated only by one or more ECMAScript spaces.
fn contains_whitespace_word_sequence(input: &str, words: &[&str]) -> bool {
    let Some(first) = words.first() else {
        return false;
    };
    let lower = input.to_ascii_lowercase();
    // every first-word occurrence may begin the whitespace expression
    for (start, _) in lower.match_indices(first) {
        // the first token must have the source's leading word boundary
        if !word_boundaries(&lower, start, first.len()) {
            continue;
        }
        let mut cursor = start + first.len();
        let mut matched = true;
        // each later word requires one or more exact ECMAScript whitespace characters
        for word in &words[1..] {
            let before_space = cursor;
            cursor = consume_ecmascript_whitespace(&lower, cursor);
            if cursor == before_space || !lower[cursor..].starts_with(word) {
                matched = false;
                break;
            }
            cursor += word.len();
        }
        // the final token must have the source's trailing word boundary
        if matched && is_word_boundary_at(&lower, cursor) {
            return true;
        }
    }
    false
}

/// Check both JavaScript ASCII-word boundaries around one literal match.
fn word_boundaries(input: &str, start: usize, length: usize) -> bool {
    is_word_boundary_at(input, start) && is_word_boundary_at(input, start + length)
}

/// Check whether adjacent bytes change between ASCII word and non-word classes.
fn is_word_boundary_at(input: &str, index: usize) -> bool {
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
const fn is_ascii_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Identify the four line terminators excluded by JavaScript dot without dotAll.
const fn is_js_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Match the anchored route capture and return its capture plus full prefix end.
fn route_match(input: &str) -> Option<(&str, usize)> {
    let capture_end = input
        .as_bytes()
        .iter()
        .take_while(|byte| is_ascii_word(**byte) || **byte == b'/')
        .count();
    // the source requires at least one route capture character
    if capture_end == 0 {
        return None;
    }
    let hyphen = consume_ecmascript_whitespace(input, capture_end);
    // a literal ASCII hyphen must follow the optional whitespace
    if input.as_bytes().get(hyphen) != Some(&b'-') {
        return None;
    }
    let end = consume_ecmascript_whitespace(input, hyphen + 1);
    Some((&input[..capture_end], end))
}

/// Match the optional second anchored ASCII-word type prefix.
fn type_match_end(input: &str) -> Option<usize> {
    let word_end = input
        .as_bytes()
        .iter()
        .take_while(|byte| is_ascii_word(**byte))
        .count();
    // the type capture cannot be empty
    if word_end == 0 {
        return None;
    }
    let hyphen = consume_ecmascript_whitespace(input, word_end);
    // a literal ASCII hyphen must follow the optional whitespace
    if input.as_bytes().get(hyphen) != Some(&b'-') {
        return None;
    }
    Some(consume_ecmascript_whitespace(input, hyphen + 1))
}

/// Consume the exact ECMAScript whitespace set used by `\s`.
fn consume_ecmascript_whitespace(input: &str, mut index: usize) -> usize {
    // advance only along valid UTF-8 character boundaries
    while let Some(character) = input[index..].chars().next() {
        // the regex stops at the first non-whitespace character
        if !is_ecmascript_whitespace(character) {
            break;
        }
        index += character.len_utf8();
    }
    index
}

/// Apply the exact ECMAScript trim set used by JavaScript String.trim.
fn trim_ecmascript(input: &str) -> &str {
    input.trim_matches(is_ecmascript_whitespace)
}

/// Identify one ECMAScript regex-space and trim character.
const fn is_ecmascript_whitespace(character: char) -> bool {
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

/// Preserve JavaScript comparator zero for unordered binary64 subtraction.
fn partial_descending(delta: f64) -> Ordering {
    // Array.sort treats NaN comparator results as zero and retains stable order
    if delta.is_nan() || delta == 0.0 {
        Ordering::Equal
    } else if delta < 0.0 {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// Return the canonical TypeScript-derived sorting index.
fn level_rank(level: WsfBulletinLevel) -> usize {
    crate::contract::SORTED_LEVELS
        .iter()
        .position(|candidate| *candidate == level)
        .expect("generated bulletin level order covers every closed level")
}

#[cfg(test)]
#[path = "wsf_bulletin_cache_tests.rs"]
mod tests;
