//! Own iOS migration route limits, decoded request projection, and exact HTTP bytes.

use std::sync::{Arc, Mutex};

use js_json_text::{Json, Kind};

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
        rate_limit::{
            Draft8Headers, IpPartition, LimitHit, LimitPolicy, MemoryLimiter, draft8_headers,
        },
    },
};

use super::{
    ios_migration::{
        IosMigrationApiEnvelope, IosMigrationEffects, IosMigrationLinkInput, IosMigrationResponse,
        IosMigrationResponseBody, IosMigrationStatus, handle_get_ios_migration_status_with_status,
        handle_post_ios_migration_link_with_status,
        handle_post_ios_migration_verification_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

const FIFTEEN_MINUTES_MS: u64 = 15 * 60 * 1_000;
const RATE_REFUSAL: &str = "Too many requests, please try again later.";

/// fixed nested verification-email limiter installed by the current router.
pub const IOS_MIGRATION_VERIFICATION_LIMIT: LimitPolicy = LimitPolicy {
    identifier: "ios-migration-verification-email",
    environment_variable: "",
    default_limit: 5,
    window_ms: FIFTEEN_MINUTES_MS,
};

/// fixed nested identity-link limiter installed by the current router.
pub const IOS_MIGRATION_LINK_LIMIT: LimitPolicy = LimitPolicy {
    identifier: "ios-migration-link",
    environment_variable: "",
    default_limit: 10,
    window_ms: FIFTEEN_MINUTES_MS,
};

/// add exact own-key counts without widening the shared decoded JSON view.
pub trait IosMigrationRequestJson: Json {
    /// return the number of own enumerable keys for one object.
    fn object_len(&self, node: Self::Node) -> Option<usize>;
}

/// distinguish GET representation transmission from implicit Express HEAD suppression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IosMigrationReadMethod {
    Get,
    Head,
}

/// bind the trusted client partition to the exact limiter observation time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IosMigrationAdmission {
    pub trusted_partition: IpPartition,
    pub now_ms: u64,
}

impl IosMigrationReadMethod {
    /// return the exact method token consumed by the shared sender.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain one nested limiter observation until its trusted-key digest is available.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IosMigrationLimitMetadata {
    pub hit: LimitHit,
    pub observed_at_ms: u64,
    pub policy: LimitPolicy,
}

impl IosMigrationLimitMetadata {
    /// format installed draft-8 headers from the trusted partition digest.
    pub fn draft8_headers(self, sha256_first_six_bytes: [u8; 6]) -> Draft8Headers {
        draft8_headers(
            self.policy,
            self.hit,
            self.observed_at_ms,
            sha256_first_six_bytes,
        )
    }
}

/// synchronization failure closes the route instead of resetting either budget.
#[derive(Debug)]
pub enum IosMigrationRouteError {
    Poisoned,
    Wire(ScheduleWireError),
}

impl From<ScheduleWireError> for IosMigrationRouteError {
    /// preserve the exact scalar encoder failure at the route boundary.
    fn from(error: ScheduleWireError) -> Self {
        Self::Wire(error)
    }
}

/// own both process-local nested migration budgets.
#[derive(Clone)]
pub struct IosMigrationRoute {
    link: Arc<Mutex<MemoryLimiter<IpPartition>>>,
    verification: Arc<Mutex<MemoryLimiter<IpPartition>>>,
}

impl Default for IosMigrationRoute {
    /// construct both fixed production budgets.
    fn default() -> Self {
        Self {
            link: Arc::new(Mutex::new(MemoryLimiter::new(
                IOS_MIGRATION_LINK_LIMIT,
                None,
            ))),
            verification: Arc::new(Mutex::new(MemoryLimiter::new(
                IOS_MIGRATION_VERIFICATION_LIMIT,
                None,
            ))),
        }
    }
}

/// finalized migration response metadata, optional limiter fields, and exact bytes.
pub struct IosMigrationWireResponse {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub rate_limit: Option<IosMigrationLimitMetadata>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
    representation: Vec<u8>,
}

impl IosMigrationWireResponse {
    /// lend the complete representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong ETag, content length, freshness, and implicit HEAD behavior.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: IosMigrationReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// apply the same sender without granting POST conditional-read behavior.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// finalize one already-buffered representation.
    fn plan<'body, 'request>(
        &'body self,
        method: &'static str,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method,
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

impl IosMigrationRoute {
    /// report migration status and sample WSF state only after profile effects settle.
    pub async fn status<E: IosMigrationEffects>(
        &self,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<IosMigrationWireResponse, IosMigrationRouteError> {
        let response = handle_get_ios_migration_status_with_status(user, status, effects).await;
        encode_ios_migration_response(response, None).map_err(Into::into)
    }

    /// admit and execute one verification-email request through its nested budget.
    pub async fn verification<E: IosMigrationEffects>(
        &self,
        user: &AuthorizedUser<'_>,
        admission: IosMigrationAdmission,
        mut status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<IosMigrationWireResponse, IosMigrationRouteError> {
        let limit = self.admit(
            &self.verification,
            IOS_MIGRATION_VERIFICATION_LIMIT,
            admission.trusted_partition,
            admission.now_ms,
        )?;
        // limiter refusal precedes every migration effect
        if limit.hit.is_blocked() {
            return encode_rate_refusal(status(), limit).map_err(Into::into);
        }
        let response =
            handle_post_ios_migration_verification_with_status(user, status, effects).await;
        encode_ios_migration_response(response, Some(limit)).map_err(Into::into)
    }

    /// admit, project, and execute one secondary-identity link request.
    pub async fn link<E: IosMigrationEffects, J: IosMigrationRequestJson>(
        &self,
        user: &AuthorizedUser<'_>,
        admission: IosMigrationAdmission,
        json: &J,
        root: Option<J::Node>,
        mut status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<IosMigrationWireResponse, IosMigrationRouteError> {
        let limit = self.admit(
            &self.link,
            IOS_MIGRATION_LINK_LIMIT,
            admission.trusted_partition,
            admission.now_ms,
        )?;
        // limiter refusal precedes request validation and provider effects
        if limit.hit.is_blocked() {
            return encode_rate_refusal(status(), limit).map_err(Into::into);
        }
        let input = project_link_input(json, root);
        let response =
            handle_post_ios_migration_link_with_status(user, input, status, effects).await;
        encode_ios_migration_response(response, Some(limit)).map_err(Into::into)
    }

    /// rotate both limiter generations from one existing maintenance tick.
    pub fn rotate_limiters(&self) -> Result<(), IosMigrationRouteError> {
        self.link
            .lock()
            .map_err(|_| IosMigrationRouteError::Poisoned)?
            .rotate();
        self.verification
            .lock()
            .map_err(|_| IosMigrationRouteError::Poisoned)?
            .rotate();
        Ok(())
    }

    /// count one trusted partition in the selected nested budget.
    fn admit(
        &self,
        limiter: &Mutex<MemoryLimiter<IpPartition>>,
        policy: LimitPolicy,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> Result<IosMigrationLimitMetadata, IosMigrationRouteError> {
        let hit = limiter
            .lock()
            .map_err(|_| IosMigrationRouteError::Poisoned)?
            .hit(trusted_partition, now_ms);
        Ok(IosMigrationLimitMetadata {
            hit,
            observed_at_ms: now_ms,
            policy,
        })
    }
}

/// preserve exact object shape and strict string validation for the link body.
pub fn project_link_input<J: IosMigrationRequestJson>(
    json: &J,
    root: Option<J::Node>,
) -> IosMigrationLinkInput<'_> {
    let Some(root) = root else {
        return IosMigrationLinkInput::Other;
    };
    // arrays, null, and primitives fail the source object guard
    if !matches!(json.kind(root), Kind::Object) {
        return IosMigrationLinkInput::Other;
    }
    let token = json.field(root, "secondaryAccessToken");
    let secondary_access_token = token.and_then(|token| match json.kind(token) {
        Kind::String(value) => Some(value),
        _ => None,
    });
    IosMigrationLinkInput::Object {
        secondary_access_token,
        has_other_keys: json.object_len(root) != Some(1) || token.is_none(),
    }
}

/// encode route-first and shared-error-first envelopes in their source order.
pub fn encode_ios_migration_response(
    response: IosMigrationResponse,
    rate_limit: Option<IosMigrationLimitMetadata>,
) -> Result<IosMigrationWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match response.envelope {
        IosMigrationApiEnvelope::Route { body, wsf_status } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
            object.field("body", |writer| write_body(writer, &body))
        }
        IosMigrationApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_body(writer, &body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))
        }
    })?;
    let metadata = response.metadata;
    Ok(IosMigrationWireResponse {
        cache_control: metadata.cache_control,
        cdn_cache_control: metadata.cdn_cache_control,
        content_type: metadata.content_type,
        rate_limit,
        status: metadata.status,
        surrogate_control: metadata.surrogate_control,
        x_robots_tag: metadata.x_robots_tag,
        representation: writer.finish(),
    })
}

/// encode the route-owned default limiter refusal through the ordinary wrapper.
fn encode_rate_refusal(
    status: WsfStatus,
    rate_limit: IosMigrationLimitMetadata,
) -> Result<IosMigrationWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
        object.field("body", |writer| writer.string(RATE_REFUSAL))
    })?;
    Ok(IosMigrationWireResponse {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        rate_limit: Some(rate_limit),
        status: 429,
        surrogate_control: "no-store",
        x_robots_tag: Some("noindex, noarchive"),
        representation: writer.finish(),
    })
}

/// serialize one canonical migration body without intermediate JSON values.
fn write_body(
    writer: &mut ScheduleJsonWriter,
    body: &IosMigrationResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| match body {
        IosMigrationResponseBody::Error(error) => object.string("error", error.value()),
        IosMigrationResponseBody::Link(link) => object.string("status", link.status.as_str()),
        IosMigrationResponseBody::VerificationEmail(verification) => {
            object.string("status", verification.status.as_str())
        }
        IosMigrationResponseBody::Status(IosMigrationStatus::Unsupported) => {
            object.string("state", "unsupported")
        }
        IosMigrationResponseBody::Status(IosMigrationStatus::Complete { email }) => {
            object.string("email", email)?;
            object.string("state", "complete")
        }
        IosMigrationResponseBody::Status(IosMigrationStatus::Eligible { email }) => {
            object.string("email", email)?;
            object.string("state", "eligible")
        }
    })
}

#[cfg(test)]
#[path = "ios_migration_route_wire_tests.rs"]
mod tests;
