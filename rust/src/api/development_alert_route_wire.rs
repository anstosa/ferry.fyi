//! Encode the development alert owner through the installed ordinary API envelope.

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
    jobs::wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinCreationNotification, WsfBulletinInput,
        WsfBulletinNormalizationAuthority, WsfSerializedBulletin,
    },
};

use super::{
    development_alert_route::{
        DevelopmentAlertExecution, DevelopmentAlertRoute, DevelopmentAlertRouteError,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Retain exact live-API metadata, buffered bytes, and held constructor work together.
#[must_use = "new Bulletin construction may carry held notification custody"]
pub struct DevelopmentAlertWireResponse {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub creation_notification: Option<WsfBulletinCreationNotification>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
    representation: Vec<u8>,
}

impl DevelopmentAlertWireResponse {
    /// Lend the exact ordinary wrapper bytes selected at the final send boundary.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply Express-compatible validators and content length for the POST response.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "POST",
                status: self.status,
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

/// Keep a serialization failure from discarding already-created notification custody.
pub struct DevelopmentAlertWireSerializationFailure {
    pub creation_notification: Option<WsfBulletinCreationNotification>,
    pub error: ScheduleWireError,
}

/// Preserve native model failures separately from final JSON projection failures.
pub enum DevelopmentAlertWireError<E> {
    Route(DevelopmentAlertRouteError<E>),
    Serialization(DevelopmentAlertWireSerializationFailure),
}

/// Execute the model owner, sample final WSF status, and encode the ordinary response.
pub fn serve_development_alert_route<A>(
    route: DevelopmentAlertRoute,
    input: &WsfBulletinInput,
    cache: &mut WsfBulletinCache,
    authority: &mut A,
    status: impl FnOnce() -> WsfStatus,
) -> Result<DevelopmentAlertWireResponse, DevelopmentAlertWireError<A::HtmlError>>
where
    A: WsfBulletinNormalizationAuthority,
{
    let execution = route
        .execute(input, cache, authority)
        .map_err(DevelopmentAlertWireError::Route)?;
    let wsf_status = status();
    encode_development_alert(execution, wsf_status)
        .map_err(DevelopmentAlertWireError::Serialization)
}

/// Encode an actor-prepared model while keeping notification custody outside HTTP delivery.
pub fn serve_prepared_development_alert(
    serialized: WsfSerializedBulletin,
    wsf_status: WsfStatus,
) -> Result<DevelopmentAlertWireResponse, ScheduleWireError> {
    encode_development_alert(
        DevelopmentAlertExecution {
            serialized,
            creation_notification: None,
        },
        wsf_status,
    )
    .map_err(|failure| failure.error)
}

/// Encode one already-executed route without repeating model or status effects.
fn encode_development_alert(
    execution: DevelopmentAlertExecution,
    wsf_status: WsfStatus,
) -> Result<DevelopmentAlertWireResponse, DevelopmentAlertWireSerializationFailure> {
    let mut writer = ScheduleJsonWriter::new();
    let serialized = &execution.serialized;
    let projection = writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
        object.field("body", |writer| write_bulletin(writer, serialized))
    });
    // failed wire projection must preserve constructor notification custody
    if let Err(error) = projection {
        return Err(DevelopmentAlertWireSerializationFailure {
            creation_notification: execution.creation_notification,
            error,
        });
    }
    Ok(DevelopmentAlertWireResponse {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        creation_notification: execution.creation_notification,
        status: 200,
        surrogate_control: "no-store",
        x_robots_tag: None,
        representation: writer.finish(),
    })
}

/// Preserve Bulletin.serialize property order and falsey URL omission.
fn write_bulletin(
    writer: &mut ScheduleJsonWriter,
    bulletin: &WsfSerializedBulletin,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("bodyHTML", &bulletin.body_html)?;
        object.string("bodyText", &bulletin.body_text)?;
        object.number("date", bulletin.date)?;
        object.string("level", bulletin.level.as_str())?;
        object.string("routePrefix", &bulletin.route_prefix)?;
        object.string("terminalId", &bulletin.terminal_id)?;
        object.string("title", &bulletin.title)?;
        // the native Bulletin owner already applies source falsey URL omission
        if let Some(url) = bulletin.url.as_deref() {
            object.string("url", url)?;
        }
        Ok(())
    })
}

#[cfg(test)]
#[path = "development_alert_route_wire_tests.rs"]
mod tests;
