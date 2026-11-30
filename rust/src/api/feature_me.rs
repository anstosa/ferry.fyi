//! authenticated subject-aware feature decision and response boundary.

extern crate alloc;

use alloc::boxed::Box;
use core::future::{Future, poll_fn};
use core::task::Poll;

use crate::contract::{HttpMethod, WsfStatus};
use crate::http::{
    application_auth::AuthorizedUser,
    buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
};

use super::public_features::{
    FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow, PUBLIC_FEATURE_READS,
};

#[path = "feature_me_generated.rs"]
mod generated;

pub use generated::{FEATURE_ME_SCHEMA_SHA256, FEATURE_ME_SOURCE_SHA256, FeatureMeFlags};

const JSON_CAPACITY: usize = 256;

/// runtime-owned feature rows and subject allowlist membership reads.
pub trait FeatureMeEffects {
    type Error: Send;

    /// read one persisted feature row with the canonical find-or-create defaults.
    fn read_flag(
        &self,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send;

    /// check explicit subject access only after global and kill-switch evaluation.
    fn subject_allowlisted<'effect>(
        &'effect self,
        name: FeatureFlagName,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect;
}

/// fixed shared error value after private feature-read failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeatureMeErrorBody {
    InternalError,
}

impl FeatureMeErrorBody {
    /// return the public error field without private provider details.
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
        }
    }
}

/// preserve route and shared-error envelope property ordering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FeatureMeApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: FeatureMeFlags,
    },
    ErrorHandler {
        body: FeatureMeErrorBody,
        wsf_status: WsfStatus,
    },
}

/// handler-adjacent metadata for the authenticated feature read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeatureMeResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// bounded ordinary API JSON bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeatureMeJsonBody {
    bytes: [u8; JSON_CAPACITY],
    len: usize,
}

impl FeatureMeJsonBody {
    /// return only initialized response bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// return deterministic UTF-8 response text.
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(self.as_bytes()).expect("static JSON fragments are UTF-8")
    }

    /// return semantic response length for both GET and HEAD.
    pub const fn len(&self) -> usize {
        self.len
    }

    /// report whether the semantic body is empty.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// one transport-neutral authenticated feature response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FeatureMeResponse {
    pub envelope: FeatureMeApiEnvelope,
    pub metadata: FeatureMeResponseMetadata,
    body: FeatureMeJsonBody,
}

impl FeatureMeResponse {
    /// suppress implicit HEAD bytes while retaining semantic content length.
    pub fn body_for_method(&self, method: HttpMethod) -> &[u8] {
        match method {
            HttpMethod::Head => b"",
            _ => self.body.as_bytes(),
        }
    }

    /// return the GET body for transport adapters and parity checks.
    pub const fn body(&self) -> &FeatureMeJsonBody {
        &self.body
    }

    /// return semantic response length for GET and HEAD.
    pub const fn content_length(&self) -> usize {
        self.body.len()
    }

    /// Finalize GET or implicit HEAD through the ordinary buffered sender.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: HttpMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        let method = match method {
            HttpMethod::Get => "GET",
            HttpMethod::Head => "HEAD",
            HttpMethod::Post => "POST",
            HttpMethod::Delete => "DELETE",
        };
        plan_buffered(
            BufferedResponse {
                method,
                status: self.metadata.status,
                body: Some(self.body.as_bytes()),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// read both canonical flags for one verified subject and build the API response.
pub async fn handle_get_feature_me<E: FeatureMeEffects>(
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> FeatureMeResponse {
    handle_get_feature_me_with_status(user, || wsf_status, effects).await
}

/// Sample status after both subject-specific feature decisions settle.
pub async fn handle_get_feature_me_with_status<E: FeatureMeEffects>(
    user: &AuthorizedUser<'_>,
    status: impl FnOnce() -> WsfStatus,
    effects: &E,
) -> FeatureMeResponse {
    let parent_request = PUBLIC_FEATURE_READS[0];
    let automatic_request = PUBLIC_FEATURE_READS[1];
    // start both row reads before independently continuing each source promise branch
    let parent = effects.read_flag(parent_request);
    let automatic = effects.read_flag(automatic_request);
    let flags = try_join(
        evaluate_subject_flag(parent_request.name, parent, user.subject(), effects),
        evaluate_subject_flag(automatic_request.name, automatic, user.subject(), effects),
    )
    .await
    .map(|(leaderboards_enabled, automatic_enabled)| FeatureMeFlags {
        automatic_leaderboard_checkins_enabled: leaderboards_enabled && automatic_enabled,
        leaderboards_enabled,
    });
    match flags {
        Ok(flags) => success_response(flags, status()),
        Err(_) => failure_response(status()),
    }
}

/// apply kill-switch, global enablement, then subject allowlist precedence.
async fn evaluate_subject_flag<E: FeatureMeEffects>(
    name: FeatureFlagName,
    read: impl Future<Output = Result<FeatureFlagRow, E::Error>>,
    subject: &str,
    effects: &E,
) -> Result<bool, E::Error> {
    let row = read.await?;
    // kill-switch precedence prevents any allowlist lookup
    if row.kill_switch {
        return Ok(false);
    }
    // global enablement prevents any allowlist lookup
    if row.enabled {
        return Ok(true);
    }
    effects.subject_allowlisted(name, subject).await
}

/// poll both source-equivalent promise branches before selecting one result.
async fn try_join<T, E, Left, Right>(left: Left, right: Right) -> Result<(T, T), E>
where
    Left: Future<Output = Result<T, E>>,
    Right: Future<Output = Result<T, E>>,
{
    let mut left = Box::pin(left);
    let mut right = Box::pin(right);
    let mut left_result = None;
    let mut right_result = None;
    poll_fn(move |context| {
        // initiate or advance the parent branch
        if left_result.is_none()
            && let Poll::Ready(result) = left.as_mut().poll(context)
        {
            left_result = Some(result);
        }
        // initiate or advance the automatic branch in the same turn
        if right_result.is_none()
            && let Poll::Ready(result) = right.as_mut().poll(context)
        {
            right_result = Some(result);
        }
        // preserve left-to-right rejection for same-turn completions
        if matches!(left_result, Some(Err(_))) {
            let Some(Err(error)) = left_result.take() else {
                unreachable!("left error presence was checked")
            };
            return Poll::Ready(Err(error));
        }
        // surface an automatic-branch rejection after both branches were polled
        if matches!(right_result, Some(Err(_))) {
            let Some(Err(error)) = right_result.take() else {
                unreachable!("right error presence was checked")
            };
            return Poll::Ready(Err(error));
        }
        // return only after both successful branches complete
        if left_result.is_some() && right_result.is_some() {
            let Some(Ok(left)) = left_result.take() else {
                unreachable!("left success presence was checked")
            };
            let Some(Ok(right)) = right_result.take() else {
                unreachable!("right success presence was checked")
            };
            return Poll::Ready(Ok((left, right)));
        }
        Poll::Pending
    })
    .await
}

/// build the exact successful wrapped response.
fn success_response(flags: FeatureMeFlags, wsf_status: WsfStatus) -> FeatureMeResponse {
    let envelope = FeatureMeApiEnvelope::Route {
        wsf_status,
        body: flags,
    };
    let mut body = JsonWriter::new();
    body.push(b"{\"wsfStatus\":");
    body.push_wsf_status(wsf_status);
    body.push(b",\"body\":{\"automaticLeaderboardCheckinsEnabled\":");
    body.push_bool(flags.automatic_leaderboard_checkins_enabled);
    body.push(b",\"leaderboardsEnabled\":");
    body.push_bool(flags.leaderboards_enabled);
    body.push(b"}}");
    response(200, envelope, body.finish(), None)
}

/// hide private effect failures behind the shared API error response.
fn failure_response(wsf_status: WsfStatus) -> FeatureMeResponse {
    let error = FeatureMeErrorBody::InternalError;
    let envelope = FeatureMeApiEnvelope::ErrorHandler {
        body: error,
        wsf_status,
    };
    let mut body = JsonWriter::new();
    body.push(b"{\"body\":{\"error\":\"");
    body.push(error.value().as_bytes());
    body.push(b"\"},\"wsfStatus\":");
    body.push_wsf_status(wsf_status);
    body.push(b"}");
    response(500, envelope, body.finish(), Some("noindex, noarchive"))
}

/// bind no-store metadata owned by the ordinary API boundary.
const fn response(
    status: u16,
    envelope: FeatureMeApiEnvelope,
    body: FeatureMeJsonBody,
    x_robots_tag: Option<&'static str>,
) -> FeatureMeResponse {
    FeatureMeResponse {
        envelope,
        metadata: FeatureMeResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag,
        },
        body,
    }
}

struct JsonWriter {
    bytes: [u8; JSON_CAPACITY],
    len: usize,
}

impl JsonWriter {
    /// start one empty bounded response body.
    const fn new() -> Self {
        Self {
            bytes: [0; JSON_CAPACITY],
            len: 0,
        }
    }

    /// append one validated static fragment.
    fn push(&mut self, value: &[u8]) {
        let end = self
            .len
            .checked_add(value.len())
            .expect("feature JSON length should not overflow");
        assert!(end <= JSON_CAPACITY, "feature JSON exceeded fixed capacity");
        self.bytes[self.len..end].copy_from_slice(value);
        self.len = end;
    }

    /// append one JSON boolean.
    fn push_bool(&mut self, value: bool) {
        self.push(if value { b"true" } else { b"false" });
    }

    /// append canonical WSF status fields in Node property order.
    fn push_wsf_status(&mut self, status: WsfStatus) {
        self.push(b"{");
        let mut separated = false;
        // include the optional core readiness first
        if let Some(core_ready) = status.core_ready {
            self.push(b"\"coreReady\":");
            self.push_bool(core_ready);
            separated = true;
        }
        // separate the required offline field
        if separated {
            self.push(b",");
        }
        self.push(b"\"offline\":");
        self.push_bool(status.offline);
        // include optional warming last
        if let Some(warming) = status.warming {
            self.push(b",\"warming\":");
            self.push_bool(warming);
        }
        self.push(b"}");
    }

    /// finish one bounded response body.
    const fn finish(self) -> FeatureMeJsonBody {
        FeatureMeJsonBody {
            bytes: self.bytes,
            len: self.len,
        }
    }
}
