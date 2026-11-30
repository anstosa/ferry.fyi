//! Owner-authorized Ferry user support lookup with privacy-minimized projection.

use std::future::Future;

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
        },
    },
    jobs::alert_metadata_normalization::{AlertMetadataJsonObject, AlertMetadataJsonValue},
    persistence::admin_user_support_sql::{
        AdminUserSupportProfileRow, AdminUserSupportRows, AdminUserSupportSqlError,
        AdminUserSupportSqlTaskOwner, read_admin_user_support,
    },
};

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

/// Preserve only Express query shapes relevant to the source string guards.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminUserSupportQueryValue {
    Missing,
    String(String),
    Strings(Vec<String>),
    Other,
}

/// Exact email-or-subject lookup query.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUserSupportQuery {
    pub email: AdminUserSupportQueryValue,
    pub subject: AdminUserSupportQueryValue,
}

/// Bounded identity returned by the selected server-side authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminUserSupportIdentity {
    pub email: Option<String>,
    pub subject: String,
}

/// Preserve JavaScript Error messages while distinguishing non-Error throws.
pub trait AdminUserSupportPublicFailure {
    /// Return `Error.message` or absence for a non-Error thrown value.
    fn javascript_error_message(&self) -> Option<&str>;
}

/// Exact selected identity operations used by the source support lookup.
pub trait AdminUserSupportIdentityEffects: OwnerIdentityEffects {
    type LookupError: AdminUserSupportPublicFailure + Send;

    /// Resolve one exact email through the bounded directory lookup.
    fn find_by_exact_email<'effect>(
        &'effect self,
        email: &'effect str,
    ) -> impl Future<Output = Result<Option<AdminUserSupportIdentity>, Self::LookupError>> + Send + 'effect;

    /// Resolve only the optional email for one already selected subject.
    fn email_for_subject<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::LookupError>> + Send + 'effect;
}

/// Source profile fields exposed to owner support tooling.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminUserSupportLeaderboardProfile {
    pub automatic_checkins_enabled: bool,
    pub display_name: String,
    pub notifications_enabled: bool,
    pub opted_out: bool,
    pub use_full_name: bool,
    pub verbose_notifications_enabled: bool,
}

/// Source check-in counts exposed to owner support tooling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdminUserSupportCheckins {
    pub terminal: f64,
    pub total: f64,
    pub vessel: f64,
}

/// Privacy-minimized leaderboard support projection.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUserSupportLeaderboard {
    pub checkins: AdminUserSupportCheckins,
    pub opted_out: Option<bool>,
    pub profile: Option<AdminUserSupportLeaderboardProfile>,
    pub profile_exists: bool,
    pub terminal_presence_count: f64,
}

/// Privacy-minimized settings projection with raw ordered public rule fields.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUserSupportSettings {
    pub alert_rules: AlertMetadataJsonValue,
    pub alert_subscriptions: AlertMetadataJsonValue,
    pub favorite_route_ids: Vec<String>,
    pub has_push_token: bool,
    pub subscribed_terminal_ids: AlertMetadataJsonValue,
    pub ticket_count: f64,
}

/// Exact support response without raw tokens, tickets, or provider metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUserSupportProfile {
    pub email: Option<String>,
    pub leaderboard: AdminUserSupportLeaderboard,
    pub settings: Option<AdminUserSupportSettings>,
    pub subject: String,
}

/// Fixed and source-thrown route error values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminUserSupportErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InvalidLookup,
    UserNotFound,
    Thrown(String),
    InternalError,
}

impl AdminUserSupportErrorBody {
    /// Return the exact public error string.
    pub fn value(&self) -> &str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InvalidLookup => "Provide exactly one email or subject",
            Self::UserNotFound => "User not found",
            Self::Thrown(message) => message,
            Self::InternalError => "Invalid user lookup",
        }
    }
}

/// Preserve ordinary route and shared-error envelope ordering.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminUserSupportApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: AdminUserSupportResponseBody,
    },
}

/// One exact support profile or public error body.
#[derive(Clone, Debug, PartialEq)]
pub enum AdminUserSupportResponseBody {
    Profile(Box<AdminUserSupportProfile>),
    Error(AdminUserSupportErrorBody),
}

/// Private no-store admin response metadata.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminUserSupportResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// One transport-neutral owner support response.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUserSupportResponse {
    pub envelope: AdminUserSupportApiEnvelope,
    pub metadata: AdminUserSupportResponseMetadata,
}

/// Authorize the owner, select one identity authority, and read six support branches.
pub async fn handle_get_admin_user_support<I, O>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminUserSupportQuery,
    wsf_status: WsfStatus,
    identity_effects: &I,
    sql_owner: &mut O,
) -> AdminUserSupportResponse
where
    I: AdminUserSupportIdentityEffects,
    O: AdminUserSupportSqlTaskOwner,
    <O::Transport as crate::persistence::admin_user_support_sql::AdminUserSupportSqlTransport>::Error:
        AdminUserSupportPublicFailure,
{
    handle_get_admin_user_support_with_status(
        authorizer,
        user,
        query,
        || wsf_status,
        identity_effects,
        sql_owner,
    )
    .await
}

/// Sample status after the exact authorized identity and support-row projection completes.
pub async fn handle_get_admin_user_support_with_status<I, O>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminUserSupportQuery,
    mut status: impl FnMut() -> WsfStatus,
    identity_effects: &I,
    sql_owner: &mut O,
) -> AdminUserSupportResponse
where
    I: AdminUserSupportIdentityEffects,
    O: AdminUserSupportSqlTaskOwner,
    <O::Transport as crate::persistence::admin_user_support_sql::AdminUserSupportSqlTransport>::Error:
        AdminUserSupportPublicFailure,
{
    match authorize_owner(authorizer, user, identity_effects).await {
        OwnerRouteDecision::Continue => {}
        OwnerRouteDecision::Respond(error) => {
            let body = match error.status {
                403 => AdminUserSupportErrorBody::AdministratorAccessRequired,
                503 => AdminUserSupportErrorBody::AdministratorIdentityVerificationUnavailable,
                _ => AdminUserSupportErrorBody::InternalError,
            };
            return error_response(error.status, body, status());
        }
    }
    let email = present_string(&query.email);
    let subject = present_string(&query.subject);
    // require exactly one nonblank string after the owner gate
    if email.is_some() == subject.is_some() {
        return error_response(400, AdminUserSupportErrorBody::InvalidLookup, status());
    }
    // select only the authority named by the admitted query
    let identity = if let Some(email) = email {
        match identity_effects.find_by_exact_email(email).await {
            Ok(identity) => identity,
            Err(error) => return lookup_error_response(&error, status()),
        }
    } else {
        let subject = subject.expect("validated subject branch");
        let email = match identity_effects.email_for_subject(subject).await {
            Ok(email) => email,
            Err(error) => return lookup_error_response(&error, status()),
        };
        Some(AdminUserSupportIdentity {
            email,
            subject: subject.to_owned(),
        })
    };
    let Some(identity) = identity else {
        return error_response(404, AdminUserSupportErrorBody::UserNotFound, status());
    };
    let rows = match read_admin_user_support(sql_owner, &identity.subject).await {
        Ok(rows) => rows,
        Err(error) => return sql_error_response(&error, status()),
    };
    let profile = project_profile(identity, rows);
    AdminUserSupportResponse {
        envelope: AdminUserSupportApiEnvelope::Route {
            wsf_status: status(),
            body: AdminUserSupportResponseBody::Profile(Box::new(profile)),
        },
        metadata: metadata(200, None),
    }
}

/// Accept only nonblank string query values while preserving their original bytes.
fn present_string(value: &AdminUserSupportQueryValue) -> Option<&str> {
    match value {
        AdminUserSupportQueryValue::String(value)
            if !value
                .trim_matches(js_whitespace::is_js_whitespace)
                .is_empty() =>
        {
            Some(value)
        }
        AdminUserSupportQueryValue::Missing
        | AdminUserSupportQueryValue::String(_)
        | AdminUserSupportQueryValue::Strings(_)
        | AdminUserSupportQueryValue::Other => None,
    }
}

/// Project only fields returned by the TypeScript support owner.
fn project_profile(
    identity: AdminUserSupportIdentity,
    rows: AdminUserSupportRows,
) -> AdminUserSupportProfile {
    let opted_out = rows.profile.as_ref().map(|profile| profile.opted_out);
    let profile_exists = rows.profile.is_some();
    let profile = rows.profile.map(project_leaderboard_profile);
    let settings = rows.settings.map(|settings| {
        let metadata = settings.app_metadata;
        AdminUserSupportSettings {
            alert_rules: nullish_metadata_value(&metadata, "alertRules", empty_array),
            alert_subscriptions: nullish_metadata_value(
                &metadata,
                "alertSubscriptions",
                empty_object,
            ),
            favorite_route_ids: settings.favorite_route_ids,
            has_push_token: metadata.get("fcmToken").is_some_and(javascript_truthy),
            subscribed_terminal_ids: nullish_metadata_value(
                &metadata,
                "subscribedTerminals",
                empty_array,
            ),
            ticket_count: metadata
                .get("tickets")
                .and_then(json_array_length)
                .unwrap_or(0.0),
        }
    });
    AdminUserSupportProfile {
        email: identity.email,
        leaderboard: AdminUserSupportLeaderboard {
            checkins: AdminUserSupportCheckins {
                terminal: rows.terminal,
                total: rows.total,
                vessel: rows.vessel,
            },
            opted_out,
            profile,
            profile_exists,
            terminal_presence_count: rows.terminal_presence_count,
        },
        settings,
        subject: identity.subject,
    }
}

/// Project only the six profile fields returned by the support owner.
fn project_leaderboard_profile(
    profile: AdminUserSupportProfileRow,
) -> AdminUserSupportLeaderboardProfile {
    AdminUserSupportLeaderboardProfile {
        automatic_checkins_enabled: profile.automatic_checkins_enabled,
        display_name: profile.display_name,
        notifications_enabled: profile.notifications_enabled,
        opted_out: profile.opted_out,
        use_full_name: profile.use_full_name,
        verbose_notifications_enabled: profile.verbose_notifications_enabled,
    }
}

/// Preserve any non-null raw value and its nested object field order.
fn nullish_metadata_value(
    metadata: &AlertMetadataJsonObject,
    key: &str,
    fallback: fn() -> AlertMetadataJsonValue,
) -> AlertMetadataJsonValue {
    match metadata.get(key) {
        Some(AlertMetadataJsonValue::Null) | None => fallback(),
        Some(value) => value.clone(),
    }
}

/// Construct one source-equivalent empty array fallback.
fn empty_array() -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Array(Vec::new())
}

/// Construct one source-equivalent empty object fallback.
fn empty_object() -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Object(AlertMetadataJsonObject::default())
}

/// Reproduce JavaScript Boolean over accepted raw JSON metadata values.
fn javascript_truthy(value: &AlertMetadataJsonValue) -> bool {
    match value {
        AlertMetadataJsonValue::Null | AlertMetadataJsonValue::Bool(false) => false,
        AlertMetadataJsonValue::Number(value) => *value != 0.0 && !value.is_nan(),
        AlertMetadataJsonValue::String(value) => !value.is_empty(),
        AlertMetadataJsonValue::Bool(true)
        | AlertMetadataJsonValue::Array(_)
        | AlertMetadataJsonValue::Object(_) => true,
    }
}

/// Read the array length admitted by the typed AppMetadata ticket contract.
fn json_array_length(value: &AlertMetadataJsonValue) -> Option<f64> {
    match value {
        AlertMetadataJsonValue::Array(values) => Some(values.len() as f64),
        _ => None,
    }
}

/// Preserve an identity-side JavaScript Error message or generic fallback.
fn lookup_error_response<E: AdminUserSupportPublicFailure>(
    error: &E,
    wsf_status: WsfStatus,
) -> AdminUserSupportResponse {
    error_response(400, thrown_error_body(error), wsf_status)
}

/// Preserve a SQL-side JavaScript Error message or generic fallback.
fn sql_error_response<E: AdminUserSupportPublicFailure>(
    error: &AdminUserSupportSqlError<E>,
    wsf_status: WsfStatus,
) -> AdminUserSupportResponse {
    let error = match error {
        AdminUserSupportSqlError::Settings(error)
        | AdminUserSupportSqlError::Profile(error)
        | AdminUserSupportSqlError::Total(error)
        | AdminUserSupportSqlError::Terminal(error)
        | AdminUserSupportSqlError::Vessel(error)
        | AdminUserSupportSqlError::Presence(error) => error,
    };
    error_response(400, thrown_error_body(error), wsf_status)
}

/// Convert one caught value through the controller's `instanceof Error` rule.
fn thrown_error_body(error: &impl AdminUserSupportPublicFailure) -> AdminUserSupportErrorBody {
    match error.javascript_error_message() {
        Some(message) => AdminUserSupportErrorBody::Thrown(message.to_owned()),
        None => AdminUserSupportErrorBody::InternalError,
    }
}

/// Build one owner middleware or controller error response.
fn error_response(
    status: u16,
    body: AdminUserSupportErrorBody,
    wsf_status: WsfStatus,
) -> AdminUserSupportResponse {
    AdminUserSupportResponse {
        envelope: AdminUserSupportApiEnvelope::Route {
            wsf_status,
            body: AdminUserSupportResponseBody::Error(body),
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// Bind private no-store response metadata.
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminUserSupportResponseMetadata {
    AdminUserSupportResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
