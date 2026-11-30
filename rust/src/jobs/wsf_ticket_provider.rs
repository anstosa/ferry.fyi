//! Preserve Wave2Go lookup semantics over explicit response transports.
//!
//! This module deliberately performs no network or subprocess work itself.
//! Explicit fixture and runtime ports share the same challenge-refusal and session semantics.

#[path = "../../spikes/js_string_number.rs"]
mod js_string_number;

use crate::{
    api::ticket_lookup_service::TicketProviderFailure, contract::generated_tickets::Ticket,
};

pub const WAVE2GO_LANDING_URL: &str = "https://wave2go.wsdot.com/webstore/landingPage?cg=21&c=76";
pub const WAVE2GO_TICKET_URL_PREFIX: &str =
    "https://wave2go.wsdot.com/webstore/account/ticketLookup.aspx?VisualID=";
pub const WAVE2GO_ACCEPT: &str =
    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8";
pub const WAVE2GO_ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";
pub const WAVE2GO_TIMEOUT_SECONDS: u16 = 20;
pub const WAVE2GO_MAX_COOKIE_BYTES: usize = 64 * 1024;
pub const WAVE2GO_MAX_LOOKUP_ID_BYTES: usize = 8 * 1024;
pub const WAVE2GO_MAX_USER_AGENT_BYTES: usize = 1024;

const LANDING_ERROR: &str = "Wave2Go landing page returned an error";
const LANDING_COOKIE_ERROR: &str = "Wave2Go landing page returned no cookie";
const LOOKUP_ERROR: &str = "Wave2Go ticket lookup returned an error";
const CHALLENGE_ERROR: &str = "Wave2Go ticket lookup is behind an anti-bot challenge";
const TRANSPORT_ERROR: &str = "Wave2Go curl request failed";

/// Name the only two requests admitted by the source lookup flow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTicketRequestKind {
    Landing,
    Ticket,
}

/// Carry closed request metadata without selecting or invoking a transport.
#[derive(Clone, Eq, PartialEq)]
pub struct WsfTicketRequest {
    kind: WsfTicketRequestKind,
    url: String,
    user_agent: String,
    cookie: Option<String>,
}

impl WsfTicketRequest {
    /// Return the fixed request kind.
    pub const fn kind(&self) -> WsfTicketRequestKind {
        self.kind
    }

    /// Return the exact source GET method.
    pub const fn method(&self) -> &'static str {
        "GET"
    }

    /// Return the already-built source URL to the selected transport boundary.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Return the exact response media preference.
    pub const fn accept(&self) -> &'static str {
        WAVE2GO_ACCEPT
    }

    /// Return the exact language preference.
    pub const fn accept_language(&self) -> &'static str {
        WAVE2GO_ACCEPT_LANGUAGE
    }

    /// Return the caller-selected truthful product identity without modifying it.
    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    /// Return the source timeout in whole seconds.
    pub const fn timeout_seconds(&self) -> u16 {
        WAVE2GO_TIMEOUT_SECONDS
    }

    /// Preserve the source redirect-following policy.
    pub const fn follows_redirects(&self) -> bool {
        true
    }

    /// Return the session cookie only for a ticket request.
    pub fn cookie(&self) -> Option<&str> {
        self.cookie.as_deref()
    }

    /// Return the fixed landing referer only for a ticket request.
    pub const fn referer(&self) -> Option<&'static str> {
        // only ticket requests carry the source referer
        match self.kind {
            WsfTicketRequestKind::Landing => None,
            WsfTicketRequestKind::Ticket => Some(WAVE2GO_LANDING_URL),
        }
    }

    /// Construct the fixed landing request.
    fn landing(user_agent: &str) -> Self {
        Self {
            kind: WsfTicketRequestKind::Landing,
            url: WAVE2GO_LANDING_URL.to_owned(),
            user_agent: user_agent.to_owned(),
            cookie: None,
        }
    }

    /// Construct one canonical ticket request from an already-normalized lookup ID.
    fn ticket(lookup_id: &str, user_agent: &str, cookie: &str) -> Self {
        let encoded = encode_uri_component(lookup_id);
        let mut url = String::with_capacity(WAVE2GO_TICKET_URL_PREFIX.len() + encoded.len());
        url.push_str(WAVE2GO_TICKET_URL_PREFIX);
        url.push_str(&encoded);
        Self {
            kind: WsfTicketRequestKind::Ticket,
            url,
            user_agent: user_agent.to_owned(),
            cookie: Some(cookie.to_owned()),
        }
    }
}

/// hold one response from the closed ticket request boundary
pub struct WsfTicketResponse {
    pub body: String,
    pub headers: String,
    pub status: u16,
}

/// preserve the existing inert fixture response contract
pub type WsfTicketFixtureResponse = WsfTicketResponse;

/// distinguish the source transport failures without exposing private process details
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTicketTransportError {
    RequestFailed,
    StatusMissing,
    StatusInvalid,
    CleanupFailed,
}

/// supply one response through the explicit request transport
pub trait WsfTicketTransport {
    /// return the result of a closed request
    fn request(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketResponse, WsfTicketTransportError>;
}

/// Supply scripted response values without granting network or subprocess capabilities.
pub trait WsfTicketFixtureSource {
    type Error;

    /// Return the next inert response while optionally recording typed request metadata.
    fn respond(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketFixtureResponse, Self::Error>;
}

/// adapt the original fixture port without manufacturing a runtime transport
struct FixtureTransport<'a, F>(&'a mut F);

impl<F: WsfTicketFixtureSource> WsfTicketTransport for FixtureTransport<'_, F> {
    /// map an inert fixture refusal to the original transport error
    fn request(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketResponse, WsfTicketTransportError> {
        self.0
            .respond(request)
            .map_err(|_| WsfTicketTransportError::RequestFailed)
    }
}

/// Preserve one descendant span after the caller's fixed `#TicketLookup span` query.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfTicketSpan {
    pub data_text: Option<String>,
    pub text_content: String,
}

/// Project an already-received document and source-local Luxon date without choosing a parser.
pub trait WsfTicketProjection {
    type Error;

    /// Return absence for no `#TicketLookup`, otherwise its descendant spans in tree order.
    fn ticket_lookup_spans(
        &mut self,
        html: &str,
    ) -> Result<Option<Vec<WsfTicketSpan>>, Self::Error>;

    /// Project exact nonempty `LLLL d, yyyy` text through the source-local Luxon authority.
    fn expiration_millis(&mut self, text: &str) -> Result<f64, Self::Error>;
}

#[derive(Clone)]
struct WsfTicketSession {
    cookie: String,
    user_agent: String,
}

/// Own the source process-local cookie cache and pure lookup sequencing.
#[derive(Default)]
pub struct WsfTicketProvider {
    session: Option<WsfTicketSession>,
}

impl WsfTicketProvider {
    /// Construct an empty source session owner.
    pub const fn new() -> Self {
        Self { session: None }
    }

    /// Resolve one canonical lookup ID through explicit inert response and projection ports.
    pub fn fetch_ticket<F: WsfTicketFixtureSource, P: WsfTicketProjection>(
        &mut self,
        lookup_id: &str,
        user_agent: &str,
        fixtures: &mut F,
        projection: &mut P,
    ) -> Result<Option<Ticket>, TicketProviderFailure> {
        self.fetch_ticket_transport(
            lookup_id,
            user_agent,
            &mut FixtureTransport(fixtures),
            projection,
        )
    }

    /// resolve one lookup through the explicitly supplied transport and projection
    pub fn fetch_ticket_transport<T: WsfTicketTransport, P: WsfTicketProjection>(
        &mut self,
        lookup_id: &str,
        user_agent: &str,
        transport: &mut T,
        projection: &mut P,
    ) -> Result<Option<Ticket>, TicketProviderFailure> {
        // reject values outside the closed request metadata budget before retaining state
        if lookup_id.len() > WAVE2GO_MAX_LOOKUP_ID_BYTES
            || user_agent.len() > WAVE2GO_MAX_USER_AGENT_BYTES
        {
            return Err(TicketProviderFailure::Other);
        }
        let cookie = self.cookie(user_agent, transport)?;
        let mut response = transport_response(
            transport,
            WsfTicketRequest::ticket(lookup_id, user_agent, &cookie),
        )?;
        // only the first unauthorized response invalidates and refreshes the cached session
        if matches!(response.status, 401 | 403) && self.session.is_some() {
            self.session = None;
            let refreshed_cookie = self.cookie(user_agent, transport)?;
            response = transport_response(
                transport,
                WsfTicketRequest::ticket(lookup_id, user_agent, &refreshed_cookie),
            )?;
        }
        // source status handling precedes challenge inspection after the optional retry
        if !(200..300).contains(&response.status) {
            return Err(unavailable(LOOKUP_ERROR, Some(response.status)));
        }
        // only a successful ticket document can be classified as an anti-bot challenge
        if is_challenge_page(&response.body) {
            return Err(unavailable(CHALLENGE_ERROR, Some(response.status)));
        }
        project_ticket(&response.body, projection)
    }

    /// Reuse only a cookie obtained under the exact same caller-selected user agent.
    fn cookie<T: WsfTicketTransport>(
        &mut self,
        user_agent: &str,
        transport: &mut T,
    ) -> Result<String, TicketProviderFailure> {
        // exact user-agent identity owns cookie reuse
        if let Some(session) = self
            .session
            .as_ref()
            .filter(|session| session.user_agent == user_agent)
        {
            return Ok(session.cookie.clone());
        }
        self.session = None;
        let response = transport_response(transport, WsfTicketRequest::landing(user_agent))?;
        // source landing status is terminal before cookie extraction or ticket-page inspection
        if !(200..300).contains(&response.status) {
            return Err(unavailable(LANDING_ERROR, Some(response.status)));
        }
        let cookie = cookie_header(&response.headers).map_err(|()| TicketProviderFailure::Other)?;
        // the source requires at least one set-cookie pair
        if cookie.is_empty() {
            return Err(unavailable(LANDING_COOKIE_ERROR, None));
        }
        self.session = Some(WsfTicketSession {
            cookie: cookie.clone(),
            user_agent: user_agent.to_owned(),
        });
        Ok(cookie)
    }
}

/// preserve the source-specific error categories and cleanup failure
fn transport_response<T: WsfTicketTransport>(
    transport: &mut T,
    request: WsfTicketRequest,
) -> Result<WsfTicketResponse, TicketProviderFailure> {
    transport.request(request).map_err(|error| {
        // only source-classified transport errors permit stale recovery
        match error {
            WsfTicketTransportError::RequestFailed => unavailable(TRANSPORT_ERROR, None),
            WsfTicketTransportError::StatusMissing => {
                unavailable("Wave2Go curl status was missing", None)
            }
            WsfTicketTransportError::StatusInvalid => {
                unavailable("Wave2Go curl status was invalid", None)
            }
            WsfTicketTransportError::CleanupFailed => TicketProviderFailure::Other,
        }
    })
}

/// Build one sanitized source unavailability result.
fn unavailable(message: &str, status: Option<u16>) -> TicketProviderFailure {
    TicketProviderFailure::Unavailable {
        message: message.to_owned(),
        status: status.map(f64::from),
    }
}

/// Extract every first set-cookie segment in response-header order under the session budget.
fn cookie_header(headers: &str) -> Result<String, ()> {
    let mut output = String::new();
    // append recognized cookie pairs without retaining a response-sized intermediate list
    for pair in headers.split('\n').filter_map(cookie_pair) {
        let separator = usize::from(!output.is_empty()) * 2;
        // fail closed before the one retained session can exceed its byte budget
        if pair.len() + separator > WAVE2GO_MAX_COOKIE_BYTES - output.len() {
            return Err(());
        }
        // separate later cookie pairs exactly like array join
        if separator != 0 {
            output.push_str("; ");
        }
        output.push_str(pair);
    }
    Ok(output)
}

/// Match the source's case-insensitive anchored set-cookie expression.
fn cookie_pair(line: &str) -> Option<&str> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let name = line.get(.."set-cookie:".len())?;
    let remainder = line.get("set-cookie:".len()..)?;
    // only the exact header name participates in cookie collection
    if !name.eq_ignore_ascii_case("set-cookie:") {
        return None;
    }
    let candidate = remainder.split(';').next()?;
    // the source regular expression requires a nonempty pre-semicolon capture
    if candidate.is_empty() {
        return None;
    }
    let trimmed = candidate.trim_start_matches(js_string_number::is_space);
    // regex whitespace greediness backtracks one scalar for an all-whitespace capture
    if trimmed.is_empty() {
        return candidate
            .char_indices()
            .next_back()
            .map(|(index, _)| &candidate[index..]);
    }
    Some(trimmed)
}

/// Recognize only the three current source challenge signatures, case-insensitively.
fn is_challenge_page(html: &str) -> bool {
    [
        b"Just a moment".as_slice(),
        b"challenges.cloudflare.com".as_slice(),
        b"cf-browser-verification".as_slice(),
    ]
    .into_iter()
    .any(|needle| contains_ascii_case_insensitive(html.as_bytes(), needle))
}

/// Search an ASCII literal without allocating or normalizing response content.
fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

#[derive(Default)]
struct TicketFields {
    description: Option<String>,
    expiration_date: Option<String>,
    id: Option<String>,
    name: Option<String>,
    plu: Option<String>,
    price: Option<String>,
    status: Option<String>,
    uses_remaining: Option<String>,
}

/// Apply source tree order, duplicate replacement, date projection, and finite guards.
fn project_ticket<P: WsfTicketProjection>(
    html: &str,
    projection: &mut P,
) -> Result<Option<Ticket>, TicketProviderFailure> {
    let spans = projection
        .ticket_lookup_spans(html)
        .map_err(|_| TicketProviderFailure::Other)?;
    // a missing lookup element and an element with no spans are both absent tickets
    let Some(spans) = spans.filter(|spans| !spans.is_empty()) else {
        return Ok(None);
    };
    let mut fields = TicketFields::default();
    // each recognized later span replaces the previous field value
    for span in spans {
        let Some(key) = span.data_text.as_deref() else {
            continue;
        };
        // preserve exact case-sensitive source data-text mapping
        match key {
            "Description" => fields.description = Some(span.text_content),
            "ExpirationDate" => fields.expiration_date = Some(span.text_content),
            "VisualId" => fields.id = Some(span.text_content),
            "ItemName" => fields.name = Some(span.text_content),
            "Plu" => fields.plu = Some(span.text_content),
            "Price" => fields.price = Some(span.text_content),
            "Status" => fields.status = Some(span.text_content),
            "TotalRemainingUses" => fields.uses_remaining = Some(span.text_content),
            _ => {}
        }
    }
    let expiration_date = match fields.expiration_date.as_deref() {
        // absent and empty date text both produce an omitted field
        None | Some("") => None,
        Some(value) => Some(
            projection
                .expiration_millis(value)
                .map_err(|_| TicketProviderFailure::Other)?,
        ),
    };
    let uses_remaining = fields
        .uses_remaining
        .as_deref()
        .map(|value| {
            // source Number never throws, so a host projection fault is an invalid number
            js_string_number::coerce(value, value.len()).unwrap_or(f64::NAN)
        })
        .unwrap_or(f64::NAN);
    let id = fields.id.unwrap_or_default();
    let status = fields.status.unwrap_or_default();
    // required strings and every derived numeric field fail closed
    if id.is_empty()
        || status.is_empty()
        || expiration_date.is_some_and(|value| !value.is_finite())
        || !uses_remaining.is_finite()
    {
        return Ok(None);
    }
    Ok(Some(Ticket {
        description: fields.description.unwrap_or_default(),
        expiration_date,
        id,
        name: fields.name.unwrap_or_default(),
        plu: fields.plu.unwrap_or_default(),
        price: fields.price.unwrap_or_default(),
        status,
        uses_remaining,
        source_updated_at: None,
    }))
}

/// Encode the canonical lookup ID with the exact encodeURIComponent safe set.
fn encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut output = String::with_capacity(value.len());
    // encode each UTF-8 byte not admitted by encodeURIComponent
    for byte in value.bytes() {
        // preserve only the source's literal safe bytes
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            output.push(char::from(byte));
        } else {
            output.push('%');
            output.push(char::from(HEX[usize::from(byte >> 4)]));
            output.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    output
}

#[cfg(test)]
#[path = "wsf_ticket_provider_tests.rs"]
mod tests;
