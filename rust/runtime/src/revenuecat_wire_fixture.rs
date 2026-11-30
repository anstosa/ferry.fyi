//! Exercise the raw webhook owner with a real transaction and no provider or listener.

use super::{
    Output, postgres::ReadinessDatabase, revenuecat_auth::Verifier, revenuecat_envelope,
    revenuecat_inbox_sql::Database,
};
use ferry_application::{
    http::{
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        cache::CachePolicy,
        revenue_cat_webhook::{
            PersistedWebhook, WebhookDispatchError, WebhookEffects, WebhookEnvelope,
            WebhookEnvironment, WebhookHeaders, WebhookRejection, begin_webhook, dispatch_webhook,
        },
        revenuecat_response_output::{RevenueCatResponseHeaders, write_revenuecat_acknowledgement},
        revenuecat_route_bridge::{RevenueCatWebhookAcknowledgement, body_hash, inbox_envelope},
    },
    persistence::revenuecat_webhook_inbox::ingest_revenuecat_webhook,
};
use http_body_util::BodyExt;
use sha2::{Digest, Sha256};
use std::io;

const BODY: &[u8] = b"{\"event\":{\"id\":\"fixture-wire\",\"type\":\"TEST\",\"event_timestamp_ms\":1800000001234,\"environment\":\"sandbox\"},\"private\":\"never stored\"}\r\n";
const GOOD_SIGNATURE: &str =
    "t=1800000000,v1=4a2fefb0c2161785e2a1edace6cb6dc4309dbff877f34eaefd5810f12bea2577";
const INVALID_EVENT_SIGNATURE: &str =
    "t=1800000000,v1=71b84967d612429e50b594f9fdffcc6f9ad6ad8b7ee5e1a8748757acd16f2ca5";
const AUTHORIZATION: &str = "Bearer disposable-revenuecat-fixture";
const FIXTURE_ERROR: &str = "disposable RevenueCat inbox: raw dispatch or acknowledgement";

struct Effects<'a> {
    database: &'a mut Database,
    verifier: &'a Verifier,
    output: Option<Output>,
    deferred: Option<(WebhookEnvironment, String)>,
}

impl WebhookEffects for Effects<'_> {
    type DurableId = String;
    type Error = io::Error;

    /// Scope synthetic credentials to the sandbox route and the fixture clock.
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> io::Result<bool> {
        Ok(environment == WebhookEnvironment::Sandbox
            && self.verifier.verify(&headers, body, 1_800_000_000_300))
    }

    /// Decode only after the raw route verified the exact same representation.
    fn parse(
        &mut self,
        environment: WebhookEnvironment,
        body: &[u8],
    ) -> io::Result<Option<WebhookEnvelope>> {
        revenuecat_envelope::parse(body, environment)
    }

    /// Keep the exact signed bytes as the durable SHA-256 identity.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32] {
        Sha256::digest(body).into()
    }

    /// Commit the same production inbox operation over the marked local fixture.
    async fn ingest(
        &mut self,
        envelope: WebhookEnvelope,
        digest: [u8; 32],
    ) -> io::Result<PersistedWebhook<String>> {
        let envelope = inbox_envelope(envelope).ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
        let digest = body_hash(digest).ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
        let saved = ingest_revenuecat_webhook(self.database, &envelope, &digest)
            .await
            .map_err(|_| io::Error::other(FIXTURE_ERROR))?;
        Ok(PersistedWebhook {
            event_id: saved.event_id,
            duplicate: saved.duplicate,
        })
    }

    /// Produce the real acknowledgement body and retain it before any deferred intent.
    fn acknowledge(&mut self, duplicate: bool) -> io::Result<()> {
        let mut output = Output::default();
        write_revenuecat_acknowledgement(
            RevenueCatWebhookAcknowledgement {
                duplicate,
                received: true,
            },
            RevenueCatResponseHeaders {
                cache: CachePolicy::Live.headers(),
                strict_transport_security: None,
                rate: None,
            },
            &mut output,
        )
        .map_err(|_| io::Error::other(FIXTURE_ERROR))?;
        self.output = Some(output);
        Ok(())
    }

    /// Observe post-ack intent without starting an external processor or provider.
    fn defer_reconciliation(&mut self, environment: WebhookEnvironment, event_id: String) {
        // capture only the expected ordering
        if self.output.is_some() {
            self.deferred = Some((environment, event_id));
        }
    }
}

/// Forward a fixed raw-body fixture through the actual verification and dispatch owner.
async fn attempt(
    effects: &mut Effects<'_>,
    body: &[u8],
    signature: &str,
) -> Result<(), WebhookDispatchError<io::Error>> {
    let mut raw = begin_webhook(
        WebhookEnvironment::Sandbox,
        || true,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(body.len() as u64),
            coding: ContentCoding::Identity,
        },
    )
    .map_err(WebhookDispatchError::Rejected)?;
    raw.append(body).map_err(WebhookDispatchError::Rejected)?;
    dispatch_webhook(
        raw,
        WebhookHeaders {
            authorization: Some(AUTHORIZATION),
            signature: Some(signature),
        },
        effects,
    )
    .await
}

/// Compare fresh and duplicate acknowledgements, then require rejects before mutation.
async fn verify_dispatch(database: &mut Database, verifier: &Verifier) -> io::Result<()> {
    let failure = || io::Error::other(FIXTURE_ERROR);
    let mut effects = Effects {
        database,
        verifier,
        output: None,
        deferred: None,
    };
    // verify failed dispatch never acknowledges or defers reconciliation
    for (body, signature, expected) in [
        (
            &BODY[..BODY.len() - 2],
            GOOD_SIGNATURE,
            WebhookRejection::InvalidSignature,
        ),
        (
            &b"{\"event\":true}"[..],
            INVALID_EVENT_SIGNATURE,
            WebhookRejection::InvalidEvent,
        ),
    ] {
        if !matches!(attempt(&mut effects, body, signature).await, Err(WebhookDispatchError::Rejected(actual)) if actual == expected)
            || effects.output.is_some()
            || effects.deferred.is_some()
        {
            return Err(failure());
        }
    }
    // verify the same signed bytes generate one commit and one duplicate acknowledgement
    for expected in [
        &br#"{"duplicate":false,"received":true}"#[..],
        &br#"{"duplicate":true,"received":true}"#[..],
    ] {
        attempt(&mut effects, BODY, GOOD_SIGNATURE)
            .await
            .map_err(|_| failure())?;
        let (environment, event_id) = effects.deferred.take().ok_or_else(failure)?;
        let reply = effects
            .output
            .take()
            .ok_or_else(failure)?
            .finish()
            .map_err(|_| failure())?;
        // check route scope, the real response owner, and acknowledgement ordering
        if environment != WebhookEnvironment::Sandbox
            || event_id != "fixture-wire"
            || reply.status() != 200
            || reply
                .headers()
                .get("cache-control")
                .is_none_or(|value| value != "no-store")
            || reply.into_body().collect().await?.to_bytes() != expected
        {
            return Err(failure());
        }
    }
    Ok(())
}

/// Run only on the explicit disposable database and drain its exact pool afterward.
pub(super) async fn verify(database: &ReadinessDatabase) -> io::Result<()> {
    database.require_fixture()?;
    let verifier = Verifier::new(AUTHORIZATION, b"local-revenuecat-hmac-fixture-only")
        .ok_or_else(|| io::Error::other(FIXTURE_ERROR))?;
    let mut database = Database::new(database);
    let result = verify_dispatch(&mut database, &verifier).await;
    database.close().await;
    result
}
