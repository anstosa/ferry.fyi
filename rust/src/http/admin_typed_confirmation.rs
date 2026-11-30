//! owner-first typed confirmation with trusted targets and a timing-safe comparison port

extern crate alloc;

use alloc::{string::String, vec::Vec};

use super::application_auth::AuthorizedUser;
use super::application_owner::{
    OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

#[path = "admin_confirmation_normalization.rs"]
mod normalization;

use normalization::normalize_confirmation_ascii;

pub use crate::contract::generated_admin::{
    ADMIN_CONFIRMATION_ACTIONS, ADMIN_SCHEMA_SHA256, ADMIN_SOURCE_SHA256, AdminConfirmationAction,
};

const MAX_CONFIRMATION_UTF16: usize = 300;

/// ordered JSON values sufficient to remove only the secret phrase
#[derive(PartialEq)]
pub enum AdminConfirmationJsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<AdminConfirmationJsonValue>),
    Object(Vec<(String, AdminConfirmationJsonValue)>),
}

/// parsed request body before the confirmation middleware
#[derive(PartialEq)]
pub enum AdminTypedConfirmationBody {
    Object(Vec<(String, AdminConfirmationJsonValue)>),
    Other,
}

/// exact trusted metadata retained after phrase removal
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedAdminConfirmation {
    action: AdminConfirmationAction,
    target: String,
}

impl VerifiedAdminConfirmation {
    /// Return the allowlisted route action verified by middleware.
    pub const fn action(&self) -> AdminConfirmationAction {
        self.action
    }

    /// Return the trusted route target rather than the client field.
    pub fn target(&self) -> &str {
        &self.target
    }
}

/// safe request body and trusted metadata passed to the mutation handler
#[derive(PartialEq)]
pub struct AdminTypedConfirmationVerified {
    pub body: Vec<(String, AdminConfirmationJsonValue)>,
    pub confirmation: VerifiedAdminConfirmation,
}

/// exact fixed errors from owner authorization and typed confirmation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminTypedConfirmationErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
}

impl AdminTypedConfirmationErrorBody {
    /// return the exact public error field
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
        }
    }
}

/// one fixed middleware rejection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminTypedConfirmationErrorResponse {
    pub body: AdminTypedConfirmationErrorBody,
    pub cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub x_robots_tag: &'static str,
}

/// continue with the safe body or stop before the mutation handler
#[derive(PartialEq)]
pub enum AdminTypedConfirmationDecision {
    Continue(AdminTypedConfirmationVerified),
    Respond(AdminTypedConfirmationErrorResponse),
}

/// trusted byte comparison required by this security boundary
pub trait AdminConfirmationComparison {
    /// compare equal-length UTF-8 byte sequences with a timing-safe primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool;
}

/// owner identity, trusted route target, and confirmation comparison ports
pub trait AdminTypedConfirmationEffects:
    OwnerIdentityEffects + AdminConfirmationComparison
{
    type TargetError: Send;

    /// resolve the target from route parameters or a trusted resource lookup, never the body
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError>;
}

/// authorize, bind the trusted target, remove the phrase, and continue
pub async fn require_admin_typed_confirmation<E: AdminTypedConfirmationEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    action: AdminConfirmationAction,
    body: AdminTypedConfirmationBody,
    effects: &E,
) -> AdminTypedConfirmationDecision {
    match require_admin_typed_confirmation_with_admission(
        authorizer,
        user,
        action,
        body,
        effects,
        || Ok::<(), core::convert::Infallible>(()),
    )
    .await
    {
        Ok(decision) => decision,
        Err(never) => match never {},
    }
}

/// Allow an installed router admission stage to deny before confirmation, after owner verification.
/// Its result cannot authorize the request or replace the exact trusted-target checks.
pub async fn require_admin_typed_confirmation_with_admission<E, B>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    action: AdminConfirmationAction,
    body: AdminTypedConfirmationBody,
    effects: &E,
    admit: impl FnOnce() -> Result<(), B>,
) -> Result<AdminTypedConfirmationDecision, B>
where
    E: AdminTypedConfirmationEffects,
{
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => {}
        OwnerRouteDecision::Respond(error) => {
            let body = match error.status {
                403 => AdminTypedConfirmationErrorBody::AdministratorAccessRequired,
                503 => {
                    AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable
                }
                _ => AdminTypedConfirmationErrorBody::InternalError,
            };
            return Ok(AdminTypedConfirmationDecision::Respond(error_response(
                error.status,
                body,
            )));
        }
    }
    admit()?;
    Ok(verify_confirmation(action, body, effects))
}

/// Validate the trusted target and remove the phrase only after owner and route admission.
fn verify_confirmation<E: AdminTypedConfirmationEffects>(
    action: AdminConfirmationAction,
    body: AdminTypedConfirmationBody,
    effects: &E,
) -> AdminTypedConfirmationDecision {
    let expected_target = match effects.trusted_target() {
        Ok(Some(target)) => target,
        Ok(None) => return invalid_confirmation(),
        Err(_) => {
            return AdminTypedConfirmationDecision::Respond(error_response(
                500,
                AdminTypedConfirmationErrorBody::InternalError,
            ));
        }
    };
    let Some(expected_phrase) = admin_confirmation_phrase(action, &expected_target) else {
        return invalid_confirmation();
    };
    let AdminTypedConfirmationBody::Object(mut entries) = body else {
        return invalid_confirmation();
    };
    let Some((provided_action, provided_target, provided_confirmation)) = payload_fields(&entries)
    else {
        return invalid_confirmation();
    };
    // require both allowlist membership and the route-configured exact action
    if AdminConfirmationAction::parse(provided_action) != Some(action)
        || provided_target != expected_target
        || provided_confirmation
            .encode_utf16()
            .take(MAX_CONFIRMATION_UTF16 + 1)
            .count()
            > MAX_CONFIRMATION_UTF16
        || !equal_phrases(provided_confirmation, &expected_phrase, effects)
    {
        return invalid_confirmation();
    }
    // remove only the phrase while preserving every remaining entry's order and value
    entries.retain(|(key, _)| key != "confirmation");
    AdminTypedConfirmationDecision::Continue(AdminTypedConfirmationVerified {
        body: entries,
        confirmation: VerifiedAdminConfirmation {
            action,
            target: expected_target,
        },
    })
}

/// bind an allowlisted action to one canonical trusted target
fn admin_confirmation_phrase(action: AdminConfirmationAction, target: &str) -> Option<String> {
    // the ASCII target grammar guarantees equal byte and UTF-16 lengths and NFKC identity
    if target.len() > MAX_CONFIRMATION_UTF16 || !canonical_target_grammar(target) {
        return None;
    }
    let mut phrase = String::with_capacity(9 + action.as_str().len() + target.len());
    phrase.push_str("CONFIRM ");
    phrase.push_str(action.as_str());
    phrase.push(' ');
    phrase.push_str(target);
    // the concrete normalization adapter proves only ASCII-expected comparisons
    if !phrase.is_ascii() {
        return None;
    }
    Some(phrase)
}

/// validate the exact ASCII target grammar without a regex dependency
fn canonical_target_grammar(target: &str) -> bool {
    let Some((kind, identifier)) = target.split_once(':') else {
        return false;
    };
    let mut kind_bytes = kind.bytes();
    let Some(first) = kind_bytes.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && kind_bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !identifier.is_empty()
        && identifier.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'|' | b'_' | b'.' | b':' | b'-')
        })
}

/// extract exactly one string value for each required payload key
fn payload_fields(entries: &[(String, AdminConfirmationJsonValue)]) -> Option<(&str, &str, &str)> {
    let mut fields = [None; 3];
    // inspect every field once without copying any phrase or payload value
    for (key, value) in entries {
        let index = match key.as_str() {
            "action" => 0,
            "target" => 1,
            "confirmation" => 2,
            _ => continue,
        };
        let AdminConfirmationJsonValue::String(text) = value else {
            return None;
        };
        // parsed JavaScript objects have one effective key, so fail on adapter duplicates
        if fields[index].replace(text.as_str()).is_some() {
            return None;
        }
    }
    let [action, target, confirmation] = fields;
    Some((action?, target?, confirmation?))
}

/// normalize both phrases then invoke timing-safe equality only for equal byte lengths
fn equal_phrases<E: AdminConfirmationComparison>(
    provided: &str,
    expected: &str,
    effects: &E,
) -> bool {
    let Some(provided) = normalize_confirmation_ascii(provided) else {
        return false;
    };
    let Some(expected) = normalize_confirmation_ascii(expected) else {
        return false;
    };
    let provided = provided.as_bytes();
    let expected = expected.as_bytes();
    provided.len() == expected.len() && effects.timing_safe_equal(provided, expected)
}

/// return the fixed malformed or mismatched confirmation response
fn invalid_confirmation() -> AdminTypedConfirmationDecision {
    AdminTypedConfirmationDecision::Respond(error_response(
        400,
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation,
    ))
}

/// build one private no-store middleware response
const fn error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
) -> AdminTypedConfirmationErrorResponse {
    AdminTypedConfirmationErrorResponse {
        body,
        cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        x_robots_tag: "noindex, noarchive",
    }
}
