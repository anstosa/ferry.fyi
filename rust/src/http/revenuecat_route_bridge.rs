//! Direct raw-route bridge to the actual durable RevenueCat inbox and processor owners.

use std::{fmt::Write, future::Future};

use super::{
    revenue_cat_webhook::{
        PersistedWebhook, WebhookEffects, WebhookEnvelope, WebhookEnvironment, WebhookHeaders,
    },
    revenuecat_webhook_envelope::{
        DecodedRevenueCatWebhook, RevenueCatWebhookScalarRuntime, parse_revenuecat_webhook_envelope,
    },
};
use crate::{
    contract::generated_supporter::SupporterEnvironment,
    jobs::revenuecat_webhook_ingest::{ParsedRevenueCatAppUserId, RevenueCatWebhookBodyHash},
    persistence::{
        revenuecat_webhook_inbox::{
            RevenueCatWebhookInboxDatabase, RevenueCatWebhookInboxEnvelope,
            RevenueCatWebhookInboxError, RevenueCatWebhookInboxTaskOwner,
            start_revenuecat_webhook_ingest,
        },
        revenuecat_webhook_processor::{
            RevenueCatWebhookProcessorTaskOwner, start_revenuecat_webhook_processor,
        },
        supporter_runtime_read::AuthorityJson,
    },
};

/// Exact successful controller body handed to the response adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevenueCatWebhookAcknowledgement {
    pub duplicate: bool,
    pub received: bool,
}

/// Keep cryptography, decoded parsing, exact hashing and response I/O behind their admitted owner.
pub trait RevenueCatWebhookRouteBoundary: Send + RevenueCatWebhookScalarRuntime {
    type BoundaryError: Send;

    /// Verify the route-bound credentials over the original representation bytes.
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<bool, Self::BoundaryError>;

    /// Decode only the raw JSON value; the accepted Rust projection owns field semantics.
    fn decode_json(&mut self, body: &[u8]) -> Result<Option<AuthorityJson>, Self::BoundaryError>;

    /// Hash the identical verified bytes with the admitted SHA-256 owner.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32];

    /// Publish the fixed success body before deferred work is admitted.
    fn acknowledge(
        &mut self,
        acknowledgement: RevenueCatWebhookAcknowledgement,
    ) -> Result<(), Self::BoundaryError>;
}

/// Retain only the source environment when deferred processing rejects.
pub trait RevenueCatDeferredFailureTerminal: Send + 'static {
    /// Publish privacy-minimal rejection evidence after processor settlement.
    fn retain_failure(&mut self, environment: WebhookEnvironment);
}

/// Own the post-acknowledgement observer until it records success or failure.
pub trait RevenueCatDeferredTaskOwner: Sync {
    type Terminal: RevenueCatDeferredFailureTerminal;
    type Receipt: Future<Output = ()> + Send;

    /// Reserve the source-compatible environment-only failure sink.
    fn terminal(&self) -> Self::Terminal;

    /// Admit the observer independently from the HTTP request lifetime.
    fn issue(&self, operation: impl Future<Output = ()> + Send + 'static) -> Self::Receipt;
}

/// Name failures introduced while adapting an already verified and parsed route request.
#[derive(Debug, PartialEq)]
pub enum RevenueCatRouteBridgeError<B, S, I> {
    Boundary(B),
    Scalar(S),
    InvalidParserBoundary,
    InvalidBodyHash,
    Inbox(I),
}

/// Preserve the actual inbox error without hiding its transaction terminal.
pub type RevenueCatRouteInboxError<O> = RevenueCatWebhookInboxError<
    <<O as RevenueCatWebhookInboxTaskOwner>::Database as RevenueCatWebhookInboxDatabase>::Error,
>;

/// Connect existing admitted owners without selecting a physical runtime implementation.
pub struct RevenueCatRouteBridge<B, I, P, D> {
    boundary: B,
    inbox: I,
    processor: P,
    deferred: D,
}

impl<B, I, P, D> RevenueCatRouteBridge<B, I, P, D> {
    /// Compose held owners without performing verification, storage or provider work.
    pub const fn new(boundary: B, inbox: I, processor: P, deferred: D) -> Self {
        Self {
            boundary,
            inbox,
            processor,
            deferred,
        }
    }

    /// Recover every held owner after the route lifetime ends.
    pub fn into_parts(self) -> (B, I, P, D) {
        (self.boundary, self.inbox, self.processor, self.deferred)
    }
}

/// Convert the route selection to the shared supporter contract without string coercion.
const fn supporter_environment(environment: WebhookEnvironment) -> SupporterEnvironment {
    match environment {
        WebhookEnvironment::Production => SupporterEnvironment::Production,
        WebhookEnvironment::Sandbox => SupporterEnvironment::Sandbox,
    }
}

/// Render the already computed digest as the source's lowercase hexadecimal identity.
pub fn body_hash(digest: [u8; 32]) -> Option<RevenueCatWebhookBodyHash> {
    let mut text = String::with_capacity(64);
    // emit exactly two lowercase hexadecimal characters per digest byte
    for byte in digest {
        write!(text, "{byte:02x}").expect("String writes");
    }
    RevenueCatWebhookBodyHash::from_sha256_hex(&text)
}

/// Revalidate only the parser's typed UUID boundary before durable ingestion.
pub fn inbox_envelope(envelope: WebhookEnvelope) -> Option<RevenueCatWebhookInboxEnvelope> {
    let mut app_user_ids = Vec::with_capacity(envelope.app_user_ids.len());
    // never silently drop an identifier that the selected parser returned
    for value in envelope.app_user_ids {
        app_user_ids.push(ParsedRevenueCatAppUserId::from_parser_boundary(&value)?);
    }
    Some(RevenueCatWebhookInboxEnvelope::from_parser_boundary(
        envelope.app_id,
        app_user_ids,
        supporter_environment(envelope.environment),
        envelope.event_id,
        envelope.event_timestamp_ms,
        envelope.event_type,
    ))
}

impl<B, I, P, D> WebhookEffects for RevenueCatRouteBridge<B, I, P, D>
where
    B: RevenueCatWebhookRouteBoundary,
    I: RevenueCatWebhookInboxTaskOwner + Send,
    P: RevenueCatWebhookProcessorTaskOwner + Clone + Send + 'static,
    P::Receipt: 'static,
    D: RevenueCatDeferredTaskOwner + Send,
{
    type DurableId = String;
    type Error = RevenueCatRouteBridgeError<
        B::BoundaryError,
        <B as RevenueCatWebhookScalarRuntime>::Error,
        RevenueCatRouteInboxError<I>,
    >;

    /// Delegate exact-byte verification without changing route rejection policy.
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<bool, Self::Error> {
        self.boundary
            .verify(environment, headers, body)
            .map_err(RevenueCatRouteBridgeError::Boundary)
    }

    /// Preserve the canonical parser as the sole raw-byte decoder.
    fn parse(
        &mut self,
        environment: WebhookEnvironment,
        body: &[u8],
    ) -> Result<Option<WebhookEnvelope>, Self::Error> {
        let decoded = self
            .boundary
            .decode_json(body)
            .map_err(RevenueCatRouteBridgeError::Boundary)?;
        let input = decoded.as_ref().map_or(
            DecodedRevenueCatWebhook::InvalidJson,
            DecodedRevenueCatWebhook::Json,
        );
        parse_revenuecat_webhook_envelope(&mut self.boundary, input, environment)
            .map_err(RevenueCatRouteBridgeError::Scalar)
    }

    /// Delegate SHA-256 over the same immutable representation.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32] {
        self.boundary.hash_body(body)
    }

    /// Await the retained actual inbox transaction before returning its response fields.
    async fn ingest(
        &mut self,
        envelope: WebhookEnvelope,
        digest: [u8; 32],
    ) -> Result<PersistedWebhook<Self::DurableId>, Self::Error> {
        let envelope =
            inbox_envelope(envelope).ok_or(RevenueCatRouteBridgeError::InvalidParserBoundary)?;
        let body_hash = body_hash(digest).ok_or(RevenueCatRouteBridgeError::InvalidBodyHash)?;
        let result = start_revenuecat_webhook_ingest(&self.inbox, envelope, body_hash)
            .await
            .map_err(RevenueCatRouteBridgeError::Inbox)?;
        Ok(PersistedWebhook {
            event_id: result.event_id,
            duplicate: result.duplicate,
        })
    }

    /// Hand off the exact fixed success object before starting the deferred observer.
    fn acknowledge(&mut self, duplicate: bool) -> Result<(), Self::Error> {
        self.boundary
            .acknowledge(RevenueCatWebhookAcknowledgement {
                duplicate,
                received: true,
            })
            .map_err(RevenueCatRouteBridgeError::Boundary)
    }

    /// Start the actual processor once and retain its environment-only rejection observer.
    fn defer_reconciliation(&mut self, environment: WebhookEnvironment, event_id: Self::DurableId) {
        let processor = self.processor.clone();
        let mut terminal = self.deferred.terminal();
        let observer = self.deferred.issue(async move {
            let processor = start_revenuecat_webhook_processor(&processor, event_id);
            // source telemetry deliberately excludes event, subject and provider data
            if processor.await.is_err() {
                terminal.retain_failure(environment);
            }
        });
        // the deferred owner, not this disposable observer, retains task custody
        drop(observer);
    }
}

#[cfg(test)]
#[path = "revenuecat_route_bridge_tests.rs"]
mod tests;
