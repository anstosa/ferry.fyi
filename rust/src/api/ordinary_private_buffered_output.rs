//! Connect existing private buffered routes to the same held typed output sink.

use crate::http::{
    buffered_response::ContentLengthPlan,
    buffered_response_writer::{
        BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
    },
    freshness::Freshness,
};

use super::{
    ordinary_account_delete_application::OrdinaryAccountDeleteResponse,
    ordinary_account_mutation_application::OrdinaryAccountMutationResponse,
    ordinary_account_read_application::OrdinaryAccountReadResponse,
    ordinary_account_status_application::OrdinaryAccountStatusReadResponse,
    ordinary_admin_ads_campaign_mutation_application::OrdinaryAdminAdsCampaignMutationResponse,
    ordinary_admin_ads_configuration_mutation_application::OrdinaryAdminAdsConfigurationMutationResponse,
    ordinary_admin_ads_read_application::OrdinaryAdminAdsReadResponse,
    ordinary_admin_ads_report_share_mutation_application::OrdinaryAdminAdsReportShareMutationResponse,
    ordinary_admin_content_application::OrdinaryAdminContentResponse,
    ordinary_admin_leaderboard_mutation_application::OrdinaryAdminLeaderboardMutationResponse,
    ordinary_admin_leaderboard_read_application::OrdinaryAdminLeaderboardReadResponse,
    ordinary_admin_legacy_settings_application::OrdinaryAdminLegacySettingsResponse,
    ordinary_admin_mutation_application::OrdinaryAdminMutationResponse,
    ordinary_admin_notification_policy_mutation_application::OrdinaryAdminNotificationPolicyMutationResponse,
    ordinary_admin_notification_preview_application::OrdinaryAdminNotificationPreviewResponse,
    ordinary_admin_notification_read_application::OrdinaryAdminNotificationReadResponse,
    ordinary_admin_notification_send_application::OrdinaryAdminNotificationSendResponse,
    ordinary_admin_openai_camera_application::OrdinaryAdminOpenaiCameraResponse,
    ordinary_admin_operation_run_application::OrdinaryAdminOperationRunResponse,
    ordinary_admin_operations_read_application::OrdinaryAdminOperationsReadResponse,
    ordinary_admin_read_application::OrdinaryAdminReadResponse,
    ordinary_admin_user_mutation_application::OrdinaryAdminUserMutationResponse,
    ordinary_admin_user_read_application::OrdinaryAdminUserReadResponse,
    ordinary_ads_application::{OrdinaryAdminAdConfigurationResponse, OrdinaryPublicAdsResponse},
    ordinary_buffered_output::ordinary_output,
    ordinary_development_alert_application::OrdinaryDevelopmentAlertResponse,
    ordinary_ios_migration_application::OrdinaryIosMigrationResponse,
    ordinary_leaderboard_account_mutation_application::OrdinaryLeaderboardAccountMutationResponse,
    ordinary_leaderboard_account_read_application::OrdinaryLeaderboardAccountReadResponse,
    ordinary_leaderboard_enrollment_lifecycle_application::OrdinaryLeaderboardEnrollmentLifecycleResponse,
    ordinary_supporter_application::OrdinarySupporterResponse,
};

ordinary_output!(OrdinaryAccountDeleteResponse, none);
ordinary_output!(OrdinaryAccountMutationResponse, retained);
ordinary_output!(OrdinaryAccountReadResponse, retained);
ordinary_output!(OrdinaryAccountStatusReadResponse, retained);
ordinary_output!(OrdinaryAdminAdsCampaignMutationResponse, none);
ordinary_output!(OrdinaryAdminAdsConfigurationMutationResponse, none);
ordinary_output!(OrdinaryAdminAdsReportShareMutationResponse, none);
ordinary_output!(OrdinaryAdminContentResponse, none);
ordinary_output!(OrdinaryAdminLeaderboardMutationResponse, none);
ordinary_output!(OrdinaryAdminLeaderboardReadResponse, none);
ordinary_output!(OrdinaryAdminLegacySettingsResponse, none);
ordinary_output!(OrdinaryAdminMutationResponse, none);
ordinary_output!(OrdinaryAdminNotificationPolicyMutationResponse, none);
ordinary_output!(OrdinaryAdminNotificationReadResponse, none);
ordinary_output!(OrdinaryAdminOpenaiCameraResponse, none);
ordinary_output!(OrdinaryAdminOperationRunResponse, none);
ordinary_output!(OrdinaryAdminOperationsReadResponse, none);
ordinary_output!(OrdinaryAdminReadResponse, none);
ordinary_output!(OrdinaryAdminUserReadResponse, none);
ordinary_output!(OrdinaryAdminUserMutationResponse, none);
ordinary_output!(OrdinaryAdminNotificationPreviewResponse, none);
ordinary_output!(OrdinaryAdminNotificationSendResponse, none);
ordinary_output!(OrdinaryDevelopmentAlertResponse, none);
ordinary_output!(OrdinaryAdminAdConfigurationResponse, none);
ordinary_output!(OrdinaryLeaderboardAccountMutationResponse, none);
ordinary_output!(OrdinaryLeaderboardAccountReadResponse, none);
ordinary_output!(OrdinaryLeaderboardEnrollmentLifecycleResponse, none);

impl OrdinaryPublicAdsResponse<'_> {
    /// Write the existing ad response including its private robots and optional challenge.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.rate.as_ref().as_slice(),
                nested_rate: &[],
                retry_after: None,
                www_authenticate: plan.www_authenticate,
                robots: Some(plan.robots),
                content_disposition: None,
                content_type: plan.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            plan.buffered,
        )
    }
}

impl OrdinaryAdminAdsReadResponse<'_> {
    /// Preserve CSV attachment metadata and any original route length before the buffered sender.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        let mut buffered = plan.buffered;
        // an explicit sender result supersedes route metadata, while Preserve retains it
        if buffered.content_length == ContentLengthPlan::Preserve
            && let Some(length) = plan.route_content_length
        {
            buffered.content_length = ContentLengthPlan::Set(length);
        }
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.rate.as_ref().as_slice(),
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: plan.robots,
                content_disposition: plan.content_disposition,
                content_type: plan.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            buffered,
        )
    }
}

impl OrdinarySupporterResponse<'_> {
    /// Apply the existing management retry delay after any earlier quota observations.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.rate.as_ref().as_slice(),
                nested_rate: &[],
                retry_after: plan.retry_after.map(u64::from),
                www_authenticate: plan.www_authenticate,
                robots: plan.robots,
                content_disposition: None,
                content_type: plan.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            plan.buffered,
        )
    }
}

impl OrdinaryIosMigrationResponse<'_> {
    /// Format the existing nested limiter only with its held trusted partition digest.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        nested_partition_digest: [u8; 6],
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        let nested = self
            .nested_rate_limit
            .map(|metadata| metadata.draft8_headers(nested_partition_digest));
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.rate.as_ref().as_slice(),
                nested_rate: nested.as_slice(),
                retry_after: None,
                www_authenticate: None,
                robots: plan.robots,
                content_disposition: None,
                content_type: plan.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            plan.buffered,
        )
    }
}
