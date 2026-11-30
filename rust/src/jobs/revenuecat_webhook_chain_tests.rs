//! Private end-to-end contract for raw RevenueCat ingress through deferred processing.

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

#[allow(dead_code)]
#[path = "../http/body_policy.rs"]
mod body_policy;
#[allow(dead_code)]
#[path = "../http/revenue_cat_webhook.rs"]
mod revenue_cat_webhook;
#[allow(dead_code)]
#[path = "revenuecat_event_reconciliation.rs"]
mod revenuecat_event_reconciliation;
#[allow(dead_code)]
#[path = "revenuecat_webhook_ingest.rs"]
mod revenuecat_webhook_ingest;

use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use body_policy::{BodyMeta, BodyRefusal, ContentCoding, DeclaredLength};
use revenue_cat_webhook::{
    PersistedWebhook, RawWebhook, WebhookDispatchError, WebhookEffects, WebhookEnvelope,
    WebhookEnvironment, WebhookHeaders, WebhookRejection, begin_webhook, dispatch_webhook,
    webhook_environment,
};
use revenuecat_event_reconciliation::{
    DeferredRevenueCatEvent, REVENUECAT_PROVIDER_PROJECT_KEY, RevenueCatEnvironment,
    RevenueCatEventReconciliationEffects, RevenueCatEventReconciliationReport,
    RevenueCatEventReconciliationResult, RevenueCatWebhookEventKey, RevenueCatWebhookEventState,
    RevenueCatWebhookStatus, RevenueCatWebhookTargetRecord, process_revenuecat_webhook_event,
};
use revenuecat_webhook_ingest::{
    NewRevenueCatWebhookEvent, NewRevenueCatWebhookTarget, ParsedRevenueCatAppUserId,
    ParsedRevenueCatWebhookEnvelope, RevenueCatKnownCustomer, RevenueCatWebhookBodyHash,
    RevenueCatWebhookFindOrCreate, RevenueCatWebhookIngestError, RevenueCatWebhookIngestKey,
    RevenueCatWebhookIngestPhase, RevenueCatWebhookIngestTransaction, ingest_revenuecat_webhook,
};

const BODY: &[u8] = br#"{"event":{"id":"event-chain-1"}}"#;
const EVENT_ID: &str = "event-chain-1";
const APP_USER_ID: &str = "7b16dbdb-d7dd-4eec-9ddf-88dfec7407ea";
const HASH_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const HASH_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scenario {
    Valid,
    InvalidSignature,
    InvalidBody,
    Collision,
    CommitFailure,
    Duplicate,
    AcknowledgeFailure,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Target {
    customer_id: String,
    required_generation: String,
    succeeded: bool,
}

impl RevenueCatWebhookTargetRecord for Target {
    /// Return the generation captured by the real ingestion boundary.
    fn required_generation(&self) -> &str {
        &self.required_generation
    }
}

struct Store {
    committed: bool,
    created_in_transaction: bool,
    event_hash: Option<String>,
    event_state: Option<RevenueCatWebhookEventState>,
    scenario: Scenario,
    targets: Vec<Target>,
    trace: Vec<&'static str>,
    now_ms: i64,
}

impl Store {
    /// Construct one isolated durable-store projection for the selected case.
    fn new(scenario: Scenario) -> Self {
        let (committed, event_hash, event_state) = match scenario {
            Scenario::Collision => (
                true,
                Some(HASH_B.to_owned()),
                Some(RevenueCatWebhookEventState {
                    attempt_count: 0,
                    status: RevenueCatWebhookStatus::Pending,
                }),
            ),
            Scenario::Duplicate => (
                true,
                Some(HASH_A.to_owned()),
                Some(RevenueCatWebhookEventState {
                    attempt_count: 3,
                    status: RevenueCatWebhookStatus::Succeeded,
                }),
            ),
            _ => (false, None, None),
        };
        Self {
            committed,
            created_in_transaction: false,
            event_hash,
            event_state,
            scenario,
            targets: vec![],
            trace: vec![],
            now_ms: 1_000,
        }
    }

    /// Remove only state staged by the current synthetic transaction.
    fn discard_staged(&mut self) {
        // existing collision and duplicate rows are never transaction-owned
        if self.created_in_transaction {
            self.event_hash = None;
            self.event_state = None;
            self.targets.clear();
            self.committed = false;
            self.created_in_transaction = false;
        }
    }
}

impl RevenueCatWebhookIngestTransaction for Store {
    type Error = &'static str;

    /// Record the real ingestion transaction boundary.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("begin");
        Ok(())
    }

    /// Return a distinct value for every source clock read.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        self.trace.push("clock");
        let now = self.now_ms;
        self.now_ms += 1;
        now
    }

    /// Project the exact provider-scoped find-or-create key and defaults.
    fn find_or_create_event(
        &mut self,
        key: RevenueCatWebhookIngestKey<'_>,
        defaults: NewRevenueCatWebhookEvent<'_>,
    ) -> Result<RevenueCatWebhookFindOrCreate, Self::Error> {
        self.trace.push("find-or-create");
        assert_eq!(key.event_id, EVENT_ID);
        assert_eq!(key.provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
        assert_eq!(defaults.event_id, EVENT_ID);
        assert_eq!(defaults.environment, RevenueCatEnvironment::Production);
        assert_eq!(
            defaults.provider_project_key,
            REVENUECAT_PROVIDER_PROJECT_KEY
        );
        // an existing replay row returns its authoritative stored body identity
        if let Some(body_hash) = &self.event_hash {
            return Ok(RevenueCatWebhookFindOrCreate {
                body_hash: body_hash.clone(),
                created: false,
            });
        }
        self.event_hash = Some(defaults.body_hash.to_owned());
        self.event_state = Some(RevenueCatWebhookEventState {
            attempt_count: 0,
            status: defaults.status,
        });
        self.created_in_transaction = true;
        Ok(RevenueCatWebhookFindOrCreate {
            body_hash: defaults.body_hash.to_owned(),
            created: true,
        })
    }

    /// Resolve the one parser-approved customer alias.
    fn find_customer(
        &mut self,
        app_user_id: &ParsedRevenueCatAppUserId,
    ) -> Result<Option<RevenueCatKnownCustomer>, Self::Error> {
        self.trace.push("find-customer");
        assert_eq!(app_user_id.as_str(), APP_USER_ID);
        Ok(Some(RevenueCatKnownCustomer {
            customer_id: "customer-chain-1".to_owned(),
        }))
    }

    /// Return the durable generation before any target is created.
    fn request_reconcile_generation(
        &mut self,
        customer: &RevenueCatKnownCustomer,
        environment: RevenueCatEnvironment,
        provider_project_key: &'static str,
    ) -> Result<String, Self::Error> {
        self.trace.push("request-generation");
        assert_eq!(customer.customer_id, "customer-chain-1");
        assert_eq!(environment, RevenueCatEnvironment::Production);
        assert_eq!(provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
        Ok("1".to_owned())
    }

    /// Stage one target after its required generation has been requested.
    fn create_event_target(
        &mut self,
        target: NewRevenueCatWebhookTarget<'_>,
    ) -> Result<(), Self::Error> {
        self.trace.push("create-target");
        assert_eq!(target.event_id, EVENT_ID);
        assert_eq!(target.environment, RevenueCatEnvironment::Production);
        assert_eq!(target.provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
        self.targets.push(Target {
            customer_id: target.customer_id.to_owned(),
            required_generation: target.required_generation.to_owned(),
            succeeded: false,
        });
        Ok(())
    }

    /// Commit staged state or model a database commit rejection atomically.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("commit");
        // a failed database commit makes no staged row observable
        if self.scenario == Scenario::CommitFailure {
            self.discard_staged();
            return Err("commit");
        }
        self.committed = true;
        self.created_in_transaction = false;
        Ok(())
    }

    /// Roll back a pre-commit policy or driver failure.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.push("rollback");
        self.discard_staged();
        Ok(())
    }
}

impl RevenueCatEventReconciliationEffects for Store {
    type Error = &'static str;
    type Target = Target;

    /// Read only a committed event under the fixed provider scope.
    fn find_event(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
    ) -> Result<Option<RevenueCatWebhookEventState>, Self::Error> {
        self.trace.push("worker-find-event");
        assert_eq!(key.event_id, EVENT_ID);
        assert_eq!(key.provider_project_key, REVENUECAT_PROVIDER_PROJECT_KEY);
        Ok(self.committed.then_some(self.event_state).flatten())
    }

    /// Advance the committed event into processing with the requested attempt.
    fn mark_event_processing(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
        attempt_count: i64,
    ) -> Result<(), Self::Error> {
        self.trace.push("worker-mark-processing");
        assert_eq!(key.event_id, EVENT_ID);
        self.event_state = Some(RevenueCatWebhookEventState {
            attempt_count: i32::try_from(attempt_count).expect("bounded attempt count"),
            status: RevenueCatWebhookStatus::Processing,
        });
        Ok(())
    }

    /// Return every committed target that has not completed.
    fn find_remaining_targets(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
    ) -> Result<Vec<Self::Target>, Self::Error> {
        self.trace.push("worker-find-targets");
        assert_eq!(key.event_id, EVENT_ID);
        Ok(self
            .targets
            .iter()
            .filter(|target| !target.succeeded)
            .cloned()
            .collect())
    }

    /// Execute the typed supporter worker without a provider call.
    fn run_supporter_reconcile(&mut self, target: &Self::Target) -> Result<(), Self::Error> {
        self.trace.push("worker-reconcile");
        assert_eq!(target.customer_id, "customer-chain-1");
        Ok(())
    }

    /// Expose the generation completed by the inert worker.
    fn find_completed_generation(
        &mut self,
        target: &Self::Target,
    ) -> Result<Option<String>, Self::Error> {
        self.trace.push("worker-find-generation");
        assert_eq!(target.required_generation, "1");
        Ok(Some("1".to_owned()))
    }

    /// Mark the matching durable target complete.
    fn mark_target_succeeded(
        &mut self,
        target: &Self::Target,
        _completed_at_ms: i64,
    ) -> Result<(), Self::Error> {
        self.trace.push("worker-target-succeeded");
        let stored = self
            .targets
            .iter_mut()
            .find(|stored| stored.customer_id == target.customer_id)
            .expect("ingestion created the selected target");
        stored.succeeded = true;
        Ok(())
    }

    /// Reject unexpected worker failures in the successful chain fixture.
    fn mark_target_failed(&mut self, _target: &Self::Target) -> Result<(), Self::Error> {
        self.trace.push("worker-target-failed");
        Err("unexpected target failure")
    }

    /// Count the authoritative incomplete durable targets.
    fn count_remaining_targets(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
    ) -> Result<u64, Self::Error> {
        self.trace.push("worker-count-targets");
        assert_eq!(key.event_id, EVENT_ID);
        Ok(self
            .targets
            .iter()
            .filter(|target| !target.succeeded)
            .count() as u64)
    }

    /// Mark the committed inbox event succeeded.
    fn mark_event_succeeded(
        &mut self,
        key: RevenueCatWebhookEventKey<'_>,
        _processed_at_ms: i64,
    ) -> Result<(), Self::Error> {
        self.trace.push("worker-event-succeeded");
        assert_eq!(key.event_id, EVENT_ID);
        let attempts = self.event_state.expect("event is processing").attempt_count;
        self.event_state = Some(RevenueCatWebhookEventState {
            attempt_count: attempts,
            status: RevenueCatWebhookStatus::Succeeded,
        });
        Ok(())
    }

    /// Reject an unexpected retry transition in the successful fixture.
    fn mark_event_failed(
        &mut self,
        _key: RevenueCatWebhookEventKey<'_>,
        _next_attempt_at_ms: i64,
    ) -> Result<(), Self::Error> {
        self.trace.push("worker-event-failed");
        Err("unexpected event failure")
    }

    /// Return the shared deterministic fixture clock.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        RevenueCatWebhookIngestTransaction::now_epoch_milliseconds(self)
    }
}

struct ChainEffects {
    database: Store,
    deferred: Vec<DeferredRevenueCatEvent>,
    scenario: Scenario,
}

impl ChainEffects {
    /// Construct the raw, persistence and worker effects around one store.
    fn new(scenario: Scenario) -> Self {
        Self {
            database: Store::new(scenario),
            deferred: vec![],
            scenario,
        }
    }
}

impl WebhookEffects for ChainEffects {
    type DurableId = String;
    type Error = &'static str;

    /// Verify the exact raw representation before parsing or persistence.
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<bool, Self::Error> {
        self.database.trace.push("verify");
        assert_eq!(environment, WebhookEnvironment::Production);
        assert_eq!(headers.authorization, Some("Bearer fixture"));
        assert_eq!(headers.signature, Some("fixture-signature"));
        assert_eq!(body, BODY);
        Ok(self.scenario != Scenario::InvalidSignature)
    }

    /// Parse the verified fixture into the raw module's typed envelope.
    fn parse(
        &mut self,
        environment: WebhookEnvironment,
        body: &[u8],
    ) -> Result<Option<WebhookEnvelope>, Self::Error> {
        self.database.trace.push("parse");
        assert_eq!(environment, WebhookEnvironment::Production);
        assert_eq!(body, BODY);
        // invalid parser output is fenced before hashing and transaction begin
        if self.scenario == Scenario::InvalidBody {
            return Ok(None);
        }
        Ok(Some(WebhookEnvelope {
            app_id: Some("app_test_store".to_owned()),
            app_user_ids: vec![APP_USER_ID.to_owned()],
            environment,
            event_id: EVENT_ID.to_owned(),
            event_timestamp_ms: 1_777_000_000_000,
            event_type: "TRANSFER".to_owned(),
        }))
    }

    /// Return the deterministic SHA-256 fixture for the exact verified bytes.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32] {
        self.database.trace.push("hash");
        assert_eq!(body, BODY);
        [0xaa; 32]
    }

    /// Adapt raw parser output to the real transactional ingestion function.
    fn ingest(
        &mut self,
        envelope: WebhookEnvelope,
        digest: [u8; 32],
    ) -> impl Future<Output = Result<PersistedWebhook<Self::DurableId>, Self::Error>> + Send {
        let environment = match envelope.environment {
            WebhookEnvironment::Production => RevenueCatEnvironment::Production,
            WebhookEnvironment::Sandbox => RevenueCatEnvironment::Sandbox,
        };
        let parsed = ParsedRevenueCatWebhookEnvelope::from_parser_boundary(
            envelope.app_id,
            envelope.app_user_ids,
            environment,
            envelope.event_id,
            envelope.event_timestamp_ms,
            envelope.event_type,
        )
        .expect("raw parser supplied only approved customer IDs");
        let digest_hex = digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let body_hash = RevenueCatWebhookBodyHash::from_sha256_hex(&digest_hex)
            .expect("raw hash is exactly one lowercase SHA-256 digest");
        let ingested =
            ingest_revenuecat_webhook(&mut self.database, &parsed, &body_hash).map_err(|error| {
                match error {
                    RevenueCatWebhookIngestError::BodyHashCollision => "collision",
                    RevenueCatWebhookIngestError::Driver {
                        phase: RevenueCatWebhookIngestPhase::Commit,
                        ..
                    } => "commit",
                    RevenueCatWebhookIngestError::Driver { .. } => "ingest",
                }
            });
        ready(ingested.map(|saved| PersistedWebhook {
            event_id: saved.event_id,
            duplicate: saved.duplicate,
        }))
    }

    /// Record the fixed successful response only after ingestion resolves.
    fn acknowledge(&mut self, duplicate: bool) -> Result<(), Self::Error> {
        self.database.trace.push(if duplicate {
            "ack-duplicate"
        } else {
            "ack-new"
        });
        // a response failure occurs after commit but prevents deferred dispatch
        if self.scenario == Scenario::AcknowledgeFailure {
            return Err("ack");
        }
        Ok(())
    }

    /// Capture the exact committed identity for the deferred typed worker.
    fn defer_reconciliation(&mut self, environment: WebhookEnvironment, event_id: Self::DurableId) {
        self.database.trace.push("defer");
        let environment = match environment {
            WebhookEnvironment::Production => RevenueCatEnvironment::Production,
            WebhookEnvironment::Sandbox => RevenueCatEnvironment::Sandbox,
        };
        self.deferred.push(DeferredRevenueCatEvent {
            environment,
            event_id,
        });
    }
}

/// Build one raw production request through the actual body-admission path.
fn request(declared_length: usize) -> RawWebhook {
    let mut request = begin_webhook(
        WebhookEnvironment::Production,
        || true,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: Some("utf-8"),
            declared: DeclaredLength::Decimal(declared_length as u64),
            coding: ContentCoding::Identity,
        },
    )
    .expect("fixture request is admitted");
    request.append(&BODY[..9]).expect("first chunk fits");
    request.append(&BODY[9..]).expect("second chunk fits");
    request
}

/// Poll the dependency-free dispatcher whose fake ingest future is immediately ready.
fn run_dispatch(
    effects: &mut ChainEffects,
    declared_length: usize,
) -> Result<(), WebhookDispatchError<&'static str>> {
    let headers = WebhookHeaders {
        authorization: Some("Bearer fixture"),
        signature: Some("fixture-signature"),
    };
    let mut future = pin!(dispatch_webhook(request(declared_length), headers, effects));
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("ready fake effects must not yield"),
    }
}

/// Fence framing, signature and parser failures before any transaction begins.
#[test]
fn invalid_signature_and_body_never_begin_a_transaction() {
    let mut framing = ChainEffects::new(Scenario::Valid);
    assert_eq!(
        run_dispatch(&mut framing, BODY.len() + 1),
        Err(WebhookDispatchError::Rejected(
            WebhookRejection::EarlyParser(BodyRefusal::LengthMismatch)
        ))
    );
    assert!(framing.database.trace.is_empty());

    let mut signature = ChainEffects::new(Scenario::InvalidSignature);
    assert_eq!(
        run_dispatch(&mut signature, BODY.len()),
        Err(WebhookDispatchError::Rejected(
            WebhookRejection::InvalidSignature
        ))
    );
    assert_eq!(signature.database.trace, vec!["verify"]);

    let mut body = ChainEffects::new(Scenario::InvalidBody);
    assert_eq!(
        run_dispatch(&mut body, BODY.len()),
        Err(WebhookDispatchError::Rejected(
            WebhookRejection::InvalidEvent
        ))
    );
    assert_eq!(body.database.trace, vec!["verify", "parse"]);
}

/// Commit before acknowledgement and deferral, then run the typed worker to completion.
#[test]
fn valid_ingress_commits_acknowledges_defers_and_runs_the_worker() {
    let mut effects = ChainEffects::new(Scenario::Valid);
    assert_eq!(run_dispatch(&mut effects, BODY.len()), Ok(()));
    assert_eq!(
        effects.database.trace,
        vec![
            "verify",
            "parse",
            "hash",
            "begin",
            "clock",
            "find-or-create",
            "find-customer",
            "request-generation",
            "create-target",
            "commit",
            "ack-new",
            "defer",
        ]
    );
    assert_eq!(
        effects.deferred,
        vec![DeferredRevenueCatEvent {
            environment: RevenueCatEnvironment::Production,
            event_id: EVENT_ID.to_owned(),
        }]
    );

    let deferred = effects.deferred.pop().expect("one deferred event");
    assert_eq!(
        process_revenuecat_webhook_event(&deferred.event_id, &mut effects.database),
        Ok(RevenueCatEventReconciliationResult::Processed(
            RevenueCatEventReconciliationReport {
                remaining_targets: 0,
                targets_failed: 0,
                targets_pending: 0,
                targets_selected: 1,
                targets_succeeded: 1,
            }
        ))
    );
    assert_eq!(
        effects.database.event_state,
        Some(RevenueCatWebhookEventState {
            attempt_count: 1,
            status: RevenueCatWebhookStatus::Succeeded,
        })
    );
    assert!(effects.database.targets[0].succeeded);
}

/// Keep collisions and failed commits outside every success response and deferred task.
#[test]
fn collision_and_commit_failure_never_acknowledge_or_defer() {
    let mut collision = ChainEffects::new(Scenario::Collision);
    assert_eq!(
        run_dispatch(&mut collision, BODY.len()),
        Err(WebhookDispatchError::Ingest("collision"))
    );
    assert!(
        collision
            .database
            .trace
            .ends_with(&["find-or-create", "rollback"])
    );
    assert!(!collision.database.trace.contains(&"ack-new"));
    assert!(!collision.database.trace.contains(&"defer"));
    assert!(collision.deferred.is_empty());
    assert_eq!(collision.database.event_hash.as_deref(), Some(HASH_B));

    let mut failed_commit = ChainEffects::new(Scenario::CommitFailure);
    assert_eq!(
        run_dispatch(&mut failed_commit, BODY.len()),
        Err(WebhookDispatchError::Ingest("commit"))
    );
    assert!(
        failed_commit
            .database
            .trace
            .ends_with(&["create-target", "commit"])
    );
    assert!(!failed_commit.database.trace.contains(&"ack-new"));
    assert!(!failed_commit.database.trace.contains(&"defer"));
    assert!(failed_commit.deferred.is_empty());
    assert!(!failed_commit.database.committed);
    assert!(failed_commit.database.event_hash.is_none());
    assert!(failed_commit.database.targets.is_empty());
}

/// Keep acknowledgement after commit as a hard barrier before deferred dispatch.
#[test]
fn acknowledgement_failure_preserves_commit_but_never_defers() {
    let mut effects = ChainEffects::new(Scenario::AcknowledgeFailure);
    assert_eq!(
        run_dispatch(&mut effects, BODY.len()),
        Err(WebhookDispatchError::Acknowledge("ack"))
    );
    assert!(effects.database.committed);
    assert!(effects.database.trace.ends_with(&["commit", "ack-new"]));
    assert!(!effects.database.trace.contains(&"defer"));
    assert!(effects.deferred.is_empty());
}

/// Preserve same-hash duplicate acknowledgement and idempotent deferred worker behavior.
#[test]
fn duplicate_replay_acknowledges_defers_and_worker_skips() {
    let mut effects = ChainEffects::new(Scenario::Duplicate);
    assert_eq!(run_dispatch(&mut effects, BODY.len()), Ok(()));
    assert_eq!(
        effects.database.trace,
        vec![
            "verify",
            "parse",
            "hash",
            "begin",
            "clock",
            "find-or-create",
            "commit",
            "ack-duplicate",
            "defer",
        ]
    );
    let deferred = effects.deferred.pop().expect("duplicate is still deferred");
    assert_eq!(
        process_revenuecat_webhook_event(&deferred.event_id, &mut effects.database),
        Ok(RevenueCatEventReconciliationResult::AlreadySucceeded)
    );
    assert!(effects.database.trace.ends_with(&["worker-find-event"]));
    assert_eq!(
        effects.database.event_state,
        Some(RevenueCatWebhookEventState {
            attempt_count: 3,
            status: RevenueCatWebhookStatus::Succeeded,
        })
    );
}

/// Keep route environment selection explicit and separate from replay identity.
#[test]
fn route_environment_and_replay_identity_are_explicit() {
    assert_eq!(
        webhook_environment(
            "POST",
            "/api/supporter/revenuecat/webhook/production?source=test"
        ),
        Some(WebhookEnvironment::Production)
    );
    assert_eq!(
        webhook_environment("POST", "/api/supporter/revenuecat/webhook/sandbox/"),
        Some(WebhookEnvironment::Sandbox)
    );
    assert_eq!(
        webhook_environment("GET", "/api/supporter/revenuecat/webhook/production"),
        None
    );
    assert_eq!(
        webhook_environment("POST", "/api/supporter/revenuecat/webhook/unknown"),
        None
    );
}
