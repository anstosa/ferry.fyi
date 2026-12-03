//! authenticated manual leaderboard route composition and exact ordinary bytes

use std::future::Future;

pub use crate::contract::generated_native_checkin_policy::{
    ForegroundTerminalCheckInRequest as AuthenticatedTerminalLocation,
    ForegroundTerminalCheckInResultReason as AuthenticatedTerminalCheckinReason,
    ForegroundTerminalPresenceResultReason as AuthenticatedTerminalPresenceReason,
    LeaderboardPreferences as AuthenticatedLeaderboardPreferences,
    VesselCheckInRequest as AuthenticatedVesselCheckin,
};

use crate::{
    contract::{
        WsfStatus,
        generated_native_checkin_policy::{
            ForegroundTerminalCheckInResult, ForegroundTerminalPresenceResult,
            LeaderboardCheckInStatus, OptionalProperty, VesselCheckInResult,
            VesselCheckInResultReason,
        },
    },
    http::{
        application_auth::AuthorizedUser,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    leaderboards::PublicLeaderboardErrorBody,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// exact method set for the non-native authenticated leaderboard routes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticatedLeaderboardMethod {
    Get,
    Head,
    Post,
    Put,
    Delete,
}

impl AuthenticatedLeaderboardMethod {
    /// return the method token consumed by the shared sender
    const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }
}

/// normalized partial preference input after the existing source parser
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AuthenticatedLeaderboardPreferencesUpdate {
    pub automatic_checkins_enabled: Option<bool>,
    pub display_name: Option<String>,
    pub notifications_enabled: Option<bool>,
    pub opted_out: Option<bool>,
    pub supporter_badge_visible: Option<bool>,
    pub use_full_name: Option<bool>,
    pub verbose_notifications_enabled: Option<bool>,
}

/// internal manual-vessel rejection states excluding the separate already-credited outcome
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticatedVesselCheckinReason {
    CoastlineCoverageUnknown,
    FutureLocation,
    LocationAccuracyTooLow,
    NotNearLiveVessel,
    StaleLocation,
    TooCloseToShore,
    UnknownOrUnstableSailing,
}

/// actual manual vessel service result before route metadata
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthenticatedVesselCheckinOutcome {
    Credited { sailing_id: String },
    AlreadyCredited { sailing_id: String },
    Rejected(AuthenticatedVesselCheckinReason),
    ParticipationDisabled,
}

/// actual manual terminal-entry service result before route metadata
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthenticatedTerminalCheckinOutcome {
    Credited {
        notification_terminal_id: Option<String>,
    },
    Denied {
        cooldown_ends_at: Option<String>,
        reason: AuthenticatedTerminalCheckinReason,
    },
    ParticipationDisabled,
    RouteDataWarming,
}

/// actual manual terminal-exit service result before route metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticatedTerminalPresenceOutcome {
    Recorded,
    Ignored(Option<AuthenticatedTerminalPresenceReason>),
    Rejected(AuthenticatedTerminalPresenceReason),
}

/// actual generic preference update outcomes
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthenticatedLeaderboardPreferencesOutcome {
    Updated(AuthenticatedLeaderboardPreferences),
    HealthyEnrollmentRequired,
}

/// existing authenticated feature and normal manual service owners
pub trait AuthenticatedLeaderboardEffects {
    type Error: Send;

    /// read subject-scoped feature admission before every normal route effect
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect;

    /// anonymize only the authenticated account through its existing transaction owner
    fn delete_account<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// read one terminal participation status without exposing presence detail
    fn terminal_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        terminal_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect;

    /// read one current-sailing participation status without exposing check-in detail
    fn vessel_checkin_status<'effect>(
        &'effect mut self,
        subject: &'effect str,
        vessel_id: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect;

    /// return the existing serialized preference projection
    fn read_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferences, Self::Error>> + Send + 'effect;

    /// apply one already-sanitized update through the existing locked policy owner
    fn update_preferences<'effect>(
        &'effect mut self,
        subject: &'effect str,
        update: AuthenticatedLeaderboardPreferencesUpdate,
    ) -> impl Future<Output = Result<AuthenticatedLeaderboardPreferencesOutcome, Self::Error>>
    + Send
    + 'effect;

    /// evaluate and credit one already-validated foreground vessel event
    fn checkin_vessel<'effect>(
        &'effect mut self,
        subject: &'effect str,
        checkin: AuthenticatedVesselCheckin,
    ) -> impl Future<Output = Result<AuthenticatedVesselCheckinOutcome, Self::Error>> + Send + 'effect;

    /// evaluate and credit one already-validated foreground terminal event
    fn checkin_terminal<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalCheckinOutcome, Self::Error>> + Send + 'effect;

    /// evaluate and record one already-validated foreground terminal exit
    fn record_terminal_presence<'effect>(
        &'effect mut self,
        subject: &'effect str,
        location: AuthenticatedTerminalLocation,
    ) -> impl Future<Output = Result<AuthenticatedTerminalPresenceOutcome, Self::Error>> + Send + 'effect;
}

/// sample WSF state only after feature and route effects settle
pub trait AuthenticatedLeaderboardStatusPort {
    /// return the final ordinary API status object
    fn wsf_status(&mut self) -> WsfStatus;
}

/// exact private route response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedLeaderboardResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: Option<&'static str>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one retained optional representation and its response metadata
pub struct AuthenticatedLeaderboardWireResponse {
    metadata: AuthenticatedLeaderboardResponseMetadata,
    representation: Option<Vec<u8>>,
}

impl AuthenticatedLeaderboardWireResponse {
    /// return the finalized private response metadata
    pub const fn metadata(&self) -> &AuthenticatedLeaderboardResponseMetadata {
        &self.metadata
    }

    /// lend the retained representation when the source sent a body
    pub fn representation(&self) -> Option<&[u8]> {
        self.representation.as_deref()
    }

    /// apply shared ETag content-length and HEAD policy for the selected method
    pub fn plan<'body, 'request>(
        &'body self,
        method: AuthenticatedLeaderboardMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.as_str(),
                status: self.metadata.status,
                body: self.representation(),
                entity: ResponseEntity {
                    etag: None,
                    last_modified_ms: None,
                },
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// route body variants with source-order provenance
enum AuthenticatedLeaderboardBody {
    CheckinStatus(LeaderboardCheckInStatus),
    Error(&'static str),
    Preferences(AuthenticatedLeaderboardPreferences),
    TerminalCheckin {
        notification_terminal_id: Option<String>,
        result: ForegroundTerminalCheckInResult,
    },
    TerminalPresence(ForegroundTerminalPresenceResult),
    VesselCheckin(VesselCheckInResult),
}

/// complete one authenticated terminal status read
pub async fn read_terminal_checkin_status<E, S>(
    user: &AuthorizedUser<'_>,
    terminal_id: &str,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before the status owner when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects
        .terminal_checkin_status(user.subject(), terminal_id)
        .await
    {
        Ok(checked_in) => route_response(
            200,
            AuthenticatedLeaderboardBody::CheckinStatus(LeaderboardCheckInStatus { checked_in }),
            status.wsf_status(),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// complete one authenticated vessel status read
pub async fn read_vessel_checkin_status<E, S>(
    user: &AuthorizedUser<'_>,
    vessel_id: &str,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before the status owner when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects
        .vessel_checkin_status(user.subject(), vessel_id)
        .await
    {
        Ok(checked_in) => route_response(
            200,
            AuthenticatedLeaderboardBody::CheckinStatus(LeaderboardCheckInStatus { checked_in }),
            status.wsf_status(),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// complete one authenticated preference read
pub async fn read_leaderboard_preferences<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before the preference owner when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects.read_preferences(user.subject()).await {
        Ok(preferences) => route_response(
            200,
            AuthenticatedLeaderboardBody::Preferences(preferences),
            status.wsf_status(),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// complete one already-sanitized authenticated preference update
pub async fn update_leaderboard_preferences<E, S>(
    user: &AuthorizedUser<'_>,
    update: AuthenticatedLeaderboardPreferencesUpdate,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before the preference owner when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects.update_preferences(user.subject(), update).await {
        Ok(AuthenticatedLeaderboardPreferencesOutcome::Updated(preferences)) => route_response(
            200,
            AuthenticatedLeaderboardBody::Preferences(preferences),
            status.wsf_status(),
        ),
        Ok(AuthenticatedLeaderboardPreferencesOutcome::HealthyEnrollmentRequired) => {
            route_response(
                400,
                AuthenticatedLeaderboardBody::Error(
                    "Automatic check-ins require a healthy native enrollment",
                ),
                status.wsf_status(),
            )
        }
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// complete one authenticated manual vessel check-in
pub async fn create_vessel_checkin<E, S>(
    user: &AuthorizedUser<'_>,
    checkin: AuthenticatedVesselCheckin,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before the vessel owner when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects.checkin_vessel(user.subject(), checkin).await {
        Ok(AuthenticatedVesselCheckinOutcome::Credited { sailing_id }) => route_response(
            201,
            AuthenticatedLeaderboardBody::VesselCheckin(VesselCheckInResult {
                credited: true,
                reason: OptionalProperty::Missing,
                sailing_id: OptionalProperty::Value(sailing_id),
            }),
            status.wsf_status(),
        ),
        Ok(AuthenticatedVesselCheckinOutcome::AlreadyCredited { sailing_id }) => route_response(
            200,
            AuthenticatedLeaderboardBody::VesselCheckin(VesselCheckInResult {
                credited: false,
                reason: OptionalProperty::Value(VesselCheckInResultReason::SailingAlreadyCredited),
                sailing_id: OptionalProperty::Value(sailing_id),
            }),
            status.wsf_status(),
        ),
        Ok(AuthenticatedVesselCheckinOutcome::Rejected(reason)) => route_response(
            422,
            AuthenticatedLeaderboardBody::VesselCheckin(VesselCheckInResult {
                credited: false,
                reason: OptionalProperty::Value(vessel_result_reason(reason)),
                sailing_id: OptionalProperty::Missing,
            }),
            status.wsf_status(),
        ),
        Ok(AuthenticatedVesselCheckinOutcome::ParticipationDisabled) => {
            participation_disabled(status.wsf_status())
        }
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// complete one authenticated manual terminal check-in
pub async fn create_terminal_checkin<E, S>(
    user: &AuthorizedUser<'_>,
    location: AuthenticatedTerminalLocation,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before the terminal owner when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects.checkin_terminal(user.subject(), location).await {
        Ok(AuthenticatedTerminalCheckinOutcome::Credited {
            notification_terminal_id,
        }) => route_response(
            201,
            AuthenticatedLeaderboardBody::TerminalCheckin {
                notification_terminal_id,
                result: ForegroundTerminalCheckInResult {
                    cooldown_ends_at: OptionalProperty::Missing,
                    credited: true,
                    reason: OptionalProperty::Missing,
                },
            },
            status.wsf_status(),
        ),
        Ok(AuthenticatedTerminalCheckinOutcome::Denied {
            cooldown_ends_at,
            reason,
        }) => {
            let response_status = match reason {
                AuthenticatedTerminalCheckinReason::TerminalNotFound => 404,
                AuthenticatedTerminalCheckinReason::Cooldown
                | AuthenticatedTerminalCheckinReason::MustLeaveTerminal
                | AuthenticatedTerminalCheckinReason::OutsideGeofence => 200,
                _ => 422,
            };
            route_response(
                response_status,
                AuthenticatedLeaderboardBody::TerminalCheckin {
                    notification_terminal_id: None,
                    result: ForegroundTerminalCheckInResult {
                        cooldown_ends_at: cooldown_ends_at
                            .map_or(OptionalProperty::Missing, OptionalProperty::Value),
                        credited: false,
                        reason: OptionalProperty::Value(reason),
                    },
                },
                status.wsf_status(),
            )
        }
        Ok(AuthenticatedTerminalCheckinOutcome::ParticipationDisabled) => {
            participation_disabled(status.wsf_status())
        }
        Ok(AuthenticatedTerminalCheckinOutcome::RouteDataWarming) => route_response(
            503,
            AuthenticatedLeaderboardBody::Error("Terminal route data is warming"),
            status.wsf_status(),
        ),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// complete one authenticated manual terminal exit observation
pub async fn record_terminal_presence<E, S>(
    user: &AuthorizedUser<'_>,
    location: AuthenticatedTerminalLocation,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before the presence owner when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects
        .record_terminal_presence(user.subject(), location)
        .await
    {
        Ok(AuthenticatedTerminalPresenceOutcome::Recorded) => route_response(
            200,
            AuthenticatedLeaderboardBody::TerminalPresence(ForegroundTerminalPresenceResult {
                recorded: true,
                reason: OptionalProperty::Missing,
            }),
            status.wsf_status(),
        ),
        Ok(AuthenticatedTerminalPresenceOutcome::Ignored(reason)) => route_response(
            200,
            AuthenticatedLeaderboardBody::TerminalPresence(ForegroundTerminalPresenceResult {
                recorded: false,
                reason: reason.map_or(OptionalProperty::Missing, OptionalProperty::Value),
            }),
            status.wsf_status(),
        ),
        Ok(AuthenticatedTerminalPresenceOutcome::Rejected(reason)) => {
            // only a missing terminal uses the source 404 branch
            let response_status = if reason == AuthenticatedTerminalPresenceReason::TerminalNotFound
            {
                404
            } else {
                422
            };
            route_response(
                response_status,
                AuthenticatedLeaderboardBody::TerminalPresence(ForegroundTerminalPresenceResult {
                    recorded: false,
                    reason: OptionalProperty::Value(reason),
                }),
                status.wsf_status(),
            )
        }
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// complete one authenticated leaderboard-account anonymization
pub async fn delete_leaderboard_account<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // stop before account anonymization when subject admission responds
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    match effects.delete_account(user.subject()).await {
        Ok(()) => Ok(empty_response(204)),
        Err(_) => internal_error(status.wsf_status()),
    }
}

/// admit one authenticated subject or complete the ordinary rejection
pub(super) async fn reject_malformed_mutation<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
    message: &'static str,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    // malformed bodies must still pass the subject feature boundary
    if let Some(response) = admit(user, effects, status).await? {
        return Ok(response);
    }
    route_response(
        400,
        AuthenticatedLeaderboardBody::Error(message),
        status.wsf_status(),
    )
}

/// admit one authenticated subject or complete the ordinary rejection
async fn admit<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
) -> Result<Option<AuthenticatedLeaderboardWireResponse>, ScheduleWireError>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
{
    match effects.leaderboards_enabled(user.subject()).await {
        Ok(true) => Ok(None),
        Ok(false) => route_response(
            404,
            AuthenticatedLeaderboardBody::Error(
                PublicLeaderboardErrorBody::ResourceNotFound.value(),
            ),
            status.wsf_status(),
        )
        .map(Some),
        Err(_) => internal_error(status.wsf_status()).map(Some),
    }
}

/// build the fixed disabled-participation route response
fn participation_disabled(
    status: WsfStatus,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError> {
    route_response(
        403,
        AuthenticatedLeaderboardBody::Error("Leaderboard participation is disabled"),
        status,
    )
}

/// build one body-first shared API failure response
fn internal_error(
    status: WsfStatus,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError> {
    encode_response(
        500,
        AuthenticatedLeaderboardBody::Error(PublicLeaderboardErrorBody::InternalError.value()),
        status,
        true,
    )
}

/// build one status-first ordinary route response
fn route_response(
    response_status: u16,
    body: AuthenticatedLeaderboardBody,
    status: WsfStatus,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError> {
    encode_response(response_status, body, status, false)
}

/// encode one body-bearing response with its exact wrapper provenance
fn encode_response(
    response_status: u16,
    body: AuthenticatedLeaderboardBody,
    status: WsfStatus,
    error_handler: bool,
) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    // preserve the shared error handler's distinct body-first insertion order
    if error_handler {
        writer.object(|object| {
            object.field("body", |writer| write_body(writer, &body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))
        })?;
    } else {
        writer.object(|object| {
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
            object.field("body", |writer| write_body(writer, &body))
        })?;
    }
    Ok(AuthenticatedLeaderboardWireResponse {
        metadata: metadata(response_status, true),
        representation: Some(writer.finish()),
    })
}

/// build one source 204 response without sampling or serializing WSF status
const fn empty_response(status: u16) -> AuthenticatedLeaderboardWireResponse {
    AuthenticatedLeaderboardWireResponse {
        metadata: metadata(status, false),
        representation: None,
    }
}

/// preserve private no-store metadata on every outcome
const fn metadata(status: u16, has_body: bool) -> AuthenticatedLeaderboardResponseMetadata {
    AuthenticatedLeaderboardResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        // 204 source responses never install a representation content type
        content_type: if has_body {
            Some("application/json; charset=utf-8")
        } else {
            None
        },
        status,
        surrogate_control: "no-store",
        // shared API policy marks every error response nonindexable
        x_robots_tag: if status >= 400 {
            Some("noindex, noarchive")
        } else {
            None
        },
    }
}

/// encode one authenticated route body without intermediate JSON values
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &AuthenticatedLeaderboardBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AuthenticatedLeaderboardBody::CheckinStatus(status) => {
            writer.object(|object| object.boolean("checkedIn", status.checked_in))
        }
        AuthenticatedLeaderboardBody::Error(error) => {
            writer.object(|object| object.string("error", error))
        }
        AuthenticatedLeaderboardBody::Preferences(preferences) => {
            write_preferences(writer, preferences)
        }
        AuthenticatedLeaderboardBody::TerminalCheckin {
            notification_terminal_id,
            result,
        } => write_terminal_checkin(writer, result, notification_terminal_id.as_deref()),
        AuthenticatedLeaderboardBody::TerminalPresence(result) => {
            write_terminal_presence(writer, result)
        }
        AuthenticatedLeaderboardBody::VesselCheckin(result) => write_vessel_checkin(writer, result),
    }
}

/// preserve the source serializePreferences property order
fn write_preferences(
    writer: &mut ScheduleJsonWriter,
    preferences: &AuthenticatedLeaderboardPreferences,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean(
            "automaticCheckinsEnabled",
            preferences.automatic_checkins_enabled,
        )?;
        object.string("displayName", &preferences.display_name)?;
        object.boolean("notificationsEnabled", preferences.notifications_enabled)?;
        object.boolean("optedOut", preferences.opted_out)?;
        object.boolean("supporterBadgeVisible", preferences.supporter_badge_visible)?;
        object.boolean("useFullName", preferences.use_full_name)?;
        object.boolean(
            "verboseNotificationsEnabled",
            preferences.verbose_notifications_enabled,
        )
    })
}

/// map the narrower service rejection domain into the generated wire vocabulary
const fn vessel_result_reason(
    reason: AuthenticatedVesselCheckinReason,
) -> VesselCheckInResultReason {
    match reason {
        AuthenticatedVesselCheckinReason::CoastlineCoverageUnknown => {
            VesselCheckInResultReason::CoastlineCoverageUnknown
        }
        AuthenticatedVesselCheckinReason::FutureLocation => {
            VesselCheckInResultReason::FutureLocation
        }
        AuthenticatedVesselCheckinReason::LocationAccuracyTooLow => {
            VesselCheckInResultReason::LocationAccuracyTooLow
        }
        AuthenticatedVesselCheckinReason::NotNearLiveVessel => {
            VesselCheckInResultReason::NotNearLiveVessel
        }
        AuthenticatedVesselCheckinReason::StaleLocation => VesselCheckInResultReason::StaleLocation,
        AuthenticatedVesselCheckinReason::TooCloseToShore => {
            VesselCheckInResultReason::TooCloseToShore
        }
        AuthenticatedVesselCheckinReason::UnknownOrUnstableSailing => {
            VesselCheckInResultReason::UnknownOrUnstableSailing
        }
    }
}

/// preserve the generated vessel result property order and optional presence
fn write_vessel_checkin(
    writer: &mut ScheduleJsonWriter,
    result: &VesselCheckInResult,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("credited", result.credited)?;
        // emit only a present canonical reason
        if let OptionalProperty::Value(reason) = result.reason {
            object.string("reason", reason.as_str())?;
        }
        // emit only a present canonical sailing identity
        if let OptionalProperty::Value(sailing_id) = &result.sailing_id {
            object.string("sailingId", sailing_id)?;
        }
        Ok(())
    })
}

/// preserve the generated terminal result order before its response extension
fn write_terminal_checkin(
    writer: &mut ScheduleJsonWriter,
    result: &ForegroundTerminalCheckInResult,
    notification_terminal_id: Option<&str>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // emit the leading optional field in canonical source order
        if let OptionalProperty::Value(cooldown_ends_at) = &result.cooldown_ends_at {
            object.string("cooldownEndsAt", cooldown_ends_at)?;
        }
        object.boolean("credited", result.credited)?;
        // emit only a present canonical reason
        if let OptionalProperty::Value(reason) = result.reason {
            object.string("reason", reason.as_str())
        } else {
            // source omits notification when the profile disabled it
            if let Some(terminal_id) = notification_terminal_id {
                object.field("notification", |writer| {
                    writer.object(|object| {
                        object.string("action", "replace")?;
                        object.string("kind", "checkin")?;
                        object.string("terminalId", terminal_id)
                    })
                })?;
            }
            Ok(())
        }
    })
}

/// preserve the generated terminal presence result order and optional presence
fn write_terminal_presence(
    writer: &mut ScheduleJsonWriter,
    result: &ForegroundTerminalPresenceResult,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("recorded", result.recorded)?;
        // emit only a present canonical reason
        if let OptionalProperty::Value(reason) = result.reason {
            object.string("reason", reason.as_str())
        } else {
            Ok(())
        }
    })
}

#[cfg(test)]
#[path = "authenticated_leaderboard_route_tests.rs"]
mod tests;
