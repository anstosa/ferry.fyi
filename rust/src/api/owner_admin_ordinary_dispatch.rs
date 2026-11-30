//! Bind canonical ordinary owner-admin registrations to their existing typed handlers.
//!
//! This boundary accepts only sealed registered operations. It neither authenticates nor
//! confirms mutations itself: every route delegates to the existing owner-first handler and
//! retains decoded path, query, and body values until that handler consumes them.

#[path = "owner_admin_legacy_settings_selectors.rs"]
mod legacy_settings_selectors;
pub(super) use legacy_settings_selectors::{
    OwnerAdminLegacySettingsRoute, select_owner_admin_legacy_settings,
};

use js_json_text::{Json, Kind};

use crate::{
    contract::{HttpMethod, WsfStatus, generated_backend_operations::BackendHttpOperation},
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminTypedConfirmationBody},
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentityEffects},
    },
    persistence::admin_user_support_sql::{
        AdminUserSupportSqlTaskOwner, AdminUserSupportSqlTransport,
    },
};

use super::{
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_feature_route_wire::{
        AdminFeatureWireResponse, read_admin_feature_route, update_admin_feature_kill_switch_route,
        update_admin_feature_route,
    },
    admin_force_sign_out_route::{
        AdminForceSignOutAuth0Effects, AdminForceSignOutDatabase, AdminForceSignOutRequest,
        AdminForceSignOutStatusPort, AdminForceSignOutWireResponse, force_sign_out_admin_user,
    },
    admin_legacy_feature_route::{read_admin_legacy_features, update_admin_legacy_features},
    admin_openai_camera::AdminOpenaiCameraEffects,
    admin_openai_camera_route_wire::{
        AdminOpenaiCameraReadMethod, AdminOpenaiCameraWireResponse, read_admin_openai_camera_route,
    },
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::{
        AdminOperationsReadMethod, AdminOperationsRouteStatusPort, AdminOperationsWireResponse,
        read_admin_operations_wire, run_admin_operation_wire,
    },
    admin_terminal_locations::AdminTerminalLocationEffects,
    admin_terminal_locations_route_wire::{
        AdminTerminalLocationsReadMethod, AdminTerminalLocationsWireResponse,
        put_admin_terminal_locations_route, read_admin_terminal_locations_route,
    },
    admin_test_safe_confirmation::{AdminTestSafeConfirmationResponse, run_test_safe_confirmation},
    admin_ticket_settings::AdminTicketSettingsEffects,
    admin_ticket_settings_route_wire::{
        AdminTicketSettingsReadMethod, AdminTicketSettingsWireResponse,
        put_admin_ticket_settings_route, read_admin_ticket_settings_route,
    },
    admin_user_data_delete::AdminUserDataDeleteEffects,
    admin_user_data_delete_wire::{AdminUserDataDeleteWireResponse, delete_admin_user_data_wire},
    admin_user_read_wire::{
        AdminUserReadWireResponse, read_admin_user_directory_route, read_admin_user_support_route,
    },
    admin_user_support::{
        AdminUserSupportIdentityEffects, AdminUserSupportPublicFailure, AdminUserSupportQuery,
    },
    admin_users_list::{AdminUsersListEffects, AdminUsersListQuery},
    ordinary_api_dispatch::{
        DecodedRouteParameter, OrdinaryApiEndpoint, OrdinaryApiResolution,
        OrdinaryApiResolutionKind, RouteParameterDecodeError,
    },
    public_feature_read::PublicFeatureReadEffects,
    public_features::FeatureFlagName,
    public_schedule_json::ScheduleWireError,
};

const LEGACY_FEATURE_READ: &str = "http.api-admin.get.api-admin-features";
const LEGACY_FEATURE_UPDATE: &str = "http.api-admin.put.api-admin-features";
const TEST_SAFE_ACTION: &str = "http.api-admin.post.api-admin-test-confirmed-safe-action";
const USER_DIRECTORY: &str = "http.api-admin-users.get.api-admin-users";
const USER_SUPPORT: &str = "http.api-admin-users.get.api-admin-users-lookup";
const USER_DATA_DELETE: &str = "http.api-admin-users.delete.api-admin-users-subject";
const USER_FORCE_SIGN_OUT: &str =
    "http.api-admin-users.post.api-admin-users-subject-force-sign-out";
const OPENAI_CAMERAS: &str = "http.api-admin-openai-cameras.get.api-admin-openai-cameras";
const OPERATIONS_READ: &str = "http.api-admin-operations.get.api-admin-operations";
const OPERATION_RUN: &str = "http.api-admin-operations.post.api-admin-operations-operation-run";
const TICKET_SETTINGS_READ: &str = "http.api-admin-tickets.get.api-admin-tickets";
const TICKET_SETTINGS_UPDATE: &str = "http.api-admin-tickets.put.api-admin-tickets-settings";
const TERMINAL_LOCATIONS_READ: &str =
    "http.api-admin-terminal-locations.get.api-admin-terminal-locations";
const TERMINAL_LOCATION_UPDATE: &str =
    "http.api-admin-terminal-locations.put.api-admin-terminal-locations-terminalid";
const LEADERBOARDS_READ: &str = "http.api-admin-features.get.api-admin-features-leaderboards";
const AUTOMATIC_CHECKINS_READ: &str =
    "http.api-admin-features.get.api-admin-features-automaticleaderboardcheckins";
const LEADERBOARDS_UPDATE: &str = "http.api-admin-features.put.api-admin-features-leaderboards";
const AUTOMATIC_CHECKINS_UPDATE: &str =
    "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins";
const LEADERBOARDS_KILL_SWITCH: &str =
    "http.api-admin-features.put.api-admin-features-leaderboards-kill-switch";
const AUTOMATIC_CHECKINS_KILL_SWITCH: &str =
    "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins-kill-switch";

/// The semantic legacy body retained after the common JSON decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerAdminLegacyFeatureInput {
    Enabled(bool),
    Invalid,
}

impl OwnerAdminLegacyFeatureInput {
    /// Preserve exactly the legacy route's object and boolean validation.
    pub fn decode<J: Json>(json: &J, root: Option<J::Node>) -> Self {
        let Some(root) = root.filter(|node| matches!(json.kind(*node), Kind::Object)) else {
            return Self::Invalid;
        };
        let Some(leaderboards) = json.field(root, "leaderboardsEnabled") else {
            return Self::Invalid;
        };
        let Kind::Bool(enabled) = json.kind(leaderboards) else {
            return Self::Invalid;
        };
        // reject the only legacy field whose true value widens mutation scope
        if json
            .field(root, "automaticLeaderboardCheckinsEnabled")
            .is_some_and(|node| !matches!(json.kind(node), Kind::Bool(false)))
        {
            return Self::Invalid;
        }
        Self::Enabled(enabled)
    }
}

/// Exact decoded input supplied by the existing query or common JSON decoder.
pub enum OwnerAdminDispatchInput {
    None,
    UserDirectory(AdminUsersListQuery),
    UserSupport(AdminUserSupportQuery),
    AdminConfirmation(AdminTypedConfirmationBody),
    LegacyFeature(OwnerAdminLegacyFeatureInput),
}

/// Input profile still owed by an existing decoder boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerAdminInputProfile {
    None,
    UserDirectory,
    UserSupport,
    AdminConfirmation,
    LegacyFeature,
}

/// One nonterminal return to an already-installed middleware or decoder owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerAdminDispatchHandoff {
    OrdinaryMiddleware,
    NotOwnerAdminOperation,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
    InputDecoder(OwnerAdminInputProfile),
}

/// Exact existing handler family selected for one registered operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnerAdminRouteFamily {
    UserDirectory,
    UserSupport,
    UserDataDelete,
    UserForceSignOut,
    LegacyFeatureRead,
    LegacyFeatureUpdate,
    FeatureRead,
    FeatureUpdate,
    FeatureKillSwitch,
    OperationsRead,
    OperationRun,
    TicketSettingsRead,
    TicketSettingsUpdate,
    TerminalLocationsRead,
    TerminalLocationUpdate,
    OpenaiCameras,
    TestSafeConfirmation,
}

/// A canonical owner-admin route ready for its existing handler, or a nonterminal handoff.
pub enum OwnerAdminDispatch {
    Route(OwnerAdminRoute),
    Handoff(OwnerAdminDispatchHandoff),
}

/// Every selected owner-admin registration grouped by its actual existing route owner.
pub enum OwnerAdminRoute {
    UserDirectory(AdminUserDirectoryRoute),
    UserSupport(AdminUserSupportRoute),
    UserDataDelete(AdminUserDataDeleteRoute),
    UserForceSignOut(AdminUserForceSignOutRoute),
    LegacyFeatureRead(AdminLegacyFeatureReadRoute),
    LegacyFeatureUpdate(AdminLegacyFeatureUpdateRoute),
    FeatureRead(AdminFeatureReadRoute),
    FeatureUpdate(AdminFeatureMutationRoute),
    FeatureKillSwitch(AdminFeatureMutationRoute),
    OperationsRead(AdminOperationsReadRoute),
    OperationRun(AdminOperationRunRoute),
    TicketSettingsRead(AdminTicketSettingsReadRoute),
    TicketSettingsUpdate(AdminTicketSettingsUpdateRoute),
    TerminalLocationsRead(AdminTerminalLocationsReadRoute),
    TerminalLocationUpdate(AdminTerminalLocationUpdateRoute),
    OpenaiCameras(AdminOpenaiCamerasRoute),
    TestSafeConfirmation(AdminTestSafeConfirmationRoute),
}

/// One exactly preselected user mutation that now owns its confirmation body.
pub(super) enum OwnerAdminUserMutationRoute {
    DataDelete(AdminUserDataDeleteRoute),
    ForceSignOut(AdminUserForceSignOutRoute),
}

/// One exactly preselected current mutation that now owns its confirmation body.
pub(super) enum OwnerAdminCurrentMutationRoute {
    FeatureUpdate(AdminFeatureMutationRoute),
    FeatureKillSwitch(AdminFeatureMutationRoute),
    TerminalLocationUpdate(AdminTerminalLocationUpdateRoute),
}

/// Exact current mutation identity retained until decoded parameters are complete.
enum OwnerAdminCurrentMutationSelection {
    FeatureUpdate,
    FeatureKillSwitch,
    TerminalLocationUpdate(String),
}

impl OwnerAdminRoute {
    /// Return the selected existing handler family without consuming decoded input.
    pub const fn family(&self) -> OwnerAdminRouteFamily {
        match self {
            Self::UserDirectory(_) => OwnerAdminRouteFamily::UserDirectory,
            Self::UserSupport(_) => OwnerAdminRouteFamily::UserSupport,
            Self::UserDataDelete(_) => OwnerAdminRouteFamily::UserDataDelete,
            Self::UserForceSignOut(_) => OwnerAdminRouteFamily::UserForceSignOut,
            Self::LegacyFeatureRead(_) => OwnerAdminRouteFamily::LegacyFeatureRead,
            Self::LegacyFeatureUpdate(_) => OwnerAdminRouteFamily::LegacyFeatureUpdate,
            Self::FeatureRead(_) => OwnerAdminRouteFamily::FeatureRead,
            Self::FeatureUpdate(_) => OwnerAdminRouteFamily::FeatureUpdate,
            Self::FeatureKillSwitch(_) => OwnerAdminRouteFamily::FeatureKillSwitch,
            Self::OperationsRead(_) => OwnerAdminRouteFamily::OperationsRead,
            Self::OperationRun(_) => OwnerAdminRouteFamily::OperationRun,
            Self::TicketSettingsRead(_) => OwnerAdminRouteFamily::TicketSettingsRead,
            Self::TicketSettingsUpdate(_) => OwnerAdminRouteFamily::TicketSettingsUpdate,
            Self::TerminalLocationsRead(_) => OwnerAdminRouteFamily::TerminalLocationsRead,
            Self::TerminalLocationUpdate(_) => OwnerAdminRouteFamily::TerminalLocationUpdate,
            Self::OpenaiCameras(_) => OwnerAdminRouteFamily::OpenaiCameras,
            Self::TestSafeConfirmation(_) => OwnerAdminRouteFamily::TestSafeConfirmation,
        }
    }

    /// Return the exact generated operation retained by the ordinary resolver.
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        match self {
            Self::UserDirectory(route) => route.operation,
            Self::UserSupport(route) => route.operation,
            Self::UserDataDelete(route) => route.operation,
            Self::UserForceSignOut(route) => route.operation,
            Self::LegacyFeatureRead(route) => route.operation,
            Self::LegacyFeatureUpdate(route) => route.operation,
            Self::FeatureRead(route) => route.operation,
            Self::FeatureUpdate(route) | Self::FeatureKillSwitch(route) => route.operation,
            Self::OperationsRead(route) => route.operation,
            Self::OperationRun(route) => route.operation,
            Self::TicketSettingsRead(route) => route.operation,
            Self::TicketSettingsUpdate(route) => route.operation,
            Self::TerminalLocationsRead(route) => route.operation,
            Self::TerminalLocationUpdate(route) => route.operation,
            Self::OpenaiCameras(route) => route.operation,
            Self::TestSafeConfirmation(route) => route.operation,
        }
    }
}

/// One owner directory GET or implicit HEAD with exact query shapes.
pub struct AdminUserDirectoryRoute {
    operation: &'static BackendHttpOperation,
    method: HttpMethod,
    query: AdminUsersListQuery,
}

impl AdminUserDirectoryRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> HttpMethod {
        self.method
    }

    /// Execute the actual owner-authorized directory handler.
    pub async fn execute<E: AdminUsersListEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminUserReadWireResponse, ScheduleWireError> {
        read_admin_user_directory_route(authorizer, user, &self.query, status, effects).await
    }
}

/// One owner support lookup GET or implicit HEAD with exact query shapes.
pub struct AdminUserSupportRoute {
    operation: &'static BackendHttpOperation,
    method: HttpMethod,
    query: AdminUserSupportQuery,
}

impl AdminUserSupportRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> HttpMethod {
        self.method
    }

    /// Execute the actual owner-authorized identity and persisted support lookup.
    pub async fn execute<I, O>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        identity_effects: &I,
        sql_owner: &mut O,
    ) -> Result<AdminUserReadWireResponse, ScheduleWireError>
    where
        I: AdminUserSupportIdentityEffects,
        O: AdminUserSupportSqlTaskOwner,
        <O::Transport as AdminUserSupportSqlTransport>::Error: AdminUserSupportPublicFailure,
    {
        read_admin_user_support_route(
            authorizer,
            user,
            &self.query,
            status,
            identity_effects,
            sql_owner,
        )
        .await
    }
}

/// One confirmed data-only deletion with a decoded subject.
pub struct AdminUserDataDeleteRoute {
    operation: &'static BackendHttpOperation,
    subject: String,
    body: AdminTypedConfirmationBody,
}

impl AdminUserDataDeleteRoute {
    /// Borrow the decoded subject retained for the existing handler.
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// Preserve owner authorization, confirmation, and data-only deletion order.
    pub async fn execute<C, D>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnOnce() -> WsfStatus,
        confirmation_effects: &C,
        deletion_effects: &D,
    ) -> Result<AdminUserDataDeleteWireResponse, ScheduleWireError>
    where
        C: OwnerIdentityEffects + AdminConfirmationComparison,
        D: AdminUserDataDeleteEffects,
    {
        delete_admin_user_data_wire(
            authorizer,
            user,
            &self.subject,
            self.body,
            status,
            confirmation_effects,
            deletion_effects,
        )
        .await
    }
}

/// One confirmed force-sign-out with a decoded subject.
pub struct AdminUserForceSignOutRoute {
    operation: &'static BackendHttpOperation,
    subject: String,
    body: AdminTypedConfirmationBody,
}

impl AdminUserForceSignOutRoute {
    /// Borrow the decoded subject retained for the existing handler.
    pub fn subject(&self) -> &str {
        &self.subject
    }

    /// Preserve confirmation, application commit, and bounded Auth0 ordering.
    #[expect(
        clippy::too_many_arguments,
        reason = "mirror the existing typed handler without hiding authorization or effect order"
    )]
    pub async fn execute<C, D, A, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        now_ms: i64,
        configured_lifetime_seconds: Option<&str>,
        confirmation_effects: &C,
        database: &mut D,
        auth0: &mut A,
        status: &mut S,
    ) -> Result<AdminForceSignOutWireResponse, ScheduleWireError>
    where
        C: OwnerIdentityEffects + AdminConfirmationComparison,
        D: AdminForceSignOutDatabase,
        A: AdminForceSignOutAuth0Effects,
        S: AdminForceSignOutStatusPort,
    {
        force_sign_out_admin_user(
            authorizer,
            user,
            AdminForceSignOutRequest {
                subject: &self.subject,
                body: self.body,
                now_ms,
                configured_lifetime_seconds,
            },
            confirmation_effects,
            database,
            auth0,
            status,
        )
        .await
    }
}

/// One legacy compact feature GET or implicit HEAD.
pub struct AdminLegacyFeatureReadRoute {
    operation: &'static BackendHttpOperation,
    method: HttpMethod,
}

impl AdminLegacyFeatureReadRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> HttpMethod {
        self.method
    }

    /// Execute the existing owner-first compact feature read.
    pub async fn execute<I, P>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        identity: &I,
        reads: &mut P,
        status: impl FnOnce() -> WsfStatus,
    ) -> Result<AdminFeatureWireResponse, ScheduleWireError>
    where
        I: OwnerIdentityEffects,
        P: PublicFeatureReadEffects,
    {
        read_admin_legacy_features(authorizer, user, identity, reads, status).await
    }
}

/// One legacy parent-only feature PUT with semantic decoded input.
pub struct AdminLegacyFeatureUpdateRoute {
    operation: &'static BackendHttpOperation,
    input: OwnerAdminLegacyFeatureInput,
}

impl AdminLegacyFeatureUpdateRoute {
    /// Execute the actual owner-first legacy mutation and final global read.
    pub async fn execute<E, P>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        effects: &E,
        reads: &mut P,
        status: impl FnOnce() -> WsfStatus,
    ) -> Result<AdminFeatureWireResponse, ScheduleWireError>
    where
        E: AdminFeaturePolicyEffects,
        P: PublicFeatureReadEffects,
    {
        let json = LegacyFeatureJson { input: self.input };
        update_admin_legacy_features(authorizer, user, effects, reads, &json, json.root(), status)
            .await
    }
}

#[derive(Clone, Copy)]
enum LegacyFeatureNode {
    Root,
    Enabled,
}

struct LegacyFeatureJson {
    input: OwnerAdminLegacyFeatureInput,
}

impl LegacyFeatureJson {
    /// Expose no root for any body already classified as invalid.
    const fn root(&self) -> Option<LegacyFeatureNode> {
        match self.input {
            OwnerAdminLegacyFeatureInput::Enabled(_) => Some(LegacyFeatureNode::Root),
            OwnerAdminLegacyFeatureInput::Invalid => None,
        }
    }
}

impl Json for LegacyFeatureJson {
    type Node = LegacyFeatureNode;

    /// Reconstruct only the validated legacy fields observed by the existing route.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match (node, self.input) {
            (LegacyFeatureNode::Root, _) => Kind::Object,
            (LegacyFeatureNode::Enabled, OwnerAdminLegacyFeatureInput::Enabled(enabled)) => {
                Kind::Bool(enabled)
            }
            (LegacyFeatureNode::Enabled, OwnerAdminLegacyFeatureInput::Invalid) => Kind::Null,
        }
    }

    /// Expose only the parent flag because validated automatic input is absent or false.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match (node, name, self.input) {
            (
                LegacyFeatureNode::Root,
                "leaderboardsEnabled",
                OwnerAdminLegacyFeatureInput::Enabled(_),
            ) => Some(LegacyFeatureNode::Enabled),
            _ => None,
        }
    }

    /// The compact legacy mutation has no array values.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// The compact legacy mutation has no array values.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

/// One current feature policy GET or implicit HEAD.
pub struct AdminFeatureReadRoute {
    operation: &'static BackendHttpOperation,
    method: HttpMethod,
    feature: FeatureFlagName,
}

impl AdminFeatureReadRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> HttpMethod {
        self.method
    }

    /// Execute the existing owner-authorized feature read.
    pub async fn execute<E: AdminFeaturePolicyEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
        read_admin_feature_route(authorizer, user, self.feature, status, effects).await
    }
}

/// One confirmed current feature mutation.
pub struct AdminFeatureMutationRoute {
    operation: &'static BackendHttpOperation,
    feature: FeatureFlagName,
    body: AdminTypedConfirmationBody,
}

impl AdminFeatureMutationRoute {
    /// Execute the existing settings mutation handler.
    pub async fn execute_update<E: AdminFeaturePolicyEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
        update_admin_feature_route(authorizer, user, self.feature, self.body, status, effects).await
    }

    /// Execute the existing kill-switch mutation handler.
    pub async fn execute_kill_switch<E: AdminFeaturePolicyEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminFeatureWireResponse, ScheduleWireError> {
        update_admin_feature_kill_switch_route(
            authorizer,
            user,
            self.feature,
            self.body,
            status,
            effects,
        )
        .await
    }
}

/// One owner operations registry GET or implicit HEAD.
pub struct AdminOperationsReadRoute {
    operation: &'static BackendHttpOperation,
    method: AdminOperationsReadMethod,
}

impl AdminOperationsReadRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminOperationsReadMethod {
        self.method
    }

    /// Execute the existing owner-authorized inert registry projection.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: &mut S,
    ) -> Result<AdminOperationsWireResponse, ScheduleWireError>
    where
        E: AdminOperationsEffects,
        S: AdminOperationsRouteStatusPort,
    {
        read_admin_operations_wire(authorizer, user, effects, status).await
    }
}

/// One confirmed operation run with an exact decoded registry key.
pub struct AdminOperationRunRoute {
    operation: &'static BackendHttpOperation,
    operation_name: String,
    body: AdminTypedConfirmationBody,
}

impl AdminOperationRunRoute {
    /// Borrow the decoded operation key retained for the actual handler.
    pub fn operation_name(&self) -> &str {
        &self.operation_name
    }

    /// Execute the existing owner and confirmation protected operation handler.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: &mut S,
    ) -> Result<AdminOperationsWireResponse, ScheduleWireError>
    where
        E: AdminOperationsEffects,
        S: AdminOperationsRouteStatusPort,
    {
        run_admin_operation_wire(
            authorizer,
            user,
            &self.operation_name,
            self.body,
            effects,
            status,
        )
        .await
    }
}

/// One owner ticket settings GET or implicit HEAD.
pub struct AdminTicketSettingsReadRoute {
    operation: &'static BackendHttpOperation,
    method: AdminTicketSettingsReadMethod,
}

impl AdminTicketSettingsReadRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminTicketSettingsReadMethod {
        self.method
    }

    /// Execute the existing owner-authorized settings read.
    pub async fn execute<E: AdminTicketSettingsEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminTicketSettingsWireResponse, ScheduleWireError> {
        read_admin_ticket_settings_route(authorizer, user, status, effects).await
    }
}

/// One confirmed ticket settings replacement.
pub struct AdminTicketSettingsUpdateRoute {
    operation: &'static BackendHttpOperation,
    body: AdminTypedConfirmationBody,
}

impl AdminTicketSettingsUpdateRoute {
    /// Execute the existing owner and confirmation protected settings mutation.
    pub async fn execute<E: AdminTicketSettingsEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminTicketSettingsWireResponse, ScheduleWireError> {
        put_admin_ticket_settings_route(authorizer, user, self.body, status, effects).await
    }
}

/// One owner terminal locations GET or implicit HEAD.
pub struct AdminTerminalLocationsReadRoute {
    operation: &'static BackendHttpOperation,
    method: AdminTerminalLocationsReadMethod,
}

impl AdminTerminalLocationsReadRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminTerminalLocationsReadMethod {
        self.method
    }

    /// Execute the existing owner-authorized terminal list.
    pub async fn execute<E: AdminTerminalLocationEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminTerminalLocationsWireResponse, ScheduleWireError> {
        read_admin_terminal_locations_route(authorizer, user, status, effects).await
    }
}

/// One confirmed terminal point replacement with an exact decoded identifier.
pub struct AdminTerminalLocationUpdateRoute {
    operation: &'static BackendHttpOperation,
    terminal_id: String,
    body: AdminTypedConfirmationBody,
}

impl AdminTerminalLocationUpdateRoute {
    /// Borrow the decoded terminal identifier retained for the actual handler.
    pub fn terminal_id(&self) -> &str {
        &self.terminal_id
    }

    /// Execute the existing owner and confirmation protected terminal mutation.
    pub async fn execute<E: AdminTerminalLocationEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminTerminalLocationsWireResponse, ScheduleWireError> {
        put_admin_terminal_locations_route(
            authorizer,
            user,
            &self.terminal_id,
            self.body,
            status,
            effects,
        )
        .await
    }
}

/// One owner-only cached OpenAI camera status GET or implicit HEAD.
pub struct AdminOpenaiCamerasRoute {
    operation: &'static BackendHttpOperation,
    method: AdminOpenaiCameraReadMethod,
}

impl AdminOpenaiCamerasRoute {
    /// Preserve the exact GET or implicit HEAD response branch.
    pub const fn method(&self) -> AdminOpenaiCameraReadMethod {
        self.method
    }

    /// Execute the existing owner-authorized cached status handler.
    pub async fn execute<E: AdminOpenaiCameraEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminOpenaiCameraWireResponse, ScheduleWireError> {
        read_admin_openai_camera_route(authorizer, user, status, effects).await
    }
}

/// One canonical test-only safe action retaining its decoded confirmation body.
pub struct AdminTestSafeConfirmationRoute {
    operation: &'static BackendHttpOperation,
    body: AdminTypedConfirmationBody,
}

impl AdminTestSafeConfirmationRoute {
    /// Invoke the existing owner and confirmation boundaries before the harmless fixture response.
    pub async fn execute<E: OwnerIdentityEffects + AdminConfirmationComparison>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnOnce() -> WsfStatus,
        effects: &E,
    ) -> Result<AdminTestSafeConfirmationResponse, ScheduleWireError> {
        run_test_safe_confirmation(authorizer, user, self.body, status, effects).await
    }
}

/// Select the harmless confirmation fixture only from its canonical test registration.
pub(super) fn select_owner_admin_test_safe_confirmation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    body: AdminTypedConfirmationBody,
) -> Result<AdminTestSafeConfirmationRoute, AdminTypedConfirmationBody> {
    // retain non-selected sidecar custody until the exact registered fixture is known
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return Err(body);
    };
    // the generated test-only operation is sufficient only with its exact method and surface
    if operation.surface != "api-admin"
        || operation.id != TEST_SAFE_ACTION
        || resolution.ingress().request().method != "POST"
        || operation.environment
            != crate::contract::generated_backend_operations::BackendRuntimeEnvironment::Test
    {
        return Err(body);
    }
    Ok(AdminTestSafeConfirmationRoute { operation, body })
}

/// Dispatch one canonical registered owner-admin operation without owning error responses.
pub fn dispatch_owner_admin_ordinary(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: OwnerAdminDispatchInput,
) -> OwnerAdminDispatch {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => {
            return OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::OrdinaryMiddleware);
        }
    };
    // admit only the exact ordinary owner-admin surfaces assigned to this dispatcher
    match operation.surface {
        "api-admin"
        | "api-admin-users"
        | "api-admin-features"
        | "api-admin-operations"
        | "api-admin-tickets"
        | "api-admin-terminal-locations"
        | "api-admin-openai-cameras" => {}
        _ => {
            return OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::NotOwnerAdminOperation);
        }
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::RouteParameters(error));
        }
    };
    dispatch_registered_owner_admin(
        operation,
        resolution.ingress().request().method,
        &parameters,
        input,
    )
}

/// Select only the two canonical user mutations before transferring body custody.
pub(super) fn select_owner_admin_user_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    body: AdminTypedConfirmationBody,
) -> Result<OwnerAdminUserMutationRoute, AdminTypedConfirmationBody> {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(body),
    };
    let mutation = match (
        operation.surface,
        operation.id,
        resolution.ingress().request().method,
    ) {
        ("api-admin-users", USER_DATA_DELETE, "DELETE") => OwnerAdminRouteFamily::UserDataDelete,
        ("api-admin-users", USER_FORCE_SIGN_OUT, "POST") => OwnerAdminRouteFamily::UserForceSignOut,
        _ => return Err(body),
    };
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(_) => return Err(body),
    };
    let subject = match parameter(&parameters, "subject") {
        Ok(subject) => subject,
        Err(_) => return Err(body),
    };
    Ok(match mutation {
        OwnerAdminRouteFamily::UserDataDelete => OwnerAdminUserMutationRoute::DataDelete(
            admin_user_data_delete_route(operation, subject, body),
        ),
        OwnerAdminRouteFamily::UserForceSignOut => OwnerAdminUserMutationRoute::ForceSignOut(
            admin_user_force_sign_out_route(operation, subject, body),
        ),
        _ => unreachable!("user mutation family selected before projection"),
    })
}

/// Select only the five canonical current mutations before transferring body custody.
pub(super) fn select_owner_admin_current_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    body: AdminTypedConfirmationBody,
) -> Result<OwnerAdminCurrentMutationRoute, AdminTypedConfirmationBody> {
    // require one exact registered endpoint before inspecting mutation identity
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(body),
    };
    // bind the generated surface, operation and method before moving the body
    let mutation = match (
        operation.surface,
        operation.id,
        resolution.ingress().request().method,
    ) {
        ("api-admin-features", LEADERBOARDS_UPDATE | AUTOMATIC_CHECKINS_UPDATE, "PUT") => {
            OwnerAdminCurrentMutationSelection::FeatureUpdate
        }
        (
            "api-admin-features",
            LEADERBOARDS_KILL_SWITCH | AUTOMATIC_CHECKINS_KILL_SWITCH,
            "PUT",
        ) => OwnerAdminCurrentMutationSelection::FeatureKillSwitch,
        ("api-admin-terminal-locations", TERMINAL_LOCATION_UPDATE, "PUT") => {
            // finish route decoding before transferring the non-clone body
            let parameters = match resolution.decode_parameters() {
                Ok(parameters) => parameters,
                Err(_) => return Err(body),
            };
            let terminal_id = match parameter(&parameters, "terminalId") {
                Ok(terminal_id) => terminal_id,
                Err(_) => return Err(body),
            };
            OwnerAdminCurrentMutationSelection::TerminalLocationUpdate(terminal_id)
        }
        _ => return Err(body),
    };
    // transfer body custody only after every selected route value is complete
    Ok(match mutation {
        OwnerAdminCurrentMutationSelection::FeatureUpdate => {
            OwnerAdminCurrentMutationRoute::FeatureUpdate(AdminFeatureMutationRoute {
                operation,
                feature: feature(operation.id),
                body,
            })
        }
        OwnerAdminCurrentMutationSelection::FeatureKillSwitch => {
            OwnerAdminCurrentMutationRoute::FeatureKillSwitch(AdminFeatureMutationRoute {
                operation,
                feature: feature(operation.id),
                body,
            })
        }
        OwnerAdminCurrentMutationSelection::TerminalLocationUpdate(terminal_id) => {
            OwnerAdminCurrentMutationRoute::TerminalLocationUpdate(
                AdminTerminalLocationUpdateRoute {
                    operation,
                    terminal_id,
                    body,
                },
            )
        }
    })
}

/// select the canonical operation run before transferring body custody
pub(super) fn select_owner_admin_operation_run(
    resolution: &OrdinaryApiResolution<'_, '_>,
    body: AdminTypedConfirmationBody,
) -> Result<AdminOperationRunRoute, AdminTypedConfirmationBody> {
    // require the exact generated owner-admin operation registration
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(body),
    };
    // reject unrelated surfaces, operations and methods before moving the body
    if operation.surface != "api-admin-operations"
        || operation.id != OPERATION_RUN
        || resolution.ingress().request().method != "POST"
    {
        return Err(body);
    }
    // finish route decoding before transferring the non-clone body
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(_) => return Err(body),
    };
    let operation_name = match parameter(&parameters, "operation") {
        Ok(operation_name) => operation_name,
        Err(_) => return Err(body),
    };
    Ok(AdminOperationRunRoute {
        operation,
        operation_name,
        body,
    })
}

/// Bind one generated operation and exact method to its existing handler owner.
fn dispatch_registered_owner_admin(
    operation: &'static BackendHttpOperation,
    method: &str,
    parameters: &[DecodedRouteParameter<'_>],
    input: OwnerAdminDispatchInput,
) -> OwnerAdminDispatch {
    let route = match (operation.id, method) {
        (TEST_SAFE_ACTION, "POST") => {
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::TestSafeConfirmation(AdminTestSafeConfirmationRoute {
                operation,
                body,
            })
        }
        (USER_DIRECTORY, "GET" | "HEAD") => {
            let query = match user_directory_input(input) {
                Ok(query) => query,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::UserDirectory(AdminUserDirectoryRoute {
                operation,
                method: http_read_method(method),
                query,
            })
        }
        (USER_SUPPORT, "GET" | "HEAD") => {
            let query = match user_support_input(input) {
                Ok(query) => query,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::UserSupport(AdminUserSupportRoute {
                operation,
                method: http_read_method(method),
                query,
            })
        }
        (USER_DATA_DELETE, "DELETE") => {
            let subject = match parameter(parameters, "subject") {
                Ok(subject) => subject,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::UserDataDelete(admin_user_data_delete_route(operation, subject, body))
        }
        (USER_FORCE_SIGN_OUT, "POST") => {
            let subject = match parameter(parameters, "subject") {
                Ok(subject) => subject,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::UserForceSignOut(admin_user_force_sign_out_route(
                operation, subject, body,
            ))
        }
        (LEGACY_FEATURE_READ, "GET" | "HEAD") => {
            let () = match no_input(input) {
                Ok(()) => (),
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::LegacyFeatureRead(AdminLegacyFeatureReadRoute {
                operation,
                method: http_read_method(method),
            })
        }
        (LEGACY_FEATURE_UPDATE, "PUT") => {
            let input = match legacy_feature_input(input) {
                Ok(input) => input,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::LegacyFeatureUpdate(AdminLegacyFeatureUpdateRoute { operation, input })
        }
        (LEADERBOARDS_READ | AUTOMATIC_CHECKINS_READ, "GET" | "HEAD") => {
            let () = match no_input(input) {
                Ok(()) => (),
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::FeatureRead(AdminFeatureReadRoute {
                operation,
                method: http_read_method(method),
                feature: feature(operation.id),
            })
        }
        (LEADERBOARDS_UPDATE | AUTOMATIC_CHECKINS_UPDATE, "PUT") => {
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::FeatureUpdate(AdminFeatureMutationRoute {
                operation,
                feature: feature(operation.id),
                body,
            })
        }
        (LEADERBOARDS_KILL_SWITCH | AUTOMATIC_CHECKINS_KILL_SWITCH, "PUT") => {
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::FeatureKillSwitch(AdminFeatureMutationRoute {
                operation,
                feature: feature(operation.id),
                body,
            })
        }
        (OPERATIONS_READ, "GET" | "HEAD") => {
            let () = match no_input(input) {
                Ok(()) => (),
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::OperationsRead(AdminOperationsReadRoute {
                operation,
                method: operations_read_method(method),
            })
        }
        (OPERATION_RUN, "POST") => {
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            let operation_name = match parameter(parameters, "operation") {
                Ok(operation_name) => operation_name,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::OperationRun(AdminOperationRunRoute {
                operation,
                operation_name,
                body,
            })
        }
        (TICKET_SETTINGS_READ, "GET" | "HEAD") => {
            let () = match no_input(input) {
                Ok(()) => (),
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::TicketSettingsRead(AdminTicketSettingsReadRoute {
                operation,
                method: ticket_read_method(method),
            })
        }
        (TICKET_SETTINGS_UPDATE, "PUT") => {
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::TicketSettingsUpdate(AdminTicketSettingsUpdateRoute {
                operation,
                body,
            })
        }
        (TERMINAL_LOCATIONS_READ, "GET" | "HEAD") => {
            let () = match no_input(input) {
                Ok(()) => (),
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::TerminalLocationsRead(AdminTerminalLocationsReadRoute {
                operation,
                method: terminal_read_method(method),
            })
        }
        (TERMINAL_LOCATION_UPDATE, "PUT") => {
            let body = match confirmation_input(input) {
                Ok(body) => body,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            let terminal_id = match parameter(parameters, "terminalId") {
                Ok(terminal_id) => terminal_id,
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::TerminalLocationUpdate(AdminTerminalLocationUpdateRoute {
                operation,
                terminal_id,
                body,
            })
        }
        (OPENAI_CAMERAS, "GET" | "HEAD") => {
            let () = match no_input(input) {
                Ok(()) => (),
                Err(handoff) => return OwnerAdminDispatch::Handoff(handoff),
            };
            OwnerAdminRoute::OpenaiCameras(AdminOpenaiCamerasRoute {
                operation,
                method: openai_read_method(method),
            })
        }
        _ => {
            return OwnerAdminDispatch::Handoff(OwnerAdminDispatchHandoff::NotOwnerAdminOperation);
        }
    };
    OwnerAdminDispatch::Route(route)
}

/// Construct the one existing data-delete route after exact selection and decoding.
fn admin_user_data_delete_route(
    operation: &'static BackendHttpOperation,
    subject: String,
    body: AdminTypedConfirmationBody,
) -> AdminUserDataDeleteRoute {
    AdminUserDataDeleteRoute {
        operation,
        subject,
        body,
    }
}

/// Construct the one existing force-sign-out route after exact selection and decoding.
fn admin_user_force_sign_out_route(
    operation: &'static BackendHttpOperation,
    subject: String,
    body: AdminTypedConfirmationBody,
) -> AdminUserForceSignOutRoute {
    AdminUserForceSignOutRoute {
        operation,
        subject,
        body,
    }
}

/// Require an operation that consumes no decoded query or body input.
fn no_input(input: OwnerAdminDispatchInput) -> Result<(), OwnerAdminDispatchHandoff> {
    match input {
        OwnerAdminDispatchInput::None => Ok(()),
        _ => Err(OwnerAdminDispatchHandoff::InputDecoder(
            OwnerAdminInputProfile::None,
        )),
    }
}

/// Select the exact already-decoded directory query.
fn user_directory_input(
    input: OwnerAdminDispatchInput,
) -> Result<AdminUsersListQuery, OwnerAdminDispatchHandoff> {
    match input {
        OwnerAdminDispatchInput::UserDirectory(query) => Ok(query),
        _ => Err(OwnerAdminDispatchHandoff::InputDecoder(
            OwnerAdminInputProfile::UserDirectory,
        )),
    }
}

/// Select the exact already-decoded support lookup query.
fn user_support_input(
    input: OwnerAdminDispatchInput,
) -> Result<AdminUserSupportQuery, OwnerAdminDispatchHandoff> {
    match input {
        OwnerAdminDispatchInput::UserSupport(query) => Ok(query),
        _ => Err(OwnerAdminDispatchHandoff::InputDecoder(
            OwnerAdminInputProfile::UserSupport,
        )),
    }
}

/// Select the existing typed owner confirmation body without interpreting it.
fn confirmation_input(
    input: OwnerAdminDispatchInput,
) -> Result<AdminTypedConfirmationBody, OwnerAdminDispatchHandoff> {
    match input {
        OwnerAdminDispatchInput::AdminConfirmation(body) => Ok(body),
        _ => Err(OwnerAdminDispatchHandoff::InputDecoder(
            OwnerAdminInputProfile::AdminConfirmation,
        )),
    }
}

/// Select the semantic legacy input produced by the common JSON decoder.
fn legacy_feature_input(
    input: OwnerAdminDispatchInput,
) -> Result<OwnerAdminLegacyFeatureInput, OwnerAdminDispatchHandoff> {
    match input {
        OwnerAdminDispatchInput::LegacyFeature(input) => Ok(input),
        _ => Err(OwnerAdminDispatchHandoff::InputDecoder(
            OwnerAdminInputProfile::LegacyFeature,
        )),
    }
}

/// Copy one actual decoded route component, never its encoded request spelling.
fn parameter(
    parameters: &[DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, OwnerAdminDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(OwnerAdminDispatchHandoff::MissingRouteParameter(name))
}

/// Select the feature identity fixed by the generated path.
fn feature(operation_id: &str) -> FeatureFlagName {
    match operation_id {
        LEADERBOARDS_READ | LEADERBOARDS_UPDATE | LEADERBOARDS_KILL_SWITCH => {
            FeatureFlagName::Leaderboards
        }
        AUTOMATIC_CHECKINS_READ | AUTOMATIC_CHECKINS_UPDATE | AUTOMATIC_CHECKINS_KILL_SWITCH => {
            FeatureFlagName::AutomaticLeaderboardCheckins
        }
        _ => unreachable!("feature operation selected before projection"),
    }
}

/// Project one already-matched generic GET or implicit HEAD.
fn http_read_method(method: &str) -> HttpMethod {
    match method {
        "HEAD" => HttpMethod::Head,
        "GET" => HttpMethod::Get,
        _ => unreachable!("owner read method selected before projection"),
    }
}

/// Project one already-matched operations GET or implicit HEAD.
fn operations_read_method(method: &str) -> AdminOperationsReadMethod {
    match method {
        "HEAD" => AdminOperationsReadMethod::Head,
        "GET" => AdminOperationsReadMethod::Get,
        _ => unreachable!("operations read method selected before projection"),
    }
}

/// Project one already-matched ticket settings GET or implicit HEAD.
fn ticket_read_method(method: &str) -> AdminTicketSettingsReadMethod {
    match method {
        "HEAD" => AdminTicketSettingsReadMethod::Head,
        "GET" => AdminTicketSettingsReadMethod::Get,
        _ => unreachable!("ticket settings read method selected before projection"),
    }
}

/// Project one already-matched terminal locations GET or implicit HEAD.
fn terminal_read_method(method: &str) -> AdminTerminalLocationsReadMethod {
    match method {
        "HEAD" => AdminTerminalLocationsReadMethod::Head,
        "GET" => AdminTerminalLocationsReadMethod::Get,
        _ => unreachable!("terminal locations read method selected before projection"),
    }
}

/// Project one already-matched OpenAI camera GET or implicit HEAD.
fn openai_read_method(method: &str) -> AdminOpenaiCameraReadMethod {
    match method {
        "HEAD" => AdminOpenaiCameraReadMethod::Head,
        "GET" => AdminOpenaiCameraReadMethod::Get,
        _ => unreachable!("OpenAI camera read method selected before projection"),
    }
}

#[cfg(test)]
#[path = "owner_admin_ordinary_dispatch_tests.rs"]
mod tests;
