//! Bind owner-authenticated operation status reads to physical runtime adapters.

use super::{
    account_http::Database as AccountDatabase,
    admin_ads_sql::AdminAdsDatabase,
    admin_content_sql::AdminContentDatabase,
    admin_leaderboard_sql::AdminLeaderboardDatabase,
    admin_notification_sql::{
        AdminNotificationDatabase, DatabaseError as NotificationDatabaseError,
    },
    admin_operation_sql::{AdminOperationDatabase, AdminOperationDatabaseError},
    admin_settings_sql::{AdminSettingsDatabase, DatabaseError as AdminSettingsDatabaseError},
    admin_user_sql::AdminUserSupportDatabase,
    feature_auth::{FeatureAuth, FeatureAuthFailure},
    live_scheduler::OperationRequests,
    openai_camera_runtime,
    openai_camera_state::{Database as OpenaiCameraDatabase, Error as OpenaiCameraDatabaseError},
    postgres::ReadinessDatabase,
    push_runtime,
    request_query::{self, Parameter},
};
use ferry_application::{
    api::{
        admin_ad_campaign_routes::AdminAdCampaignPlacementFilter,
        admin_ad_inventory_route::{AdminAdInventoryQuery, AdminAdInventoryQueryValue},
        admin_business_ordinary_dispatch::{AdminBusinessDispatchBody, AdminBusinessDispatchInput},
        admin_content_application::AdminContentApplication,
        admin_feature_policy::{
            AdminFeaturePolicyEffects, AdminFeaturePolicyState, AdminFeaturePolicyUpdate,
        },
        admin_force_sign_out_route::AdminForceSignOutStatusPort,
        admin_leaderboard_moderation::{AdminLeaderboardQueryValue, AdminLeaderboardSubjectQuery},
        admin_notification_policy::{
            AdminNotificationPolicyEffects, AdminNotificationPreview,
            AdminNotificationPreviewInput, NotificationDashboard, NotificationPolicy,
        },
        admin_notification_send::{
            AdminNotificationSendEffects, AdminNotificationSendInput, AdminNotificationSendResult,
        },
        admin_notification_service::{
            AdminNotificationPushMessage, AdminNotificationRecipientQuery,
            AdminNotificationServiceEffects, AdminNotificationUserSettings,
            send_admin_notification,
        },
        admin_openai_camera::{
            AdminOpenaiCameraEffects, AdminOpenaiCameraStatusInputs, OpenaiCameraPipelineState,
        },
        admin_operations_route::{
            AdminOperationName, AdminOperationRunResult, AdminOperationState,
            AdminOperationsEffects,
        },
        admin_operations_route_wire::AdminOperationsRouteStatusPort,
        admin_terminal_locations::{
            AdminTerminalLocation, AdminTerminalLocationEffects, AdminTerminalLocationSaveFailure,
            AdminTerminalLocationsResponse, TerminalLocationPoints,
        },
        admin_ticket_settings::{
            AdminTicketLookupSettings, AdminTicketSettingsEffects,
            AdminTicketSettingsMutationFailure,
        },
        admin_user_support::{
            AdminUserSupportIdentity, AdminUserSupportIdentityEffects,
            AdminUserSupportPublicFailure, AdminUserSupportQuery, AdminUserSupportQueryValue,
        },
        admin_users_list::{
            AdminUserList, AdminUsersListEffects, AdminUsersListQuery, AdminUsersListRequest,
            AdminUsersQueryValue,
        },
        ads_ordinary_dispatch::AdsOrdinaryDispatchInput,
        ordinary_admin_ads_mutation_composition_application::{
            OrdinaryAdminAdsMutationPorts, execute_ordinary_admin_ads_mutation_composition_terminal,
        },
        ordinary_admin_ads_read_application::{
            OrdinaryAdminAdsReadPorts, execute_ordinary_admin_ads_read_terminal,
        },
        ordinary_admin_content_application::{
            OrdinaryAdminContentApplication, OrdinaryAdminContentPorts,
            execute_ordinary_admin_content, execute_ordinary_admin_content_mutation_terminal,
        },
        ordinary_admin_leaderboard_mutation_application::{
            OrdinaryAdminLeaderboardMutationPorts,
            execute_ordinary_admin_leaderboard_mutation_terminal,
        },
        ordinary_admin_leaderboard_read_application::{
            OrdinaryAdminLeaderboardRead, OrdinaryAdminLeaderboardReadPorts,
            execute_ordinary_admin_leaderboard_read,
        },
        ordinary_admin_legacy_settings_application::{
            OrdinaryAdminLegacySettingsInput, OrdinaryAdminLegacySettingsPorts,
            execute_ordinary_admin_legacy_settings_terminal,
        },
        ordinary_admin_mutation_application::{
            OrdinaryAdminMutationPorts, execute_ordinary_admin_mutation_terminal,
        },
        ordinary_admin_notification_policy_mutation_application::{
            OrdinaryAdminNotificationPolicyMutationPorts,
            execute_ordinary_admin_notification_policy_mutation_terminal,
        },
        ordinary_admin_notification_preview_application::{
            OrdinaryAdminNotificationPreviewPorts,
            execute_ordinary_admin_notification_preview_terminal,
        },
        ordinary_admin_notification_read_application::{
            OrdinaryAdminNotificationReadApplication, OrdinaryAdminNotificationReadPorts,
            execute_ordinary_admin_notification_read,
        },
        ordinary_admin_notification_send_application::{
            OrdinaryAdminNotificationSendPorts, execute_ordinary_admin_notification_send_terminal,
        },
        ordinary_admin_openai_camera_application::{
            OrdinaryAdminOpenaiCamera, OrdinaryAdminOpenaiCameraPorts,
            execute_ordinary_admin_openai_camera,
        },
        ordinary_admin_operation_run_application::{
            OrdinaryAdminOperationRunPorts, execute_ordinary_admin_operation_run_terminal,
        },
        ordinary_admin_read_terminal_application::{
            OrdinaryAdminReadTerminalPorts, execute_ordinary_admin_read_terminal,
        },
        ordinary_admin_user_mutation_application::{
            OrdinaryAdminUserMutationPorts, execute_ordinary_admin_user_mutation_terminal,
        },
        ordinary_admin_user_read_application::{
            OrdinaryAdminUserReadPorts, execute_ordinary_admin_user_read_terminal,
        },
        ordinary_ads_terminal_application::{
            OrdinaryAdminAdConfigurationTerminalPorts,
            execute_ordinary_admin_ad_configuration_terminal,
        },
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        owner_admin_ordinary_dispatch::{OwnerAdminDispatchInput, OwnerAdminLegacyFeatureInput},
        public_features::FeatureFlagName,
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    },
};
use ring::hmac;
use serde_json::Value as JsonValue;
use std::{
    env,
    future::Future,
    sync::{Arc, OnceLock},
};

/// long-lived owner cache and bounded registry reader
pub(super) struct AdminHttp {
    authorizer: OwnerAuthorizer,
    ads: AdminAdsDatabase,
    operations: AdminOperationDatabase,
    settings: AdminSettingsDatabase,
    content: AdminContentDatabase,
    leaderboards: AdminLeaderboardDatabase,
    openai_cameras: OpenaiCameraDatabase,
    notifications: AdminNotificationDatabase,
    push: OnceLock<Arc<push_runtime::Runtime>>,
    operation_requests: OnceLock<OperationRequests>,
    accounts: OnceLock<Arc<AccountDatabase>>,
    users: AdminUserSupportDatabase,
}

impl AdminHttp {
    /// construct the production and fixture adapter from one vetted database
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            authorizer: OwnerAuthorizer::new(),
            ads: AdminAdsDatabase::new(database),
            operations: AdminOperationDatabase::new(database),
            settings: AdminSettingsDatabase::new(database),
            content: AdminContentDatabase::new(database),
            leaderboards: AdminLeaderboardDatabase::new(database),
            openai_cameras: OpenaiCameraDatabase::new(database),
            notifications: AdminNotificationDatabase::new(database),
            push: OnceLock::new(),
            operation_requests: OnceLock::new(),
            accounts: OnceLock::new(),
            users: AdminUserSupportDatabase::new(database),
        }
    }

    /// reuse the canonical owner authorizer for delivery reconciliation
    pub(super) async fn authorize_ticket_email(
        &self,
        auth: &super::feature_auth::FeatureAuth,
        user: &AuthorizedUser<'_>,
    ) -> bool {
        use ferry_application::http::application_owner::{OwnerRouteDecision, authorize_owner};
        let effects = Effects {
            auth,
            ads: &self.ads,
            operations: &self.operations,
            settings: &self.settings,
            leaderboards: &self.leaderboards,
            openai_cameras: &self.openai_cameras,
            notifications: &self.notifications,
            push: self.push.get().map(Arc::as_ref),
            operation_requests: self.operation_requests.get(),
        };
        matches!(
            authorize_owner(&self.authorizer, user, &effects).await,
            OwnerRouteDecision::Continue
        )
    }

    /// Install the sole live scheduler request ingress after scheduler launch.
    pub(super) fn install_operation_requests(&self, requests: OperationRequests) -> bool {
        self.operation_requests.set(requests).is_ok()
    }

    /// Install the sole shared account owner used by confirmed administrator mutations.
    pub(super) fn install_accounts(&self, accounts: Arc<AccountDatabase>) -> bool {
        self.accounts.set(accounts).is_ok()
    }

    /// Install the sole serial final-policy push runtime shared with background producers.
    pub(super) fn install_push(&self, push: Arc<push_runtime::Runtime>) -> bool {
        self.push.set(push).is_ok()
    }

    /// execute one exact settings or operation owner through its typed application
    pub(super) async fn write<'request, S, O>(
        &self,
        request: BoundOrdinaryApplicationRequest<'request, JsonValue>,
        environment: OrdinaryRuntimeEnvironment,
        user: &AuthorizedUser<'_>,
        auth: &FeatureAuth,
        freshness: Freshness<'_>,
        status: S,
        output: &mut O,
    ) -> Result<bool, ()>
    where
        S: Fn() -> WsfStatus + Copy,
        O: BufferedResponseSink,
    {
        let operation = match request.resolution(environment).kind() {
            ferry_application::api::ordinary_api_dispatch::OrdinaryApiResolutionKind::Endpoint(
                endpoint,
            ) => endpoint.id(),
            _ => return Ok(false),
        };
        // do not give unsupported neighboring admin operations an identity or database effect
        if !Self::accepts(operation) {
            return Ok(false);
        }
        let effects = Effects {
            auth,
            ads: &self.ads,
            operations: &self.operations,
            settings: &self.settings,
            leaderboards: &self.leaderboards,
            openai_cameras: &self.openai_cameras,
            notifications: &self.notifications,
            push: self.push.get().map(Arc::as_ref),
            operation_requests: self.operation_requests.get(),
        };
        let mut route_status = || status();
        let mut operation_status = Status(|| status());
        // confirmed user deletion and force-sign-out reuse the physical account owner
        if matches!(
            operation,
            "http.api-admin-users.delete.api-admin-users-subject"
                | "http.api-admin-users.post.api-admin-users-subject-force-sign-out"
        ) {
            let Some(accounts) = self.accounts.get() else {
                return Err(());
            };
            let deletion = accounts.deletion_effects(auth.account_deletion_identity());
            let mut database = accounts.force_sign_out_database();
            let mut auth0 = auth.admin_force_sign_out_auth0();
            let configured_lifetime = env::var("APPLICATION_TOKEN_MAX_AGE_SECONDS").ok();
            let body = confirmation_body(request.body());
            return execute_ordinary_admin_user_mutation_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                body,
                OrdinaryAdminUserMutationPorts {
                    authorizer: &self.authorizer,
                    user,
                    now_ms: i64::try_from(auth.owner_now_ms()).map_err(|_| ())?,
                    configured_lifetime_seconds: configured_lifetime.as_deref(),
                    confirmation_effects: &effects,
                    deletion_effects: &deletion,
                    database: &mut database,
                    auth0: &mut auth0,
                    status: &mut operation_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        // owner user directory and support lookups retain their privacy-minimized typed owners
        if matches!(
            operation,
            "http.api-admin-users.get.api-admin-users"
                | "http.api-admin-users.get.api-admin-users-lookup"
        ) {
            let query = request
                .ingress()
                .request()
                .target
                .split_once('?')
                .map(|(_, query)| query);
            let input = if operation == "http.api-admin-users.get.api-admin-users" {
                OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
                    page: admin_users_query_value(request_query::parameter(query, "page")),
                    query: admin_users_query_value(request_query::parameter(query, "query")),
                })
            } else {
                OwnerAdminDispatchInput::UserSupport(AdminUserSupportQuery {
                    email: admin_user_support_query_value(request_query::parameter(query, "email")),
                    subject: admin_user_support_query_value(request_query::parameter(
                        query, "subject",
                    )),
                })
            };
            let project = push_runtime::Runtime::configured_registration_project(
                effects.push,
                environment == OrdinaryRuntimeEnvironment::Development,
            );
            let mut support_sql_owner = self.users.owner(project);
            return execute_ordinary_admin_user_read_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                input,
                OrdinaryAdminUserReadPorts {
                    authorizer: &self.authorizer,
                    user,
                    directory_effects: &effects,
                    support_identity_effects: &effects,
                    support_sql_owner: &mut support_sql_owner,
                    status: &mut route_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        // operation runs cross only the exact typed owner and installed scheduler ingress
        if operation == "http.api-admin-operations.post.api-admin-operations-operation-run" {
            let body = confirmation_body(request.body());
            return execute_ordinary_admin_operation_run_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                body,
                OrdinaryAdminOperationRunPorts {
                    authorizer: &self.authorizer,
                    user,
                    effects: &effects,
                    status: &mut operation_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        // notification reads, controls, previews and sends retain distinct typed route owners
        if operation.starts_with("http.api-admin-notifications.") {
            if operation == "http.api-admin-notifications.get.api-admin-notifications" {
                return match execute_ordinary_admin_notification_read(
                    request,
                    environment,
                    OrdinaryAdminNotificationReadPorts {
                        authorizer: &self.authorizer,
                        user,
                        effects: &effects,
                        status: || status(),
                    },
                )
                .await
                .map_err(|_| ())?
                {
                    OrdinaryAdminNotificationReadApplication::Response(response) => {
                        response.write(freshness, output).map_err(|_| ())?;
                        Ok(true)
                    }
                    OrdinaryAdminNotificationReadApplication::Other(_) => Ok(false),
                };
            }
            let input = AdminBusinessDispatchInput {
                body: AdminBusinessDispatchBody::AdminConfirmation(confirmation_body(
                    request.body(),
                )),
                ..AdminBusinessDispatchInput::without_body()
            };
            if matches!(
                operation,
                "http.api-admin-notifications.post.api-admin-notifications-broadcast-preview"
                    | "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-preview"
                    | "http.api-admin-notifications.post.api-admin-notifications-test-preview"
            ) {
                return execute_ordinary_admin_notification_preview_terminal(
                    OrdinaryParsedDispatch::Admitted(request),
                    environment,
                    input,
                    OrdinaryAdminNotificationPreviewPorts {
                        authorizer: &self.authorizer,
                        user,
                        effects: &effects,
                        status: || status(),
                    },
                    freshness,
                    output,
                )
                .await
                .map(|remaining| remaining.is_none())
                .map_err(|_| ());
            }
            if matches!(
                operation,
                "http.api-admin-notifications.post.api-admin-notifications-broadcast-send"
                    | "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-send"
                    | "http.api-admin-notifications.post.api-admin-notifications-test-send"
            ) {
                return execute_ordinary_admin_notification_send_terminal(
                    OrdinaryParsedDispatch::Admitted(request),
                    environment,
                    input,
                    OrdinaryAdminNotificationSendPorts {
                        authorizer: &self.authorizer,
                        user,
                        effects: &effects,
                        status: || status(),
                    },
                    freshness,
                    output,
                )
                .await
                .map(|remaining| remaining.is_none())
                .map_err(|_| ());
            }
            return execute_ordinary_admin_notification_policy_mutation_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                input,
                OrdinaryAdminNotificationPolicyMutationPorts {
                    authorizer: &self.authorizer,
                    user,
                    effects: &effects,
                    status: || status(),
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        if operation.starts_with("http.api-admin-ads.") {
            let target = request.ingress().request().target;
            let query = target.split_once('?').map(|(_, query)| query);
            let campaign_filter = match request_query::parameter(query, "placementKey") {
                Parameter::Scalar(value) => Some(value),
                Parameter::Missing | Parameter::Multiple => None,
            };
            let input = AdsOrdinaryDispatchInput {
                campaign_placement_filter: campaign_filter.as_deref().map_or(
                    AdminAdCampaignPlacementFilter::MissingOrOther,
                    AdminAdCampaignPlacementFilter::String,
                ),
                inventory_query: AdminAdInventoryQuery {
                    end_date: inventory_query_value(request_query::parameter(query, "endDate")),
                    placement_key: inventory_query_value(request_query::parameter(
                        query,
                        "placementKey",
                    )),
                    start_date: inventory_query_value(request_query::parameter(query, "startDate")),
                },
            };
            // configuration uses its independent typed read owner
            if operation == "http.api-admin-ads.get.api-admin-ads" {
                return execute_ordinary_admin_ad_configuration_terminal(
                    OrdinaryParsedDispatch::Admitted(request),
                    environment,
                    OrdinaryAdminAdConfigurationTerminalPorts {
                        authorizer: &self.authorizer,
                        user,
                        effects: &effects,
                        status: &mut route_status,
                    },
                    freshness,
                    output,
                )
                .await
                .map(|remaining| remaining.is_none())
                .map_err(|_| ());
            }
            // every other GET or implicit HEAD uses the canonical campaign/inventory owner
            if operation.contains(".get.") {
                return execute_ordinary_admin_ads_read_terminal(
                    OrdinaryParsedDispatch::Admitted(request),
                    environment,
                    input,
                    OrdinaryAdminAdsReadPorts {
                        authorizer: &self.authorizer,
                        user,
                        campaign_effects: &effects,
                        inventory_effects: &effects,
                        status: &mut route_status,
                    },
                    freshness,
                    output,
                )
                .await
                .map(|remaining| remaining.is_none())
                .map_err(|_| ());
            }
            let body = confirmation_body(request.body());
            return execute_ordinary_admin_ads_mutation_composition_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                body,
                OrdinaryAdminAdsMutationPorts {
                    authorizer: &self.authorizer,
                    user,
                    configuration: &effects,
                    campaign: &effects,
                    status: &mut route_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        // leaderboard moderation keeps its typed query, confirmation and response owners
        if operation.starts_with("http.api-admin-leaderboards.") {
            let query = request
                .ingress()
                .request()
                .target
                .split_once('?')
                .map(|(_, query)| query);
            let input = AdminBusinessDispatchInput {
                body: if operation.contains(".get.") {
                    AdminBusinessDispatchBody::None
                } else {
                    AdminBusinessDispatchBody::AdminConfirmation(confirmation_body(request.body()))
                },
                leaderboard_subject_query: AdminLeaderboardSubjectQuery {
                    limit: leaderboard_query_value(request_query::parameter(query, "limit")),
                    offset: leaderboard_query_value(request_query::parameter(query, "offset")),
                },
            };
            // reads retain their distinct nonterminal response owner
            if operation.contains(".get.") {
                return match execute_ordinary_admin_leaderboard_read(
                    request,
                    environment,
                    input,
                    OrdinaryAdminLeaderboardReadPorts {
                        authorizer: &self.authorizer,
                        user,
                        effects: &effects,
                        status: &mut route_status,
                    },
                )
                .await
                .map_err(|_| ())?
                {
                    OrdinaryAdminLeaderboardRead::Response(response) => {
                        response.write(freshness, output).map_err(|_| ())?;
                        Ok(true)
                    }
                    OrdinaryAdminLeaderboardRead::Other(_) => Ok(false),
                };
            }
            return execute_ordinary_admin_leaderboard_mutation_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                input,
                OrdinaryAdminLeaderboardMutationPorts {
                    authorizer: &self.authorizer,
                    user,
                    effects: &effects,
                    status: &mut route_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        // the status route reads cached pipeline state without starting provider work
        if operation == "http.api-admin-openai-cameras.get.api-admin-openai-cameras" {
            return match execute_ordinary_admin_openai_camera(
                request,
                environment,
                OrdinaryAdminOpenaiCameraPorts {
                    authorizer: &self.authorizer,
                    user,
                    effects: &effects,
                    status: &mut route_status,
                },
            )
            .await
            .map_err(|_| ())?
            {
                OrdinaryAdminOpenaiCamera::Response(response) => {
                    response.write(freshness, output).map_err(|_| ())?;
                    Ok(true)
                }
                OrdinaryAdminOpenaiCamera::Other(_) => Ok(false),
            };
        }
        if matches!(
            operation,
            "http.api-admin-features.get.api-admin-features-leaderboards"
                | "http.api-admin-features.get.api-admin-features-automaticleaderboardcheckins"
                | "http.api-admin-terminal-locations.get.api-admin-terminal-locations"
                | "http.api-admin-operations.get.api-admin-operations"
        ) {
            return execute_ordinary_admin_read_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                OrdinaryAdminReadTerminalPorts {
                    authorizer: &self.authorizer,
                    user,
                    feature_effects: &effects,
                    terminal_effects: &effects,
                    operations_effects: &effects,
                    status: &mut route_status,
                    operations_status: &mut operation_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        if matches!(
            operation,
            "http.api-admin-features.put.api-admin-features-leaderboards"
                | "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins"
                | "http.api-admin-features.put.api-admin-features-leaderboards-kill-switch"
                | "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins-kill-switch"
                | "http.api-admin-terminal-locations.put.api-admin-terminal-locations-terminalid"
        ) {
            let body = confirmation_body(request.body());
            return execute_ordinary_admin_mutation_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                body,
                OrdinaryAdminMutationPorts {
                    authorizer: &self.authorizer,
                    user,
                    feature_effects: &effects,
                    terminal_effects: &effects,
                    status: &mut route_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        if matches!(
            operation,
            "http.api-admin.get.api-admin-features"
                | "http.api-admin.put.api-admin-features"
                | "http.api-admin-tickets.get.api-admin-tickets"
                | "http.api-admin-tickets.put.api-admin-tickets-settings"
        ) {
            let input = match operation {
                "http.api-admin.get.api-admin-features"
                | "http.api-admin-tickets.get.api-admin-tickets" => {
                    OrdinaryAdminLegacySettingsInput::None
                }
                "http.api-admin.put.api-admin-features" => {
                    OrdinaryAdminLegacySettingsInput::LegacyFeature(legacy_feature(request.body()))
                }
                _ => OrdinaryAdminLegacySettingsInput::TicketSettings(confirmation_body(
                    request.body(),
                )),
            };
            let mut feature_reads = self.settings.feature_reads();
            return execute_ordinary_admin_legacy_settings_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                input,
                OrdinaryAdminLegacySettingsPorts {
                    authorizer: &self.authorizer,
                    user,
                    identity: &effects,
                    feature_effects: &effects,
                    feature_reads: &mut feature_reads,
                    ticket_effects: &effects,
                    status: &mut route_status,
                },
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        if operation.starts_with("http.api-admin-content.") {
            let input = if operation == "http.api-admin-content.get.api-admin-content" {
                AdminBusinessDispatchInput::without_body()
            } else {
                AdminBusinessDispatchInput {
                    body: AdminBusinessDispatchBody::AdminConfirmation(confirmation_body(
                        request.body(),
                    )),
                    ..AdminBusinessDispatchInput::without_body()
                }
            };
            let application = AdminContentApplication::new(effects, self.content.service());
            let ports = OrdinaryAdminContentPorts {
                authorizer: &self.authorizer,
                user,
                effects: &application,
                status: || status(),
            };
            // retain GET and implicit HEAD through the non-mutation content sender
            if operation == "http.api-admin-content.get.api-admin-content" {
                return match execute_ordinary_admin_content(request, environment, input, ports)
                    .await
                    .map_err(|_| ())?
                {
                    OrdinaryAdminContentApplication::Response(response) => {
                        response.write(freshness, output).map_err(|_| ())?;
                        Ok(true)
                    }
                    OrdinaryAdminContentApplication::Other { .. } => Ok(false),
                };
            }
            return execute_ordinary_admin_content_mutation_terminal(
                OrdinaryParsedDispatch::Admitted(request),
                environment,
                input,
                ports,
                freshness,
                output,
            )
            .await
            .map(|remaining| remaining.is_none())
            .map_err(|_| ());
        }
        Ok(false)
    }

    /// recognize only the exact owner-admin operation identifiers this adapter implements
    pub(super) fn accepts(operation_id: &str) -> bool {
        matches!(
            operation_id,
            "http.api-admin.get.api-admin-features"
                | "http.api-admin.put.api-admin-features"
                | "http.api-admin-content.get.api-admin-content"
                | "http.api-admin-content.post.api-admin-content-announcements"
                | "http.api-admin-content.put.api-admin-content-announcements-id"
                | "http.api-admin-content.put.api-admin-content-maintenance"
                | "http.api-admin-content.put.api-admin-content-settings"
                | "http.api-admin-content.put.api-admin-content-crawler-policy"
                | "http.api-admin-content.put.api-admin-content-leaderboard-discovery"
                | "http.api-admin-features.get.api-admin-features-leaderboards"
                | "http.api-admin-features.get.api-admin-features-automaticleaderboardcheckins"
                | "http.api-admin-features.put.api-admin-features-leaderboards"
                | "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins"
                | "http.api-admin-features.put.api-admin-features-leaderboards-kill-switch"
                | "http.api-admin-features.put.api-admin-features-automaticleaderboardcheckins-kill-switch"
                | "http.api-admin-operations.get.api-admin-operations"
                | "http.api-admin-operations.post.api-admin-operations-operation-run"
                | "http.api-admin-tickets.get.api-admin-tickets"
                | "http.api-admin-tickets.put.api-admin-tickets-settings"
                | "http.api-admin-terminal-locations.get.api-admin-terminal-locations"
                | "http.api-admin-terminal-locations.put.api-admin-terminal-locations-terminalid"
                | "http.api-admin-ads.get.api-admin-ads"
                | "http.api-admin-ads.put.api-admin-ads-global"
                | "http.api-admin-ads.get.api-admin-ads-campaigns"
                | "http.api-admin-ads.post.api-admin-ads-campaigns"
                | "http.api-admin-ads.post.api-admin-ads-campaigns-id-end"
                | "http.api-admin-ads.get.api-admin-ads-reports-inventory"
                | "http.api-admin-ads.get.api-admin-ads-reports-campaigns-id-csv"
                | "http.api-admin-ads.get.api-admin-ads-reports-campaigns-id"
                | "http.api-admin-ads.get.api-admin-ads-campaigns-id-shares"
                | "http.api-admin-ads.post.api-admin-ads-campaigns-id-shares"
                | "http.api-admin-ads.post.api-admin-ads-shares-id-revoke"
                | "http.api-admin-ads.put.api-admin-ads-placements-key"
                | "http.api-admin-leaderboards.get.api-admin-leaderboards-metrics"
                | "http.api-admin-leaderboards.get.api-admin-leaderboards-subjects-subject"
                | "http.api-admin-leaderboards.delete.api-admin-leaderboards-checkins-id"
                | "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-hide"
                | "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-opt-out"
                | "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-reset"
                | "http.api-admin-leaderboards.post.api-admin-leaderboards-rebuild"
                | "http.api-admin-openai-cameras.get.api-admin-openai-cameras"
                | "http.api-admin-notifications.get.api-admin-notifications"
                | "http.api-admin-notifications.post.api-admin-notifications-pause"
                | "http.api-admin-notifications.post.api-admin-notifications-resume"
                | "http.api-admin-notifications.post.api-admin-notifications-broadcast-preview"
                | "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-preview"
                | "http.api-admin-notifications.post.api-admin-notifications-test-preview"
                | "http.api-admin-notifications.post.api-admin-notifications-broadcast-send"
                | "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-send"
                | "http.api-admin-notifications.post.api-admin-notifications-test-send"
                | "http.api-admin-users.get.api-admin-users"
                | "http.api-admin-users.get.api-admin-users-lookup"
                | "http.api-admin-users.delete.api-admin-users-subject"
                | "http.api-admin-users.post.api-admin-users-subject-force-sign-out"
        )
    }

    /// close every retained PostgreSQL session
    pub(super) async fn close(&self) {
        self.ads.close().await;
        self.operations.close().await;
        self.settings.close().await;
        self.content.close().await;
        self.leaderboards.close().await;
        self.openai_cameras.close().await;
        self.notifications.close().await;
        self.users.close().await;
    }
}

struct Status<S>(S);

impl<S: FnMut() -> WsfStatus> AdminOperationsRouteStatusPort for Status<S> {
    /// sample final ordinary status only when the route owner requests it
    fn wsf_status(&mut self) -> WsfStatus {
        (self.0)()
    }
}

impl<S: FnMut() -> WsfStatus> AdminForceSignOutStatusPort for Status<S> {
    /// sample final ordinary status only after both revocation phases settle
    fn wsf_status(&mut self) -> WsfStatus {
        (self.0)()
    }
}

pub(super) struct Effects<'effects> {
    pub(super) auth: &'effects FeatureAuth,
    pub(super) ads: &'effects AdminAdsDatabase,
    pub(super) operations: &'effects AdminOperationDatabase,
    settings: &'effects AdminSettingsDatabase,
    pub(super) leaderboards: &'effects AdminLeaderboardDatabase,
    openai_cameras: &'effects OpenaiCameraDatabase,
    notifications: &'effects AdminNotificationDatabase,
    push: Option<&'effects push_runtime::Runtime>,
    pub(super) operation_requests: Option<&'effects OperationRequests>,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum EffectsError {
    Identity,
    Database,
    MutationUnavailable,
}

impl OwnerIdentityEffects for Effects<'_> {
    type Error = EffectsError;

    /// share the token verifier's current owner-cache clock
    fn now_ms(&self) -> u64 {
        self.auth.owner_now_ms()
    }

    /// resolve identity only through the validated token's fixed issuer
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        async move {
            self.auth
                .owner_identity(access_token)
                .await
                .map_err(|_: FeatureAuthFailure| EffectsError::Identity)
        }
    }

    /// use the fixed-origin management compatibility lookup after user-info failures
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        async move {
            self.auth
                .owner_email(subject)
                .await
                .map_err(|_: FeatureAuthFailure| EffectsError::Identity)
        }
    }
}

impl AdminUserSupportPublicFailure for EffectsError {
    /// Hide provider and persistence failure details behind fixed private API errors.
    fn javascript_error_message(&self) -> Option<&str> {
        None
    }
}

impl AdminUsersListEffects for Effects<'_> {
    type ListError = EffectsError;

    /// Read one validated bounded Auth0 directory page.
    fn list_ferry_users<'effect>(
        &'effect self,
        request: AdminUsersListRequest<'effect>,
    ) -> impl Future<Output = Result<AdminUserList, Self::ListError>> + Send + 'effect {
        async move {
            let page = request.page as u64;
            self.auth
                .admin_user_directory(page, request.query)
                .await
                .map_err(|_| EffectsError::Identity)
        }
    }
}

impl AdminUserSupportIdentityEffects for Effects<'_> {
    type LookupError = EffectsError;

    /// Resolve one exact normalized email through fixed management authority.
    fn find_by_exact_email<'effect>(
        &'effect self,
        email: &'effect str,
    ) -> impl Future<Output = Result<Option<AdminUserSupportIdentity>, Self::LookupError>> + Send + 'effect
    {
        async move {
            self.auth
                .admin_user_by_exact_email(email)
                .await
                .map_err(|_| EffectsError::Identity)
        }
    }

    /// Resolve only the optional email for one already selected subject.
    fn email_for_subject<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::LookupError>> + Send + 'effect {
        async move {
            self.auth
                .owner_email(subject)
                .await
                .map_err(|_| EffectsError::Identity)
        }
    }
}

impl AdminOpenaiCameraEffects for Effects<'_> {
    type CacheError = OpenaiCameraDatabaseError;

    /// assemble only credential-free current configuration and reviewed identities
    fn status_inputs(&self) -> AdminOpenaiCameraStatusInputs {
        openai_camera_runtime::status_inputs()
    }

    /// read the detached persisted snapshot without claiming or executing a slot
    fn read_cached_state(
        &self,
    ) -> impl Future<Output = Result<OpenaiCameraPipelineState, Self::CacheError>> + Send {
        self.openai_cameras.admin_state()
    }
}

impl AdminNotificationPolicyEffects for Effects<'_> {
    type ServiceError = NotificationDatabaseError;

    /// Read only the bounded current aggregates and global policy.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        self.notifications.dashboard()
    }

    /// Persist only the route-owned fixed global pause state.
    fn set_notifications_paused(
        &self,
        paused: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        self.notifications.set_paused(paused)
    }

    /// Keep recipient preview disabled until its complete identity and eligibility owner exists.
    fn preview_notification(
        &self,
        input: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        self.notifications.preview(input, self.push.and_then(|push| push.deliveries().project()))
    }
}

impl AdminNotificationSendEffects for Effects<'_> {
    type SendError = EffectsError;

    /// Execute only through the typed recipient service and installed final push runtime.
    fn send_admin_notification(
        &self,
        input: AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send {
        async move {
            let push = self.push.ok_or(EffectsError::MutationUnavailable)?;
            let mut service = NotificationService {
                database: self.notifications,
                push,
            };
            send_admin_notification(input, &mut service)
                .await
                .map_err(|_| EffectsError::Database)
        }
    }
}

/// Bind physical recipient storage to the sole installed serial push runtime.
struct NotificationService<'service> {
    database: &'service AdminNotificationDatabase,
    push: &'service push_runtime::Runtime,
}

impl AdminNotificationServiceEffects for NotificationService<'_> {
    type Error = EffectsError;

    /// Load the complete typed eligibility projection at send time.
    fn load_user_settings(
        &mut self,
        query: AdminNotificationRecipientQuery,
    ) -> impl Future<Output = Result<Vec<AdminNotificationUserSettings>, Self::Error>> + Send {
        async move {
            self.database
                .recipients(query, self.push.deliveries().project())
                .await
                .map_err(|_| EffectsError::Database)
        }
    }

    /// Read the already validated public base URL from the push runtime.
    fn base_url(&self) -> Option<String> {
        self.push.base_url()
    }

    /// Apply the runtime's closed absolute-or-root-relative browser-link policy.
    fn resolve_web_link(&self, url: &str, base_url: Option<&str>) -> Option<String> {
        self.push.resolve_web_link(url, base_url)
    }

    /// Await one provider-boundary result through the serial final-policy queue.
    fn submit_push_queue(
        &mut self,
        message: AdminNotificationPushMessage,
    ) -> impl Future<Output = Result<ferry_application::jobs::PushSendResult, Self::Error>> + Send
    {
        async move {
            self.push
                .submit_admin(message)
                .await
                .map_err(|_| EffectsError::Database)
        }
    }
}

impl AdminConfirmationComparison for Effects<'_> {
    /// compare confirmed phrases with a keyed fixed-width primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        // retain the source's exact-length requirement before fixed-width comparison
        if provided.len() != expected.len() {
            return false;
        }
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"ferry-admin-confirmation-compare-v1");
        let provided = hmac::sign(&key, provided);
        hmac::verify(&key, expected, provided.as_ref()).is_ok()
    }
}

impl AdminFeaturePolicyEffects for Effects<'_> {
    type FeatureError = AdminSettingsDatabaseError;

    /// read one supported persisted feature policy
    fn read_feature(
        &self,
        feature: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        self.settings.read_feature(feature)
    }

    /// apply one validated feature mutation under database locks
    fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        self.settings.update_feature(feature, update)
    }
}

impl AdminTerminalLocationEffects for Effects<'_> {
    type ListError = AdminSettingsDatabaseError;

    /// list reviewed terminal identities with stored overrides
    fn list_locations(
        &self,
    ) -> impl Future<Output = Result<AdminTerminalLocationsResponse, Self::ListError>> + Send {
        self.settings.list_terminals()
    }

    /// save both validated point pairs atomically
    fn save_locations<'effect>(
        &'effect self,
        terminal_id: &'effect str,
        points: TerminalLocationPoints,
    ) -> impl Future<Output = Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure>>
    + Send
    + 'effect {
        self.settings.save_terminal(terminal_id, points)
    }
}

impl AdminTicketSettingsEffects for Effects<'_> {
    type ReadError = AdminSettingsDatabaseError;

    /// read the persisted ticket lookup singleton
    fn read_settings(
        &self,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, Self::ReadError>> + Send {
        self.settings.read_ticket_settings()
    }

    /// persist only the generated profile from a phrase-free body
    fn save_settings(
        &self,
        safe_body: Vec<(String, AdminConfirmationJsonValue)>,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, AdminTicketSettingsMutationFailure>> + Send
    {
        self.settings.save_ticket_settings(safe_body)
    }

    /// no process-local ticket cache exists in this runtime
    fn reset_lookup_runtime(&self) -> Result<(), AdminTicketSettingsMutationFailure> {
        Ok(())
    }
}

impl AdminOperationsEffects for Effects<'_> {
    type ServiceError = EffectsError;

    /// read the complete inert operation registry projection
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send {
        async move {
            self.operations
                .operation_states()
                .await
                .map_err(|_: AdminOperationDatabaseError| EffectsError::Database)
        }
    }

    /// Run one supported operation through the live physical-owner scheduler ingress.
    fn run_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        async move {
            let requests = self
                .operation_requests
                .filter(|_| OperationRequests::supports(operation))
                .ok_or(EffectsError::MutationUnavailable)?;
            let started = requests
                .run(operation)
                .await
                .map_err(|_| EffectsError::MutationUnavailable)?;
            let operation_state = self
                .operations
                .operation_states()
                .await
                .map_err(|_| EffectsError::Database)?
                .into_iter()
                .find(|state| state.operation == operation)
                .ok_or(EffectsError::Database)?;
            Ok(AdminOperationRunResult {
                operation: operation_state,
                started,
            })
        }
    }
}

/// project the strict common JSON value into the typed confirmation vocabulary
fn confirmation_body(value: Option<&JsonValue>) -> AdminTypedConfirmationBody {
    let Some(JsonValue::Object(entries)) = value else {
        return AdminTypedConfirmationBody::Other;
    };
    let entries = entries
        .iter()
        .map(|(key, value)| (key.clone(), confirmation_value(value)))
        .collect();
    AdminTypedConfirmationBody::Object(entries)
}

/// preserve every nested JSON value without interpreting route fields
fn confirmation_value(value: &JsonValue) -> AdminConfirmationJsonValue {
    match value {
        JsonValue::Null => AdminConfirmationJsonValue::Null,
        JsonValue::Bool(value) => AdminConfirmationJsonValue::Bool(*value),
        JsonValue::Number(value) => {
            AdminConfirmationJsonValue::Number(value.as_f64().unwrap_or(0.0))
        }
        JsonValue::String(value) => AdminConfirmationJsonValue::String(value.clone()),
        JsonValue::Array(values) => {
            AdminConfirmationJsonValue::Array(values.iter().map(confirmation_value).collect())
        }
        JsonValue::Object(entries) => AdminConfirmationJsonValue::Object(
            entries
                .iter()
                .map(|(key, value)| (key.clone(), confirmation_value(value)))
                .collect(),
        ),
    }
}

/// decode only the two legacy boolean fields retained by the typed dispatcher
fn legacy_feature(value: Option<&JsonValue>) -> OwnerAdminLegacyFeatureInput {
    let Some(JsonValue::Object(entries)) = value else {
        return OwnerAdminLegacyFeatureInput::Invalid;
    };
    let Some(JsonValue::Bool(enabled)) = entries.get("leaderboardsEnabled") else {
        return OwnerAdminLegacyFeatureInput::Invalid;
    };
    // the legacy route may only carry an explicitly disabled automatic child
    if entries
        .get("automaticLeaderboardCheckinsEnabled")
        .is_some_and(|value| !matches!(value, JsonValue::Bool(false)))
    {
        return OwnerAdminLegacyFeatureInput::Invalid;
    }
    OwnerAdminLegacyFeatureInput::Enabled(*enabled)
}

/// preserve scalar, missing, and repeated Express query shapes
fn inventory_query_value(parameter: Parameter) -> AdminAdInventoryQueryValue {
    match parameter {
        Parameter::Missing => AdminAdInventoryQueryValue::Missing,
        Parameter::Scalar(value) => AdminAdInventoryQueryValue::String(value),
        Parameter::Multiple => AdminAdInventoryQueryValue::Strings(Vec::new()),
    }
}

/// preserve scalar, missing and repeated subject pagination query shapes
fn leaderboard_query_value(parameter: Parameter) -> AdminLeaderboardQueryValue {
    match parameter {
        Parameter::Missing => AdminLeaderboardQueryValue::Missing,
        Parameter::Scalar(value) => AdminLeaderboardQueryValue::String(value),
        Parameter::Multiple => AdminLeaderboardQueryValue::Strings(Vec::new()),
    }
}

/// Preserve scalar, missing and repeated directory query shapes.
fn admin_users_query_value(parameter: Parameter) -> AdminUsersQueryValue {
    match parameter {
        Parameter::Missing => AdminUsersQueryValue::Missing,
        Parameter::Scalar(value) => AdminUsersQueryValue::String(value),
        Parameter::Multiple => AdminUsersQueryValue::Strings(Vec::new()),
    }
}

/// Preserve scalar, missing and repeated support query shapes.
fn admin_user_support_query_value(parameter: Parameter) -> AdminUserSupportQueryValue {
    match parameter {
        Parameter::Missing => AdminUserSupportQueryValue::Missing,
        Parameter::Scalar(value) => AdminUserSupportQueryValue::String(value),
        Parameter::Multiple => AdminUserSupportQueryValue::Strings(Vec::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// classify only the physical admin routes owned by this adapter
    #[test]
    fn accepts_exact_installed_operations() {
        assert!(AdminHttp::accepts(
            "http.api-admin-content.put.api-admin-content-maintenance"
        ));
        assert!(AdminHttp::accepts(
            "http.api-admin-terminal-locations.put.api-admin-terminal-locations-terminalid"
        ));
        assert!(AdminHttp::accepts(
            "http.api-admin-openai-cameras.get.api-admin-openai-cameras"
        ));
        assert!(AdminHttp::accepts(
            "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-reset"
        ));
        assert!(AdminHttp::accepts(
            "http.api-admin-notifications.get.api-admin-notifications"
        ));
        assert!(AdminHttp::accepts(
            "http.api-admin-operations.post.api-admin-operations-operation-run"
        ));
        assert!(AdminHttp::accepts(
            "http.api-admin-users.delete.api-admin-users-subject"
        ));
        assert!(AdminHttp::accepts(
            "http.api-admin-users.post.api-admin-users-subject-force-sign-out"
        ));
    }

    /// retain malformed common JSON as typed route rejection input
    #[test]
    fn confirmation_projection_rejects_nonobjects() {
        assert!(matches!(
            confirmation_body(Some(&serde_json::json!([]))),
            AdminTypedConfirmationBody::Other
        ));
    }
}
