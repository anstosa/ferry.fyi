use super::*;
use crate::{
    contract::WsfStatus,
    http::application_auth::{
        self, AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
    },
    persistence::{
        supporter_preference_application::{
            PreferenceRollback, PreferenceUpdate, SupporterPreferenceReadWrite,
            SupporterPreferenceTerminal, SupporterPreferenceTransaction,
        },
        supporter_reconcile_application::{
            SupporterReconcileTerminal, SupporterReconcileTransport,
        },
        supporter_reconcile_lease::{
            LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey, ReconcileLeaseRow,
            ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunCause, ReconcileRunError,
            ReconcileRunStore,
        },
        supporter_reconcile_request::{
            SupporterReconcileCreateBind, SupporterReconcileFindOrCreate,
            SupporterReconcileRequestDatabase, SupporterReconcileRequestTransaction,
            SupporterReconcileScope, SupporterReconcileUpdate,
        },
        supporter_runtime_read::{
            AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement,
            RuntimeSubscription, ScopedRead,
        },
        supporter_status_application::{BadgeProfile, LatestEntitlement},
    },
};
use std::{
    future::{Future, Pending, Ready, pending, ready},
    pin::pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
};

type PreferenceError<O> = SupporterPreferenceFailure<
    <<O as SupporterPreferenceTaskOwner>::Transport as SupporterRuntimeRead>::Error,
>;

/// poll only fixture futures that are intentionally ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly suspended"),
    }
}

/// produce one verified route identity through the real auth boundary.
fn verified_user(method: &'static str) -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method,
        query_access_token: None,
        request_url: "https://fixture.invalid/api/supporter",
    };
    let mut effects = ProofEffects;
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("fixture authorization did not admit its user"),
    }
}

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// return one stable verified identity.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        _: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: Some("validated"),
            issued_at_seconds: Some(123.0),
            subject: Some("auth0|supporter".into()),
        }))
    }

    /// keep the verified identity current.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// build a canonical status that exercises every nested response field.
fn canonical_status() -> canonical::SupporterStatus {
    canonical::SupporterStatus {
        active: true,
        active_until: Some("2027-01-02T03:04:05.000Z".into()),
        ads_enabled: true,
        lifecycle_state: canonical::SupporterLifecycleState::Grace,
        resolved: true,
        revision: "v1:9007199254740993:9007199254740995".into(),
        app_user_id: "customer".into(),
        checkout_availability: canonical::SupporterCheckoutAvailability {
            android: true,
            ios: false,
            web: true,
        },
        degraded_code: None,
        last_reconciled_at: Some("2026-11-25T00:00:00.000Z".into()),
        last_verified_at: Some("2026-11-25T00:00:01.000Z".into()),
        supporter_badge_visible: true,
        sources: vec![canonical::SupporterSource {
            active_until: None,
            lifecycle_state: canonical::SupporterLifecycleState::CancelledActive,
            plan_interval: canonical::SupporterPlanInterval::Year,
            product_identifier: "supporter_yearly".into(),
            store: canonical::SupporterStore::AppStore,
            will_renew: false,
        }],
    }
}

/// a closed transport type satisfies source bounds but is never opened by fixture receipts.
struct DummyTransport;

impl SupporterRuntimeRead for DummyTransport {
    type Error = &'static str;

    /// reject an unexpected compact read.
    fn customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send {
        ready(Err("unused customer"))
    }

    /// reject an unexpected policy read.
    fn authority_policy(
        &mut self,
        _: &'static str,
        _: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        ready(Err("unused policy"))
    }

    /// reject an unexpected switch read.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        None
    }

    /// reject an unexpected allowlist read.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        _: &'static str,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err("unused allowlist"))
    }

    /// reject an unexpected legacy policy parse.
    fn parse_serialized_authority(&mut self, _: &str) -> Option<AuthorityJson> {
        None
    }

    /// return an inert clock if the ignored operation is accidentally polled.
    fn now_millis(&mut self) -> i64 {
        0
    }

    /// reject an unexpected entitlement read.
    fn entitlements(
        &mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send {
        ready(Err("unused entitlements"))
    }

    /// reject an unexpected subscription read.
    fn subscriptions(
        &mut self,
        _: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send {
        ready(Err("unused subscriptions"))
    }
}

impl SupporterStatusRead for DummyTransport {
    /// reject an unexpected admission.
    fn admitted_customer<'a>(
        &'a mut self,
        subject: &'a str,
        issued: f64,
    ) -> impl Future<Output = Result<RuntimeCustomer, CustomerAdmissionError<Self::Error>>> + Send
    {
        assert_eq!((subject, issued), ("auth0|supporter", 123.0));
        ready(Err(CustomerAdmissionError::Failed("unused admission")))
    }

    /// reject an unexpected latest-entitlement read.
    fn last_entitlement<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send {
        ready(Err("unused last entitlement"))
    }

    /// reject an unexpected profile read.
    fn badge_profile<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send {
        ready(Err("unused profile"))
    }

    /// return no checkout switch for an ignored operation.
    fn checkout_switch(&mut self, _: &'static str) -> Option<String> {
        None
    }
}

struct DummyTransaction;

impl SupporterPreferenceTransaction for DummyTransaction {
    type Error = &'static str;

    /// reject an unexpected lock.
    fn lock_customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send {
        ready(Err("unused lock"))
    }

    /// return an inert model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        0
    }

    /// reject an unexpected update.
    fn update(
        &mut self,
        _: &'static str,
        _: PreferenceUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused update"))
    }

    /// reject an unexpected commit.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused commit"))
    }

    /// retire ignored commit state.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// settle ignored rollback state.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// retire ignored rollback state.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
}

impl SupporterPreferenceReadWrite for DummyTransport {
    type Transaction = DummyTransaction;

    /// reject an unexpected preference transaction.
    fn begin_preference(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        ready(Err("unused preference begin"))
    }
}

struct StatusTerminal;

impl SupporterStatusTerminal<&'static str> for StatusTerminal {
    /// the fixture receipt already owns its classified terminal.
    fn retain_terminal(
        &mut self,
        _: &Result<canonical::SupporterStatus, SupporterStatusReadError<&'static str>>,
    ) {
    }
}

#[derive(Clone, Copy)]
enum StatusCase {
    Status,
    Unauthorized,
    Failed,
}

struct StatusOwner(StatusCase);

impl SupporterStatusTaskOwner for StatusOwner {
    type Transport = DummyTransport;
    type Terminal = StatusTerminal;
    type Receipt = Ready<Result<canonical::SupporterStatus, StatusReadError<Self>>>;

    /// return one inert transport capability.
    fn transport(&self) -> Self::Transport {
        DummyTransport
    }

    /// reserve one inert terminal sink.
    fn terminal(&self, _: &str) -> Self::Terminal {
        StatusTerminal
    }

    /// return the selected already-retained terminal receipt.
    fn issue(
        &self,
        _: impl Future<Output = Result<canonical::SupporterStatus, StatusReadError<Self>>>
        + Send
        + 'static,
    ) -> Self::Receipt {
        ready(match self.0 {
            StatusCase::Status => Ok(canonical_status()),
            StatusCase::Unauthorized => Err(SupporterStatusReadError::Admission(
                CustomerAdmissionError::Unauthorized,
            )),
            StatusCase::Failed => Err(SupporterStatusReadError::Profile("profile")),
        })
    }
}

struct CustodyStatusOwner(Arc<AtomicBool>);

impl SupporterStatusTaskOwner for CustodyStatusOwner {
    type Transport = DummyTransport;
    type Terminal = StatusTerminal;
    type Receipt = Pending<Result<canonical::SupporterStatus, StatusReadError<Self>>>;

    /// return one inert transport capability
    fn transport(&self) -> Self::Transport {
        DummyTransport
    }

    /// reserve one inert terminal sink
    fn terminal(&self, _: &str) -> Self::Terminal {
        StatusTerminal
    }

    /// admit the operation before returning its independently droppable observer
    fn issue(
        &self,
        _: impl Future<Output = Result<canonical::SupporterStatus, StatusReadError<Self>>>
        + Send
        + 'static,
    ) -> Self::Receipt {
        self.0.store(true, Ordering::SeqCst);
        pending()
    }
}

struct PreferenceTerminal;

impl SupporterPreferenceTerminal<&'static str> for PreferenceTerminal {
    /// the fixture receipt already owns its classified terminal.
    fn retain_terminal(
        &mut self,
        _: &Result<canonical::SupporterStatus, SupporterPreferenceFailure<&'static str>>,
    ) {
    }
}

#[derive(Clone, Copy)]
enum PreferenceCase {
    Updated,
    InitialUnauthorized,
    LockedUnauthorized,
    LockedUnauthorizedRollbackFailed,
    PostCommitUnauthorized,
    Failed,
}

struct PreferenceOwner(PreferenceCase);

impl SupporterPreferenceTaskOwner for PreferenceOwner {
    type Transport = DummyTransport;
    type Terminal = PreferenceTerminal;
    type Receipt = Ready<Result<canonical::SupporterStatus, PreferenceError<Self>>>;

    /// return one inert preference transport.
    fn transport(&self) -> Self::Transport {
        DummyTransport
    }

    /// reserve one inert terminal sink.
    fn terminal(&self, _: &str) -> Self::Terminal {
        PreferenceTerminal
    }

    /// return the selected already-retained terminal receipt.
    fn issue(
        &self,
        _: impl Future<Output = Result<canonical::SupporterStatus, PreferenceError<Self>>>
        + Send
        + 'static,
    ) -> Self::Receipt {
        ready(match self.0 {
            PreferenceCase::Updated => Ok(canonical_status()),
            PreferenceCase::InitialUnauthorized => Err(SupporterPreferenceFailure::Admission(
                CustomerAdmissionError::Unauthorized,
            )),
            PreferenceCase::LockedUnauthorized => Err(SupporterPreferenceFailure::Callback {
                cause: PreferenceCallbackFailure::Unauthorized,
                terminal: PreferenceRollback::RolledBack,
            }),
            PreferenceCase::LockedUnauthorizedRollbackFailed => {
                Err(SupporterPreferenceFailure::Callback {
                    cause: PreferenceCallbackFailure::Unauthorized,
                    terminal: PreferenceRollback::Failed {
                        rollback: "rollback",
                        retirement: Ok(()),
                    },
                })
            }
            PreferenceCase::PostCommitUnauthorized => {
                Err(SupporterPreferenceFailure::StatusAfterCommit(
                    SupporterStatusReadError::Admission(CustomerAdmissionError::Unauthorized),
                ))
            }
            PreferenceCase::Failed => Err(SupporterPreferenceFailure::Begin("begin")),
        })
    }
}

struct DummyRequestTransaction;

impl SupporterReconcileRequestTransaction for DummyRequestTransaction {
    type Error = &'static str;

    /// Reject an unexpected request find/create.
    fn find_or_create(
        &mut self,
        _: &'static str,
        _: &'static str,
        _: SupporterReconcileCreateBind,
    ) -> impl Future<Output = Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error>> + Send
    {
        ready(Err("unused request find"))
    }

    /// Reject an unexpected unique-conflict reread.
    fn read_after_key_conflict<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a SupporterReconcileScope,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unused request conflict"))
    }

    /// Reject an unexpected request lock.
    fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a SupporterReconcileScope,
    ) -> impl Future<
        Output = Result<
            Option<crate::persistence::supporter_reconcile_request::SupporterReconcileWork>,
            Self::Error,
        >,
    > + Send
    + 'a {
        ready(Err("unused request lock"))
    }

    /// Return an inert request source clock.
    fn source_now_millis(&mut self) -> i64 {
        0
    }

    /// Return an inert request model clock.
    fn model_timestamp_millis(&mut self) -> i64 {
        0
    }

    /// Reject an unexpected request update.
    fn update_work(
        &mut self,
        _: SupporterReconcileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused request update"))
    }

    /// Reject an unexpected request commit.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused request commit"))
    }

    /// Retire ignored request commit state.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// Settle ignored request rollback state.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// Retire ignored request rollback state.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
}

struct DummyRequestDatabase;

impl SupporterReconcileRequestDatabase for DummyRequestDatabase {
    type Error = &'static str;
    type Transaction = DummyRequestTransaction;

    /// Reject an unexpected request transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        ready(Err("unused request begin"))
    }

    /// Retire ignored failed-begin state.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
}

struct DummyRunTransaction;

impl ReconcileLeaseTransaction for DummyRunTransaction {
    type Error = &'static str;

    /// Reject an unexpected lease lock.
    fn lock_work<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a ReconcileLeaseKey,
    ) -> impl Future<Output = Result<Option<ReconcileLeaseRow>, Self::Error>> + Send + 'a {
        ready(Err("unused lease lock"))
    }

    /// Return an inert lease source clock.
    fn now_millis(&mut self) -> i64 {
        0
    }

    /// Reject an unexpected lease token allocation.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        Err("unused lease token")
    }

    /// Return an inert lease model timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        0
    }

    /// Reject an unexpected lease update.
    fn update_work(
        &mut self,
        _: LeaseUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused lease update"))
    }

    /// Reject an unexpected lease commit.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused lease commit"))
    }

    /// Retire ignored lease commit state.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// Settle ignored lease rollback state.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// Retire ignored lease rollback state.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
}

struct DummyRunStore;

impl ReconcileLeaseStore for DummyRunStore {
    type Error = &'static str;
    type Transaction = DummyRunTransaction;

    /// Reject an unexpected lease transaction.
    fn begin_lease(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        ready(Err("unused lease begin"))
    }

    /// Return an inert failure source clock.
    fn failure_now_millis(&mut self) -> i64 {
        0
    }

    /// Return an inert failure model clock.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        0
    }

    /// Reject an unexpected fenced failure update.
    fn fail_work(
        &mut self,
        _: &'static str,
        _: Vec<LeaseBind>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused failure update"))
    }
}

impl ReconcileRunStore for DummyRunStore {
    type Subscriptions = ();

    /// Reject an unexpected provider read.
    fn list_subscriptions<'a>(
        &'a mut self,
        _: &'a str,
        _: canonical::SupporterEnvironment,
    ) -> impl Future<Output = Result<Self::Subscriptions, Self::Error>> + Send + 'a {
        ready(Err("unused provider"))
    }

    /// Reject an unexpected projection commit.
    fn commit_projection<'a>(
        &'a mut self,
        _: &'a ReconcileLeaseKey,
        _: &'a ReconcileLease,
        _: Self::Subscriptions,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unused projection"))
    }
}

impl SupporterReconcileTransport for DummyTransport {
    type RequestDatabase = DummyRequestDatabase;
    type RunStore = DummyRunStore;

    /// Return an inert request owner that remains unopened by fixture receipts.
    fn request_database(&mut self, _: &SupporterReconcileScope) -> Self::RequestDatabase {
        DummyRequestDatabase
    }

    /// Return an inert run owner that remains unopened by fixture receipts.
    fn run_store(&mut self, _: &ReconcileLeaseKey) -> Self::RunStore {
        DummyRunStore
    }
}

#[derive(Clone)]
enum ReconcileCase {
    Status(canonical::SupporterStatus),
    Unauthorized,
    RefreshUnauthorized,
    Failed,
}

struct ReconcileTerminal;
impl SupporterReconcileTerminal<&'static str> for ReconcileTerminal {
    /// fixture terminal retains its own selected result.
    fn retain_terminal(
        &mut self,
        _: &Result<canonical::SupporterStatus, SupporterReconcileFailure<&'static str>>,
    ) {
    }
}

struct ReconcileOwner(ReconcileCase);
impl SupporterReconcileTaskOwner for ReconcileOwner {
    type Transport = DummyTransport;
    type Terminal = ReconcileTerminal;
    type Receipt =
        Ready<Result<canonical::SupporterStatus, SupporterReconcileFailure<&'static str>>>;

    /// return the held source transport before any effects start.
    fn transport(&self) -> DummyTransport {
        DummyTransport
    }

    /// retain the exact verified route subject.
    fn terminal(&self, subject: &str) -> ReconcileTerminal {
        assert_eq!(subject, "auth0|supporter");
        ReconcileTerminal
    }

    /// observe the selected typed terminal from the actual coordinator owner.
    fn issue(
        &self,
        _: impl Future<
            Output = Result<canonical::SupporterStatus, SupporterReconcileFailure<&'static str>>,
        > + Send
        + 'static,
    ) -> Self::Receipt {
        ready(match &self.0 {
            ReconcileCase::Status(value) => Ok(value.clone()),
            ReconcileCase::Unauthorized => Err(SupporterReconcileFailure::Admission(
                CustomerAdmissionError::Unauthorized,
            )),
            ReconcileCase::RefreshUnauthorized => Err(SupporterReconcileFailure::Status(
                SupporterStatusReadError::Admission(CustomerAdmissionError::Unauthorized),
            )),
            ReconcileCase::Failed => Err(SupporterReconcileFailure::Run {
                index: 0,
                error: ReconcileRunError::Run(ReconcileRunCause::Provider("provider")),
            }),
        })
    }
}

/// build one complete bridge fixture.
fn effects(
    status: StatusCase,
    preference: PreferenceCase,
    reconcile: ReconcileCase,
) -> SupporterApplicationEffects<StatusOwner, PreferenceOwner, ReconcileOwner> {
    SupporterApplicationEffects::new(
        StatusOwner(status),
        PreferenceOwner(preference),
        ReconcileOwner(reconcile),
    )
}

#[test]
fn status_bridge_preserves_private_route_body_and_metadata() {
    let user = verified_user("GET");
    let wsf = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    let effects = effects(
        StatusCase::Status,
        PreferenceCase::Failed,
        ReconcileCase::Failed,
    );
    let response = settle(supporter_status_route::handle_get_supporter(
        &user, wsf, &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(response.metadata.cdn_cache_control, "no-store");
    assert_eq!(response.metadata.surrogate_control, "no-store");
    match response.envelope {
        supporter_status_route::SupporterStatusApiEnvelope::Route {
            body: supporter_status_route::SupporterStatusResponseBody::Status(status),
            wsf_status,
        } => {
            assert_eq!(wsf_status, wsf);
            assert_eq!(status.revision, "v1:9007199254740993:9007199254740995");
            assert_eq!(
                status.lifecycle_state,
                supporter_status_route::SupporterLifecycleState::Grace
            );
            assert_eq!(status.sources.len(), 1);
        }
        _ => panic!("status fixture returned the wrong route envelope"),
    }
}

#[test]
fn status_and_reconcile_failure_classes_match_current_handlers() {
    use supporter_status_route::{
        SupporterReconcileResultVerification, SupporterStatusEffectOutcome, SupporterStatusEffects,
    };
    let unauthorized = effects(
        StatusCase::Unauthorized,
        PreferenceCase::Failed,
        ReconcileCase::Unauthorized,
    );
    assert_eq!(
        settle(unauthorized.get_status("auth0|supporter", 123.0)),
        SupporterStatusEffectOutcome::Unauthorized
    );
    assert_eq!(
        settle(unauthorized.reconcile("auth0|supporter", 123.0)),
        SupporterStatusEffectOutcome::Unauthorized
    );
    let refresh_unauthorized = effects(
        StatusCase::Status,
        PreferenceCase::Failed,
        ReconcileCase::RefreshUnauthorized,
    );
    assert!(matches!(
        settle(refresh_unauthorized.reconcile("auth0|supporter", 123.0)),
        SupporterStatusEffectOutcome::Unauthorized
    ));
    let complete = effects(
        StatusCase::Failed,
        PreferenceCase::Failed,
        ReconcileCase::Status(canonical_status()),
    );
    assert!(matches!(
        settle(complete.reconcile("auth0|supporter", 123.0)),
        SupporterStatusEffectOutcome::Status(_)
    ));
    let fallback = effects(
        StatusCase::Status,
        PreferenceCase::Failed,
        ReconcileCase::Failed,
    );
    let user = verified_user("POST");
    let response = settle(supporter_status_route::handle_post_supporter_reconcile(
        &user,
        WsfStatus {
            core_ready: None,
            offline: true,
            warming: Some(true),
        },
        &fallback,
    ));
    match response.envelope {
        supporter_status_route::SupporterStatusApiEnvelope::Route {
            body: supporter_status_route::SupporterStatusResponseBody::Reconcile(result),
            ..
        } => assert_eq!(
            result.verification,
            SupporterReconcileResultVerification::Pending
        ),
        _ => panic!("reconciliation fallback returned the wrong route envelope"),
    }
    let failed = effects(
        StatusCase::Failed,
        PreferenceCase::LockedUnauthorizedRollbackFailed,
        ReconcileCase::Failed,
    );
    assert_eq!(
        settle(failed.get_status("auth0|supporter", 123.0)),
        SupporterStatusEffectOutcome::Failed
    );
}

#[test]
fn preference_bridge_preserves_all_authorization_paths_and_no_store_response() {
    use supporter_preferences::{
        SupporterPreferenceField, SupporterPreferencesEffectOutcome, SupporterPreferencesEffects,
        SupporterPreferencesInput,
    };
    for case in [
        PreferenceCase::InitialUnauthorized,
        PreferenceCase::LockedUnauthorized,
        PreferenceCase::PostCommitUnauthorized,
    ] {
        let effects = effects(StatusCase::Failed, case, ReconcileCase::Failed);
        assert_eq!(
            settle(effects.set_ads_enabled("auth0|supporter", 123.0, true)),
            SupporterPreferencesEffectOutcome::Unauthorized
        );
    }
    let updated = effects(
        StatusCase::Failed,
        PreferenceCase::Updated,
        ReconcileCase::Failed,
    );
    let response = settle(supporter_preferences::handle_put_supporter_preferences(
        &verified_user("PUT"),
        SupporterPreferencesInput {
            ads_enabled: SupporterPreferenceField::Boolean(true),
        },
        WsfStatus {
            core_ready: Some(false),
            offline: false,
            warming: None,
        },
        &updated,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(response.metadata.cdn_cache_control, "no-store");
    assert_eq!(response.metadata.surrogate_control, "no-store");
    let failed = effects(
        StatusCase::Failed,
        PreferenceCase::Failed,
        ReconcileCase::Failed,
    );
    assert_eq!(
        settle(failed.set_ads_enabled("auth0|supporter", 123.0, false)),
        SupporterPreferencesEffectOutcome::Failed
    );
    let generic = effects(
        StatusCase::Failed,
        PreferenceCase::Failed,
        ReconcileCase::Failed,
    );
    assert_eq!(
        settle(generic.set_ads_enabled("auth0|supporter", 123.0, false)),
        SupporterPreferencesEffectOutcome::Failed
    );
}

/// The three routes must share the actual generated status type and move the nested source buffer.
#[test]
fn generated_routes_share_canonical_status_and_source_allocation() {
    let canonical = canonical_status();
    let source_buffer = canonical.sources.as_ptr();
    let status: supporter_status_route::SupporterStatus = canonical;
    assert_eq!(status.sources.as_ptr(), source_buffer);
    let preference: supporter_preferences::SupporterStatus = status;
    assert_eq!(preference.sources.as_ptr(), source_buffer);
    assert_eq!(preference, canonical_status());
}

#[test]
fn dropped_status_observer_cannot_cancel_admitted_source_work() {
    use supporter_status_route::SupporterStatusEffects;
    let admitted = Arc::new(AtomicBool::new(false));
    let effects = SupporterApplicationEffects::new(
        CustodyStatusOwner(Arc::clone(&admitted)),
        PreferenceOwner(PreferenceCase::Failed),
        ReconcileOwner(ReconcileCase::Failed),
    );
    // admission occurs before the response observer is returned
    let observer = effects.get_status("auth0|supporter", 123.0);
    assert!(admitted.load(Ordering::SeqCst));
    drop(observer);
    assert!(admitted.load(Ordering::SeqCst));
}

type ReconcileResult = Result<canonical::SupporterStatus, SupporterReconcileFailure<&'static str>>;
type HeldReconcileTask = std::pin::Pin<Box<dyn Future<Output = ReconcileResult> + Send>>;

struct CustodyReconcileTerminal(Arc<AtomicBool>);
impl SupporterReconcileTerminal<&'static str> for CustodyReconcileTerminal {
    /// retain the actual coordinator's typed terminal before release
    fn retain_terminal(&mut self, result: &ReconcileResult) {
        assert!(matches!(
            result,
            Err(SupporterReconcileFailure::Admission(
                CustomerAdmissionError::Failed("unused admission")
            ))
        ));
        self.0.store(true, Ordering::SeqCst);
    }
}

struct CustodyReconcileOwner {
    task: Arc<std::sync::Mutex<Option<HeldReconcileTask>>>,
    terminal: Arc<AtomicBool>,
}
impl SupporterReconcileTaskOwner for CustodyReconcileOwner {
    type Transport = DummyTransport;
    type Terminal = CustodyReconcileTerminal;
    type Receipt = Pending<ReconcileResult>;

    /// acquire the fixture transport without running its source operation
    fn transport(&self) -> DummyTransport {
        DummyTransport
    }

    /// reserve terminal custody for the exact verified subject
    fn terminal(&self, subject: &str) -> Self::Terminal {
        assert_eq!(subject, "auth0|supporter");
        CustodyReconcileTerminal(self.terminal.clone())
    }

    /// retain the actual coordinator independently from its route receipt
    fn issue(
        &self,
        operation: impl Future<Output = ReconcileResult> + Send + 'static,
    ) -> Self::Receipt {
        assert!(
            self.task
                .lock()
                .unwrap()
                .replace(Box::pin(operation))
                .is_none()
        );
        pending()
    }
}

#[test]
fn dropped_reconcile_route_receipt_still_runs_actual_coordinator_and_terminal() {
    use supporter_status_route::SupporterStatusEffects;
    let task = Arc::new(std::sync::Mutex::new(None));
    let terminal = Arc::new(AtomicBool::new(false));
    let effects = SupporterApplicationEffects::new(
        StatusOwner(StatusCase::Failed),
        PreferenceOwner(PreferenceCase::Failed),
        CustodyReconcileOwner {
            task: task.clone(),
            terminal: terminal.clone(),
        },
    );
    let observer = effects.reconcile("auth0|supporter", 123.0);
    assert!(task.lock().unwrap().is_some());
    drop(observer);
    let actual = task.lock().unwrap().take().unwrap();
    assert!(matches!(
        settle(actual),
        Err(SupporterReconcileFailure::Admission(
            CustomerAdmissionError::Failed("unused admission")
        ))
    ));
    assert!(terminal.load(Ordering::SeqCst));
}
