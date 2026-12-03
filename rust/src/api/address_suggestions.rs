//! anonymous address-suggestion request, admission, and provider boundary

extern crate alloc;

use alloc::string::String;

use crate::contract::WsfStatus;

#[path = "generated_address_suggestions.rs"]
mod generated;

pub use generated::{
    ADDRESS_SUGGESTIONS_SCHEMA_SHA256, ADDRESS_SUGGESTIONS_SOURCE_SHA256, AddressSuggestion,
    AddressSuggestionsResponse,
};

/// structured body state before exact request validation
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AddressSuggestionInputCandidate {
    pub has_unknown_keys: bool,
    pub input: Option<String>,
    pub is_object: bool,
    pub key_count: usize,
}

/// parse and normalize one bounded body-only provider query
pub fn parse_address_suggestion_input(candidate: &AddressSuggestionInputCandidate) -> Option<&str> {
    // constrain the body to one exact ephemeral text field
    if !candidate.is_object || candidate.key_count != 1 || candidate.has_unknown_keys {
        return None;
    }
    let input = candidate.input.as_deref()?;
    let trimmed = trim_ecmascript_whitespace(input);
    // preserve javascript utf-16 length and control-byte validation
    if trimmed.encode_utf16().count() < 3
        || input.encode_utf16().count() > 200
        || input.chars().any(|character| {
            let code = u32::from(character);
            code < 32 || code == 127
        })
    {
        return None;
    }
    Some(trimmed)
}

/// trim exactly the whitespace set used by ecmascript String.trim
fn trim_ecmascript_whitespace(value: &str) -> &str {
    value.trim_matches(is_ecmascript_whitespace)
}

/// identify one ecmascript whitespace or line-terminator code point
fn is_ecmascript_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'
            ..='\u{000D}'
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

/// daily limiter result before route validation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressSuggestionDailyAdmission {
    Admitted,
    Limited,
    Failed,
}

/// exact fixed errors owned by the route and shared error handler
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressSuggestionErrorBody {
    InternalError,
    InvalidRequest,
}

impl AddressSuggestionErrorBody {
    /// return the exact public error field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::InvalidRequest => "invalid_request",
        }
    }
}

/// canonical provider response or fixed api error body
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressSuggestionResponseBody {
    Error(AddressSuggestionErrorBody),
    Suggestions(AddressSuggestionsResponse),
}

/// preserve current route and shared error-handler envelope ordering
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressSuggestionApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: AddressSuggestionResponseBody,
    },
    ErrorHandler {
        body: AddressSuggestionResponseBody,
        wsf_status: WsfStatus,
    },
}

/// privacy and no-store metadata applied before every downstream boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AddressSuggestionResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: &'static str,
}

/// one transport-neutral address-suggestion response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AddressSuggestionResponse {
    pub envelope: AddressSuggestionApiEnvelope,
    pub metadata: AddressSuggestionResponseMetadata,
}

/// first route decision after daily admission and validation
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressSuggestionRequestDecision {
    CheckProcessAdmission(String),
    Respond(AddressSuggestionResponse),
}

/// preserve the eager-status compatibility entry used by decision parity callers
pub fn begin_post_address_suggestions(
    candidate: &AddressSuggestionInputCandidate,
    daily_admission: AddressSuggestionDailyAdmission,
    wsf_status: WsfStatus,
) -> AddressSuggestionRequestDecision {
    begin_post_address_suggestions_with_status(candidate, daily_admission, || wsf_status)
}

/// preserve daily admission while sampling WSF status only at a terminal send
pub fn begin_post_address_suggestions_with_status(
    candidate: &AddressSuggestionInputCandidate,
    daily_admission: AddressSuggestionDailyAdmission,
    mut wsf_status: impl FnMut() -> WsfStatus,
) -> AddressSuggestionRequestDecision {
    // daily admission short-circuits before body validation
    if let Some(response) =
        begin_address_suggestion_daily_admission_with_status(daily_admission, &mut wsf_status)
    {
        return AddressSuggestionRequestDecision::Respond(response);
    }
    // admitted requests validate before process-local provider admission
    match parse_address_suggestion_input(candidate) {
        Some(input) => AddressSuggestionRequestDecision::CheckProcessAdmission(input.into()),
        None => AddressSuggestionRequestDecision::Respond(invalid_response(wsf_status())),
    }
}

/// apply only the daily limiter before any address body projection or validation
pub fn begin_address_suggestion_daily_admission_with_status(
    daily_admission: AddressSuggestionDailyAdmission,
    mut wsf_status: impl FnMut() -> WsfStatus,
) -> Option<AddressSuggestionResponse> {
    // admitted calls continue without sampling mutable status
    match daily_admission {
        AddressSuggestionDailyAdmission::Admitted => None,
        AddressSuggestionDailyAdmission::Limited => Some(unavailable_response(429, wsf_status())),
        AddressSuggestionDailyAdmission::Failed => Some(failed_response(wsf_status())),
    }
}

/// synchronous process-wide provider budget result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressSuggestionProcessAdmission {
    Admitted,
    Limited,
    Failed,
}

/// second route decision before an injected provider effect
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressSuggestionProcessDecision {
    QueryProvider(String),
    Respond(AddressSuggestionResponse),
}

/// preserve the eager-status compatibility entry used by decision parity callers
pub fn complete_address_suggestion_process_admission(
    input: String,
    admission: AddressSuggestionProcessAdmission,
    wsf_status: WsfStatus,
) -> AddressSuggestionProcessDecision {
    complete_address_suggestion_process_admission_with_status(input, admission, || wsf_status)
}

/// preserve process admission while deferring WSF status until a response exists
pub fn complete_address_suggestion_process_admission_with_status(
    input: String,
    admission: AddressSuggestionProcessAdmission,
    mut wsf_status: impl FnMut() -> WsfStatus,
) -> AddressSuggestionProcessDecision {
    match admission {
        AddressSuggestionProcessAdmission::Admitted => {
            AddressSuggestionProcessDecision::QueryProvider(input)
        }
        AddressSuggestionProcessAdmission::Limited => {
            AddressSuggestionProcessDecision::Respond(unavailable_response(429, wsf_status()))
        }
        AddressSuggestionProcessAdmission::Failed => {
            AddressSuggestionProcessDecision::Respond(failed_response(wsf_status()))
        }
    }
}

/// completed sanitized provider response or one unexpected rejected effect
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AddressSuggestionProviderOutcome {
    Completed(AddressSuggestionsResponse),
    Failed,
}

/// preserve the eager-status compatibility entry used by decision parity callers
pub fn complete_post_address_suggestions(
    outcome: AddressSuggestionProviderOutcome,
    wsf_status: WsfStatus,
) -> AddressSuggestionResponse {
    complete_post_address_suggestions_with_status(outcome, || wsf_status)
}

/// sample WSF status after the provider effect reaches its terminal outcome
pub fn complete_post_address_suggestions_with_status(
    outcome: AddressSuggestionProviderOutcome,
    mut wsf_status: impl FnMut() -> WsfStatus,
) -> AddressSuggestionResponse {
    match outcome {
        AddressSuggestionProviderOutcome::Completed(response) => AddressSuggestionResponse {
            envelope: AddressSuggestionApiEnvelope::Route {
                wsf_status: wsf_status(),
                body: AddressSuggestionResponseBody::Suggestions(response),
            },
            metadata: metadata(200),
        },
        AddressSuggestionProviderOutcome::Failed => failed_response(wsf_status()),
    }
}

/// construct the neutral daily or process quota response
fn unavailable_response(status: u16, wsf_status: WsfStatus) -> AddressSuggestionResponse {
    AddressSuggestionResponse {
        envelope: AddressSuggestionApiEnvelope::Route {
            wsf_status,
            body: AddressSuggestionResponseBody::Suggestions(AddressSuggestionsResponse {
                available: false,
                suggestions: alloc::vec::Vec::new(),
            }),
        },
        metadata: metadata(status),
    }
}

/// construct the fixed malformed-body response
fn invalid_response(wsf_status: WsfStatus) -> AddressSuggestionResponse {
    AddressSuggestionResponse {
        envelope: AddressSuggestionApiEnvelope::Route {
            wsf_status,
            body: AddressSuggestionResponseBody::Error(AddressSuggestionErrorBody::InvalidRequest),
        },
        metadata: metadata(400),
    }
}

/// hide rejected limiter or provider effects behind the shared error handler
fn failed_response(wsf_status: WsfStatus) -> AddressSuggestionResponse {
    AddressSuggestionResponse {
        envelope: AddressSuggestionApiEnvelope::ErrorHandler {
            body: AddressSuggestionResponseBody::Error(AddressSuggestionErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500),
    }
}

/// bind explicit privacy headers and outer live-api cache headers
const fn metadata(status: u16) -> AddressSuggestionResponseMetadata {
    AddressSuggestionResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag: "noindex, noarchive",
    }
}
