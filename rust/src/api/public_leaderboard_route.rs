//! Actual anonymous terminal and vessel leaderboard reads through the buffered sender.

use crate::{
    contract::{Leaderboard, WsfStatus},
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    leaderboards::{
        PublicLeaderboardApiEnvelope, PublicLeaderboardFeatureOutcome, PublicLeaderboardKind,
        PublicLeaderboardPeriodQuery, PublicLeaderboardReadOutcome,
        PublicLeaderboardRequestDecision, PublicLeaderboardResponse, PublicLeaderboardResponseBody,
        PublicLeaderboardResponseMetadata, begin_get_public_leaderboard,
        complete_get_public_leaderboard, parse_public_leaderboard_period,
    },
    public_feature_read::{PublicFeatureReadEffects, read_public_leaderboards_enabled},
    public_leaderboard_read::{PublicLeaderboardReadEffects, get_public_leaderboard},
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// GET and implicit HEAD are the only methods mounted at public leaderboard paths.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicLeaderboardReadMethod {
    Get,
    Head,
}

impl PublicLeaderboardReadMethod {
    /// Return the method token consumed by the shared buffered sender.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// Keep exact leaderboard bytes and current route metadata together until send time.
pub struct PublicLeaderboardWireResponse {
    pub metadata: PublicLeaderboardResponseMetadata,
    representation: Vec<u8>,
}

impl PublicLeaderboardWireResponse {
    /// Return the serialized representation retained for GET and HEAD metadata.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply strong ETag, conditional-read, content-length, and HEAD behavior once.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: PublicLeaderboardReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.token(),
                status: self.metadata.status,
                body: Some(self.representation()),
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

/// Internal result retained until the final WSF status sample is allowed.
enum PublicLeaderboardResolution {
    Completed(Leaderboard),
    Disabled,
    Failed,
    InvalidPeriod,
}

/// Execute one public terminal leaderboard path without admitting private subject policy.
pub async fn read_public_terminal_leaderboard_route<E>(
    terminal_id: &str,
    period_query: PublicLeaderboardPeriodQuery<'_>,
    effects: &mut E,
    status: impl FnOnce() -> WsfStatus,
) -> Result<PublicLeaderboardWireResponse, ScheduleWireError>
where
    E: PublicFeatureReadEffects + PublicLeaderboardReadEffects,
{
    read_public_leaderboard_route(
        terminal_id,
        PublicLeaderboardKind::Terminal,
        period_query,
        effects,
        status,
    )
    .await
}

/// Execute one public vessel leaderboard path without admitting private subject policy.
pub async fn read_public_vessel_leaderboard_route<E>(
    vessel_id: &str,
    period_query: PublicLeaderboardPeriodQuery<'_>,
    effects: &mut E,
    status: impl FnOnce() -> WsfStatus,
) -> Result<PublicLeaderboardWireResponse, ScheduleWireError>
where
    E: PublicFeatureReadEffects + PublicLeaderboardReadEffects,
{
    read_public_leaderboard_route(
        vessel_id,
        PublicLeaderboardKind::Vessel,
        period_query,
        effects,
        status,
    )
    .await
}

/// Preserve feature-first admission, strict query parsing, and actual read sequencing.
async fn read_public_leaderboard_route<E>(
    entity_id: &str,
    kind: PublicLeaderboardKind,
    period_query: PublicLeaderboardPeriodQuery<'_>,
    effects: &mut E,
    status: impl FnOnce() -> WsfStatus,
) -> Result<PublicLeaderboardWireResponse, ScheduleWireError>
where
    E: PublicFeatureReadEffects + PublicLeaderboardReadEffects,
{
    let resolution = match read_public_leaderboards_enabled(effects).await {
        Err(_) => PublicLeaderboardResolution::Failed,
        Ok(false) => PublicLeaderboardResolution::Disabled,
        Ok(true) => match parse_public_leaderboard_period(period_query) {
            None => PublicLeaderboardResolution::InvalidPeriod,
            Some(period) => {
                let request = super::leaderboards::PublicLeaderboardReadRequest {
                    entity_id: entity_id.into(),
                    kind,
                    period,
                };
                match get_public_leaderboard(effects, request).await {
                    Ok(leaderboard) => PublicLeaderboardResolution::Completed(leaderboard),
                    Err(_) => PublicLeaderboardResolution::Failed,
                }
            }
        },
    };
    let response =
        finalize_public_leaderboard_resolution(entity_id, kind, period_query, resolution, status());
    encode_public_leaderboard_response(&response)
}

/// Map the held resolution through the already-proven route and error decisions.
fn finalize_public_leaderboard_resolution(
    entity_id: &str,
    kind: PublicLeaderboardKind,
    period_query: PublicLeaderboardPeriodQuery<'_>,
    resolution: PublicLeaderboardResolution,
    wsf_status: WsfStatus,
) -> PublicLeaderboardResponse {
    match resolution {
        PublicLeaderboardResolution::Completed(leaderboard) => complete_get_public_leaderboard(
            PublicLeaderboardReadOutcome::Completed(leaderboard),
            wsf_status,
        ),
        PublicLeaderboardResolution::Disabled => {
            response_from_decision(begin_get_public_leaderboard(
                entity_id,
                kind,
                period_query,
                PublicLeaderboardFeatureOutcome::Disabled,
                wsf_status,
            ))
        }
        PublicLeaderboardResolution::Failed => {
            complete_get_public_leaderboard(PublicLeaderboardReadOutcome::Failed, wsf_status)
        }
        PublicLeaderboardResolution::InvalidPeriod => {
            response_from_decision(begin_get_public_leaderboard(
                entity_id,
                kind,
                period_query,
                PublicLeaderboardFeatureOutcome::Enabled,
                wsf_status,
            ))
        }
    }
}

/// Extract one terminal decision that cannot legally request a ranking read.
fn response_from_decision(decision: PublicLeaderboardRequestDecision) -> PublicLeaderboardResponse {
    match decision {
        PublicLeaderboardRequestDecision::Respond(response) => response,
        PublicLeaderboardRequestDecision::Read(_) => {
            unreachable!("held leaderboard resolution must terminate before a read")
        }
    }
}

/// Serialize the current envelope order and canonical public projection directly to bytes.
fn encode_public_leaderboard_response(
    response: &PublicLeaderboardResponse,
) -> Result<PublicLeaderboardWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match &response.envelope {
        PublicLeaderboardApiEnvelope::Route { wsf_status, body } => {
            writer.object(|envelope| {
                envelope.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
                envelope.field("body", |writer| write_response_body(writer, body))
            })?;
        }
        PublicLeaderboardApiEnvelope::ErrorHandler { body, wsf_status } => {
            writer.object(|envelope| {
                envelope.field("body", |writer| write_response_body(writer, body))?;
                envelope.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
            })?;
        }
    }
    Ok(PublicLeaderboardWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// Serialize one fixed error or canonical leaderboard body without an intermediate JSON tree.
fn write_response_body(
    writer: &mut ScheduleJsonWriter,
    body: &PublicLeaderboardResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        PublicLeaderboardResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
        PublicLeaderboardResponseBody::Leaderboard(leaderboard) => writer.object(|object| {
            object.string("entityId", &leaderboard.entity_id)?;
            object.string("period", leaderboard.period.as_str())?;
            object.field("ranks", |writer| {
                writer.array(&leaderboard.ranks, |writer, rank| {
                    writer.object(|object| {
                        object.string("label", &rank.label)?;
                        object.number("score", rank.score)?;
                        object.boolean("supporterBadge", rank.supporter_badge)?;
                        object.number("rank", rank.rank)
                    })
                })
            })
        }),
    }
}

#[cfg(test)]
#[path = "public_leaderboard_route_tests.rs"]
mod tests;
