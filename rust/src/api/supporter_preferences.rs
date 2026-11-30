//! authenticated supporter ad-preference mutation boundary

extern crate alloc;

use alloc::boxed::Box;
use core::future::Future;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;

#[path = "supporter_preferences_generated.rs"]
mod generated;

pub use generated::{
    SUPPORTER_PREFERENCES_SCHEMA_SHA256, SUPPORTER_PREFERENCES_SOURCE_SHA256,
    SupporterCheckoutAvailability, SupporterLifecycleState, SupporterPlanInterval, SupporterSource,
    SupporterStatus, SupporterStore, SupporterSummary,
};

/// raw adsEnabled field after JSON object projection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterPreferenceField {
    Missing,
    Boolean(bool),
    Other,
}

/// bounded untrusted request fields consumed by the controller
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterPreferencesInput {
    pub ads_enabled: SupporterPreferenceField,
}

/// exact supporter preference service outcome
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterPreferencesEffectOutcome {
    Updated(SupporterStatus),
    Unauthorized,
    Failed,
}

/// runtime-owned supporter preference effect
pub trait SupporterPreferencesEffects {
    /// update only the verified subject with its verified token issuance time
    fn set_ads_enabled<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
        ads_enabled: bool,
    ) -> impl Future<Output = SupporterPreferencesEffectOutcome> + Send + 'effect;
}

/// fixed public supporter preference error fields
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterPreferencesErrorBody {
    InvalidRequest,
    Unauthorized,
    InternalError,
}

impl SupporterPreferencesErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::Unauthorized => "unauthorized",
            Self::InternalError => "internal_error",
        }
    }
}

/// canonical success or one fixed public error
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterPreferencesResponseBody {
    Status(Box<SupporterStatus>),
    Error(SupporterPreferencesErrorBody),
}

/// preserve controller and shared-error envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterPreferencesApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: SupporterPreferencesResponseBody,
    },
    ErrorHandler {
        body: SupporterPreferencesResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private no-store mutation metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterPreferencesResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: &'static str,
}

/// one transport-neutral supporter preference response
#[derive(Clone, Debug, PartialEq)]
pub struct SupporterPreferencesResponse {
    pub envelope: SupporterPreferencesApiEnvelope,
    pub metadata: SupporterPreferencesResponseMetadata,
}

/// validate one preference and update only the verified subject
pub async fn handle_put_supporter_preferences<E: SupporterPreferencesEffects>(
    user: &AuthorizedUser<'_>,
    input: SupporterPreferencesInput,
    wsf_status: WsfStatus,
    effects: &E,
) -> SupporterPreferencesResponse {
    handle_put_supporter_preferences_with_status(user, input, || wsf_status, effects).await
}

/// Sample the mutable WSF status after the verified preference operation settles.
pub async fn handle_put_supporter_preferences_with_status<E: SupporterPreferencesEffects>(
    user: &AuthorizedUser<'_>,
    input: SupporterPreferencesInput,
    wsf_status: impl FnOnce() -> WsfStatus,
    effects: &E,
) -> SupporterPreferencesResponse {
    let SupporterPreferenceField::Boolean(ads_enabled) = input.ads_enabled else {
        return route_error_response(
            400,
            SupporterPreferencesErrorBody::InvalidRequest,
            wsf_status(),
        );
    };
    match effects
        .set_ads_enabled(user.subject(), user.issued_at_seconds(), ads_enabled)
        .await
    {
        SupporterPreferencesEffectOutcome::Updated(status) => SupporterPreferencesResponse {
            envelope: SupporterPreferencesApiEnvelope::Route {
                wsf_status: wsf_status(),
                body: SupporterPreferencesResponseBody::Status(Box::new(status)),
            },
            metadata: metadata(200, "noindex, noarchive, nofollow"),
        },
        SupporterPreferencesEffectOutcome::Unauthorized => route_error_response(
            401,
            SupporterPreferencesErrorBody::Unauthorized,
            wsf_status(),
        ),
        SupporterPreferencesEffectOutcome::Failed => failure_response(wsf_status()),
    }
}

/// build one controller-owned error response
fn route_error_response(
    status: u16,
    error: SupporterPreferencesErrorBody,
    wsf_status: WsfStatus,
) -> SupporterPreferencesResponse {
    SupporterPreferencesResponse {
        envelope: SupporterPreferencesApiEnvelope::Route {
            wsf_status,
            body: SupporterPreferencesResponseBody::Error(error),
        },
        metadata: metadata(status, "noindex, noarchive"),
    }
}

/// hide one unexpected service failure behind the shared API error handler
fn failure_response(wsf_status: WsfStatus) -> SupporterPreferencesResponse {
    SupporterPreferencesResponse {
        envelope: SupporterPreferencesApiEnvelope::ErrorHandler {
            body: SupporterPreferencesResponseBody::Error(
                SupporterPreferencesErrorBody::InternalError,
            ),
            wsf_status,
        },
        metadata: metadata(500, "noindex, noarchive"),
    }
}

/// bind private no-store mutation metadata
const fn metadata(status: u16, x_robots_tag: &'static str) -> SupporterPreferencesResponseMetadata {
    SupporterPreferencesResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
