//! Bind canonical account-facing ordinary registrations to their existing typed handlers.
//!
//! This boundary neither authenticates nor decodes request bodies. Authenticated routes
//! require an already-admitted `AuthorizedUser`, ticket routes retain their existing
//! optional-auth admission, and body-consuming routes accept only their decoded input type.

use js_json_text::Json;

use crate::{
    contract::{HttpMethod, WsfStatus},
    http::application_auth::{AuthEffects, AuthInput, AuthorizedUser},
    persistence::{
        supporter_management_admission::{
            SupporterManagementAdmissionDatabase, SupporterManagementIpHasher,
            SupporterManagementIpSecretSource,
        },
        supporter_management_read_sql::SupporterManagementSubscriptionSqlTransport,
    },
};

use super::{
    feature_me::{FeatureMeEffects, FeatureMeResponse, handle_get_feature_me_with_status},
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{
        IosMigrationAdmission, IosMigrationReadMethod, IosMigrationRequestJson, IosMigrationRoute,
        IosMigrationRouteError, IosMigrationWireResponse,
    },
    ordinary_api_dispatch::{
        DecodedRouteParameter, OrdinaryApiEndpoint, OrdinaryApiResolution,
        OrdinaryApiResolutionKind, RouteParameterDecodeError,
    },
    public_schedule_json::ScheduleWireError,
    supporter_management::SupporterManagementProviderPort,
    supporter_management_application::{
        SupporterManagementApplication, SupporterManagementApplicationFailure,
        SupporterManagementApplicationPorts,
    },
    supporter_management_route_wire::{
        SupporterManagementRouteStatusPort, SupporterManagementWireStart,
        start_supporter_management_wire,
    },
    supporter_preferences::SupporterPreferencesEffects,
    supporter_preferences_route_wire::{
        SupporterPreferencesWireResponse, update_supporter_preferences_wire,
    },
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::{
        SupporterStatusReadMethod, SupporterStatusRouteStatusPort, SupporterStatusWireResponse,
        get_supporter_status_wire, reconcile_supporter_status_wire,
    },
    ticket_delete_route_wire::TicketDeleteWireResponse,
    ticket_lookup_service::{TicketLookupEffects, TicketTaskSpawner},
    ticket_read_route::{TicketReadRoute, TicketReadRouteError, TicketReadRouteStatusPort},
    ticket_read_route_wire::{TicketReadMethod, TicketReadWireResponse},
    user_delete::{UserDeleteEffects, UserDeleteInput},
    user_read::UserReadEffects,
    user_route_wire::{
        UserReadMethod, UserRouteStatusPort, UserWireResponse, delete_current_user_wire,
        get_current_user_wire, post_current_user_wire,
    },
    user_update::{UserUpdateEffects, UserUpdateJson},
};

const GET_CURRENT_USER: &str = "getCurrentUser";
const UPDATE_CURRENT_USER: &str = "updateCurrentUser";
const DELETE_CURRENT_USER: &str = "deleteCurrentUser";
const GET_TICKET: &str = "getTicket";

const FEATURE_ME: &str = "http.api-features.get.api-features-me";
const DELETE_TICKET: &str = "http.api-tickets.delete.api-tickets-ticketid";
const IOS_STATUS: &str = "http.api-ios-migration.get.api-ios-migration-status";
const IOS_VERIFICATION: &str = "http.api-ios-migration.post.api-ios-migration-verification-email";
const IOS_LINK: &str = "http.api-ios-migration.post.api-ios-migration-link";
const SUPPORTER_STATUS: &str = "http.api-supporter.get.api-supporter";
const SUPPORTER_RECONCILE: &str = "http.api-supporter.post.api-supporter-reconcile";
const SUPPORTER_PREFERENCES: &str = "http.api-supporter.put.api-supporter-preferences";
const SUPPORTER_MANAGEMENT: &str = "http.api-supporter.post.api-supporter-management";

/// One nonterminal return to an already-installed middleware or parameter owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountOrdinaryDispatchHandoff {
    OrdinaryMiddleware,
    NotAccountOperation,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
}

/// The actual existing owner selected for one canonical account operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountOrdinaryRouteFamily {
    UserRead,
    UserUpdate,
    UserDelete,
    TicketRead,
    TicketDelete,
    FeatureMe,
    SupporterStatus,
    SupporterReconcile,
    SupporterPreferences,
    SupporterManagement,
    IosMigrationStatus,
    IosMigrationVerification,
    IosMigrationLink,
}

/// A canonical account route ready for its existing handler, or a nonterminal handoff.
pub enum AccountOrdinaryDispatch {
    Route(AccountOrdinaryRoute),
    Handoff(AccountOrdinaryDispatchHandoff),
}

/// Every selected account-facing registration grouped by its current route owner.
pub enum AccountOrdinaryRoute {
    UserRead(CurrentUserReadRoute),
    UserUpdate(CurrentUserUpdateRoute),
    UserDelete(CurrentUserDeleteRoute),
    TicketRead(AccountTicketReadRoute),
    TicketDelete(AccountTicketDeleteRoute),
    FeatureMe(FeatureMeRoute),
    SupporterStatus(SupporterStatusRoute),
    SupporterReconcile(SupporterReconcileRoute),
    SupporterPreferences(SupporterPreferencesRoute),
    SupporterManagement(SupporterManagementRoute),
    IosMigrationStatus(IosMigrationStatusRoute),
    IosMigrationVerification(IosMigrationVerificationRoute),
    IosMigrationLink(IosMigrationLinkRoute),
}

impl AccountOrdinaryRoute {
    /// Return the existing handler family without consuming its route values.
    pub const fn family(&self) -> AccountOrdinaryRouteFamily {
        match self {
            Self::UserRead(_) => AccountOrdinaryRouteFamily::UserRead,
            Self::UserUpdate(_) => AccountOrdinaryRouteFamily::UserUpdate,
            Self::UserDelete(_) => AccountOrdinaryRouteFamily::UserDelete,
            Self::TicketRead(_) => AccountOrdinaryRouteFamily::TicketRead,
            Self::TicketDelete(_) => AccountOrdinaryRouteFamily::TicketDelete,
            Self::FeatureMe(_) => AccountOrdinaryRouteFamily::FeatureMe,
            Self::SupporterStatus(_) => AccountOrdinaryRouteFamily::SupporterStatus,
            Self::SupporterReconcile(_) => AccountOrdinaryRouteFamily::SupporterReconcile,
            Self::SupporterPreferences(_) => AccountOrdinaryRouteFamily::SupporterPreferences,
            Self::SupporterManagement(_) => AccountOrdinaryRouteFamily::SupporterManagement,
            Self::IosMigrationStatus(_) => AccountOrdinaryRouteFamily::IosMigrationStatus,
            Self::IosMigrationVerification(_) => {
                AccountOrdinaryRouteFamily::IosMigrationVerification
            }
            Self::IosMigrationLink(_) => AccountOrdinaryRouteFamily::IosMigrationLink,
        }
    }

    /// Return the exact canonical endpoint retained by the ordinary resolver.
    pub const fn operation(&self) -> OrdinaryApiEndpoint {
        match self {
            Self::UserRead(route) => route.operation,
            Self::UserUpdate(route) => route.operation,
            Self::UserDelete(route) => route.operation,
            Self::TicketRead(route) => route.operation,
            Self::TicketDelete(route) => route.operation,
            Self::FeatureMe(route) => route.operation,
            Self::SupporterStatus(route) => route.operation,
            Self::SupporterReconcile(route) => route.operation,
            Self::SupporterPreferences(route) => route.operation,
            Self::SupporterManagement(route) => route.operation,
            Self::IosMigrationStatus(route) => route.operation,
            Self::IosMigrationVerification(route) => route.operation,
            Self::IosMigrationLink(route) => route.operation,
        }
    }
}

/// One authenticated current-user GET or implicit HEAD.
pub struct CurrentUserReadRoute {
    operation: OrdinaryApiEndpoint,
    method: UserReadMethod,
}

impl CurrentUserReadRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> UserReadMethod {
        self.method
    }

    /// Execute only after the required-auth boundary supplied a verified user.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: &mut S,
    ) -> Result<UserWireResponse, ScheduleWireError>
    where
        E: UserReadEffects,
        S: UserRouteStatusPort,
    {
        get_current_user_wire(user, effects, status).await
    }
}

/// One authenticated current-user POST retaining the source API method.
pub struct CurrentUserUpdateRoute {
    operation: OrdinaryApiEndpoint,
}

impl CurrentUserUpdateRoute {
    /// Execute the existing typed settings mutation with an already-decoded body.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        input: &UserUpdateJson,
        effects: &E,
        status: &mut S,
    ) -> Result<UserWireResponse, ScheduleWireError>
    where
        E: UserUpdateEffects,
        S: UserRouteStatusPort,
    {
        post_current_user_wire(user, input, effects, status).await
    }
}

/// One authenticated current-account DELETE.
pub struct CurrentUserDeleteRoute {
    operation: OrdinaryApiEndpoint,
}

impl CurrentUserDeleteRoute {
    /// Execute the existing confirmation and deletion handler with decoded fields.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        input: UserDeleteInput<'_>,
        effects: &E,
        status: &mut S,
    ) -> Result<UserWireResponse, ScheduleWireError>
    where
        E: UserDeleteEffects,
        S: UserRouteStatusPort,
    {
        delete_current_user_wire(user, input, effects, status).await
    }
}

/// One sensitive ticket GET or implicit HEAD with a decoded opaque identifier.
pub struct AccountTicketReadRoute {
    operation: OrdinaryApiEndpoint,
    method: TicketReadMethod,
    ticket_id: String,
}

impl AccountTicketReadRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> TicketReadMethod {
        self.method
    }

    /// Borrow the decoded identifier retained for the existing ticket handler.
    pub fn ticket_id(&self) -> &str {
        &self.ticket_id
    }

    /// Execute through the existing optional-auth and lookup-service admission.
    pub async fn execute<'request, E, T, A, S>(
        self,
        route: &TicketReadRoute<E, T>,
        input: AuthInput<'request>,
        auth: &mut A,
        status: &mut S,
    ) -> Result<TicketReadWireResponse, TicketReadRouteError<A::Error>>
    where
        E: TicketLookupEffects,
        T: TicketTaskSpawner,
        A: AuthEffects,
        S: TicketReadRouteStatusPort,
    {
        route.read(&self.ticket_id, input, auth, status).await
    }
}

/// One ticket-cache DELETE with a decoded opaque identifier.
pub struct AccountTicketDeleteRoute {
    operation: OrdinaryApiEndpoint,
    ticket_id: String,
}

impl AccountTicketDeleteRoute {
    /// Borrow the decoded identifier retained for the existing ticket handler.
    pub fn ticket_id(&self) -> &str {
        &self.ticket_id
    }

    /// Execute through the same optional-auth and lookup-service owner as ticket reads.
    pub async fn execute<'request, E, T, A, S>(
        self,
        route: &TicketReadRoute<E, T>,
        input: AuthInput<'request>,
        auth: &mut A,
        status: &mut S,
    ) -> Result<TicketDeleteWireResponse, TicketReadRouteError<A::Error>>
    where
        E: TicketLookupEffects,
        T: TicketTaskSpawner,
        A: AuthEffects,
        S: TicketReadRouteStatusPort,
    {
        route.delete(&self.ticket_id, input, auth, status).await
    }
}

/// One authenticated subject-aware feature GET or implicit HEAD.
pub struct FeatureMeRoute {
    operation: OrdinaryApiEndpoint,
    method: HttpMethod,
}

impl FeatureMeRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> HttpMethod {
        self.method
    }

    /// Execute only after the required-auth boundary supplied a verified user.
    pub async fn execute<E: FeatureMeEffects>(
        self,
        user: &AuthorizedUser<'_>,
        status: impl FnOnce() -> WsfStatus,
        effects: &E,
    ) -> FeatureMeResponse {
        handle_get_feature_me_with_status(user, status, effects).await
    }
}

/// One authenticated supporter status GET or implicit HEAD.
pub struct SupporterStatusRoute {
    operation: OrdinaryApiEndpoint,
    method: SupporterStatusReadMethod,
}

impl SupporterStatusRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> SupporterStatusReadMethod {
        self.method
    }

    /// Execute the existing token-time-aware supporter status handler.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: &mut S,
    ) -> Result<SupporterStatusWireResponse, ScheduleWireError>
    where
        E: SupporterStatusEffects,
        S: SupporterStatusRouteStatusPort,
    {
        get_supporter_status_wire(user, effects, status).await
    }
}

/// One authenticated supporter reconciliation POST.
pub struct SupporterReconcileRoute {
    operation: OrdinaryApiEndpoint,
}

impl SupporterReconcileRoute {
    /// Execute the existing token-time-aware provider reconciliation handler.
    pub async fn execute<E, S>(
        self,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: &mut S,
    ) -> Result<SupporterStatusWireResponse, ScheduleWireError>
    where
        E: SupporterStatusEffects,
        S: SupporterStatusRouteStatusPort,
    {
        reconcile_supporter_status_wire(user, effects, status).await
    }
}

/// One authenticated supporter preference PUT.
pub struct SupporterPreferencesRoute {
    operation: OrdinaryApiEndpoint,
}

impl SupporterPreferencesRoute {
    /// Execute the existing JSON projection and subject-scoped preference handler.
    pub async fn execute<E, J>(
        self,
        user: &AuthorizedUser<'_>,
        json: &J,
        root: Option<J::Node>,
        status: impl FnOnce() -> WsfStatus,
        effects: &E,
    ) -> Result<SupporterPreferencesWireResponse, ScheduleWireError>
    where
        E: SupporterPreferencesEffects,
        J: Json,
    {
        update_supporter_preferences_wire(user, json, root, status, effects).await
    }
}

/// One authenticated two-phase supporter management POST.
pub struct SupporterManagementRoute {
    operation: OrdinaryApiEndpoint,
}

impl SupporterManagementRoute {
    /// Start the existing admission, subscription read, and provider handoff.
    pub async fn start<T, D, S, H, P, Status>(
        self,
        application: &mut SupporterManagementApplication,
        user: &AuthorizedUser<'_>,
        caller_ip: Option<&str>,
        ports: SupporterManagementApplicationPorts<'_, T, D, S, H, P>,
        status: &mut Status,
    ) -> Result<
        SupporterManagementWireStart<SupporterManagementApplicationFailure<T, D, H, P>>,
        ScheduleWireError,
    >
    where
        T: SupporterManagementSubscriptionSqlTransport,
        T::Error: 'static,
        D: SupporterManagementAdmissionDatabase,
        S: SupporterManagementIpSecretSource,
        H: SupporterManagementIpHasher,
        P: SupporterManagementProviderPort,
        Status: SupporterManagementRouteStatusPort,
    {
        start_supporter_management_wire(application, user, caller_ip, ports, status).await
    }
}

/// One authenticated iOS migration status GET or implicit HEAD.
pub struct IosMigrationStatusRoute {
    operation: OrdinaryApiEndpoint,
    method: IosMigrationReadMethod,
}

impl IosMigrationStatusRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> IosMigrationReadMethod {
        self.method
    }

    /// Execute through the existing migration route owner.
    pub async fn execute<E: IosMigrationEffects>(
        self,
        route: &IosMigrationRoute,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<IosMigrationWireResponse, IosMigrationRouteError> {
        route.status(user, status, effects).await
    }
}

/// One authenticated, nested-rate-limited iOS verification POST.
pub struct IosMigrationVerificationRoute {
    operation: OrdinaryApiEndpoint,
}

impl IosMigrationVerificationRoute {
    /// Execute through the existing migration limiter and verification handler.
    pub async fn execute<E: IosMigrationEffects>(
        self,
        route: &IosMigrationRoute,
        user: &AuthorizedUser<'_>,
        admission: IosMigrationAdmission,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<IosMigrationWireResponse, IosMigrationRouteError> {
        route.verification(user, admission, status, effects).await
    }
}

/// One authenticated, nested-rate-limited iOS identity-link POST.
pub struct IosMigrationLinkRoute {
    operation: OrdinaryApiEndpoint,
}

/// One decoded migration-link body keeps its JSON view and root together.
pub struct IosMigrationLinkInput<'a, J: IosMigrationRequestJson> {
    pub json: &'a J,
    pub root: Option<J::Node>,
}

impl IosMigrationLinkRoute {
    /// Execute through the existing migration JSON projection, limiter, and handler.
    pub async fn execute<E, J>(
        self,
        route: &IosMigrationRoute,
        user: &AuthorizedUser<'_>,
        admission: IosMigrationAdmission,
        input: IosMigrationLinkInput<'_, J>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<IosMigrationWireResponse, IosMigrationRouteError>
    where
        E: IosMigrationEffects,
        J: IosMigrationRequestJson,
    {
        route
            .link(user, admission, input.json, input.root, status, effects)
            .await
    }
}

/// Dispatch one canonical account operation without owning middleware error responses.
pub fn dispatch_account_ordinary(
    resolution: &OrdinaryApiResolution<'_, '_>,
) -> AccountOrdinaryDispatch {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(operation) => operation,
        _ => {
            return AccountOrdinaryDispatch::Handoff(
                AccountOrdinaryDispatchHandoff::OrdinaryMiddleware,
            );
        }
    };
    // reject unrelated canonical registrations before decoding any route-local values
    if !is_account_operation(operation) {
        return AccountOrdinaryDispatch::Handoff(
            AccountOrdinaryDispatchHandoff::NotAccountOperation,
        );
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return AccountOrdinaryDispatch::Handoff(
                AccountOrdinaryDispatchHandoff::RouteParameters(error),
            );
        }
    };
    dispatch_account_operation(
        operation,
        resolution.ingress().request().method,
        &parameters,
    )
}

/// Bind one exact operation and method to its existing typed route owner.
fn dispatch_account_operation(
    operation: OrdinaryApiEndpoint,
    method: &str,
    parameters: &[DecodedRouteParameter<'_>],
) -> AccountOrdinaryDispatch {
    let route = match (operation, operation.id(), method) {
        (OrdinaryApiEndpoint::Public(_), GET_CURRENT_USER, "GET" | "HEAD") => {
            AccountOrdinaryRoute::UserRead(CurrentUserReadRoute {
                operation,
                method: user_read_method(method),
            })
        }
        (OrdinaryApiEndpoint::Public(_), UPDATE_CURRENT_USER, "POST") => {
            AccountOrdinaryRoute::UserUpdate(CurrentUserUpdateRoute { operation })
        }
        (OrdinaryApiEndpoint::Public(_), DELETE_CURRENT_USER, "DELETE") => {
            AccountOrdinaryRoute::UserDelete(CurrentUserDeleteRoute { operation })
        }
        (OrdinaryApiEndpoint::Public(_), GET_TICKET, "GET" | "HEAD") => {
            let ticket_id = match parameter(parameters, "ticketId") {
                Ok(ticket_id) => ticket_id,
                Err(handoff) => return AccountOrdinaryDispatch::Handoff(handoff),
            };
            AccountOrdinaryRoute::TicketRead(AccountTicketReadRoute {
                operation,
                method: ticket_read_method(method),
                ticket_id,
            })
        }
        (OrdinaryApiEndpoint::Registered(_), DELETE_TICKET, "DELETE") => {
            let ticket_id = match parameter(parameters, "ticketId") {
                Ok(ticket_id) => ticket_id,
                Err(handoff) => return AccountOrdinaryDispatch::Handoff(handoff),
            };
            AccountOrdinaryRoute::TicketDelete(AccountTicketDeleteRoute {
                operation,
                ticket_id,
            })
        }
        (OrdinaryApiEndpoint::Registered(_), FEATURE_ME, "GET" | "HEAD") => {
            AccountOrdinaryRoute::FeatureMe(FeatureMeRoute {
                operation,
                method: read_http_method(method),
            })
        }
        (OrdinaryApiEndpoint::Registered(_), SUPPORTER_STATUS, "GET" | "HEAD") => {
            AccountOrdinaryRoute::SupporterStatus(SupporterStatusRoute {
                operation,
                method: supporter_read_method(method),
            })
        }
        (OrdinaryApiEndpoint::Registered(_), SUPPORTER_RECONCILE, "POST") => {
            AccountOrdinaryRoute::SupporterReconcile(SupporterReconcileRoute { operation })
        }
        (OrdinaryApiEndpoint::Registered(_), SUPPORTER_PREFERENCES, "PUT") => {
            AccountOrdinaryRoute::SupporterPreferences(SupporterPreferencesRoute { operation })
        }
        (OrdinaryApiEndpoint::Registered(_), SUPPORTER_MANAGEMENT, "POST") => {
            AccountOrdinaryRoute::SupporterManagement(SupporterManagementRoute { operation })
        }
        (OrdinaryApiEndpoint::Registered(_), IOS_STATUS, "GET" | "HEAD") => {
            AccountOrdinaryRoute::IosMigrationStatus(IosMigrationStatusRoute {
                operation,
                method: ios_read_method(method),
            })
        }
        (OrdinaryApiEndpoint::Registered(_), IOS_VERIFICATION, "POST") => {
            AccountOrdinaryRoute::IosMigrationVerification(IosMigrationVerificationRoute {
                operation,
            })
        }
        (OrdinaryApiEndpoint::Registered(_), IOS_LINK, "POST") => {
            AccountOrdinaryRoute::IosMigrationLink(IosMigrationLinkRoute { operation })
        }
        _ => {
            return AccountOrdinaryDispatch::Handoff(
                AccountOrdinaryDispatchHandoff::NotAccountOperation,
            );
        }
    };
    AccountOrdinaryDispatch::Route(route)
}

/// Recognize only the explicit account operation identities owned by this dispatcher.
fn is_account_operation(operation: OrdinaryApiEndpoint) -> bool {
    matches!(
        operation.id(),
        GET_CURRENT_USER
            | UPDATE_CURRENT_USER
            | DELETE_CURRENT_USER
            | GET_TICKET
            | FEATURE_ME
            | DELETE_TICKET
            | IOS_STATUS
            | IOS_VERIFICATION
            | IOS_LINK
            | SUPPORTER_STATUS
            | SUPPORTER_RECONCILE
            | SUPPORTER_PREFERENCES
            | SUPPORTER_MANAGEMENT
    )
}

/// Copy one actual decoded route component, never its encoded request spelling.
fn parameter(
    parameters: &[DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, AccountOrdinaryDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(AccountOrdinaryDispatchHandoff::MissingRouteParameter(name))
}

/// Project the already-matched user GET or implicit HEAD registration.
fn user_read_method(method: &str) -> UserReadMethod {
    match method {
        "HEAD" => UserReadMethod::Head,
        "GET" => UserReadMethod::Get,
        _ => unreachable!("user read method was matched before projection"),
    }
}

/// Project the already-matched ticket GET or implicit HEAD registration.
fn ticket_read_method(method: &str) -> TicketReadMethod {
    match method {
        "HEAD" => TicketReadMethod::Head,
        "GET" => TicketReadMethod::Get,
        _ => unreachable!("ticket read method was matched before projection"),
    }
}

/// Project the already-matched generic GET or implicit HEAD registration.
fn read_http_method(method: &str) -> HttpMethod {
    match method {
        "HEAD" => HttpMethod::Head,
        "GET" => HttpMethod::Get,
        _ => unreachable!("feature read method was matched before projection"),
    }
}

/// Project the already-matched supporter GET or implicit HEAD registration.
fn supporter_read_method(method: &str) -> SupporterStatusReadMethod {
    match method {
        "HEAD" => SupporterStatusReadMethod::Head,
        "GET" => SupporterStatusReadMethod::Get,
        _ => unreachable!("supporter read method was matched before projection"),
    }
}

/// Project the already-matched migration GET or implicit HEAD registration.
fn ios_read_method(method: &str) -> IosMigrationReadMethod {
    match method {
        "HEAD" => IosMigrationReadMethod::Head,
        "GET" => IosMigrationReadMethod::Get,
        _ => unreachable!("migration read method was matched before projection"),
    }
}

#[cfg(test)]
#[path = "account_ordinary_dispatch_tests.rs"]
mod tests;
