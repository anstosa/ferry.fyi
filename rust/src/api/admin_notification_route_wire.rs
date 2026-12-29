//! serialize owner notification policy and send decisions through the ordinary sender.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_notification_policy::{
        AdminNotificationPolicyApiEnvelope, AdminNotificationPolicyEffects,
        AdminNotificationPolicyHttpResponse, AdminNotificationPolicyResponseBody,
        AdminNotificationPreview, NotificationChannelDashboard, NotificationDashboard,
        NotificationPolicy, handle_get_admin_notification_dashboard_with_status,
        handle_post_admin_notification_broadcast_preview_with_status,
        handle_post_admin_notification_targeted_preview_with_status,
        handle_post_admin_notification_test_preview_with_status,
        handle_post_admin_notifications_pause_with_status,
        handle_post_admin_notifications_resume_with_status,
    },
    admin_notification_send::{
        AdminNotificationSendApiEnvelope, AdminNotificationSendEffects,
        AdminNotificationSendHttpResponse, AdminNotificationSendResponseBody,
        AdminNotificationSendResult, handle_post_admin_notification_broadcast_send_with_status,
        handle_post_admin_notification_targeted_send_with_status,
        handle_post_admin_notification_test_send_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// unify identical private metadata across policy and send responses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminNotificationWireMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// retain exact private metadata and one complete response representation.
pub struct AdminNotificationWireResponse {
    pub metadata: AdminNotificationWireMetadata,
    representation: Vec<u8>,
}

impl AdminNotificationWireResponse {
    /// lend the complete representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply one ordinary method through the shared buffered sender.
    pub fn plan<'body, 'request>(
        &'body self,
        method: &'request str,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method,
                status: self.metadata.status,
                body: Some(&self.representation),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// authorize and execute one dashboard GET or implicit HEAD.
pub async fn read_admin_notification_dashboard_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_policy_response(
        handle_get_admin_notification_dashboard_with_status(authorizer, user, effects, status)
            .await,
    )
}

/// confirm and pause the global notification policy.
pub async fn pause_admin_notifications_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_policy_response(
        handle_post_admin_notifications_pause_with_status(authorizer, user, body, effects, status)
            .await,
    )
}

/// confirm and resume the global notification policy.
pub async fn resume_admin_notifications_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_policy_response(
        handle_post_admin_notifications_resume_with_status(authorizer, user, body, effects, status)
            .await,
    )
}

/// validate content and preview broadcast recipient count without sending.
pub async fn preview_admin_notification_broadcast_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_policy_response(
        handle_post_admin_notification_broadcast_preview_with_status(
            authorizer, user, body, effects, status,
        )
        .await,
    )
}

/// validate content and preview one route subject without sending.
pub async fn preview_admin_notification_targeted_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    route_subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_policy_response(
        handle_post_admin_notification_targeted_preview_with_status(
            authorizer,
            user,
            route_subject,
            body,
            effects,
            status,
        )
        .await,
    )
}

/// validate content and preview the authenticated subject without sending.
pub async fn preview_admin_notification_test_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_policy_response(
        handle_post_admin_notification_test_preview_with_status(
            authorizer, user, body, effects, status,
        )
        .await,
    )
}

/// confirm and submit one broadcast through the existing final service.
pub async fn send_admin_notification_broadcast_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_send_response(
        handle_post_admin_notification_broadcast_send_with_status(
            authorizer, user, body, effects, status,
        )
        .await,
    )
}

/// confirm and submit one route subject through the existing final service.
pub async fn send_admin_notification_targeted_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    route_subject: &str,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_send_response(
        handle_post_admin_notification_targeted_send_with_status(
            authorizer,
            user,
            route_subject,
            body,
            effects,
            status,
        )
        .await,
    )
}

/// confirm and submit one self-test through the existing final service.
pub async fn send_admin_notification_test_route<E, S>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    body: AdminTypedConfirmationBody,
    effects: &E,
    status: S,
) -> Result<AdminNotificationWireResponse, ScheduleWireError>
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_send_response(
        handle_post_admin_notification_test_send_with_status(
            authorizer, user, body, effects, status,
        )
        .await,
    )
}

/// preserve policy route versus shared-error envelope order.
pub fn encode_policy_response(
    response: AdminNotificationPolicyHttpResponse,
) -> Result<AdminNotificationWireResponse, ScheduleWireError> {
    let metadata = AdminNotificationWireMetadata {
        cache_control: response.metadata.cache_control,
        cdn_cache_control: response.metadata.cdn_cache_control,
        content_type: response.metadata.content_type,
        status: response.metadata.status,
        surrogate_control: response.metadata.surrogate_control,
        x_robots_tag: response.metadata.x_robots_tag,
    };
    encode_envelope(metadata, response.envelope, write_policy_body)
}

/// preserve send route versus shared-error envelope order.
pub fn encode_send_response(
    response: AdminNotificationSendHttpResponse,
) -> Result<AdminNotificationWireResponse, ScheduleWireError> {
    let metadata = AdminNotificationWireMetadata {
        cache_control: response.metadata.cache_control,
        cdn_cache_control: response.metadata.cdn_cache_control,
        content_type: response.metadata.content_type,
        status: response.metadata.status,
        surrogate_control: response.metadata.surrogate_control,
        x_robots_tag: response.metadata.x_robots_tag,
    };
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match &response.envelope {
        AdminNotificationSendApiEnvelope::Route { body, wsf_status } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
            object.field("body", |writer| write_send_body(writer, body))
        }
        AdminNotificationSendApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_send_body(writer, body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
        }
    })?;
    Ok(AdminNotificationWireResponse {
        metadata,
        representation: writer.finish(),
    })
}

/// encode one nominal policy envelope with the shared source order.
fn encode_envelope(
    metadata: AdminNotificationWireMetadata,
    envelope: AdminNotificationPolicyApiEnvelope,
    body_writer: fn(
        &mut ScheduleJsonWriter,
        &AdminNotificationPolicyResponseBody,
    ) -> Result<(), ScheduleWireError>,
) -> Result<AdminNotificationWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match &envelope {
        AdminNotificationPolicyApiEnvelope::Route { body, wsf_status } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
            object.field("body", |writer| body_writer(writer, body))
        }
        AdminNotificationPolicyApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| body_writer(writer, body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
        }
    })?;
    Ok(AdminNotificationWireResponse {
        metadata,
        representation: writer.finish(),
    })
}

/// serialize one dashboard, policy, preview, or policy error.
fn write_policy_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminNotificationPolicyResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminNotificationPolicyResponseBody::Dashboard(value) => write_dashboard(writer, value),
        AdminNotificationPolicyResponseBody::Error(value) => {
            writer.object(|object| object.string("error", value.value()))
        }
        AdminNotificationPolicyResponseBody::Policy(value) => writer
            .object(|object| object.field("policy", |writer| write_policy(writer, value.policy))),
        AdminNotificationPolicyResponseBody::Preview(value) => write_preview(writer, value),
    }
}

/// serialize one final aggregate send result or send error.
fn write_send_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminNotificationSendResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminNotificationSendResponseBody::Error(value) => {
            writer.object(|object| object.string("error", value.value()))
        }
        AdminNotificationSendResponseBody::Result(value) => write_send_result(writer, value),
    }
}

/// preserve the dashboard constructor and transitional alias order.
fn write_dashboard(
    writer: &mut ScheduleJsonWriter,
    dashboard: &NotificationDashboard,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("channels", |writer| {
            writer.object(|object| {
                object.field("push", |writer| {
                    write_channel_dashboard(writer, &dashboard.channels.push)
                })
            })
        })?;
        object.number("inFlight", dashboard.in_flight)?;
        object.field("policy", |writer| write_policy(writer, dashboard.policy))?;
        object.string("queueState", dashboard.queue_state.as_str())?;
        object.number("queued", dashboard.queued)?;
        object.field("requestResult", |writer| match dashboard.request_result {
            Some(value) => writer.string(value.as_str()),
            None => writer.null(),
        })
    })
}

/// preserve one bounded push-channel dashboard constructor order.
fn write_channel_dashboard(
    writer: &mut ScheduleJsonWriter,
    dashboard: &NotificationChannelDashboard,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number("inFlight", dashboard.in_flight)?;
        object.string("queueState", dashboard.queue_state.as_str())?;
        object.number("queued", dashboard.queued)?;
        object.field("requestResult", |writer| match dashboard.request_result {
            Some(value) => writer.string(value.as_str()),
            None => writer.null(),
        })
    })
}

/// preserve the one-field policy constructor.
fn write_policy(
    writer: &mut ScheduleJsonWriter,
    policy: NotificationPolicy,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| object.boolean("paused", policy.paused))
}

/// preserve the count-only preview constructor.
fn write_preview(
    writer: &mut ScheduleJsonWriter,
    preview: &AdminNotificationPreview,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| object.number("recipientCount", preview.recipient_count))
}

/// preserve the exact aggregate send-result constructor order.
fn write_send_result(
    writer: &mut ScheduleJsonWriter,
    result: &AdminNotificationSendResult,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.number("acceptedCount", result.accepted_count)?;
        object.string("delivery", result.delivery.as_str())?;
        object.number("notSubmittedCount", result.not_submitted_count)?;
        object.number("recipientCount", result.recipient_count)?;
        object.number("unknownCount", result.unknown_count)
    })
}

#[cfg(test)]
#[path = "admin_notification_route_wire_tests.rs"]
mod tests;
