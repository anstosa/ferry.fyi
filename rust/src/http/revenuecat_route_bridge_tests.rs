use super::*;
use crate::http::{
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    revenue_cat_webhook::{
        WebhookDispatchError, WebhookRejection, begin_webhook, dispatch_webhook,
    },
};
use crate::persistence::{
    revenuecat_webhook_inbox::{
        RevenueCatWebhookEventCreateBind, RevenueCatWebhookEventFindOrCreate,
        RevenueCatWebhookEventScope, RevenueCatWebhookExistingEvent, RevenueCatWebhookInboxFailure,
        RevenueCatWebhookInboxTerminal, RevenueCatWebhookInboxTerminalSink,
        RevenueCatWebhookInboxTransaction, RevenueCatWebhookKnownCustomer,
        RevenueCatWebhookTargetCreateBind,
    },
    revenuecat_webhook_processor::{
        RevenueCatProcessorStatement, RevenueCatWebhookEvent, RevenueCatWebhookProcessorError,
        RevenueCatWebhookProcessorResult, RevenueCatWebhookProcessorStore,
        RevenueCatWebhookProcessorTerminal, RevenueCatWebhookTarget,
    },
    supporter_reconcile_lease::{
        LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey, ReconcileLeaseRow,
        ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunStore,
    },
    supporter_reconcile_request::{
        SupporterReconcileCreateBind, SupporterReconcileFindOrCreate, SupporterReconcileScope,
        SupporterReconcileUpdate, SupporterReconcileWork,
    },
};
use std::{
    collections::VecDeque,
    future::{Future, Pending, Ready, pending, ready},
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const BODY: &[u8] = br#"{"event":{"id":"event-route"}}"#;
const EVENT: &str = "event-route";
const CUSTOMER: &str = "00000000-0000-4000-8000-000000000007";
const HASH: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// Resolve one fixture future that cannot depend on external I/O.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

/// Build one admitted identity-encoded raw request.
fn request() -> crate::http::revenue_cat_webhook::RawWebhook {
    let mut request = begin_webhook(
        WebhookEnvironment::Production,
        || true,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
    )
    .unwrap();
    request.append(BODY).unwrap();
    request
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scenario {
    Success,
    AckFailure,
    InvalidSignature,
    InboxBeginFailure,
    InboxCommitFailure,
    ParseFailure,
    ProcessorFailure,
}

#[derive(Default)]
struct State {
    trace: Vec<String>,
    telemetry: Vec<WebhookEnvironment>,
}

type Shared = Arc<Mutex<State>>;

#[derive(Clone)]
struct Boundary {
    scenario: Scenario,
    shared: Shared,
}

impl Boundary {
    /// Record one exact route stage.
    fn step(&self, value: impl Into<String>) {
        self.shared.lock().unwrap().trace.push(value.into());
    }
}

impl RevenueCatWebhookRouteBoundary for Boundary {
    type BoundaryError = &'static str;

    /// Verify the selected environment, headers and immutable raw bytes.
    fn verify(
        &mut self,
        environment: WebhookEnvironment,
        headers: WebhookHeaders<'_>,
        body: &[u8],
    ) -> Result<bool, Self::BoundaryError> {
        assert_eq!(environment, WebhookEnvironment::Production);
        assert_eq!(headers.authorization, Some("authorization"));
        assert_eq!(headers.signature, Some("signature"));
        assert_eq!(body, BODY);
        self.step("verify");
        Ok(self.scenario != Scenario::InvalidSignature)
    }

    /// Decode only JSON structure while the accepted parser owns every field rule.
    fn decode_json(&mut self, body: &[u8]) -> Result<Option<AuthorityJson>, Self::BoundaryError> {
        assert_eq!(body, BODY);
        self.step("parse");
        Ok(Some(AuthorityJson::Object(vec![(
            "event".into(),
            AuthorityJson::Object(vec![
                ("app_id".into(), AuthorityJson::String("app".into())),
                ("app_user_id".into(), AuthorityJson::String(CUSTOMER.into())),
                (
                    "environment".into(),
                    AuthorityJson::String("production".into()),
                ),
                ("id".into(), AuthorityJson::String(EVENT.into())),
                (
                    "event_timestamp_ms".into(),
                    AuthorityJson::Number(1_795_608_000_000.0),
                ),
                ("type".into(), AuthorityJson::String("RENEWAL".into())),
            ]),
        )])))
    }

    /// Confirm hashing receives the same representation as verification and parsing.
    fn hash_body(&mut self, body: &[u8]) -> [u8; 32] {
        assert_eq!(body, BODY);
        self.step("hash");
        [0xaa; 32]
    }

    /// Observe the exact fixed acknowledgement or inject its source failure.
    fn acknowledge(
        &mut self,
        acknowledgement: RevenueCatWebhookAcknowledgement,
    ) -> Result<(), Self::BoundaryError> {
        assert_eq!(
            acknowledgement,
            RevenueCatWebhookAcknowledgement {
                duplicate: true,
                received: true,
            }
        );
        self.step("ack");
        // the controller catch prevents deferral when response publication rejects
        if self.scenario == Scenario::AckFailure {
            return Err("ack");
        }
        Ok(())
    }
}

impl RevenueCatWebhookScalarRuntime for Boundary {
    type Error = &'static str;

    /// Apply source Number to the accepted decoded numeric fixture.
    fn js_number(&mut self, value: Option<&AuthorityJson>) -> Result<f64, Self::Error> {
        // the accepted parser must propagate valid-JSON scalar coercion rejection
        if self.scenario == Scenario::ParseFailure {
            return Err("scalar");
        }
        Ok(match value {
            Some(AuthorityJson::Number(value)) => *value,
            _ => f64::NAN,
        })
    }

    /// Apply source String-lowercase to the accepted decoded string fixture.
    fn js_string_lowercase(&mut self, value: &AuthorityJson) -> Result<String, Self::Error> {
        Ok(match value {
            AuthorityJson::String(value) => value.to_lowercase(),
            _ => String::new(),
        })
    }
}

#[derive(Clone)]
struct Database {
    scenario: Scenario,
    shared: Shared,
}

struct Transaction {
    scenario: Scenario,
    shared: Shared,
}

impl Transaction {
    /// Record one transaction stage without exposing payload contents.
    fn step(&self, value: &'static str) {
        self.shared.lock().unwrap().trace.push(value.into());
    }
}

impl crate::persistence::supporter_reconcile_request::SupporterReconcileRequestTransaction
    for Transaction
{
    type Error = &'static str;

    /// Reject an unexpected reconcile request for an existing duplicate event.
    async fn find_or_create(
        &mut self,
        _: &'static str,
        _: &'static str,
        _: SupporterReconcileCreateBind,
    ) -> Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error> {
        panic!("unexpected reconcile create")
    }

    /// Reject conflict recovery outside a reconcile request.
    async fn read_after_key_conflict<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a SupporterReconcileScope,
    ) -> Result<bool, Self::Error> {
        panic!("unexpected reconcile conflict")
    }

    /// Reject a reconcile work read for a duplicate event.
    async fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a SupporterReconcileScope,
    ) -> Result<Option<SupporterReconcileWork>, Self::Error> {
        panic!("unexpected reconcile lock")
    }

    /// Preserve the source inbox date preceding find-or-create.
    fn source_now_millis(&mut self) -> i64 {
        self.step("inbox-clock");
        100
    }

    /// Reject an unused model timestamp for the duplicate path.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model timestamp")
    }

    /// Reject a reconcile mutation for the duplicate path.
    async fn update_work(&mut self, _: SupporterReconcileUpdate) -> Result<(), Self::Error> {
        panic!("unexpected reconcile update")
    }

    /// Commit the managed inbox transaction once.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.step("inbox-commit");
        // commit ambiguity must stop acknowledgement and deferred processing
        if self.scenario == Scenario::InboxCommitFailure {
            return Err("commit");
        }
        Ok(())
    }

    /// Retain the ambiguous commit without retrying it.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.step("inbox-retire-commit");
        Ok(())
    }

    /// Reject rollback after commit initiation.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected rollback")
    }

    /// Reject rollback retirement on the successful callback path.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected rollback retirement")
    }
}

impl RevenueCatWebhookInboxTransaction for Transaction {
    /// Return the authoritative same-body duplicate before customer processing.
    async fn find_or_create_event(
        &mut self,
        _: &'static str,
        _: &'static str,
        scope: &RevenueCatWebhookEventScope,
        bind: RevenueCatWebhookEventCreateBind,
    ) -> Result<RevenueCatWebhookEventFindOrCreate<Self::Error>, Self::Error> {
        assert_eq!(scope.event_id, EVENT);
        assert_eq!(bind.body_hash, HASH);
        assert_eq!(bind.environment, SupporterEnvironment::Production);
        self.step("inbox-find");
        Ok(RevenueCatWebhookEventFindOrCreate::Found(
            RevenueCatWebhookExistingEvent {
                body_hash: HASH.into(),
            },
        ))
    }

    /// Reject an unselected unique-race recovery path.
    async fn read_event_after_key_conflict<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a RevenueCatWebhookEventScope,
    ) -> Result<Option<RevenueCatWebhookExistingEvent>, Self::Error> {
        panic!("unexpected event conflict")
    }

    /// Reject customer reads because duplicate detection terminates first.
    async fn find_customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a ParsedRevenueCatAppUserId,
    ) -> Result<Option<RevenueCatWebhookKnownCustomer>, Self::Error> {
        panic!("unexpected customer read")
    }

    /// Reject target insertion because duplicate detection terminates first.
    async fn insert_target(
        &mut self,
        _: &'static str,
        _: RevenueCatWebhookTargetCreateBind,
    ) -> Result<(), Self::Error> {
        panic!("unexpected target insert")
    }
}

impl RevenueCatWebhookInboxDatabase for Database {
    type Error = &'static str;
    type Transaction = Transaction;

    /// Begin one actual managed inbox transaction or inject its source rejection.
    async fn begin(&mut self) -> Result<Self::Transaction, Self::Error> {
        self.shared.lock().unwrap().trace.push("inbox-begin".into());
        // a failed begin is retired without acknowledgement or processor admission
        if self.scenario == Scenario::InboxBeginFailure {
            return Err("begin");
        }
        Ok(Transaction {
            scenario: self.scenario,
            shared: self.shared.clone(),
        })
    }

    /// Retain failed-begin cleanup without replay.
    async fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.shared
            .lock()
            .unwrap()
            .trace
            .push("inbox-retire-begin".into());
        Ok(())
    }
}

type InboxResult = Result<
    crate::persistence::revenuecat_webhook_inbox::RevenueCatWebhookInboxIngested,
    RevenueCatWebhookInboxError<&'static str>,
>;

struct InboxTerminal(Shared);

impl RevenueCatWebhookInboxTerminalSink<&'static str> for InboxTerminal {
    /// Record terminal retention before the inbox receipt resolves.
    fn retain_terminal(&mut self, result: &InboxResult) {
        self.0.lock().unwrap().trace.push(
            if result.is_ok() {
                "inbox-terminal-ok"
            } else {
                "inbox-terminal-error"
            }
            .into(),
        );
    }
}

#[derive(Clone)]
struct InboxOwner {
    scenario: Scenario,
    shared: Shared,
}

impl RevenueCatWebhookInboxTaskOwner for InboxOwner {
    type Database = Database;
    type Receipt = Ready<InboxResult>;
    type TerminalSink = InboxTerminal;

    /// Supply one held database capability.
    fn database(&self) -> Self::Database {
        Database {
            scenario: self.scenario,
            shared: self.shared.clone(),
        }
    }

    /// Reserve terminal custody for the exact event.
    fn terminal_sink(&self, event_id: &str) -> Self::TerminalSink {
        assert_eq!(event_id, EVENT);
        InboxTerminal(self.shared.clone())
    }

    /// Settle the inert fixture while retaining the actual owner call boundary.
    fn issue(
        &self,
        operation: impl Future<Output = InboxResult> + Send + 'static,
    ) -> Self::Receipt {
        ready(run(operation))
    }
}

struct NeverTransaction;

impl ReconcileLeaseTransaction for NeverTransaction {
    type Error = &'static str;

    /// Reject a lease read because the processor event read fails or is missing.
    async fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a ReconcileLeaseKey,
    ) -> Result<Option<ReconcileLeaseRow>, Self::Error> {
        Err("unexpected lease")
    }

    /// Reject an unused lease clock.
    fn now_millis(&mut self) -> i64 {
        panic!("unexpected lease clock")
    }

    /// Reject an unused token source.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        Err("unexpected token")
    }

    /// Reject an unused model clock.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected lease model clock")
    }

    /// Reject an unused lease mutation.
    async fn update_work(&mut self, _: LeaseUpdate) -> Result<(), Self::Error> {
        Err("unexpected lease update")
    }

    /// Reject an unused lease commit.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        Err("unexpected lease commit")
    }

    /// Reject an unused commit retirement.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        Err("unexpected lease retirement")
    }

    /// Reject an unused rollback.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        Err("unexpected lease rollback")
    }

    /// Reject an unused rollback retirement.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        Err("unexpected lease retirement")
    }
}

#[derive(Clone)]
struct ProcessorStore {
    scenario: Scenario,
    shared: Shared,
}

impl ReconcileLeaseStore for ProcessorStore {
    type Error = &'static str;
    type Transaction = NeverTransaction;

    /// Reject a supporter lease because no processor target is selected.
    async fn begin_lease(&mut self) -> Result<Self::Transaction, Self::Error> {
        Err("unexpected lease")
    }

    /// Reject an unused failure clock.
    fn failure_now_millis(&mut self) -> i64 {
        panic!("unexpected failure clock")
    }

    /// Reject an unused failure model timestamp.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected failure model clock")
    }

    /// Reject an unused failure update.
    async fn fail_work(&mut self, _: &'static str, _: Vec<LeaseBind>) -> Result<(), Self::Error> {
        Err("unexpected failure update")
    }
}

impl ReconcileRunStore for ProcessorStore {
    type Subscriptions = ();

    /// Reject provider work because no target reaches this owner.
    async fn list_subscriptions<'a>(
        &'a mut self,
        _: &'a str,
        _: SupporterEnvironment,
    ) -> Result<Self::Subscriptions, Self::Error> {
        Err("unexpected provider")
    }

    /// Reject projection work because no target reaches this owner.
    async fn commit_projection<'a>(
        &'a mut self,
        _: &'a ReconcileLeaseKey,
        _: &'a ReconcileLease,
        _: Self::Subscriptions,
    ) -> Result<bool, Self::Error> {
        Err("unexpected projection")
    }
}

impl RevenueCatWebhookProcessorStore for ProcessorStore {
    type Error = &'static str;
    type RunStore = Self;

    /// Observe one direct actual processor call after acknowledgement.
    async fn find_event(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Option<RevenueCatWebhookEvent>, Self::Error> {
        self.shared
            .lock()
            .unwrap()
            .trace
            .push("processor-find".into());
        // the source catch reports only the selected environment
        if self.scenario == Scenario::ProcessorFailure {
            return Err("processor");
        }
        Ok(None)
    }

    /// Reject mutation after a missing or rejected event.
    async fn update_event(&mut self, _: RevenueCatProcessorStatement) -> Result<(), Self::Error> {
        panic!("unexpected event update")
    }

    /// Reject target selection after a missing or rejected event.
    async fn find_targets(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Vec<RevenueCatWebhookTarget>, Self::Error> {
        panic!("unexpected target selection")
    }

    /// Reject target reconciliation after a missing or rejected event.
    fn reconcile_store(&mut self, _: &RevenueCatWebhookTarget) -> Self::RunStore {
        panic!("unexpected reconcile store")
    }

    /// Reject a generation read after a missing or rejected event.
    async fn find_completed_generation(
        &mut self,
        _: RevenueCatProcessorStatement,
    ) -> Result<Option<String>, Self::Error> {
        panic!("unexpected work generation")
    }

    /// Reject target mutation after a missing or rejected event.
    async fn update_target(&mut self, _: RevenueCatProcessorStatement) -> Result<(), Self::Error> {
        panic!("unexpected target update")
    }

    /// Reject target counting after a missing or rejected event.
    async fn count_targets(&mut self, _: RevenueCatProcessorStatement) -> Result<u64, Self::Error> {
        panic!("unexpected target count")
    }

    /// Reject an unused source date.
    fn source_now_millis(&mut self) -> i64 {
        panic!("unexpected source date")
    }

    /// Reject an unused retry date.
    fn source_date_now_millis(&mut self) -> i64 {
        panic!("unexpected retry date")
    }

    /// Reject an unused model date.
    fn model_timestamp_millis(&mut self) -> i64 {
        panic!("unexpected model date")
    }
}

struct ProcessorTerminal(Shared);

impl RevenueCatWebhookProcessorTerminal<&'static str> for ProcessorTerminal {
    /// Retain processor settlement independently from the deferred observer.
    fn retain_terminal(
        &mut self,
        result: &Result<
            RevenueCatWebhookProcessorResult,
            RevenueCatWebhookProcessorError<&'static str>,
        >,
    ) {
        self.0.lock().unwrap().trace.push(
            if result.is_ok() {
                "processor-terminal-ok"
            } else {
                "processor-terminal-error"
            }
            .into(),
        );
    }
}

#[derive(Clone)]
struct ProcessorOwner {
    scenario: Scenario,
    shared: Shared,
}

type ProcessorResult =
    Result<RevenueCatWebhookProcessorResult, RevenueCatWebhookProcessorError<&'static str>>;

impl RevenueCatWebhookProcessorTaskOwner for ProcessorOwner {
    type Store = ProcessorStore;
    type Terminal = ProcessorTerminal;
    type Receipt = Ready<ProcessorResult>;

    /// Supply one held actual processor store.
    fn store(&self) -> Self::Store {
        ProcessorStore {
            scenario: self.scenario,
            shared: self.shared.clone(),
        }
    }

    /// Reserve terminal custody for the exact durable event.
    fn terminal(&self, event_id: &str) -> Self::Terminal {
        assert_eq!(event_id, EVENT);
        ProcessorTerminal(self.shared.clone())
    }

    /// Settle the inert processor while preserving its actual owner boundary.
    fn issue(
        &self,
        operation: impl Future<Output = ProcessorResult> + Send + 'static,
    ) -> Self::Receipt {
        ready(run(operation))
    }
}

struct FailureTerminal(Shared);

impl RevenueCatDeferredFailureTerminal for FailureTerminal {
    /// Retain only the route-selected environment on processor rejection.
    fn retain_failure(&mut self, environment: WebhookEnvironment) {
        let mut state = self.0.lock().unwrap();
        state.trace.push("deferred-failure".into());
        state.telemetry.push(environment);
    }
}

type DeferredTask = Pin<Box<dyn Future<Output = ()> + Send>>;

#[derive(Clone)]
struct DeferredOwner {
    shared: Shared,
    tasks: Arc<Mutex<VecDeque<DeferredTask>>>,
}

impl RevenueCatDeferredTaskOwner for DeferredOwner {
    type Terminal = FailureTerminal;
    type Receipt = Pending<()>;

    /// Reserve an environment-only terminal sink.
    fn terminal(&self) -> Self::Terminal {
        FailureTerminal(self.shared.clone())
    }

    /// Retain the catch observer after the route drops its receipt.
    fn issue(&self, operation: impl Future<Output = ()> + Send + 'static) -> Self::Receipt {
        self.shared
            .lock()
            .unwrap()
            .trace
            .push("deferred-issue".into());
        self.tasks.lock().unwrap().push_back(Box::pin(operation));
        pending()
    }
}

impl DeferredOwner {
    /// Poll every retained catch observer after the HTTP route has completed.
    fn drain(&self) {
        // each fixture processor receipt is already terminal
        while let Some(mut task) = self.tasks.lock().unwrap().pop_front() {
            assert!(matches!(
                task.as_mut().poll(&mut Context::from_waker(Waker::noop())),
                Poll::Ready(())
            ));
        }
    }
}

type Bridge = RevenueCatRouteBridge<Boundary, InboxOwner, ProcessorOwner, DeferredOwner>;

/// Compose one source scenario with independently observable owners.
fn bridge(scenario: Scenario) -> (Bridge, Shared, DeferredOwner) {
    let shared = Shared::default();
    let deferred = DeferredOwner {
        shared: shared.clone(),
        tasks: Arc::default(),
    };
    (
        RevenueCatRouteBridge::new(
            Boundary {
                scenario,
                shared: shared.clone(),
            },
            InboxOwner {
                scenario,
                shared: shared.clone(),
            },
            ProcessorOwner {
                scenario,
                shared: shared.clone(),
            },
            deferred.clone(),
        ),
        shared,
        deferred,
    )
}

/// Run one request through the existing raw dispatcher with fixed headers.
fn dispatch(
    bridge: &mut Bridge,
) -> Result<(), WebhookDispatchError<<Bridge as WebhookEffects>::Error>> {
    run(dispatch_webhook(
        request(),
        WebhookHeaders {
            authorization: Some("authorization"),
            signature: Some("signature"),
        },
        bridge,
    ))
}

#[test]
fn duplicate_commit_acknowledges_before_one_deferred_processor() {
    let (mut bridge, shared, deferred) = bridge(Scenario::Success);
    assert_eq!(dispatch(&mut bridge), Ok(()));
    assert_eq!(
        shared.lock().unwrap().trace,
        [
            "verify",
            "parse",
            "hash",
            "inbox-begin",
            "inbox-clock",
            "inbox-find",
            "inbox-commit",
            "inbox-terminal-ok",
            "ack",
            "deferred-issue",
        ]
    );
    deferred.drain();
    let state = shared.lock().unwrap();
    assert!(state.telemetry.is_empty());
    assert_eq!(
        &state.trace[state.trace.len() - 2..],
        ["processor-find", "processor-terminal-ok"]
    );
}

#[test]
fn dropped_deferred_observer_still_records_environment_only_failure() {
    let (mut bridge, shared, deferred) = bridge(Scenario::ProcessorFailure);
    assert_eq!(dispatch(&mut bridge), Ok(()));
    assert!(shared.lock().unwrap().telemetry.is_empty());
    deferred.drain();
    let state = shared.lock().unwrap();
    assert_eq!(state.telemetry, [WebhookEnvironment::Production]);
    assert_eq!(state.trace.last().unwrap(), "deferred-failure");
    assert!(!state.trace.iter().any(|value| value.contains(EVENT)));
}

#[test]
fn acknowledgement_failure_never_admits_processor_work() {
    let (mut bridge, shared, deferred) = bridge(Scenario::AckFailure);
    assert!(matches!(
        dispatch(&mut bridge),
        Err(WebhookDispatchError::Acknowledge(
            RevenueCatRouteBridgeError::Boundary("ack")
        ))
    ));
    assert_eq!(shared.lock().unwrap().trace.last().unwrap(), "ack");
    assert!(deferred.tasks.lock().unwrap().is_empty());
}

#[test]
fn invalid_parser_identifier_never_reaches_database_or_acknowledgement() {
    assert!(
        inbox_envelope(WebhookEnvelope {
            app_id: None,
            app_user_ids: vec!["not-a-customer".into()],
            environment: WebhookEnvironment::Production,
            event_id: EVENT.into(),
            event_timestamp_ms: 0,
            event_type: "TEST".into(),
        })
        .is_none()
    );
}

#[test]
fn failed_inbox_begin_is_retired_without_acknowledgement_or_deferral() {
    let (mut bridge, shared, deferred) = bridge(Scenario::InboxBeginFailure);
    let result = dispatch(&mut bridge);
    assert!(matches!(
        result,
        Err(WebhookDispatchError::Ingest(
            RevenueCatRouteBridgeError::Inbox(RevenueCatWebhookInboxError {
                failure: RevenueCatWebhookInboxFailure::Begin("begin"),
                terminal: RevenueCatWebhookInboxTerminal::StartFailed {
                    retirement_error: None
                },
            })
        ))
    ));
    assert_eq!(
        shared.lock().unwrap().trace,
        [
            "verify",
            "parse",
            "hash",
            "inbox-begin",
            "inbox-retire-begin",
            "inbox-terminal-error",
        ]
    );
    assert!(deferred.tasks.lock().unwrap().is_empty());
}

#[test]
fn scalar_coercion_failure_uses_outer_parse_error_without_database_effects() {
    let (mut bridge, shared, deferred) = bridge(Scenario::ParseFailure);
    assert!(matches!(
        dispatch(&mut bridge),
        Err(WebhookDispatchError::Parse(
            RevenueCatRouteBridgeError::Scalar("scalar")
        ))
    ));
    assert_eq!(shared.lock().unwrap().trace, ["verify", "parse"]);
    assert!(deferred.tasks.lock().unwrap().is_empty());
}

#[test]
fn ambiguous_inbox_commit_is_retired_without_acknowledgement_or_replay() {
    let (mut bridge, shared, deferred) = bridge(Scenario::InboxCommitFailure);
    let result = dispatch(&mut bridge);
    assert!(matches!(
        result,
        Err(WebhookDispatchError::Ingest(
            RevenueCatRouteBridgeError::Inbox(RevenueCatWebhookInboxError {
                failure: RevenueCatWebhookInboxFailure::Commit("commit"),
                terminal: RevenueCatWebhookInboxTerminal::CommitUncertain {
                    retirement_error: None
                },
            })
        ))
    ));
    assert_eq!(
        shared.lock().unwrap().trace.last().unwrap(),
        "inbox-terminal-error"
    );
    assert!(
        !shared
            .lock()
            .unwrap()
            .trace
            .iter()
            .any(|step| step == "ack")
    );
    assert!(deferred.tasks.lock().unwrap().is_empty());
}

#[test]
fn raw_dispatch_rejections_remain_owned_by_existing_route_policy() {
    let (mut bridge, shared, deferred) = bridge(Scenario::InvalidSignature);
    let rejected = run(dispatch_webhook(
        request(),
        WebhookHeaders {
            authorization: Some("authorization"),
            signature: Some("signature"),
        },
        &mut bridge,
    ));
    assert!(matches!(
        rejected,
        Err(WebhookDispatchError::Rejected(
            WebhookRejection::InvalidSignature
        ))
    ));
    assert_eq!(shared.lock().unwrap().trace, ["verify"]);
    assert!(deferred.tasks.lock().unwrap().is_empty());
}
