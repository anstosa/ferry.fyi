//! Compose every source-owned owner-admin read behind one authenticated terminal boundary.
//!
//! Required authentication remains upstream and supplies one opaque authorized identity. Each
//! existing terminal retains canonical route selection, owner authorization, effect custody,
//! serialization, and response policy. Nonselected parser outcomes remain untouched.

use crate::{
    http::{
        application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
        buffered_response_writer::BufferedResponseSink, freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
    persistence::admin_user_support_sql::{
        AdminUserSupportSqlTaskOwner, AdminUserSupportSqlTransport,
    },
};

use super::{
    admin_ad_campaign_routes::AdminAdCampaignRoutesEffects,
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    admin_ad_inventory_route::AdminAdInventoryEffects,
    admin_business_ordinary_dispatch::AdminBusinessDispatchInput,
    admin_content_policy::AdminContentPolicyEffects,
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_leaderboard_moderation::AdminLeaderboardModerationEffects,
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_openai_camera::AdminOpenaiCameraEffects,
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::AdminOperationsRouteStatusPort,
    admin_terminal_locations::AdminTerminalLocationEffects,
    admin_ticket_settings::AdminTicketSettingsEffects,
    admin_user_support::{AdminUserSupportIdentityEffects, AdminUserSupportPublicFailure},
    admin_users_list::AdminUsersListEffects,
    ads_ordinary_dispatch::AdsOrdinaryDispatchInput,
    ordinary_admin_ads_read_application::{
        OrdinaryAdminAdsReadPorts, execute_ordinary_admin_ads_read_terminal,
    },
    ordinary_admin_content_notification_read_terminal_application::{
        OrdinaryAdminContentNotificationReadTerminalPorts,
        execute_ordinary_admin_content_notification_read_terminal,
    },
    ordinary_admin_leaderboard_camera_read_terminal_application::{
        OrdinaryAdminLeaderboardCameraReadTerminalPorts,
        execute_ordinary_admin_leaderboard_camera_read_terminal,
    },
    ordinary_admin_legacy_settings_application::{
        OrdinaryAdminLegacySettingsInput, OrdinaryAdminLegacySettingsPorts,
        execute_ordinary_admin_legacy_settings_terminal,
    },
    ordinary_admin_read_terminal_application::{
        OrdinaryAdminReadTerminalPorts, execute_ordinary_admin_read_terminal,
    },
    ordinary_admin_user_read_application::{
        OrdinaryAdminUserReadPorts, execute_ordinary_admin_user_read_terminal,
    },
    ordinary_ads_terminal_application::{
        OrdinaryAdminAdConfigurationTerminalPorts, execute_ordinary_admin_ad_configuration_terminal,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::OwnerAdminDispatchInput,
    public_feature_read::PublicFeatureReadEffects,
};

/// Preserve the three independently decoded read sidecars until their exact owner is selected.
pub struct OrdinaryAdminReadCompositionInput<'input> {
    pub user: OwnerAdminDispatchInput,
    pub leaderboard: AdminBusinessDispatchInput,
    pub ads: AdsOrdinaryDispatchInput<'input>,
}

/// Borrow all compatible owner-admin read ports through one verified identity.
pub struct OrdinaryAdminReadCompositionPorts<
    'ports,
    'user,
    F,
    L,
    E,
    OS,
    I,
    P,
    T,
    D,
    U,
    Q,
    C,
    N,
    B,
    A,
    AC,
    CR,
    AR,
    S,
> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'user>,
    pub feature_effects: &'ports F,
    pub terminal_effects: &'ports L,
    pub operations_effects: &'ports E,
    pub operations_status: &'ports mut OS,
    pub identity: &'ports I,
    pub legacy_feature_reads: &'ports mut P,
    pub ticket_effects: &'ports T,
    pub directory_effects: &'ports D,
    pub support_identity_effects: &'ports U,
    pub support_sql_owner: &'ports mut Q,
    pub content_effects: &'ports C,
    pub notification_effects: &'ports N,
    pub leaderboard_effects: &'ports B,
    pub camera_effects: &'ports A,
    pub ad_configuration_effects: &'ports AC,
    pub ad_campaign_effects: &'ports CR,
    pub ad_inventory_effects: &'ports AR,
    pub status: &'ports mut S,
}

/// execute at most one canonical owner-admin read from an admitted dispatch.
#[expect(
    clippy::type_complexity,
    reason = "seven existing terminal port families retain exact static custody"
)]
pub async fn execute_ordinary_admin_read_composition_terminal<
    'request,
    'input,
    'ports,
    'user,
    TNode,
    F,
    L,
    E,
    OS,
    I,
    P,
    TS,
    D,
    U,
    Q,
    C,
    N,
    B,
    A,
    AC,
    CR,
    AR,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, TNode>,
    environment: OrdinaryRuntimeEnvironment,
    input: OrdinaryAdminReadCompositionInput<'input>,
    ports: OrdinaryAdminReadCompositionPorts<
        'ports,
        'user,
        F,
        L,
        E,
        OS,
        I,
        P,
        TS,
        D,
        U,
        Q,
        C,
        N,
        B,
        A,
        AC,
        CR,
        AR,
        S,
    >,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, TNode>>, OrdinaryTerminalError<O::Error>>
where
    'user: 'ports,
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    E: AdminOperationsEffects,
    OS: AdminOperationsRouteStatusPort,
    I: crate::http::application_owner::OwnerIdentityEffects,
    P: PublicFeatureReadEffects,
    TS: AdminTicketSettingsEffects,
    D: AdminUsersListEffects,
    U: AdminUserSupportIdentityEffects,
    Q: AdminUserSupportSqlTaskOwner,
    <Q::Transport as AdminUserSupportSqlTransport>::Error: AdminUserSupportPublicFailure,
    C: AdminContentPolicyEffects,
    N: AdminNotificationPolicyEffects,
    B: AdminLeaderboardModerationEffects,
    A: AdminOpenaiCameraEffects,
    AC: AdminAdConfigurationEffects,
    CR: AdminAdCampaignRoutesEffects,
    AR: AdminAdInventoryEffects,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    let OrdinaryAdminReadCompositionInput {
        user: user_input,
        leaderboard: leaderboard_input,
        ads: ads_input,
    } = input;
    let OrdinaryAdminReadCompositionPorts {
        authorizer,
        user,
        feature_effects,
        terminal_effects,
        operations_effects,
        operations_status,
        identity,
        legacy_feature_reads,
        ticket_effects,
        directory_effects,
        support_identity_effects,
        support_sql_owner,
        content_effects,
        notification_effects,
        leaderboard_effects,
        camera_effects,
        ad_configuration_effects,
        ad_campaign_effects,
        ad_inventory_effects,
        status,
    } = ports;

    // the first owner handles feature, terminal-location, and operation reads only
    let Some(dispatch) = execute_ordinary_admin_read_terminal(
        dispatch,
        environment,
        OrdinaryAdminReadTerminalPorts {
            authorizer,
            user,
            feature_effects,
            terminal_effects,
            operations_effects,
            status,
            operations_status,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };

    // bodyless settings reads retain their exact legacy and ticket owners
    let Some(handoff) = execute_ordinary_admin_legacy_settings_terminal(
        dispatch,
        environment,
        OrdinaryAdminLegacySettingsInput::None,
        OrdinaryAdminLegacySettingsPorts {
            authorizer,
            user,
            identity,
            feature_effects,
            feature_reads: legacy_feature_reads,
            ticket_effects,
            status,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };
    // prove the bodyless read sidecar survived an unselected settings handoff
    let OrdinaryAdminLegacySettingsInput::None = handoff.input else {
        unreachable!("read composition supplied only the no-input settings profile")
    };
    let dispatch = handoff.dispatch;

    // the separately decoded owner query reaches only directory or support reads
    let Some(dispatch) = execute_ordinary_admin_user_read_terminal(
        dispatch,
        environment,
        user_input,
        OrdinaryAdminUserReadPorts {
            authorizer,
            user,
            directory_effects,
            support_identity_effects,
            support_sql_owner,
            status,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };

    // bodyless content and notification dashboard reads share the same identity
    let Some(dispatch) = execute_ordinary_admin_content_notification_read_terminal(
        dispatch,
        environment,
        OrdinaryAdminContentNotificationReadTerminalPorts {
            authorizer,
            user,
            content_effects,
            notification_effects,
            status,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };

    // leaderboard queries and the bodyless camera read retain separate effect custody
    let Some(dispatch) = execute_ordinary_admin_leaderboard_camera_read_terminal(
        dispatch,
        environment,
        leaderboard_input,
        OrdinaryAdminLeaderboardCameraReadTerminalPorts {
            authorizer,
            user,
            leaderboard_effects,
            camera_effects,
            status,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };

    // ad configuration remains isolated from campaign and inventory reads
    let Some(dispatch) = execute_ordinary_admin_ad_configuration_terminal(
        dispatch,
        environment,
        OrdinaryAdminAdConfigurationTerminalPorts {
            authorizer,
            user,
            effects: ad_configuration_effects,
            status,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };

    // the final owner consumes only campaign, inventory, report, or share reads
    execute_ordinary_admin_ads_read_terminal(
        dispatch,
        environment,
        ads_input,
        OrdinaryAdminAdsReadPorts {
            authorizer,
            user,
            campaign_effects: ad_campaign_effects,
            inventory_effects: ad_inventory_effects,
            status,
        },
        freshness,
        output,
    )
    .await
}

#[cfg(test)]
#[path = "ordinary_admin_read_composition_application_tests.rs"]
pub(super) mod tests;
