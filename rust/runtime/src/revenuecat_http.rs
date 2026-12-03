//! Serve RevenueCat webhooks through the sealed application ingress.

use super::{
    InvalidOutput, Output, postgres::ReadinessDatabase, production_http,
    request_codec::RequestCodec, revenuecat_auth::Verifier, revenuecat_envelope,
    revenuecat_inbox_sql::Database, revenuecat_production,
};
use ferry_application::{
    contract::WsfStatus,
    http::{
        body_policy::BodyMeta,
        cache::CacheHeaders,
        framed_request_body::{BodyErrorOutput, BodyOutputReadiness, RequestBodyFrame},
        ingress_dispatch::BoundIngress,
        rate_limit::{Draft8Headers, IpPartition, LimitPolicy, MemoryLimiter, draft8_headers},
        revenue_cat_webhook::{
            PersistedWebhook, WebhookEffects, WebhookEnvelope, WebhookEnvironment, WebhookHeaders,
            webhook_environment,
        },
        revenuecat_response_output::{RevenueCatResponseHeaders, write_revenuecat_acknowledgement},
        revenuecat_route_bridge::{RevenueCatWebhookAcknowledgement, body_hash, inbox_envelope},
        webhook_application::{
            WebhookApplicationCompletion, WebhookApplicationPreparation, WebhookRateDecision,
            prepare_webhook_application,
        },
    },
    persistence::revenuecat_webhook_inbox::ingest_revenuecat_webhook,
};
use rustls::RootCertStore;
use sha2::{Digest, Sha256};
use std::{env, io, net::SocketAddr, sync::Mutex};

const AUTHORIZATION: &str = "Bearer disposable-revenuecat-fixture";
const SECRET: &[u8] = b"local-revenuecat-hmac-fixture-only";
const FIXTURE_NOW_MS: i64 = 1_800_000_000_300;
const FIXTURE_LIMIT: &str = "3";
const RATE_POLICY: LimitPolicy = LimitPolicy {
    identifier: "revenuecat-webhook",
    environment_variable: "REVENUECAT_WEBHOOK_RATE_LIMIT",
    default_limit: 120,
    window_ms: 60_000,
};

/// Keep synthetic credentials, process-local quota and durable inbox ownership together.
pub(super) struct RevenueCatHttp {
    database: Database,
    limiter: Mutex<MemoryLimiter<IpPartition>>,
    profile: Profile,
}

/// Keep fixture time and production processor authority mutually exclusive.
enum Profile {
    Fixture(Verifier),
    Production {
        production: Option<Verifier>,
        runtime: revenuecat_production::Runtime,
        sandbox: Option<Verifier>,
    },
}

impl RevenueCatHttp {
    /// Construct the HTTP owner only after the caller proves disposable database provenance.
    pub(super) fn new(database: &ReadinessDatabase) -> io::Result<Self> {
        database.require_fixture()?;
        let verifier = Verifier::new(AUTHORIZATION, SECRET)
            .ok_or_else(|| io::Error::other("invalid disposable RevenueCat credentials"))?;
        Ok(Self {
            database: Database::new(database),
            limiter: Mutex::new(MemoryLimiter::new(RATE_POLICY, Some(FIXTURE_LIMIT))),
            profile: Profile::Fixture(verifier),
        })
    }

    /// Enable live webhooks only with an active durable reconciliation runtime.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> io::Result<Option<Self>> {
        let Some(runtime) = revenuecat_production::Runtime::production(database, roots)? else {
            return Ok(None);
        };
        let production = environment_verifier("PRODUCTION")?;
        let sandbox = environment_verifier("SANDBOX")?;
        // an inert route must never acknowledge a durable event it cannot process
        if production.is_none() && sandbox.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            database: Database::new(database),
            limiter: Mutex::new(MemoryLimiter::new(RATE_POLICY, None)),
            profile: Profile::Production {
                production,
                runtime,
                sandbox,
            },
        }))
    }

    /// install only sandbox webhooks on the explicitly marked dev database
    pub(super) async fn development(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> io::Result<Option<Self>> {
        database.verify_development_database().await?;
        // require both configured sandbox signing credentials and a provider reader
        let Some(sandbox) = environment_verifier("SANDBOX")? else {
            return Ok(None);
        };
        let Some(runtime) = revenuecat_production::Runtime::production(database, roots)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            database: Database::new(database),
            limiter: Mutex::new(MemoryLimiter::new(RATE_POLICY, None)),
            profile: Profile::Production {
                production: None,
                runtime,
                sandbox: Some(sandbox),
            },
        }))
    }

    /// Exercise live webhook and worker behavior through disposable physical dependencies.
    pub(super) fn production_fixture(
        database: &ReadinessDatabase,
        endpoint: SocketAddr,
        roots: RootCertStore,
        project_id: String,
        secret: String,
    ) -> io::Result<Option<Self>> {
        database.require_fixture()?;
        let runtime =
            revenuecat_production::Runtime::fixture(database, endpoint, roots, project_id, secret)?;
        let production = environment_verifier("PRODUCTION")?;
        let sandbox = environment_verifier("SANDBOX")?;
        // the fixture never opens a route without its exact credential pair
        if production.is_none() && sandbox.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            database: Database::new(database),
            limiter: Mutex::new(MemoryLimiter::new(RATE_POLICY, None)),
            profile: Profile::Production {
                production,
                runtime,
                sandbox,
            },
        }))
    }

    /// Close every reusable inbox session after admitted HTTP requests have drained.
    pub(super) async fn close(&self) {
        // production owns detached processor custody in addition to inbox sessions
        if let Profile::Production { runtime, .. } = &self.profile {
            runtime.close().await;
        }
        self.database.close().await;
    }

    /// Drive the selected raw owner through framing, verification, storage and response output.
    #[expect(
        clippy::too_many_arguments,
        reason = "the sealed ingress keeps transport, rate, headers, body and response custody distinct"
    )]
    pub(super) async fn write(
        &self,
        ingress: BoundIngress<'_>,
        meta: BodyMeta<'_>,
        body: &[u8],
        authorization: Option<&str>,
        signature: Option<&str>,
        partition: IpPartition,
        partition_digest: [u8; 6],
        now_ms: u64,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let Some(environment) =
            webhook_environment(ingress.request().method, ingress.request().target)
        else {
            return Ok(false);
        };
        let (verifier, verification_time, runtime) = match (&self.profile, environment) {
            (Profile::Fixture(verifier), WebhookEnvironment::Sandbox) => {
                (verifier, FIXTURE_NOW_MS, None)
            }
            (
                Profile::Production {
                    production: Some(verifier),
                    runtime,
                    ..
                },
                WebhookEnvironment::Production,
            )
            | (
                Profile::Production {
                    runtime,
                    sandbox: Some(verifier),
                    ..
                },
                WebhookEnvironment::Sandbox,
            ) => (
                verifier,
                production_http::unix_time_milliseconds().unwrap_or(i64::MIN),
                Some(runtime),
            ),
            _ => return Ok(false),
        };
        let cache = ingress.selection().cache.headers();
        let strict_transport_security = ingress.selection().strict_transport_security;
        let preparation = prepare_webhook_application(
            ingress,
            meta,
            || self.rate_decision(partition, partition_digest, now_ms),
            RequestCodec::new,
        );
        let drained = BodyOutputReadiness::Drained;
        let reader = match preparation {
            WebhookApplicationPreparation::Ready(reader) => reader,
            WebhookApplicationPreparation::Rejected(refusal) => {
                return refusal
                    .settle(drained, wsf_status, output)
                    .map(|result| matches!(result, BodyErrorOutput::Written))
                    .map_err(|_| InvalidOutput);
            }
            WebhookApplicationPreparation::ReaderFailed(failure) => {
                return failure
                    .settle(drained, wsf_status, output)
                    .map(|result| matches!(result, BodyErrorOutput::Written))
                    .map_err(|_| InvalidOutput);
            }
            WebhookApplicationPreparation::Handoff(_)
            | WebhookApplicationPreparation::Options(_)
            | WebhookApplicationPreparation::InconsistentSelection(_) => return Ok(false),
        };
        let reader = match reader.frame(RequestBodyFrame::Data(body)) {
            Ok(reader) => reader,
            Err(failure) => {
                return failure
                    .settle(drained, wsf_status, output)
                    .map(|result| matches!(result, BodyErrorOutput::Written))
                    .map_err(|_| InvalidOutput);
            }
        };
        let rate = reader.rate_headers().clone();
        let mut database = self.database.clone();
        let mut effects = Effects {
            acknowledged: false,
            cache,
            database: &mut database,
            deferred: false,
            output,
            rate,
            strict_transport_security,
            verification_time,
            verifier,
            runtime,
        };
        let completion = reader
            .end(
                WebhookHeaders {
                    authorization,
                    signature,
                },
                &mut effects,
            )
            .await;
        match completion {
            WebhookApplicationCompletion::Acknowledged
                if effects.acknowledged && effects.deferred =>
            {
                Ok(true)
            }
            WebhookApplicationCompletion::Rejected(refusal) => refusal
                .settle(drained, wsf_status, effects.output)
                .map(|result| matches!(result, BodyErrorOutput::Written))
                .map_err(|_| InvalidOutput),
            WebhookApplicationCompletion::ReaderFailed(failure) => failure
                .settle(drained, wsf_status, effects.output)
                .map(|result| matches!(result, BodyErrorOutput::Written))
                .map_err(|_| InvalidOutput),
            WebhookApplicationCompletion::Acknowledged
            | WebhookApplicationCompletion::DispatchFailed(_)
            | WebhookApplicationCompletion::InconsistentSelection(_) => Ok(false),
        }
    }

    /// Count one selected sandbox request and bind its exact draft-8 receipt to the response.
    fn rate_decision(
        &self,
        partition: IpPartition,
        digest: [u8; 6],
        now_ms: u64,
    ) -> WebhookRateDecision {
        let mut limiter = self.limiter.lock().expect("RevenueCat fixture limiter");
        let hit = limiter.hit(partition, now_ms);
        let headers = draft8_headers(RATE_POLICY, hit, now_ms, digest);
        // the limiter short-circuits body framing on the first over-limit request
        if hit.is_blocked() {
            WebhookRateDecision::Denied(headers)
        } else {
            WebhookRateDecision::Allowed(headers)
        }
    }
}

/// Retain only acknowledged response ordering; no deferred processor is started by this fixture.
struct Effects<'a> {
    acknowledged: bool,
    cache: CacheHeaders,
    database: &'a mut Database,
    deferred: bool,
    output: &'a mut Output,
    rate: Draft8Headers,
    strict_transport_security: Option<&'static str>,
    verifier: &'a Verifier,
    verification_time: i64,
    runtime: Option<&'a revenuecat_production::Runtime>,
}

impl WebhookEffects for Effects<'_> {
    type DurableId = String;
    type Error = io::Error;

    /// Verify the selected environment's exact credentials and raw signed bytes.
    fn verify(
        &mut self,
        _environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> io::Result<bool> {
        Ok(self.verifier.verify(&headers, body, self.verification_time))
    }

    /// Decode the exact verified representation through the existing typed envelope parser.
    fn parse(
        &mut self,
        environment: WebhookEnvironment,
        body: &[u8],
    ) -> io::Result<Option<WebhookEnvelope>> {
        revenuecat_envelope::parse(body, environment)
    }

    /// Hash the identical signed bytes without JSON reserialization.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32] {
        Sha256::digest(body).into()
    }

    /// Commit one event through the existing transaction and duplicate/collision owner.
    async fn ingest(
        &mut self,
        envelope: WebhookEnvelope,
        digest: [u8; 32],
    ) -> io::Result<PersistedWebhook<String>> {
        let envelope = inbox_envelope(envelope)
            .ok_or_else(|| io::Error::other("invalid disposable RevenueCat envelope"))?;
        let digest = body_hash(digest)
            .ok_or_else(|| io::Error::other("invalid disposable RevenueCat digest"))?;
        let saved = ingest_revenuecat_webhook(self.database, &envelope, &digest)
            .await
            .map_err(|_| io::Error::other("disposable RevenueCat inbox failed"))?;
        Ok(PersistedWebhook {
            event_id: saved.event_id,
            duplicate: saved.duplicate,
        })
    }

    /// Write the exact route acknowledgement before recording deferred intent.
    fn acknowledge(&mut self, duplicate: bool) -> io::Result<()> {
        write_revenuecat_acknowledgement(
            RevenueCatWebhookAcknowledgement {
                duplicate,
                received: true,
            },
            RevenueCatResponseHeaders {
                cache: self.cache,
                strict_transport_security: self.strict_transport_security,
                rate: Some(&self.rate),
            },
            self.output,
        )
        .map_err(|_| io::Error::other("disposable RevenueCat acknowledgement failed"))?;
        self.acknowledged = true;
        Ok(())
    }

    /// Transfer production work to detached custody only after acknowledgement output exists.
    fn defer_reconciliation(&mut self, environment: WebhookEnvironment, event_id: String) {
        // only an acknowledged nonempty event may reach the retained processor
        if self.acknowledged && !event_id.is_empty() {
            if let Some(runtime) = self.runtime {
                runtime.defer_event(event_id);
            } else if environment != WebhookEnvironment::Sandbox {
                return;
            }
            self.deferred = true;
        }
    }
}

/// Read one environment's credentials without requiring the optional route.
fn environment_verifier(prefix: &str) -> io::Result<Option<Verifier>> {
    let authorization = optional_environment(&format!("REVENUECAT_{prefix}_WEBHOOK_AUTHORIZATION"))
        .ok()
        .flatten();
    let secret = optional_environment(&format!("REVENUECAT_{prefix}_WEBHOOK_HMAC_SECRET"))
        .ok()
        .flatten();
    match (authorization, secret) {
        (Some(authorization), Some(secret)) => Verifier::new(&authorization, secret.as_bytes())
            .map(Some)
            .ok_or_else(|| io::Error::other("invalid RevenueCat webhook credentials")),
        // Node loads webhook credentials lazily; incomplete optional routes stay unavailable
        _ => Ok(None),
    }
}

/// Read one bounded nonempty optional environment value.
fn optional_environment(name: &str) -> io::Result<Option<String>> {
    let value = match env::var(name) {
        Ok(value) => value.trim().to_owned(),
        Err(env::VarError::NotPresent) => return Ok(None),
        Err(env::VarError::NotUnicode(_)) => {
            return Err(io::Error::other("invalid RevenueCat environment"));
        }
    };
    // reject header injection and unbounded retained credential values
    if value.is_empty() || value.len() > 32 * 1024 || value.contains(['\r', '\n']) {
        return Err(io::Error::other("invalid RevenueCat environment"));
    }
    Ok(Some(value))
}
