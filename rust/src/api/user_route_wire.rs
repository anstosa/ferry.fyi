//! encode authenticated current-user decisions through the ordinary API sender.

use crate::{
    contract::{WsfStatus, generated_supporter::SupporterSummary},
    http::{
        application_auth::AuthorizedUser,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
    user_delete::{
        UserDeleteApiEnvelope, UserDeleteEffects, UserDeleteInput, UserDeleteResponse,
        UserDeleteResponseBody, handle_delete_current_user_with_status,
    },
    user_read::{
        UserReadApiEnvelope, UserReadEffects, UserReadJson, UserReadResponse,
        handle_get_current_user_with_status,
    },
    user_update::{
        UserUpdateApiEnvelope, UserUpdateEffects, UserUpdateJson, UserUpdateResponse,
        handle_post_current_user_with_status,
    },
};

/// distinguish transmitted GET bytes from implicit HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserReadMethod {
    Get,
    Head,
}

impl UserReadMethod {
    /// return the method token used by the shared buffered sender.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// sample WSF status only after the selected account effects settle.
pub trait UserRouteStatusPort {
    /// return the final ordinary API status object for this response.
    fn wsf_status(&mut self) -> WsfStatus;
}

/// unify immutable private metadata across the three user operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UserWireMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// retain one exact serialized current-user response and its metadata.
pub struct UserWireResponse {
    pub metadata: UserWireMetadata,
    representation: Vec<u8>,
}

impl UserWireResponse {
    /// lend the complete representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply GET or implicit HEAD validators and length policy.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: UserReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// apply the ordinary buffered sender to POST settings.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// apply the ordinary buffered sender to DELETE account.
    pub fn plan_delete<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("DELETE", freshness)
    }

    /// finalize one prepared representation through the shared strong ETag policy.
    fn plan<'body, 'request>(
        &'body self,
        method: &'static str,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method,
                status: self.metadata.status,
                body: Some(&self.representation),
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

/// execute one authenticated current-user read through the final wire boundary.
pub async fn get_current_user_wire<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<UserWireResponse, ScheduleWireError>
where
    E: UserReadEffects,
    S: UserRouteStatusPort,
{
    let response = handle_get_current_user_with_status(user, effects, || status.wsf_status()).await;
    encode_user_read_response(&response)
}

/// execute one authenticated settings mutation through the final wire boundary.
pub async fn post_current_user_wire<E, S>(
    user: &AuthorizedUser<'_>,
    input: &UserUpdateJson,
    effects: &E,
    status: &mut S,
) -> Result<UserWireResponse, ScheduleWireError>
where
    E: UserUpdateEffects,
    S: UserRouteStatusPort,
{
    let response =
        handle_post_current_user_with_status(user, input, effects, || status.wsf_status()).await;
    encode_user_update_response(&response)
}

/// execute one authenticated account deletion through the final wire boundary.
pub async fn delete_current_user_wire<E, S>(
    user: &AuthorizedUser<'_>,
    input: UserDeleteInput<'_>,
    effects: &E,
    status: &mut S,
) -> Result<UserWireResponse, ScheduleWireError>
where
    E: UserDeleteEffects,
    S: UserRouteStatusPort,
{
    let response =
        handle_delete_current_user_with_status(user, input, effects, || status.wsf_status()).await;
    encode_user_delete_response(&response)
}

/// serialize one read response with its lossless ordered metadata carrier.
fn encode_user_read_response(
    response: &UserReadResponse,
) -> Result<UserWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        UserReadApiEnvelope::Route { wsf_status, body } => {
            let raw = response
                .app_metadata_raw
                .as_ref()
                .expect("successful user read retains ordered app metadata");
            write_route_envelope(&mut writer, *wsf_status, |writer| {
                write_read_current_user(writer, body, raw)
            })?;
        }
        UserReadApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, *wsf_status, |writer| {
                write_error(writer, body.value())
            })?;
        }
    }
    Ok(UserWireResponse {
        metadata: UserWireMetadata {
            cache_control: response.metadata.cache_control,
            cdn_cache_control: response.metadata.cdn_cache_control,
            content_type: response.metadata.content_type,
            status: response.metadata.status,
            surrogate_control: response.metadata.surrogate_control,
            x_robots_tag: response.metadata.x_robots_tag,
        },
        representation: writer.finish(),
    })
}

/// serialize one settings response with its lossless ordered metadata carrier.
fn encode_user_update_response(
    response: &UserUpdateResponse,
) -> Result<UserWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        UserUpdateApiEnvelope::Route { wsf_status, body } => {
            let raw = response
                .app_metadata_raw
                .as_ref()
                .expect("successful user update retains ordered app metadata");
            write_route_envelope(&mut writer, *wsf_status, |writer| {
                write_update_current_user(writer, body, raw)
            })?;
        }
        UserUpdateApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, *wsf_status, |writer| {
                write_error(writer, body.value())
            })?;
        }
    }
    Ok(UserWireResponse {
        metadata: UserWireMetadata {
            cache_control: response.metadata.cache_control,
            cdn_cache_control: response.metadata.cdn_cache_control,
            content_type: response.metadata.content_type,
            status: response.metadata.status,
            surrogate_control: response.metadata.surrogate_control,
            x_robots_tag: response.metadata.x_robots_tag,
        },
        representation: writer.finish(),
    })
}

/// serialize one account-deletion response.
fn encode_user_delete_response(
    response: &UserDeleteResponse,
) -> Result<UserWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match response.envelope {
        UserDeleteApiEnvelope::Route { wsf_status, body } => {
            write_route_envelope(&mut writer, wsf_status, |writer| {
                write_delete_body(writer, body)
            })?;
        }
        UserDeleteApiEnvelope::ErrorHandler { body, wsf_status } => {
            write_error_envelope(&mut writer, wsf_status, |writer| {
                write_delete_body(writer, body)
            })?;
        }
    }
    Ok(UserWireResponse {
        metadata: UserWireMetadata {
            cache_control: response.metadata.cache_control,
            cdn_cache_control: response.metadata.cdn_cache_control,
            content_type: response.metadata.content_type,
            status: response.metadata.status,
            surrogate_control: response.metadata.surrogate_control,
            x_robots_tag: response.metadata.x_robots_tag,
        },
        representation: writer.finish(),
    })
}

/// preserve the ordinary wrapper's WSF-status-first insertion order.
fn write_route_envelope(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
    body: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
        object.field("body", body)
    })
}

/// preserve the shared error handler's body-first insertion order.
fn write_error_envelope(
    writer: &mut ScheduleJsonWriter,
    status: WsfStatus,
    body: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("body", body)?;
        object.field("wsfStatus", |writer| write_wsf_status(writer, status))
    })
}

/// write one fixed public error body.
fn write_error(writer: &mut ScheduleJsonWriter, error: &str) -> Result<(), ScheduleWireError> {
    writer.object(|object| object.string("error", error))
}

/// write the exact read controller's current-user constructor order.
fn write_read_current_user(
    writer: &mut ScheduleJsonWriter,
    user: &super::user_read::CurrentUser,
    raw: &UserReadJson,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // emit present normalized metadata
        if user.app_metadata.is_some() {
            object.field("app_metadata", |writer| write_read_json(writer, raw))?;
        }
        // emit present route favorites
        if let Some(favorites) = &user.favorite_route_ids {
            object.field("favoriteRouteIds", |writer| {
                writer.array(favorites, |writer, value| writer.string(value))
            })?;
        }
        // emit present supporter projection
        if let Some(supporter) = &user.supporter {
            object.field("supporter", |writer| {
                write_supporter_summary(writer, supporter)
            })?;
        }
        // emit present verified subject
        if let Some(user_id) = &user.user_id {
            object.string("user_id", user_id)?;
        }
        Ok(())
    })
}

/// write the exact update controller's current-user constructor order.
fn write_update_current_user(
    writer: &mut ScheduleJsonWriter,
    user: &super::user_update::CurrentUser,
    raw: &UserUpdateJson,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // emit present normalized metadata
        if user.app_metadata.is_some() {
            object.field("app_metadata", |writer| write_update_json(writer, raw))?;
        }
        // emit present route favorites
        if let Some(favorites) = &user.favorite_route_ids {
            object.field("favoriteRouteIds", |writer| {
                writer.array(favorites, |writer, value| writer.string(value))
            })?;
        }
        // emit present supporter projection
        if let Some(supporter) = &user.supporter {
            object.field("supporter", |writer| {
                write_supporter_summary(writer, supporter)
            })?;
        }
        // emit present verified subject
        if let Some(user_id) = &user.user_id {
            object.string("user_id", user_id)?;
        }
        Ok(())
    })
}

/// write the compact supporter constructor order used by the source helper.
fn write_supporter_summary(
    writer: &mut ScheduleJsonWriter,
    supporter: &SupporterSummary,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("active", supporter.active)?;
        nullable_string(object, "activeUntil", supporter.active_until.as_deref())?;
        object.boolean("adsEnabled", supporter.ads_enabled)?;
        object.string("lifecycleState", supporter.lifecycle_state.as_str())?;
        object.boolean("resolved", supporter.resolved)?;
        object.string("revision", &supporter.revision)
    })
}

/// write one route-owned ordered read JSON value.
fn write_read_json(
    writer: &mut ScheduleJsonWriter,
    value: &UserReadJson,
) -> Result<(), ScheduleWireError> {
    match value {
        UserReadJson::Null => writer.null(),
        UserReadJson::Boolean(value) => writer.boolean(*value),
        UserReadJson::Number(value) => writer.number(*value),
        UserReadJson::String(value) => writer.string(value),
        UserReadJson::Array(values) => writer.array(values, write_read_json),
        UserReadJson::Object(fields) => writer.object(|object| {
            // retain decoded property order
            for (name, value) in fields {
                object.field(name, |writer| write_read_json(writer, value))?;
            }
            Ok(())
        }),
    }
}

/// write one route-owned ordered update JSON value.
fn write_update_json(
    writer: &mut ScheduleJsonWriter,
    value: &UserUpdateJson,
) -> Result<(), ScheduleWireError> {
    match value {
        UserUpdateJson::Null => writer.null(),
        UserUpdateJson::Boolean(value) => writer.boolean(*value),
        UserUpdateJson::Number(value) => writer.number(*value),
        UserUpdateJson::String(value) => writer.string(value),
        UserUpdateJson::Array(values) => writer.array(values, write_update_json),
        UserUpdateJson::Object(fields) => writer.object(|object| {
            // retain decoded property order
            for (name, value) in fields {
                object.field(name, |writer| write_update_json(writer, value))?;
            }
            Ok(())
        }),
    }
}

/// write one account-deletion success or fixed error body.
fn write_delete_body(
    writer: &mut ScheduleJsonWriter,
    body: UserDeleteResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        UserDeleteResponseBody::Complete(result) => {
            writer.object(|object| object.string("status", result.status.as_str()))
        }
        UserDeleteResponseBody::Error(error) => write_error(writer, error.value()),
    }
}

/// write one required-null string value.
fn nullable_string(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.string(key, value),
        None => object.null(key),
    }
}

#[cfg(test)]
#[path = "user_route_wire_tests.rs"]
mod tests;
