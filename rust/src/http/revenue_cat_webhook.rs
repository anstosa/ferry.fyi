//! Raw RevenueCat webhook dispatch, before the ordinary JSON API router.

use std::future::Future;

use super::body_policy::{
    self, BodyAdmission, BodyBudget, BodyMeta, BodyProfile, BodyRefusal, CompletedBody,
    ContentCoding, DeclaredLength,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WebhookEnvironment {
    Production,
    Sandbox,
}

/// Select only a registered POST and bind its provider environment to the route.
pub fn webhook_environment(method: &str, target: &str) -> Option<WebhookEnvironment> {
    // a method mismatch belongs to the next router
    if method != "POST" {
        return None;
    }
    let (path, _) = target.split_once('?').unwrap_or((target, ""));
    let path = path.strip_suffix('/').unwrap_or(path);
    // preserve the express case and single trailing-slash aliases
    if path.eq_ignore_ascii_case("/api/supporter/revenuecat/webhook/production") {
        Some(WebhookEnvironment::Production)
    } else if path.eq_ignore_ascii_case("/api/supporter/revenuecat/webhook/sandbox") {
        Some(WebhookEnvironment::Sandbox)
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WebhookRejection {
    RateLimited,
    InvalidBody,
    InvalidSignature,
    InvalidEvent,
    /// Run the shared early API error adapter, not the raw controller response writer.
    EarlyParser(BodyRefusal),
}

impl WebhookRejection {
    /// Return the fixed route-owned response; outer parser errors are not raw JSON.
    pub const fn raw_response(self) -> Option<(u16, &'static str)> {
        match self {
            Self::RateLimited => Some((429, "rate_limited")),
            Self::InvalidBody => Some((400, "invalid_body")),
            Self::InvalidSignature => Some((401, "invalid_webhook_signature")),
            Self::InvalidEvent => Some((400, "invalid_webhook_event")),
            Self::EarlyParser(_) => None,
        }
    }
}

/// Hold byte-for-byte decoded representation, never a JSON reserialization.
pub struct RawWebhook {
    environment: WebhookEnvironment,
    budget: BodyBudget,
    bytes: Vec<u8>,
}

/// Retain route identity while the sole admitted budget moves through framing.
pub(super) struct PendingRawWebhook {
    coding: ContentCoding,
    environment: WebhookEnvironment,
    wire_length: DeclaredLength,
}

/// Carry only a completed, policy-validated raw representation into effects.
pub(super) struct CompleteRawWebhook {
    body: CompletedBody,
    environment: WebhookEnvironment,
}

/// Consult the shared per-source limiter before selecting or touching the body.
pub fn begin_webhook(
    environment: WebhookEnvironment,
    take_rate_slot: impl FnOnce() -> bool,
    meta: BodyMeta<'_>,
) -> Result<RawWebhook, WebhookRejection> {
    // the limiter short-circuits even malformed or oversized requests
    if !take_rate_slot() {
        return Err(WebhookRejection::RateLimited);
    }
    let budget = match body_policy::admit(BodyProfile::RevenueCatRaw, meta)
        .map_err(WebhookRejection::EarlyParser)?
    {
        BodyAdmission::Read(budget) => budget,
        BodyAdmission::Unselected => return Err(WebhookRejection::InvalidBody),
    };
    Ok(RawWebhook {
        environment,
        budget,
        bytes: Vec::new(),
    })
}

impl RawWebhook {
    /// Choose the transport decoder using the raw-body policy, not a JSON parser.
    pub const fn coding(&self) -> ContentCoding {
        self.budget.coding()
    }

    /// Move the sole unread budget to framing while retaining route identity.
    pub(super) fn into_framing(self) -> Option<(PendingRawWebhook, BodyBudget)> {
        let Self {
            environment,
            budget,
            bytes,
        } = self;
        // streamed or previously rejected inputs cannot start a second reader
        if !bytes.is_empty()
            || budget.profile() != BodyProfile::RevenueCatRaw
            || !budget.is_unread()
        {
            return None;
        }
        let pending = PendingRawWebhook {
            coding: budget.coding(),
            environment,
            wire_length: budget.wire_length(),
        };
        Some((pending, budget))
    }

    /// Charge before retaining any representation bytes.
    pub fn append(&mut self, bytes: &[u8]) -> Result<(), WebhookRejection> {
        self.budget
            .charge(bytes.len())
            .map_err(WebhookRejection::EarlyParser)?;
        let next_len = self.bytes.len() + bytes.len();
        let capacity = self.bytes.capacity();
        // grow amortized without asking the allocator to exceed the route limit
        if next_len > capacity {
            let next_capacity = (capacity * 2)
                .max(next_len)
                .min(BodyProfile::RevenueCatRaw.limit());
            self.bytes.reserve_exact(next_capacity - self.bytes.len());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

impl PendingRawWebhook {
    /// Expose the sealed route environment for its unchanged error adapter.
    pub(super) const fn environment(&self) -> WebhookEnvironment {
        self.environment
    }

    /// Join exact route metadata to the completed representation proof.
    pub(super) fn complete(self, body: CompletedBody) -> Option<CompleteRawWebhook> {
        // a proof for another codec, declaration, or profile cannot change owners
        if body.profile() != BodyProfile::RevenueCatRaw
            || body.coding() != self.coding
            || body.wire_length() != self.wire_length
        {
            return None;
        }
        Some(CompleteRawWebhook {
            body,
            environment: self.environment,
        })
    }
}

/// Borrow transport headers without cloning or exposing them in diagnostics.
pub struct WebhookHeaders<'a> {
    pub authorization: Option<&'a str>,
    pub signature: Option<&'a str>,
}

/// Persist and defer only the privacy-minimal routing envelope, not the body.
pub struct WebhookEnvelope {
    pub app_id: Option<String>,
    pub app_user_ids: Vec<String>,
    pub environment: WebhookEnvironment,
    pub event_id: String,
    pub event_timestamp_ms: i64,
    pub event_type: String,
}

pub struct PersistedWebhook<Id> {
    pub event_id: Id,
    pub duplicate: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum WebhookDispatchError<E> {
    Rejected(WebhookRejection),
    /// The outer API forwards this to its shared error policy.
    Verification(E),
    /// Decoded JavaScript scalar coercion can reject after verification; use the outer error policy.
    Parse(E),
    Ingest(E),
    Acknowledge(E),
}

/// The production adapters own cryptography, JSON, durable storage and queue effects.
pub trait WebhookEffects {
    type DurableId;
    type Error;

    /// Verify the closure-bound environment against the exact representation bytes.
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<bool, Self::Error>;
    /// Parse only after successful authorization; distinguish a rejected envelope from scalar failure.
    fn parse(
        &mut self,
        environment: WebhookEnvironment,
        body: &[u8],
    ) -> Result<Option<WebhookEnvelope>, Self::Error>;
    /// Hash the same bytes the verifier saw, without reserializing the envelope.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32];
    /// Resolve only after the normalized event and digest are committed.
    fn ingest(
        &mut self,
        envelope: WebhookEnvelope,
        digest: [u8; 32],
    ) -> impl Future<Output = Result<PersistedWebhook<Self::DurableId>, Self::Error>> + Send;
    /// Hand off the fixed 200 body {"duplicate":bool,"received":true} synchronously.
    fn acknowledge(&mut self, duplicate: bool) -> Result<(), Self::Error>;
    /// Queue durable reconciliation without delaying or changing the acknowledgement.
    fn defer_reconciliation(&mut self, environment: WebhookEnvironment, event_id: Self::DurableId);
}

/// Guard raw bytes, verify, persist and acknowledge before dispatching the follow-up.
pub async fn dispatch_webhook<E: WebhookEffects>(
    request: RawWebhook,
    headers: WebhookHeaders<'_>,
    effects: &mut E,
) -> Result<(), WebhookDispatchError<E::Error>> {
    use WebhookDispatchError::Rejected;

    let RawWebhook {
        environment,
        budget,
        bytes,
    } = request;
    let body = budget
        .finish_owned(bytes)
        .map_err(|reason| Rejected(WebhookRejection::EarlyParser(reason)))?;
    // a raw request cannot relabel a body admitted for another profile
    if body.profile() != BodyProfile::RevenueCatRaw {
        return Err(Rejected(WebhookRejection::InvalidBody));
    }
    CompleteRawWebhook { environment, body }
        .dispatch(headers, effects)
        .await
}

impl CompleteRawWebhook {
    /// Verify, persist, acknowledge, and defer one completed raw representation.
    pub(super) async fn dispatch<E: WebhookEffects>(
        self,
        headers: WebhookHeaders<'_>,
        effects: &mut E,
    ) -> Result<(), WebhookDispatchError<E::Error>> {
        use WebhookDispatchError::{Acknowledge, Ingest, Parse, Rejected, Verification};

        let environment = self.environment;
        // configuration errors and bad credentials have distinct wire handling
        if !effects
            .verify(environment, headers, self.body.bytes())
            .map_err(Verification)?
        {
            return Err(Rejected(WebhookRejection::InvalidSignature));
        }
        let envelope = effects
            .parse(environment, self.body.bytes())
            .map_err(Parse)?
            .filter(|envelope| envelope.environment == environment)
            .ok_or(Rejected(WebhookRejection::InvalidEvent))?;
        let digest = effects.hash_body(self.body.bytes());
        drop(self.body.into_bytes());
        let saved = effects.ingest(envelope, digest).await.map_err(Ingest)?;
        effects.acknowledge(saved.duplicate).map_err(Acknowledge)?;
        effects.defer_reconciliation(environment, saved.event_id);
        Ok(())
    }
}
