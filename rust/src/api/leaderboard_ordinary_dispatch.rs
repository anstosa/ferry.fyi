//! bind canonical authenticated leaderboard registrations to their existing typed handlers.
//!
//! this boundary neither authenticates nor parses JSON. It consumes only a sealed registered
//! ordinary resolution plus an exact typed body produced by the existing decoder.

#[path = "leaderboard_mutation_selectors.rs"]
mod mutation_selectors;
pub(super) use mutation_selectors::{
    select_leaderboard_mutation, select_leaderboard_mutation_family,
    select_leaderboard_registered_mutation_family,
};

use crate::{
    contract::{generated_backend_operations::BackendHttpOperation, generated_seo::JsonValue},
    http::application_auth::AuthorizedUser,
    persistence::{
        authenticated_enrollment_account::AuthenticatedEnrollmentAccountDatabase,
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
        native_enrollment_create::NativeEnrollmentCreateReadiness,
        native_enrollment_create_service::{
            NativeEnrollmentCreateServiceDatabase, NativeEnrollmentCreateServiceIssuer,
        },
        native_enrollment_health_ack_service::NativeEnrollmentHealthAckServiceDatabase,
        native_enrollment_revocation::NativeEnrollmentRevocationDatabase,
        native_enrollment_rotate::NativeEnrollmentRotationReadiness,
        native_enrollment_rotate_service::{
            NativeEnrollmentRotationCredentialIssuer, NativeEnrollmentRotationServiceDatabase,
        },
    },
};

use super::{
    authenticated_enrollment_account_route::{
        AuthenticatedEnrollmentAccountMethod, AuthenticatedEnrollmentAccountResponse,
        AuthenticatedEnrollmentDisableBody, disable_authenticated_enrollment_route,
        list_authenticated_enrollment_route,
    },
    authenticated_enrollment_lifecycle_route::{
        EnrollmentLifecycleCreatePorts, EnrollmentLifecycleHealthAckPorts,
        EnrollmentLifecycleIssueConfigurationPort, EnrollmentLifecycleNonceHasher,
        EnrollmentLifecycleRotatePorts, acknowledge_authenticated_enrollment_rotation_route,
        create_authenticated_enrollment_route, rotate_authenticated_enrollment_route,
        update_authenticated_enrollment_health_route,
    },
    authenticated_enrollment_lifecycle_wire::EnrollmentLifecycleWireResponse,
    authenticated_enrollment_revoke_route::{
        AuthenticatedEnrollmentAdmission, AuthenticatedEnrollmentRevokeResponse,
        AuthenticatedEnrollmentRevokeStatusPort, revoke_authenticated_enrollment,
    },
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardMethod,
        AuthenticatedLeaderboardPreferencesUpdate, AuthenticatedLeaderboardStatusPort,
        AuthenticatedLeaderboardWireResponse, AuthenticatedTerminalLocation,
        AuthenticatedVesselCheckin, create_terminal_checkin, create_vessel_checkin,
        delete_leaderboard_account, read_leaderboard_preferences, read_terminal_checkin_status,
        read_vessel_checkin_status, record_terminal_presence, update_leaderboard_preferences,
    },
    ordinary_api_dispatch::{
        DecodedRouteParameter, OrdinaryApiEndpoint, OrdinaryApiResolution,
        OrdinaryApiResolutionKind, RouteParameterDecodeError,
    },
    public_schedule_json::ScheduleWireError,
};

const DISABLE_ENROLLMENTS: &str = "http.api-leaderboards.post.api-leaderboards-automatic-disable";
const CREATE_ENROLLMENT: &str = "http.api-leaderboards.post.api-leaderboards-automatic-enrollments";
const LIST_ENROLLMENTS: &str = "http.api-leaderboards.get.api-leaderboards-automatic-enrollments";
const UPDATE_ENROLLMENT_HEALTH: &str =
    "http.api-leaderboards.put.api-leaderboards-automatic-enrollments-enrollmentid-health";
const ROTATE_ENROLLMENT: &str =
    "http.api-leaderboards.post.api-leaderboards-automatic-enrollments-enrollmentid-rotate";
const ACKNOWLEDGE_ENROLLMENT_ROTATION: &str = "http.api-leaderboards.post.api-leaderboards-automatic-enrollments-enrollmentid-rotation-acknowledge";
const REVOKE_ENROLLMENT: &str =
    "http.api-leaderboards.delete.api-leaderboards-automatic-enrollments-enrollmentid";
const DELETE_ACCOUNT: &str = "http.api-leaderboards.delete.api-leaderboards-account";
const TERMINAL_STATUS: &str =
    "http.api-leaderboards.get.api-leaderboards-checkins-terminals-terminalid-status";
const VESSEL_STATUS: &str =
    "http.api-leaderboards.get.api-leaderboards-checkins-vessels-vesselid-status";
const CREATE_VESSEL_CHECKIN: &str = "http.api-leaderboards.post.api-leaderboards-checkins-vessels";
const READ_PREFERENCES: &str = "http.api-leaderboards.get.api-leaderboards-preferences";
const UPDATE_PREFERENCES: &str = "http.api-leaderboards.put.api-leaderboards-preferences";
const RECORD_TERMINAL_PRESENCE: &str =
    "http.api-leaderboards.post.api-leaderboards-presence-terminals";
const CREATE_TERMINAL_CHECKIN: &str =
    "http.api-leaderboards.post.api-leaderboards-checkins-terminals";

/// exact typed request body supplied by the already-installed JSON decoder.
pub enum LeaderboardOrdinaryDispatchBody<'request> {
    None,
    DisableEnrollments(AuthenticatedEnrollmentDisableBody<'request>),
    EnrollmentLifecycle(&'request JsonValue),
    Preferences(AuthenticatedLeaderboardPreferencesUpdate),
    TerminalLocation(AuthenticatedTerminalLocation),
    VesselCheckin(AuthenticatedVesselCheckin),
}

/// typed values available after common ordinary request decoding.
pub struct LeaderboardOrdinaryDispatchInput<'request> {
    pub body: LeaderboardOrdinaryDispatchBody<'request>,
}

impl LeaderboardOrdinaryDispatchInput<'_> {
    /// construct input for a registration whose existing handler consumes no body.
    pub const fn without_body() -> Self {
        Self {
            body: LeaderboardOrdinaryDispatchBody::None,
        }
    }
}

/// body profile still owed by the existing common JSON decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardOrdinaryBodyProfile {
    DisableEnrollments,
    EnrollmentLifecycle,
    Preferences,
    TerminalLocation,
    VesselCheckin,
}

/// one nonterminal return to an already-installed middleware or decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardOrdinaryDispatchHandoff {
    OrdinaryMiddleware,
    NotLeaderboardOperation,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
    BodyDecoder(LeaderboardOrdinaryBodyProfile),
}

/// actual existing handler family selected for one canonical leaderboard operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardOrdinaryRouteFamily {
    CheckinStatus,
    PreferencesRead,
    PreferencesUpdate,
    VesselCheckin,
    TerminalCheckin,
    TerminalPresence,
    AccountDelete,
    EnrollmentList,
    EnrollmentDisable,
    EnrollmentRevoke,
    EnrollmentCreate,
    EnrollmentHealthUpdate,
    EnrollmentRotate,
    EnrollmentRotationAcknowledgement,
}

/// one canonical leaderboard route ready for its existing handler, or a nonterminal handoff.
pub enum LeaderboardOrdinaryDispatch<'request> {
    Route(LeaderboardOrdinaryRoute<'request>),
    Handoff(LeaderboardOrdinaryDispatchHandoff),
}

/// every supported authenticated leaderboard registration grouped by its current route owner.
pub enum LeaderboardOrdinaryRoute<'request> {
    CheckinStatus(LeaderboardCheckinStatusRoute),
    PreferencesRead(LeaderboardPreferencesReadRoute),
    PreferencesUpdate(LeaderboardPreferencesUpdateRoute),
    VesselCheckin(LeaderboardVesselCheckinRoute),
    TerminalCheckin(LeaderboardTerminalCheckinRoute),
    TerminalPresence(LeaderboardTerminalPresenceRoute),
    AccountDelete(LeaderboardAccountDeleteRoute),
    EnrollmentList(LeaderboardEnrollmentListRoute),
    EnrollmentDisable(LeaderboardEnrollmentDisableRoute<'request>),
    EnrollmentRevoke(LeaderboardEnrollmentRevokeRoute),
    EnrollmentCreate(LeaderboardEnrollmentCreateRoute<'request>),
    EnrollmentHealthUpdate(LeaderboardEnrollmentHealthRoute<'request>),
    EnrollmentRotate(LeaderboardEnrollmentRotateRoute<'request>),
    EnrollmentRotationAcknowledgement(LeaderboardEnrollmentAcknowledgementRoute<'request>),
}

impl LeaderboardOrdinaryRoute<'_> {
    /// return the existing handler family without consuming its typed request.
    pub const fn family(&self) -> LeaderboardOrdinaryRouteFamily {
        match self {
            Self::CheckinStatus(_) => LeaderboardOrdinaryRouteFamily::CheckinStatus,
            Self::PreferencesRead(_) => LeaderboardOrdinaryRouteFamily::PreferencesRead,
            Self::PreferencesUpdate(_) => LeaderboardOrdinaryRouteFamily::PreferencesUpdate,
            Self::VesselCheckin(_) => LeaderboardOrdinaryRouteFamily::VesselCheckin,
            Self::TerminalCheckin(_) => LeaderboardOrdinaryRouteFamily::TerminalCheckin,
            Self::TerminalPresence(_) => LeaderboardOrdinaryRouteFamily::TerminalPresence,
            Self::AccountDelete(_) => LeaderboardOrdinaryRouteFamily::AccountDelete,
            Self::EnrollmentList(_) => LeaderboardOrdinaryRouteFamily::EnrollmentList,
            Self::EnrollmentDisable(_) => LeaderboardOrdinaryRouteFamily::EnrollmentDisable,
            Self::EnrollmentRevoke(_) => LeaderboardOrdinaryRouteFamily::EnrollmentRevoke,
            Self::EnrollmentCreate(_) => LeaderboardOrdinaryRouteFamily::EnrollmentCreate,
            Self::EnrollmentHealthUpdate(_) => {
                LeaderboardOrdinaryRouteFamily::EnrollmentHealthUpdate
            }
            Self::EnrollmentRotate(_) => LeaderboardOrdinaryRouteFamily::EnrollmentRotate,
            Self::EnrollmentRotationAcknowledgement(_) => {
                LeaderboardOrdinaryRouteFamily::EnrollmentRotationAcknowledgement
            }
        }
    }

    /// return the exact registered operation retained by the ordinary resolver.
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        match self {
            Self::CheckinStatus(route) => route.operation,
            Self::PreferencesRead(route) => route.operation,
            Self::PreferencesUpdate(route) => route.operation,
            Self::VesselCheckin(route) => route.operation,
            Self::TerminalCheckin(route) => route.operation,
            Self::TerminalPresence(route) => route.operation,
            Self::AccountDelete(route) => route.operation,
            Self::EnrollmentList(route) => route.operation,
            Self::EnrollmentDisable(route) => route.operation,
            Self::EnrollmentRevoke(route) => route.operation,
            Self::EnrollmentCreate(route) => route.operation,
            Self::EnrollmentHealthUpdate(route) => route.operation,
            Self::EnrollmentRotate(route) => route.operation,
            Self::EnrollmentRotationAcknowledgement(route) => route.operation,
        }
    }
}

/// supported authenticated status projection selected from a decoded opaque identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardCheckinStatusKind {
    Terminal,
    Vessel,
}

/// one terminal or vessel participation-status read.
pub struct LeaderboardCheckinStatusRoute {
    operation: &'static BackendHttpOperation,
    method: AuthenticatedLeaderboardMethod,
    kind: LeaderboardCheckinStatusKind,
    entity_id: String,
}

impl LeaderboardCheckinStatusRoute {
    /// preserve whether the canonical registration selected terminal or vessel status.
    pub const fn kind(&self) -> LeaderboardCheckinStatusKind {
        self.kind
    }

    /// preserve the exact GET or HEAD response-planning method.
    pub const fn method(&self) -> AuthenticatedLeaderboardMethod {
        self.method
    }

    /// borrow the decoded opaque identity retained for the existing handler.
    pub fn entity_id(&self) -> &str {
        &self.entity_id
    }

    /// execute through the existing feature admission and status effect owner.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &mut E,
        status: &mut S,
    ) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
    where
        E: AuthenticatedLeaderboardEffects,
        S: AuthenticatedLeaderboardStatusPort,
    {
        match self.kind {
            LeaderboardCheckinStatusKind::Terminal => {
                read_terminal_checkin_status(user, &self.entity_id, effects, status).await
            }
            LeaderboardCheckinStatusKind::Vessel => {
                read_vessel_checkin_status(user, &self.entity_id, effects, status).await
            }
        }
    }
}

/// one authenticated preference GET or HEAD.
pub struct LeaderboardPreferencesReadRoute {
    operation: &'static BackendHttpOperation,
    method: AuthenticatedLeaderboardMethod,
}

impl LeaderboardPreferencesReadRoute {
    /// preserve the exact GET or HEAD response-planning method.
    pub const fn method(&self) -> AuthenticatedLeaderboardMethod {
        self.method
    }

    /// execute through the existing feature admission and preference read owner.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &mut E,
        status: &mut S,
    ) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
    where
        E: AuthenticatedLeaderboardEffects,
        S: AuthenticatedLeaderboardStatusPort,
    {
        read_leaderboard_preferences(user, effects, status).await
    }
}

/// one authenticated already-decoded preference update.
pub struct LeaderboardPreferencesUpdateRoute {
    operation: &'static BackendHttpOperation,
    update: AuthenticatedLeaderboardPreferencesUpdate,
}

impl LeaderboardPreferencesUpdateRoute {
    /// execute through the existing locked preference policy owner.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &mut E,
        status: &mut S,
    ) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
    where
        E: AuthenticatedLeaderboardEffects,
        S: AuthenticatedLeaderboardStatusPort,
    {
        update_leaderboard_preferences(user, self.update, effects, status).await
    }
}

/// one authenticated already-validated vessel check-in.
pub struct LeaderboardVesselCheckinRoute {
    operation: &'static BackendHttpOperation,
    checkin: AuthenticatedVesselCheckin,
}

impl LeaderboardVesselCheckinRoute {
    /// execute through the existing feature and vessel transaction contexts.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &mut E,
        status: &mut S,
    ) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
    where
        E: AuthenticatedLeaderboardEffects,
        S: AuthenticatedLeaderboardStatusPort,
    {
        create_vessel_checkin(user, self.checkin, effects, status).await
    }
}

/// one authenticated already-validated terminal check-in.
pub struct LeaderboardTerminalCheckinRoute {
    operation: &'static BackendHttpOperation,
    location: AuthenticatedTerminalLocation,
}

impl LeaderboardTerminalCheckinRoute {
    /// execute through the existing feature and terminal transaction contexts.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &mut E,
        status: &mut S,
    ) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
    where
        E: AuthenticatedLeaderboardEffects,
        S: AuthenticatedLeaderboardStatusPort,
    {
        create_terminal_checkin(user, self.location, effects, status).await
    }
}

/// one authenticated already-validated terminal presence observation.
pub struct LeaderboardTerminalPresenceRoute {
    operation: &'static BackendHttpOperation,
    location: AuthenticatedTerminalLocation,
}

impl LeaderboardTerminalPresenceRoute {
    /// execute through the existing feature and terminal presence contexts.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &mut E,
        status: &mut S,
    ) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
    where
        E: AuthenticatedLeaderboardEffects,
        S: AuthenticatedLeaderboardStatusPort,
    {
        record_terminal_presence(user, self.location, effects, status).await
    }
}

/// one authenticated leaderboard-account anonymization.
pub struct LeaderboardAccountDeleteRoute {
    operation: &'static BackendHttpOperation,
}

impl LeaderboardAccountDeleteRoute {
    /// execute through the existing feature and account transaction contexts.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &mut E,
        status: &mut S,
    ) -> Result<AuthenticatedLeaderboardWireResponse, ScheduleWireError>
    where
        E: AuthenticatedLeaderboardEffects,
        S: AuthenticatedLeaderboardStatusPort,
    {
        delete_leaderboard_account(user, effects, status).await
    }
}

/// one authenticated enrollment-list GET or HEAD.
pub struct LeaderboardEnrollmentListRoute {
    operation: &'static BackendHttpOperation,
    method: AuthenticatedEnrollmentAccountMethod,
}

impl LeaderboardEnrollmentListRoute {
    /// preserve the exact GET or HEAD response-planning method.
    pub const fn method(&self) -> AuthenticatedEnrollmentAccountMethod {
        self.method
    }

    /// execute through the existing feature admissions and managed transaction owner.
    pub async fn execute<A, D, S>(
        self,
        user: &AuthorizedUser<'_>,
        now: EnrollmentCleanupDateMilliseconds,
        admission: &mut A,
        database: &mut D,
        status: &mut S,
    ) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError>
    where
        A: AuthenticatedEnrollmentAdmission,
        D: AuthenticatedEnrollmentAccountDatabase,
        S: AuthenticatedEnrollmentRevokeStatusPort,
    {
        list_authenticated_enrollment_route(user, now, admission, database, status).await
    }
}

/// one authenticated account-wide enrollment disable request.
pub struct LeaderboardEnrollmentDisableRoute<'request> {
    operation: &'static BackendHttpOperation,
    body: AuthenticatedEnrollmentDisableBody<'request>,
}

impl LeaderboardEnrollmentDisableRoute<'_> {
    /// execute through the existing managed enrollment transaction owner.
    pub fn execute<D, S>(
        self,
        user: &AuthorizedUser<'_>,
        now: EnrollmentCleanupDateMilliseconds,
        database: &mut D,
        status: &mut S,
    ) -> Result<AuthenticatedEnrollmentAccountResponse, ScheduleWireError>
    where
        D: AuthenticatedEnrollmentAccountDatabase,
        S: AuthenticatedEnrollmentRevokeStatusPort,
    {
        disable_authenticated_enrollment_route(user, self.body, now, database, status)
    }
}

/// one authenticated subject-owned enrollment revocation.
pub struct LeaderboardEnrollmentRevokeRoute {
    operation: &'static BackendHttpOperation,
    enrollment_id: String,
}

impl LeaderboardEnrollmentRevokeRoute {
    /// borrow the decoded opaque enrollment identity retained for the existing handler.
    pub fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }

    /// execute through the existing feature admissions and revocation transaction owner.
    pub async fn execute<A, D, S>(
        self,
        user: &AuthorizedUser<'_>,
        now: EnrollmentCleanupDateMilliseconds,
        admission: &mut A,
        database: &mut D,
        status: &mut S,
    ) -> Result<AuthenticatedEnrollmentRevokeResponse, ScheduleWireError>
    where
        A: AuthenticatedEnrollmentAdmission,
        D: NativeEnrollmentRevocationDatabase,
        S: AuthenticatedEnrollmentRevokeStatusPort,
    {
        revoke_authenticated_enrollment(user, &self.enrollment_id, now, admission, database, status)
            .await
    }
}

/// one admitted create registration with the exact decoded JSON body.
pub struct LeaderboardEnrollmentCreateRoute<'request> {
    operation: &'static BackendHttpOperation,
    body: &'request JsonValue,
}

impl LeaderboardEnrollmentCreateRoute<'_> {
    /// enter the existing admission and managed creation owner.
    pub async fn execute<A, H, S, C, R, D, I>(
        self,
        user: &AuthorizedUser<'_>,
        now: EnrollmentCleanupDateMilliseconds,
        ports: EnrollmentLifecycleCreatePorts<'_, A, H, S, C, R, D, I>,
    ) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
    where
        A: AuthenticatedEnrollmentAdmission,
        H: EnrollmentLifecycleNonceHasher,
        S: AuthenticatedEnrollmentRevokeStatusPort,
        C: EnrollmentLifecycleIssueConfigurationPort,
        R: NativeEnrollmentCreateReadiness,
        D: NativeEnrollmentCreateServiceDatabase,
        I: NativeEnrollmentCreateServiceIssuer,
    {
        create_authenticated_enrollment_route(user, self.body, now, ports).await
    }
}

/// one admitted health registration with the exact decoded route identity and JSON body.
pub struct LeaderboardEnrollmentHealthRoute<'request> {
    operation: &'static BackendHttpOperation,
    enrollment_id: String,
    body: &'request JsonValue,
}

impl LeaderboardEnrollmentHealthRoute<'_> {
    /// retain the decoded enrollment identity without normalizing it.
    pub fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }

    /// enter the existing admission and managed health owner.
    pub async fn execute<A, H, S, D>(
        self,
        user: &AuthorizedUser<'_>,
        now: EnrollmentCleanupDateMilliseconds,
        ports: EnrollmentLifecycleHealthAckPorts<'_, A, H, S, D>,
    ) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
    where
        A: AuthenticatedEnrollmentAdmission,
        H: EnrollmentLifecycleNonceHasher,
        S: AuthenticatedEnrollmentRevokeStatusPort,
        D: NativeEnrollmentHealthAckServiceDatabase,
    {
        update_authenticated_enrollment_health_route(
            user,
            &self.enrollment_id,
            self.body,
            now,
            ports,
        )
        .await
    }
}

/// one admitted rotation registration retaining decoded identity and JSON body.
pub struct LeaderboardEnrollmentRotateRoute<'request> {
    operation: &'static BackendHttpOperation,
    enrollment_id: String,
    body: &'request JsonValue,
}

impl LeaderboardEnrollmentRotateRoute<'_> {
    /// retain the decoded enrollment identity without normalizing it.
    pub fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }

    /// enter the existing admission and managed rotation owner.
    pub async fn execute<A, H, S, C, R, D, I>(
        self,
        user: &AuthorizedUser<'_>,
        now: EnrollmentCleanupDateMilliseconds,
        ports: EnrollmentLifecycleRotatePorts<'_, A, H, S, C, R, D, I>,
    ) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
    where
        A: AuthenticatedEnrollmentAdmission,
        H: EnrollmentLifecycleNonceHasher,
        S: AuthenticatedEnrollmentRevokeStatusPort,
        C: EnrollmentLifecycleIssueConfigurationPort,
        R: NativeEnrollmentRotationReadiness,
        D: NativeEnrollmentRotationServiceDatabase,
        I: NativeEnrollmentRotationCredentialIssuer,
    {
        rotate_authenticated_enrollment_route(user, &self.enrollment_id, self.body, now, ports)
            .await
    }
}

/// one admitted rotation acknowledgement with the decoded identity and JSON body.
pub struct LeaderboardEnrollmentAcknowledgementRoute<'request> {
    operation: &'static BackendHttpOperation,
    enrollment_id: String,
    body: &'request JsonValue,
}

impl LeaderboardEnrollmentAcknowledgementRoute<'_> {
    /// retain the decoded enrollment identity without normalizing it.
    pub fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }

    /// enter the existing admission and managed acknowledgement owner.
    pub async fn execute<A, H, S, D>(
        self,
        user: &AuthorizedUser<'_>,
        now: EnrollmentCleanupDateMilliseconds,
        ports: EnrollmentLifecycleHealthAckPorts<'_, A, H, S, D>,
    ) -> Result<EnrollmentLifecycleWireResponse, ScheduleWireError>
    where
        A: AuthenticatedEnrollmentAdmission,
        H: EnrollmentLifecycleNonceHasher,
        S: AuthenticatedEnrollmentRevokeStatusPort,
        D: NativeEnrollmentHealthAckServiceDatabase,
    {
        acknowledge_authenticated_enrollment_rotation_route(
            user,
            &self.enrollment_id,
            self.body,
            now,
            ports,
        )
        .await
    }
}

/// dispatch one canonical registered leaderboard operation without owning error responses.
pub fn dispatch_leaderboard_ordinary<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: LeaderboardOrdinaryDispatchInput<'request>,
) -> LeaderboardOrdinaryDispatch<'request> {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => {
            return LeaderboardOrdinaryDispatch::Handoff(
                LeaderboardOrdinaryDispatchHandoff::OrdinaryMiddleware,
            );
        }
    };
    // reject unrelated registrations before decoding any route-local values
    if operation.surface != "api-leaderboards" {
        return LeaderboardOrdinaryDispatch::Handoff(
            LeaderboardOrdinaryDispatchHandoff::NotLeaderboardOperation,
        );
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return LeaderboardOrdinaryDispatch::Handoff(
                LeaderboardOrdinaryDispatchHandoff::RouteParameters(error),
            );
        }
    };
    dispatch_registered_leaderboard(
        operation,
        resolution.ingress().request().method,
        &parameters,
        input.body,
    )
}

/// bind one exact registered operation to its existing typed route owner.
fn dispatch_registered_leaderboard<'request>(
    operation: &'static BackendHttpOperation,
    method: &str,
    parameters: &[DecodedRouteParameter<'_>],
    body: LeaderboardOrdinaryDispatchBody<'request>,
) -> LeaderboardOrdinaryDispatch<'request> {
    let route = match (operation.id, method) {
        (CREATE_ENROLLMENT, "POST") => {
            let LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(body) = body else {
                return body_decoder(LeaderboardOrdinaryBodyProfile::EnrollmentLifecycle);
            };
            LeaderboardOrdinaryRoute::EnrollmentCreate(LeaderboardEnrollmentCreateRoute {
                operation,
                body,
            })
        }
        (UPDATE_ENROLLMENT_HEALTH, "PUT")
        | (ROTATE_ENROLLMENT, "POST")
        | (ACKNOWLEDGE_ENROLLMENT_ROTATION, "POST") => {
            let enrollment_id = match parameter(parameters, "enrollmentId") {
                Ok(enrollment_id) => enrollment_id,
                Err(handoff) => return LeaderboardOrdinaryDispatch::Handoff(handoff),
            };
            let LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(body) = body else {
                return body_decoder(LeaderboardOrdinaryBodyProfile::EnrollmentLifecycle);
            };
            // bind each exact registered method to its distinct lifecycle owner.
            match operation.id {
                UPDATE_ENROLLMENT_HEALTH => LeaderboardOrdinaryRoute::EnrollmentHealthUpdate(
                    LeaderboardEnrollmentHealthRoute {
                        operation,
                        enrollment_id,
                        body,
                    },
                ),
                ROTATE_ENROLLMENT => {
                    LeaderboardOrdinaryRoute::EnrollmentRotate(LeaderboardEnrollmentRotateRoute {
                        operation,
                        enrollment_id,
                        body,
                    })
                }
                ACKNOWLEDGE_ENROLLMENT_ROTATION => {
                    LeaderboardOrdinaryRoute::EnrollmentRotationAcknowledgement(
                        LeaderboardEnrollmentAcknowledgementRoute {
                            operation,
                            enrollment_id,
                            body,
                        },
                    )
                }
                _ => unreachable!("matched exact enrollment lifecycle registration"),
            }
        }
        (DISABLE_ENROLLMENTS, "POST") => {
            let body = match body {
                LeaderboardOrdinaryDispatchBody::DisableEnrollments(body) => body,
                _ => return body_decoder(LeaderboardOrdinaryBodyProfile::DisableEnrollments),
            };
            LeaderboardOrdinaryRoute::EnrollmentDisable(LeaderboardEnrollmentDisableRoute {
                operation,
                body,
            })
        }
        (LIST_ENROLLMENTS, "GET" | "HEAD") => {
            LeaderboardOrdinaryRoute::EnrollmentList(LeaderboardEnrollmentListRoute {
                operation,
                method: enrollment_read_method(method),
            })
        }
        (REVOKE_ENROLLMENT, "DELETE") => {
            let enrollment_id = match parameter(parameters, "enrollmentId") {
                Ok(enrollment_id) => enrollment_id,
                Err(handoff) => return LeaderboardOrdinaryDispatch::Handoff(handoff),
            };
            LeaderboardOrdinaryRoute::EnrollmentRevoke(LeaderboardEnrollmentRevokeRoute {
                operation,
                enrollment_id,
            })
        }
        (DELETE_ACCOUNT, "DELETE") => {
            LeaderboardOrdinaryRoute::AccountDelete(LeaderboardAccountDeleteRoute { operation })
        }
        (TERMINAL_STATUS, "GET" | "HEAD") => {
            let entity_id = match parameter(parameters, "terminalId") {
                Ok(entity_id) => entity_id,
                Err(handoff) => return LeaderboardOrdinaryDispatch::Handoff(handoff),
            };
            LeaderboardOrdinaryRoute::CheckinStatus(LeaderboardCheckinStatusRoute {
                operation,
                method: leaderboard_method(method),
                kind: LeaderboardCheckinStatusKind::Terminal,
                entity_id,
            })
        }
        (VESSEL_STATUS, "GET" | "HEAD") => {
            let entity_id = match parameter(parameters, "vesselId") {
                Ok(entity_id) => entity_id,
                Err(handoff) => return LeaderboardOrdinaryDispatch::Handoff(handoff),
            };
            LeaderboardOrdinaryRoute::CheckinStatus(LeaderboardCheckinStatusRoute {
                operation,
                method: leaderboard_method(method),
                kind: LeaderboardCheckinStatusKind::Vessel,
                entity_id,
            })
        }
        (CREATE_VESSEL_CHECKIN, "POST") => {
            let checkin = match body {
                LeaderboardOrdinaryDispatchBody::VesselCheckin(checkin) => checkin,
                _ => return body_decoder(LeaderboardOrdinaryBodyProfile::VesselCheckin),
            };
            LeaderboardOrdinaryRoute::VesselCheckin(LeaderboardVesselCheckinRoute {
                operation,
                checkin,
            })
        }
        (READ_PREFERENCES, "GET" | "HEAD") => {
            LeaderboardOrdinaryRoute::PreferencesRead(LeaderboardPreferencesReadRoute {
                operation,
                method: leaderboard_method(method),
            })
        }
        (UPDATE_PREFERENCES, "PUT") => {
            let update = match body {
                LeaderboardOrdinaryDispatchBody::Preferences(update) => update,
                _ => return body_decoder(LeaderboardOrdinaryBodyProfile::Preferences),
            };
            LeaderboardOrdinaryRoute::PreferencesUpdate(LeaderboardPreferencesUpdateRoute {
                operation,
                update,
            })
        }
        (RECORD_TERMINAL_PRESENCE, "POST") => {
            let location = match body {
                LeaderboardOrdinaryDispatchBody::TerminalLocation(location) => location,
                _ => return body_decoder(LeaderboardOrdinaryBodyProfile::TerminalLocation),
            };
            LeaderboardOrdinaryRoute::TerminalPresence(LeaderboardTerminalPresenceRoute {
                operation,
                location,
            })
        }
        (CREATE_TERMINAL_CHECKIN, "POST") => {
            let location = match body {
                LeaderboardOrdinaryDispatchBody::TerminalLocation(location) => location,
                _ => return body_decoder(LeaderboardOrdinaryBodyProfile::TerminalLocation),
            };
            LeaderboardOrdinaryRoute::TerminalCheckin(LeaderboardTerminalCheckinRoute {
                operation,
                location,
            })
        }
        _ => {
            return LeaderboardOrdinaryDispatch::Handoff(
                LeaderboardOrdinaryDispatchHandoff::NotLeaderboardOperation,
            );
        }
    };
    LeaderboardOrdinaryDispatch::Route(route)
}

/// copy one actual decoded route component, never its encoded request spelling.
fn parameter(
    parameters: &[DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, LeaderboardOrdinaryDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(LeaderboardOrdinaryDispatchHandoff::MissingRouteParameter(
            name,
        ))
}

/// return control to the exact body decoder required by the selected handler.
const fn body_decoder<'request>(
    profile: LeaderboardOrdinaryBodyProfile,
) -> LeaderboardOrdinaryDispatch<'request> {
    LeaderboardOrdinaryDispatch::Handoff(LeaderboardOrdinaryDispatchHandoff::BodyDecoder(profile))
}

/// project one already-matched authenticated leaderboard method.
fn leaderboard_method(method: &str) -> AuthenticatedLeaderboardMethod {
    match method {
        "HEAD" => AuthenticatedLeaderboardMethod::Head,
        "GET" => AuthenticatedLeaderboardMethod::Get,
        _ => unreachable!("leaderboard read method was matched before projection"),
    }
}

/// project one already-matched enrollment-list method.
fn enrollment_read_method(method: &str) -> AuthenticatedEnrollmentAccountMethod {
    match method {
        "HEAD" => AuthenticatedEnrollmentAccountMethod::Head,
        "GET" => AuthenticatedEnrollmentAccountMethod::Get,
        _ => unreachable!("enrollment read method was matched before projection"),
    }
}

#[cfg(test)]
#[path = "leaderboard_ordinary_dispatch_tests.rs"]
mod tests;
