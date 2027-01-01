//! Normalize and retain WSF bulletins with the source model's stable cache identity.

use std::{cell::RefCell, cmp::Ordering, collections::HashMap, rc::Rc};

use super::wsf_bulletin_notifications::{
    AMENITY_PHRASES, ASSERTED_DELAYS, ASSERTED_SUSPENSIONS, CANCELLATION_ACTIONS,
    CONDITIONAL_WORDS, EVENT_PHRASES, NEGATION_PHRASES, NO_WAIT_PHRASES, NOMINAL_DELAYS,
    NOMINAL_SUSPENSIONS, PASSENGER_LOADING_PHRASES, TerminalClosureScope, WsfBulletinDateError,
    WsfBulletinLevel, WsfBulletinNotification, WsfBulletinNotificationSkip,
    consume_ecmascript_whitespace, has_asserted_disruption, has_cancellation_word,
    has_impact_phrase, impact_body_text, impact_units, impact_words, is_ascii_word,
    is_canceled_status, is_word_boundary_at, negates_impact, participation_cue_start,
    preceding_impact_words, queue_has_cleared, terminal_closure_scope, trim_ecmascript,
    trip_noun_remainder, wait_impacts, word_boundaries,
};
use super::wsf_terminal_static_authority::WsfTerminalStaticAuthority;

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
    let level = bulletin_level(&input.title, &body_text, &input.body_html);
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
    // remove one known provider label after the route prefix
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
    // the provider's global label has no terminal lookup
    if raw_route.eq_ignore_ascii_case("all") {
        return "All".to_owned();
    }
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
    // preserve global delivery when the recognized route is not hydrated
    if abbreviations.is_empty() {
        "All".to_owned()
    } else {
        abbreviations.join("/")
    }
}

// match the same rider impact cues as the typescript classifier
const NO_CANCELLATION_PHRASES: &[&str] = &[
    "no canceled sailings",
    "no cancelled sailings",
    "no sailings canceled",
    "no sailings cancelled",
    "no ferry service disruption",
    "no cancellations",
    "no cancelations",
    "will not be canceled",
    "will not be cancelled",
    "not canceled",
    "not cancelled",
    "no cancelations",
    "will not be canceled",
    "will not be cancelled",
    "not canceled",
    "not cancelled",
];
const RESTORED_PHRASES: &[&str] = &[
    "all clear",
    "back in service",
    "back on schedule",
    "service restored",
    "service has been restored",
    "resumes service",
    "resume service",
    "resumed service",
    "service resumes",
    "service has resumed",
    "service returns to normal",
    "service has returned to normal",
    "sailings reinstated",
    "reopened",
    "returns to service",
    "returning to service",
    "return to service",
    "returned to service",
    "returns to the",
    "remain in service",
    "remains in service",
    "stay in service",
    "stays in service",
    "will be in service",
    "repairs completed",
    "sail as scheduled",
    "no service disruption",
    "regular passenger loading resumes",
    "overhead loading available",
];
const UNRESTORED_PHRASES: &[&str] = &[
    "not back in service",
    "not yet back in service",
    "not back on schedule",
    "not yet back on schedule",
    "not return to service",
    "not returning to service",
    "cannot return to service",
    "not resume service",
    "cannot resume service",
    "not been restored",
    "not yet been restored",
];
const FACILITY_RESTRICTIONS: &[&str] = &[
    "closed",
    "closure",
    "unavailable",
    "out of service",
    "restricted",
    "limited",
    "no overhead loading",
    "no passenger loading",
    "via the car deck",
];
const ACCESSIBILITY_PHRASES: &[&str] = &[
    "accessibility",
    "accessible",
    "ada",
    "elevator",
    "elevators",
    "wheelchair access",
    "accessible access",
];
const PLANNING_PHRASES: &[&str] = &[
    "reservation",
    "reservations",
    "ticketing",
    "ticket",
    "tickets",
    "boarding pass",
    "boarding passes",
    "summer schedule",
    "winter schedule",
    "spring schedule",
    "fall schedule",
    "summer sailing schedule",
    "winter sailing schedule",
    "spring sailing schedule",
    "fall sailing schedule",
    "seasonal schedule",
    "holiday schedule",
    "holiday service",
    "veterans day",
    "new year s day",
    "new years day",
    "christmas day",
    "thanksgiving",
];
const ACCESS_RESTRICTIONS: &[&str] = &[
    "road closure",
    "bridge closure",
    "lane closure",
    "lane closures",
    "loading restriction",
    "loading restrictions",
    "vehicle restrictions",
    "limited passenger capacity",
    "closed to vehicles",
    "closed to vehicle traffic",
];
const ACCESS_SUBJECTS: &[&str] = &[
    "roadway",
    "bike lane",
    "terminal access",
    "vehicle access",
    "vehicle loading",
    "vehicle capacity",
    "section of",
    "intersection work",
    "paving project",
    "construction project",
];
const SERVICE_CHANGE_PHRASES: &[&str] = &[
    "service change",
    "service changes",
    "modified service",
    "modified round trip",
    "reduced service",
    "reduced capacity",
    "limited service",
    "additional service",
    "additional sailing",
    "additional sailings",
    "extra sailing",
    "extra sailings",
    "additional kitsap transit",
    "vessel change",
    "vessel changes",
    "replaces",
    "replaced",
    "to replace",
    "will replace",
    "joins the route",
    "operating schedule",
    "boat schedule",
    "boat service",
    "service outlook",
    "service disruptions expected",
    "potential service disruptions",
];
const GENERIC_SERVICE_PHRASES: &[&str] = &[
    "adjusted schedule",
    "modified schedule",
    "modified sailing schedule",
    "adjusted interisland schedule",
    "schedule adjustment",
    "schedule adjustments",
    "schedule change",
    "schedule changes",
];
const BOAT_COUNT_PHRASES: &[&str] = &[
    "one boat service",
    "1 boat service",
    "two boat service",
    "2 boat service",
    "three boat service",
    "3 boat service",
    "one boat schedule",
    "1 boat schedule",
    "two boat schedule",
    "2 boat schedule",
    "three boat schedule",
    "3 boat schedule",
    "one boat sailing schedule",
    "1 boat sailing schedule",
    "two boat sailing schedule",
    "2 boat sailing schedule",
    "three boat sailing schedule",
    "3 boat sailing schedule",
];
const VESSEL_OUTAGE_PHRASES: &[&str] = &["out of service", "tie up", "ties up"];
const CONTINUING_SERVICE_SUBJECTS: &[&str] = &[
    "route",
    "service",
    "ferry",
    "ferries",
    "vessel",
    "vessels",
    "boat",
    "boats",
    "sailing",
    "sailings",
    "departure",
    "departures",
];
const TEMPORARY_RETURN_PHRASES: &[&str] = &[
    "return to service for",
    "returns to service for",
    "resume service for",
    "resumes service for",
];
const SPECIFIC_CANCELLATION_PHRASES: &[&str] = &[
    "cancels the following",
    "cancel the following",
    "following sailings are canceled",
    "following sailings are cancelled",
    "canceled sailings",
    "cancelled sailings",
    "sailing is canceled",
    "sailing is cancelled",
    "sailing was canceled",
    "sailing was cancelled",
    "sailing has been canceled",
    "sailing has been cancelled",
    "departure is canceled",
    "departure is cancelled",
    "departure was canceled",
    "departure was cancelled",
    "departure has been canceled",
    "departure has been cancelled",
    "departures have been canceled",
    "departures have been cancelled",
    "departures are canceled",
    "departures are cancelled",
    "departures were canceled",
    "departures were cancelled",
    "sailings have been canceled",
    "sailings have been cancelled",
    "sailings were canceled",
    "sailings were cancelled",
    "stop has been canceled",
    "stop has been cancelled",
];

const HISTORICAL_CANCELLATION_PHRASES: &[&str] =
    &["yesterday", "last night", "previously", "during the outage"];

// exclude explicit notices that sailings were not canceled
fn active_impact_words(mut words: String) -> String {
    // remove phrases that specifically clear a cancellation
    for phrase in NO_CANCELLATION_PHRASES.iter().chain(NO_WAIT_PHRASES) {
        // replace only when the literal phrase is present
        if contains_word_phrase(&words, phrase) {
            words = words.replace(&format!(" {phrase} "), " ");
        }
    }
    words
}

// distinguish whole-route shutdowns from loading restrictions
fn mentions_suspension(words: &str) -> bool {
    has_impact_phrase(words, ASSERTED_SUSPENSIONS)
        || has_impact_phrase(words, NOMINAL_SUSPENSIONS)
        || terminal_closure_scope(words) == Some(TerminalClosureScope::Full)
}

// require a facility or passenger-loading subject and its restriction
fn mentions_facility_restriction(words: &str) -> bool {
    (has_impact_phrase(words, AMENITY_PHRASES)
        || has_impact_phrase(words, PASSENGER_LOADING_PHRASES))
        && has_impact_phrase(words, FACILITY_RESTRICTIONS)
}

// recognize the advisory access categories in a whole statement
fn mentions_access(words: &str) -> bool {
    has_impact_phrase(words, ACCESS_RESTRICTIONS) || has_impact_phrase(words, ACCESS_SUBJECTS)
}

// require actionable restrictions before a subsequent participation cue
fn mentions_advisory_restriction(words: &str) -> bool {
    mentions_facility_restriction(words)
        || terminal_closure_scope(words) == Some(TerminalClosureScope::Vehicles)
        || has_impact_phrase(words, ACCESS_RESTRICTIONS)
        || (has_impact_phrase(words, ACCESS_SUBJECTS)
            && has_impact_phrase(words, FACILITY_RESTRICTIONS))
}

// recognize either a stated delay or its accepted heading
fn mentions_delay(words: &str) -> bool {
    has_impact_phrase(words, ASSERTED_DELAYS) || has_impact_phrase(words, NOMINAL_DELAYS)
}

// disregard a nominal closure or cancellation before an invitation
fn asserted_disruption_words(words: String) -> String {
    let length = words.len();
    let preceding = preceding_impact_words(words);
    // a completed assertion still stands before a separate outreach topic
    if preceding.len() == length || has_asserted_disruption(&preceding) {
        preceding
    } else {
        " ".to_owned()
    }
}

// identify a completed impact before an incidental outreach topic
fn has_primary_impact(words: &str) -> bool {
    mentions_advisory_restriction(words)
        || mentions_suspension(words)
        || mentions_specific_cancellation(words)
        || mentions_delay(words)
}

// the first complete advisory or outreach cue determines the primary subject
fn mentions_primary_participation(clauses: &[String]) -> bool {
    // consider each clause in title order
    for clause in clauses {
        if participation_cue_start(clause).is_some() {
            let preceding = preceding_impact_words(clause.clone());
            return !mentions_advisory_restriction(&preceding)
                && !has_asserted_disruption(&preceding);
        }
        // a complete earlier restriction makes later event wording incidental
        if has_primary_impact(clause) {
            return false;
        }
    }
    false
}

// require affirmative evidence of continuing service in this clause
fn mentions_continuing_service(words: &str) -> bool {
    let words: Vec<_> = words.split_ascii_whitespace().collect();
    // a condition in this unit can qualify operation after a schedule phrase
    if words.iter().any(|word| CONDITIONAL_WORDS.contains(word)) {
        return false;
    }
    words.iter().enumerate().any(|(index, subject)| {
        let before = &words[index.saturating_sub(5)..index];
        CONTINUING_SERVICE_SUBJECTS.contains(subject)
            && affirms_service_operation(&words[index + 1..])
            && !has_impact_phrase(&format!(" {} ", before.join(" ")), NEGATION_PHRASES)
    })
}

// recognize completed affirmative operation after a route or vessel subject
fn affirms_service_operation(mut predicate: &[&str]) -> bool {
    const ADVERBS: &[&str] = &["still", "currently", "now"];
    // one provider vessel number can sit between the subject and verb
    if let Some((number, rest)) = predicate.split_first()
        && number.bytes().all(|byte| byte.is_ascii_digit())
    {
        predicate = rest;
    }
    let direct = predicate.strip_prefix(&["will"]).unwrap_or(predicate);
    let direct = strip_operation_word(direct, ADVERBS);
    let direct = direct
        .strip_prefix(&["continue", "to"])
        .or_else(|| direct.strip_prefix(&["continues", "to"]))
        .unwrap_or(direct);
    // accept an affirmative simple operation verb
    if matches!(
        direct.first(),
        Some(&("operate" | "operates" | "sail" | "sails" | "run" | "runs"))
    ) {
        return true;
    }
    let copula = predicate
        .strip_prefix(&["will", "be"])
        .unwrap_or_else(|| strip_operation_word(predicate, &["is", "are"]));
    let progressive = if copula.len() < predicate.len() {
        copula
    } else {
        predicate
            .strip_prefix(&["will", "continue"])
            .unwrap_or_else(|| strip_operation_word(predicate, &["continue", "continues"]))
    };
    // accept progressive operation following a supporting verb
    if progressive.len() < predicate.len()
        && matches!(
            strip_operation_word(progressive, ADVERBS).first(),
            Some(&("operating" | "sailing" | "running"))
        )
    {
        return true;
    }
    // recognize an affirmative route operating on an explicit schedule
    if copula.len() < predicate.len()
        && let Some(schedule) = strip_operation_word(copula, ADVERBS).strip_prefix(&["on"])
    {
        let schedule = strip_operation_word(schedule, &["a", "the"]);
        return BOAT_COUNT_PHRASES.iter().any(|phrase| {
            let count: Vec<_> = phrase.split_ascii_whitespace().collect();
            schedule.starts_with(count.as_slice())
        });
    }
    false
}

// skip one optional word from a finite operation phrase
fn strip_operation_word<'a, 'b>(words: &'a [&'b str], choices: &[&str]) -> &'a [&'b str] {
    words
        .split_first()
        .filter(|(word, _)| choices.contains(word))
        .map_or(words, |(_, after)| after)
}

// exclude cancellations explicitly confined to an earlier outage
fn mentions_current_cancellation(words: &str) -> bool {
    has_cancellation_word(words)
        && (!has_impact_phrase(words, HISTORICAL_CANCELLATION_PHRASES)
            || mentions_current_timed_cancellation(words))
}

// exclude prospective, conditional, and negated trip cancellations
fn mentions_asserted_cancellation(words: &str) -> bool {
    if !mentions_current_cancellation(words) || has_impact_phrase(words, CONDITIONAL_WORDS) {
        return false;
    }
    let tokens: Vec<_> = words.split_ascii_whitespace().collect();
    !(0..tokens.len()).any(|index| {
        let following = match &tokens[index..] {
            ["not" | "never" | "may" | "might" | "could", after @ ..]
            | ["no", "longer", after @ ..] => after,
            _ => return false,
        };
        let following = following.strip_prefix(&["be"]).unwrap_or(following);
        following
            .first()
            .is_some_and(|term| CANCELLATION_ACTIONS.contains(term))
    })
}

// require an asserted trip cancellation to override continuing service
fn mentions_specific_cancellation(words: &str) -> bool {
    let active = active_impact_words(words.to_owned());
    // retrospective or possible statements do not establish a current trip impact
    if !mentions_asserted_cancellation(&active) {
        return false;
    }
    has_impact_phrase(&active, SPECIFIC_CANCELLATION_PHRASES)
        || mentions_timed_passive_cancellation(&active)
        || mentions_current_timed_cancellation(&active)
        || (has_impact_phrase(&active, CANCELLATION_ACTIONS)
            && count_sailing_references(&active) > 0)
}

// count actual trip nouns rather than individual words within a noun
fn count_sailing_references(words: &str) -> usize {
    let tokens: Vec<_> = words.split_ascii_whitespace().collect();
    (0..tokens.len())
        .filter(|&index| trip_noun_remainder(&tokens[index..]).is_some())
        .count()
}

// retain advisory when only one numbered vessel is canceled and others still operate
fn is_vessel_cancellation_scope(text: &str, words: &str) -> bool {
    if count_sailing_references(words) != 1 || mentions_timed_passive_cancellation(words) {
        return false;
    }
    let text = text.to_ascii_lowercase();
    text.match_indices("all").any(|(start, _)| {
        is_word_boundary_at(&text, start)
            && after_vessel_scope_space(&text[start + 3..]).is_some_and(has_numbered_vessel_trips)
    })
}

// recognize a provider vessel number and one optional name before the trip list
fn has_numbered_vessel_trips(text: &str) -> bool {
    let text = text
        .strip_prefix("the")
        .and_then(after_vessel_scope_space)
        .unwrap_or(text);
    let Some(number) = text.strip_prefix('#') else {
        return false;
    };
    let digits = number.bytes().take_while(u8::is_ascii_digit).count();
    // keep the literal vessel marker distinct from a sailing time or count
    if digits == 0 {
        return false;
    }
    let Some(trips) = after_vessel_scope_space(&number[digits..]) else {
        return false;
    };
    if starts_plural_vessel_trips(trips) {
        return true;
    }
    let name = trips
        .bytes()
        .take_while(|byte| byte.is_ascii_alphabetic() || matches!(byte, b'\'' | b'-'))
        .count();
    name > 0
        && trips.as_bytes()[0].is_ascii_alphabetic()
        && after_vessel_scope_space(&trips[name..]).is_some_and(starts_plural_vessel_trips)
}

// require a complete plural trip reference after the vessel identifier
fn starts_plural_vessel_trips(text: &str) -> bool {
    ["sailings", "departures", "roundtrips", "round trips"]
        .iter()
        .any(|phrase| text.starts_with(phrase) && is_word_boundary_at(text, phrase.len()))
}

// consume required raw separation between provider vessel label components
fn after_vessel_scope_space(text: &str) -> Option<&str> {
    let end = consume_ecmascript_whitespace(text, 0);
    (end > 0).then_some(&text[end..])
}

// recognize a passive cancellation of trips identified by time or order
fn mentions_timed_passive_cancellation(words: &str) -> bool {
    let words: Vec<_> = words.split_ascii_whitespace().collect();
    (0..words.len()).any(|index| {
        trip_reference_remainder(&words[index..]).is_some_and(|after| {
            // allow five words between the reference and trip noun
            (0..=5).any(|gap| {
                after
                    .get(gap..)
                    .and_then(trip_noun_remainder)
                    .is_some_and(is_canceled_status)
            })
        })
    })
}

// keep a current timed sailing in a shared cancellation with retrospective sailings
fn mentions_current_timed_cancellation(words: &str) -> bool {
    let words: Vec<_> = words.split_ascii_whitespace().collect();
    (0..words.len()).any(|index| {
        let Some(date) = sailing_date_remainder(&words[index..], false) else {
            return false;
        };
        let Some(mut after) = dated_sailing_subject_remainder(date) else {
            return false;
        };
        // retain other timed sailings and repeated nouns before the shared predicate
        while let ["and" | "or", following @ ..] = after {
            let following = sailing_date_remainder(following, true).unwrap_or(following);
            let Some(remainder) = dated_sailing_subject_remainder(following) else {
                return false;
            };
            after = remainder;
        }
        is_canceled_status(after)
    })
}

// recognize a dated trip by its clock, noun, or both
fn dated_sailing_subject_remainder<'a, 'b>(words: &'a [&'b str]) -> Option<&'a [&'b str]> {
    let words = words.strip_prefix(&["the"]).unwrap_or(words);
    sailing_time_remainder(words)
        .map(|after| trip_noun_remainder(after).unwrap_or(after))
        .or_else(|| trip_noun_remainder(words))
}

// consume a current date or an allowed historical date and possessive marker
fn sailing_date_remainder<'a, 'b>(
    words: &'a [&'b str],
    allow_historical: bool,
) -> Option<&'a [&'b str]> {
    let remainder = match words {
        ["today" | "tonight" | "tomorrow", tail @ ..]
        | ["this", "morning" | "afternoon" | "evening", tail @ ..] => tail,
        ["yesterday" | "previously", tail @ ..] | ["last", "night", tail @ ..]
            if allow_historical =>
        {
            tail
        }
        _ => return None,
    };
    Some(strip_operation_word(remainder, &["s"]))
}

// consume one ordinal, compact time, or hour and minute pair
fn trip_reference_remainder<'a, 'b>(words: &'a [&'b str]) -> Option<&'a [&'b str]> {
    let (&first, rest) = words.split_first()?;
    // a named trip order is a specific reference without a clock
    if matches!(first, "first" | "last" | "final") {
        return Some(rest);
    }
    sailing_time_remainder(words)
}

// recognize the source clock spellings after punctuation normalization
fn sailing_time_remainder<'a, 'b>(words: &'a [&'b str]) -> Option<&'a [&'b str]> {
    let (&first, rest) = words.split_first()?;
    let digits = first.bytes().take_while(u8::is_ascii_digit).count();
    // a compact time has three or four digits and an optional meridiem
    if (3..=4).contains(&digits) {
        return match &first[digits..] {
            "" => Some(strip_operation_word(rest, &["am", "pm"])),
            "am" | "pm" => Some(rest),
            _ => None,
        };
    }
    // short clock references require a meridiem or a valid minute token
    if !(1..=2).contains(&digits) {
        return None;
    }
    let hour_suffix = &first[digits..];
    // accept hour-only spellings such as 4pm or 4 p m
    if let Some(after) = sailing_meridiem_remainder(hour_suffix, rest) {
        return Some(after);
    }
    if !hour_suffix.is_empty() {
        return None;
    }
    let (&minutes, after) = rest.split_first()?;
    let [b'0'..=b'5', b'0'..=b'9', ..] = minutes.as_bytes() else {
        return None;
    };
    let minute_suffix = &minutes[2..];
    sailing_meridiem_remainder(minute_suffix, after)
        .or_else(|| minute_suffix.is_empty().then_some(after))
}

// match an attached or separated meridiem after a clock component
fn sailing_meridiem_remainder<'a, 'b>(suffix: &str, words: &'a [&'b str]) -> Option<&'a [&'b str]> {
    match (suffix, words) {
        ("", ["a" | "p", "m", tail @ ..]) | ("a" | "p", ["m", tail @ ..]) => Some(tail),
        ("", ["am" | "pm", tail @ ..]) => Some(tail),
        ("am" | "pm", _) => Some(words),
        _ => None,
    }
}

// classify the title before looking for clarifying details
fn bulletin_level(title: &str, body_text: &str, body_html: &str) -> WsfBulletinLevel {
    let words = impact_words(title);
    let clauses: Vec<_> = impact_units(title).map(impact_words).collect();
    let asserted: Vec<_> = clauses
        .iter()
        .cloned()
        .map(preceding_impact_words)
        .collect();
    let amenities = has_impact_phrase(&words, AMENITY_PHRASES);
    let access = mentions_access(&words);
    let passenger_loading = has_impact_phrase(&words, PASSENGER_LOADING_PHRASES);
    let accessibility = has_impact_phrase(&words, ACCESSIBILITY_PHRASES);
    let event = has_impact_phrase(&words, EVENT_PHRASES);
    let participation = mentions_primary_participation(&clauses);
    let waits: Vec<_> = wait_impacts(title).collect();
    let non_vehicle_wait = waits.iter().any(|wait| wait.current_other_queue());
    let planning = has_impact_phrase(&words, PLANNING_PHRASES);
    // keep active disruptions in mixed titles
    if clauses.iter().any(|clause| {
        let active = active_impact_words(asserted_disruption_words(clause.clone()));
        let sailing_cancellation = mentions_current_cancellation(&active)
            && ((!participation && !event && !planning)
                || has_impact_phrase(
                    &active,
                    &[
                        "sailing",
                        "sailings",
                        "departure",
                        "departures",
                        "roundtrip",
                        "round trip",
                    ],
                ));
        sailing_cancellation || mentions_suspension(&active) || mentions_delay(&active)
    }) {
        return WsfBulletinLevel::High;
    }
    // keep current vehicle queues above related ticket notices
    if waits.iter().any(|wait| wait.current_vehicle_queue()) {
        return WsfBulletinLevel::High;
    }
    let boat_count = has_impact_phrase(&words, BOAT_COUNT_PHRASES);
    let partial_service = has_impact_phrase(
        &words,
        &[
            "one boat service",
            "1 boat service",
            "reduced service",
            "limited service",
            "reduced capacity",
            "reduced passenger capacity",
        ],
    );
    let temporary_return = has_impact_phrase(&words, TEMPORARY_RETURN_PHRASES)
        && has_impact_phrase(
            &words,
            &["roundtrip", "roundtrips", "round trip", "round trips"],
        );
    let reassignment =
        has_impact_phrase(&words, &["move to"]) && has_impact_phrase(&words, &["position"]);
    let still_out = clauses.iter().any(|clause| {
        has_impact_phrase(clause, UNRESTORED_PHRASES) || negates_impact(clause, RESTORED_PHRASES)
    });
    let loading_restricted = passenger_loading
        && has_impact_phrase(
            &words,
            &[
                "unavailable",
                "out of service",
                "no overhead loading",
                "no passenger loading",
                "via the car deck",
            ],
        );
    let facility_restricted = asserted
        .iter()
        .any(|clause| mentions_facility_restriction(clause));
    let vehicle_closure = asserted
        .iter()
        .any(|clause| terminal_closure_scope(clause) == Some(TerminalClosureScope::Vehicles));
    let restoration = has_impact_phrase(&words, RESTORED_PHRASES)
        || has_impact_phrase(&words, NO_CANCELLATION_PHRASES)
        || has_impact_phrase(&words, NO_WAIT_PHRASES)
        || (boat_count && has_impact_phrase(&words, &["returns to", "return to"]))
        || clauses.iter().any(|clause| queue_has_cleared(clause));
    // hide recovered service without an ongoing change
    if restoration
        && !still_out
        && !loading_restricted
        && !facility_restricted
        && !non_vehicle_wait
        && !vehicle_closure
        && !partial_service
        && !temporary_return
        && !reassignment
    {
        return WsfBulletinLevel::Low;
    }
    // keep participation notices hidden when they only mention travel topics
    if participation {
        return WsfBulletinLevel::Low;
    }
    // show actionable restrictions and nonvehicle waits despite incidental labels
    if access || vehicle_closure || facility_restricted || non_vehicle_wait {
        return WsfBulletinLevel::Info;
    }
    // hide event notices without an actionable restriction
    if event {
        return WsfBulletinLevel::Low;
    }
    // a clear service change takes precedence over body context
    if boat_count
        || partial_service
        || reassignment
        || temporary_return
        || has_impact_phrase(&words, SERVICE_CHANGE_PHRASES)
    {
        return WsfBulletinLevel::Info;
    }
    // show passenger loading and facilities with ada labels
    if passenger_loading || amenities {
        return WsfBulletinLevel::Info;
    }
    // hide other accessibility notices
    if accessibility {
        return WsfBulletinLevel::Low;
    }
    // show planning notices as advisories
    if planning {
        return WsfBulletinLevel::Info;
    }
    let generic_update = has_impact_phrase(&words, GENERIC_SERVICE_PHRASES);
    let service_summary = has_impact_phrase(&words, &["service update"]);
    let vessel_outage = has_impact_phrase(&words, VESSEL_OUTAGE_PHRASES);
    // use the body only to clarify a vague service title
    if generic_update || vessel_outage || service_summary {
        let detail_text = impact_body_text(body_text, body_html);
        let details: Vec<_> = impact_units(&detail_text).collect();
        let continues = details.iter().any(|clause| {
            mentions_continuing_service(&preceding_impact_words(impact_words(clause)))
        });
        // keep independently canceled sailings or shutdowns high priority
        if details.iter().any(|clause| {
            let active = active_impact_words(asserted_disruption_words(impact_words(clause)));
            mentions_suspension(&active)
                || (mentions_specific_cancellation(&active)
                    && !(continues && is_vessel_cancellation_scope(clause, &active)))
                || ((service_summary || (vessel_outage && !continues))
                    && mentions_asserted_cancellation(&active))
        }) {
            return WsfBulletinLevel::High;
        }
        // downgrade a stated change or confirmed continuing service
        if generic_update || continues {
            return WsfBulletinLevel::Info;
        }
    }
    // confirm an abbreviated return to service in the body
    if !still_out
        && has_impact_phrase(&words, &["to service with"])
        && has_impact_phrase(
            &impact_words(&impact_body_text(body_text, body_html)),
            &["return to service with"],
        )
    {
        return WsfBulletinLevel::Low;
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

/// Identify the four line terminators excluded by JavaScript dot without dotAll.
const fn is_js_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Match a recognized source route and return its capture plus full prefix end.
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
    let route = &input[..capture_end];
    // admit known terminal aliases and the provider's global label
    if !route.eq_ignore_ascii_case("all")
        && !route
            .split('/')
            .any(|alias| WsfTerminalStaticAuthority.has_alias(alias))
    {
        return None;
    }
    let end = consume_ecmascript_whitespace(input, hyphen + 1);
    Some((route, end))
}

/// Match the optional second anchored provider type prefix.
fn type_match_end(input: &str) -> Option<usize> {
    let word_end = input
        .as_bytes()
        .iter()
        .take_while(|byte| is_ascii_word(**byte))
        .count();
    // ordinary hyphenated words belong to the title
    if !matches!(
        input[..word_end].to_ascii_lowercase().as_str(),
        "alert" | "correction" | "update"
    ) {
        return None;
    }
    let hyphen = consume_ecmascript_whitespace(input, word_end);
    // a literal ASCII hyphen must follow the optional whitespace
    if input.as_bytes().get(hyphen) != Some(&b'-') {
        return None;
    }
    Some(consume_ecmascript_whitespace(input, hyphen + 1))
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
