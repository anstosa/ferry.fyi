//! Exercise the authenticated Supporter billing-management route with inert ports.

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;

pub mod http {
    pub use crate::application_auth;
}

#[path = "../contract/generated_supporter.rs"]
pub mod generated_supporter;

pub mod contract {
    pub use crate::generated_supporter;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

#[path = "../persistence/supporter_management_admission.rs"]
pub mod supporter_management_admission;

pub mod persistence {
    pub use crate::supporter_management_admission;
}

pub mod supporter_management;

use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use contract::WsfStatus;
use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};
use supporter_management::{
    SupporterManagementApiEnvelope, SupporterManagementAuthorityEntry,
    SupporterManagementAuthorityEnvironment, SupporterManagementAuthorityPolicy,
    SupporterManagementAuthoritySet, SupporterManagementDeliveryError,
    SupporterManagementEnvironment, SupporterManagementErrorBody,
    SupporterManagementLifecycleState, SupporterManagementPending,
    SupporterManagementPreRouterFailure, SupporterManagementPreparationFailure,
    SupporterManagementPreparationPorts, SupporterManagementProviderBody,
    SupporterManagementProviderConfig, SupporterManagementProviderDelivery,
    SupporterManagementProviderFailure, SupporterManagementProviderField,
    SupporterManagementProviderPort, SupporterManagementProviderReceipt,
    SupporterManagementProviderRequest, SupporterManagementReadPort, SupporterManagementResponse,
    SupporterManagementResponseBody, SupporterManagementService, SupporterManagementStart,
    SupporterManagementStartFailure, SupporterManagementStore, SupporterManagementSubscription,
    SupporterManagementSubscriptionQuery, supporter_management_pre_router_failure,
};
use supporter_management_admission::{
    SUPPORTER_MANAGEMENT_ACCOUNT_LIMIT, SUPPORTER_MANAGEMENT_ACTION, SUPPORTER_MANAGEMENT_IP_LIMIT,
    SUPPORTER_MANAGEMENT_IP_PURPOSE, SupporterManagementAdmissionDatabase,
    SupporterManagementAdmissionError, SupporterManagementAdmissionPhase,
    SupporterManagementHmacSecret, SupporterManagementIpHasher, SupporterManagementIpSecretSource,
    SupporterManagementPrincipalKind, SupporterManagementRollbackCause,
    SupporterManagementWindowParams, SupporterManagementWindowResult,
    UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL, admit_supporter_management,
};

/// Poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture future"),
    }
}

struct AuthFixture {
    subject: &'static str,
}

impl AuthEffects for AuthFixture {
    type Error = &'static str;

    /// Produce the verified identity used by the real route boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(input.method, "POST");
        assert_eq!(input.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(123.0),
            subject: Some(self.subject.into()),
        }))
    }

    /// Keep the fixture token non-revoked.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!((subject, issued_at_seconds), (self.subject, 123.0));
        ready(Ok(false))
    }
}

/// Obtain an unforgeable user proof through the existing authentication path.
fn verified_user() -> AuthorizedUser<'static> {
    verified_user_for("auth0|supporter")
}

/// Obtain a verified proof for one explicit fixture subject.
fn verified_user_for(subject: &'static str) -> AuthorizedUser<'static> {
    let mut effects = AuthFixture { subject };
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "POST",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/supporter/management",
    };
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("fixture authentication did not produce a verified user"),
    }
}

const WSF_STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct CapturedWindow {
    sql: &'static str,
    action: &'static str,
    kind: SupporterManagementPrincipalKind,
    key: String,
    window: i64,
    limit: i32,
}

#[derive(Default)]
struct AdmissionDatabase {
    results: VecDeque<Result<SupporterManagementWindowResult, &'static str>>,
    calls: Vec<String>,
    windows: Vec<CapturedWindow>,
    begin_error: Option<&'static str>,
    commit_error: Option<&'static str>,
    rollback_error: Option<&'static str>,
    discard_error: Option<&'static str>,
}

impl SupporterManagementAdmissionDatabase for AdmissionDatabase {
    type Error = &'static str;

    /// Record transaction admission.
    fn begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.calls.push("begin".into());
        ready(self.begin_error.take().map_or(Ok(()), Err))
    }

    /// Record failed-begin quarantine.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.calls.push("discard-begin".into());
        ready(self.discard_error.take().map_or(Ok(()), Err))
    }

    /// Capture exact SQL and bind ordering.
    fn upsert_window<'a>(
        &'a mut self,
        sql: &'static str,
        params: SupporterManagementWindowParams<'a>,
    ) -> impl Future<Output = Result<SupporterManagementWindowResult, Self::Error>> + 'a {
        self.calls
            .push(format!("upsert:{}", params.principal_kind.as_str()));
        self.windows.push(CapturedWindow {
            sql,
            action: params.action,
            kind: params.principal_kind,
            key: params.principal_key.into(),
            window: params.window_start_millis,
            limit: params.limit,
        });
        ready(self.results.pop_front().unwrap_or(Ok(allowed(1))))
    }

    /// Record a certain commit.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.calls.push("commit".into());
        ready(self.commit_error.take().map_or(Ok(()), Err))
    }

    /// Record failed-commit quarantine.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.calls.push("discard-commit".into());
        ready(self.discard_error.take().map_or(Ok(()), Err))
    }

    /// Record a certain rollback.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.calls.push("rollback".into());
        ready(self.rollback_error.take().map_or(Ok(()), Err))
    }

    /// Record failed-rollback quarantine.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.calls.push("discard-rollback".into());
        ready(self.discard_error.take().map_or(Ok(()), Err))
    }
}

/// Build one accepted exact-cardinality upsert result.
const fn allowed(count: i32) -> SupporterManagementWindowResult {
    SupporterManagementWindowResult {
        affected_rows: 1,
        returned_count: Some(count),
    }
}

/// Build one limit-exhausted upsert result.
const fn denied() -> SupporterManagementWindowResult {
    SupporterManagementWindowResult {
        affected_rows: 0,
        returned_count: None,
    }
}

struct Hasher {
    digest: Result<String, &'static str>,
    messages: Vec<String>,
}

impl Default for Hasher {
    fn default() -> Self {
        Self {
            digest: Ok("a".repeat(64)),
            messages: Vec::new(),
        }
    }
}

impl SupporterManagementIpHasher for Hasher {
    type Error = &'static str;

    /// Capture the exact domain-separated HMAC message.
    fn hmac_sha256_hex(
        &mut self,
        secret: &SupporterManagementHmacSecret,
        message: &str,
    ) -> Result<String, Self::Error> {
        assert_eq!(
            format!("{secret:?}"),
            "SupporterManagementHmacSecret([redacted])"
        );
        self.messages.push(format!(
            "secret={};message={message}",
            secret.expose_to_hasher()
        ));
        self.digest.clone()
    }
}

struct Secrets {
    primary: Option<String>,
    fallback: Option<String>,
    calls: Vec<&'static str>,
}

impl Default for Secrets {
    fn default() -> Self {
        Self {
            primary: Some("synthetic-primary".into()),
            fallback: Some("synthetic-fallback".into()),
            calls: Vec::new(),
        }
    }
}

impl SupporterManagementIpSecretSource for Secrets {
    /// Return the primary source without trimming or logging it.
    fn supporter_action_hmac_secret(&mut self) -> Option<String> {
        self.calls.push("primary");
        self.primary.clone()
    }

    /// Return the fallback only when the primary is absent.
    fn auth0_server_secret(&mut self) -> Option<String> {
        self.calls.push("fallback");
        self.fallback.clone()
    }
}

#[test]
fn admission_commits_exact_account_and_ip_windows() {
    let mut database = AdmissionDatabase::default();
    let mut secrets = Secrets::default();
    let mut hasher = Hasher::default();
    let admission = settle(admit_supporter_management(
        &mut database,
        &mut secrets,
        &mut hasher,
        "customer-1",
        "203.0.113.4",
        -1,
    ))
    .expect("valid admission");
    assert_eq!(admission.window_start_millis(), -60_000);
    assert_eq!(
        database.calls,
        ["begin", "upsert:account", "upsert:ip", "commit"]
    );
    assert_eq!(
        hasher.messages,
        [format!(
            "secret=synthetic-primary;message={SUPPORTER_MANAGEMENT_IP_PURPOSE}203.0.113.4"
        )]
    );
    assert_eq!(database.windows.len(), 2);
    assert_eq!(
        database.windows[0].sql,
        UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL
    );
    assert_eq!(database.windows[0].action, SUPPORTER_MANAGEMENT_ACTION);
    assert_eq!(
        database.windows[0].kind,
        SupporterManagementPrincipalKind::Account
    );
    assert_eq!(database.windows[0].key, "customer-1");
    assert_eq!(
        database.windows[0].limit,
        SUPPORTER_MANAGEMENT_ACCOUNT_LIMIT
    );
    assert_eq!(
        database.windows[1].kind,
        SupporterManagementPrincipalKind::Ip
    );
    assert_eq!(database.windows[1].key, format!("v1:{}", "a".repeat(64)));
    assert_eq!(database.windows[1].limit, SUPPORTER_MANAGEMENT_IP_LIMIT);
}

#[test]
fn admission_denials_roll_back_both_principals_and_preserve_retry() {
    let mut account_database = AdmissionDatabase {
        results: [Ok(denied())].into(),
        ..AdmissionDatabase::default()
    };
    let mut account_secrets = Secrets::default();
    let mut account_hasher = Hasher::default();
    let account = settle(admit_supporter_management(
        &mut account_database,
        &mut account_secrets,
        &mut account_hasher,
        "customer-1",
        "203.0.113.4",
        15_250,
    ));
    assert_eq!(
        account,
        Err(SupporterManagementAdmissionError::RateLimited {
            principal_kind: SupporterManagementPrincipalKind::Account,
            retry_after_seconds: 45,
        })
    );
    assert!(account_hasher.messages.is_empty());
    assert!(account_secrets.calls.is_empty());
    assert_eq!(
        account_database.calls,
        ["begin", "upsert:account", "rollback"]
    );

    let mut ip_database = AdmissionDatabase {
        results: [Ok(allowed(4)), Ok(denied())].into(),
        ..AdmissionDatabase::default()
    };
    let mut ip_secrets = Secrets::default();
    let mut ip_hasher = Hasher::default();
    let ip = settle(admit_supporter_management(
        &mut ip_database,
        &mut ip_secrets,
        &mut ip_hasher,
        "customer-1",
        "203.0.113.4",
        15_250,
    ));
    assert_eq!(
        ip,
        Err(SupporterManagementAdmissionError::RateLimited {
            principal_kind: SupporterManagementPrincipalKind::Ip,
            retry_after_seconds: 45,
        })
    );
    assert_eq!(
        ip_database.calls,
        ["begin", "upsert:account", "upsert:ip", "rollback"]
    );
}

#[test]
fn admission_uncertainty_never_becomes_success() {
    let mut commit_database = AdmissionDatabase {
        commit_error: Some("commit-unknown"),
        discard_error: Some("discard-failed"),
        ..AdmissionDatabase::default()
    };
    let mut secrets = Secrets::default();
    let mut hasher = Hasher::default();
    assert_eq!(
        settle(admit_supporter_management(
            &mut commit_database,
            &mut secrets,
            &mut hasher,
            "customer-1",
            "unknown",
            0,
        )),
        Err(SupporterManagementAdmissionError::CommitUnknown {
            source: "commit-unknown",
            discard_failure: Some("discard-failed"),
        })
    );
    assert_eq!(
        commit_database.calls,
        [
            "begin",
            "upsert:account",
            "upsert:ip",
            "commit",
            "discard-commit"
        ]
    );

    let mut rollback_database = AdmissionDatabase {
        results: [Err("write-failed")].into(),
        rollback_error: Some("rollback-unknown"),
        discard_error: Some("discard-failed"),
        ..AdmissionDatabase::default()
    };
    let mut secrets = Secrets::default();
    let mut hasher = Hasher::default();
    assert_eq!(
        settle(admit_supporter_management(
            &mut rollback_database,
            &mut secrets,
            &mut hasher,
            "customer-1",
            "unknown",
            0,
        )),
        Err(SupporterManagementAdmissionError::RollbackUnknown {
            cause: SupporterManagementRollbackCause::Database {
                phase: SupporterManagementAdmissionPhase::AccountUpsert,
                source: "write-failed",
            },
            source: "rollback-unknown",
            discard_failure: Some("discard-failed"),
        })
    );
}

#[test]
fn admission_secret_precedence_and_policy_failures_are_fail_closed() {
    let mut fallback_database = AdmissionDatabase::default();
    let mut fallback_secrets = Secrets {
        primary: None,
        fallback: Some("fallback-only".into()),
        calls: Vec::new(),
    };
    let mut fallback_hasher = Hasher::default();
    assert!(
        settle(admit_supporter_management(
            &mut fallback_database,
            &mut fallback_secrets,
            &mut fallback_hasher,
            "customer-1",
            "unknown",
            0,
        ))
        .is_ok()
    );
    assert_eq!(fallback_secrets.calls, ["primary", "fallback"]);
    assert_eq!(
        fallback_hasher.messages,
        ["secret=fallback-only;message=supporter-management-ip-v1:unknown"]
    );

    let mut empty_database = AdmissionDatabase::default();
    let mut empty_secrets = Secrets {
        primary: Some(String::new()),
        fallback: Some("must-not-read".into()),
        calls: Vec::new(),
    };
    let mut empty_hasher = Hasher::default();
    assert_eq!(
        settle(admit_supporter_management(
            &mut empty_database,
            &mut empty_secrets,
            &mut empty_hasher,
            "customer-1",
            "unknown",
            0,
        )),
        Err(SupporterManagementAdmissionError::Policy(
            supporter_management_admission::SupporterManagementAdmissionPolicyError::MissingIpSecret,
        ))
    );
    assert_eq!(empty_secrets.calls, ["primary"]);
    assert_eq!(
        empty_database.calls,
        ["begin", "upsert:account", "rollback"]
    );
    assert!(empty_hasher.messages.is_empty());

    let mut invalid_database = AdmissionDatabase {
        results: [Ok(SupporterManagementWindowResult {
            affected_rows: 2,
            returned_count: Some(1),
        })]
        .into(),
        ..AdmissionDatabase::default()
    };
    let mut secrets = Secrets::default();
    let mut hasher = Hasher::default();
    assert!(matches!(
        settle(admit_supporter_management(
            &mut invalid_database,
            &mut secrets,
            &mut hasher,
            "customer-1",
            "unknown",
            0,
        )),
        Err(SupporterManagementAdmissionError::Policy(
            supporter_management_admission::SupporterManagementAdmissionPolicyError::InvalidUpsertResult {
                principal_kind: SupporterManagementPrincipalKind::Account,
                ..
            }
        ))
    ));
    assert_eq!(
        invalid_database.calls.last().map(String::as_str),
        Some("rollback")
    );
}

/// Preserve typed begin, hash, and IP-write failures without committing.
#[test]
fn admission_phase_failures_remain_typed_and_roll_back() {
    let mut begin_database = AdmissionDatabase {
        begin_error: Some("begin-failed"),
        discard_error: Some("discard-failed"),
        ..AdmissionDatabase::default()
    };
    let mut secrets = Secrets::default();
    let mut hasher = Hasher::default();
    assert_eq!(
        settle(admit_supporter_management(
            &mut begin_database,
            &mut secrets,
            &mut hasher,
            "customer-1",
            "unknown",
            0,
        )),
        Err(SupporterManagementAdmissionError::Begin {
            source: "begin-failed",
            discard_failure: Some("discard-failed"),
        })
    );
    assert_eq!(begin_database.calls, ["begin", "discard-begin"]);

    let mut hash_database = AdmissionDatabase::default();
    let mut secrets = Secrets::default();
    let mut hasher = Hasher {
        digest: Err("hash-failed"),
        messages: Vec::new(),
    };
    assert_eq!(
        settle(admit_supporter_management(
            &mut hash_database,
            &mut secrets,
            &mut hasher,
            "customer-1",
            "unknown",
            0,
        )),
        Err(SupporterManagementAdmissionError::Hash("hash-failed"))
    );
    assert_eq!(hash_database.calls, ["begin", "upsert:account", "rollback"]);

    let mut ip_database = AdmissionDatabase {
        results: [Ok(allowed(1)), Err("ip-write-failed")].into(),
        ..AdmissionDatabase::default()
    };
    let mut secrets = Secrets::default();
    let mut hasher = Hasher::default();
    assert_eq!(
        settle(admit_supporter_management(
            &mut ip_database,
            &mut secrets,
            &mut hasher,
            "customer-1",
            "unknown",
            0,
        )),
        Err(SupporterManagementAdmissionError::Database {
            phase: SupporterManagementAdmissionPhase::IpUpsert,
            source: "ip-write-failed",
        })
    );
    assert_eq!(
        ip_database.calls,
        ["begin", "upsert:account", "upsert:ip", "rollback"]
    );
}

#[derive(Default)]
struct ReadPort {
    calls: Vec<String>,
    customer: Option<String>,
    policy: Option<SupporterManagementAuthorityPolicy>,
    sandbox_raw: Option<String>,
    allowlisted: bool,
    subscriptions: Vec<SupporterManagementSubscription>,
    clocks: VecDeque<i64>,
    query: Option<SupporterManagementSubscriptionQuery>,
}

impl SupporterManagementReadPort for ReadPort {
    type Error = &'static str;

    /// Capture verified-subject lookup.
    fn find_customer_id<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + 'a {
        self.calls.push(format!("customer:{subject}"));
        ready(Ok(self.customer.clone()))
    }

    /// Capture authority lookup.
    fn find_authority_policy(
        &mut self,
    ) -> impl Future<Output = Result<Option<SupporterManagementAuthorityPolicy>, Self::Error>> + '_
    {
        self.calls.push("authority".into());
        ready(Ok(self.policy.clone()))
    }

    /// Return the configured raw sandbox switch.
    fn sandbox_runtime_enabled_value(&mut self) -> Option<String> {
        self.calls.push("sandbox-switch".into());
        self.sandbox_raw.clone()
    }

    /// Capture subject allowlisting.
    fn sandbox_allowlisted<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + 'a {
        self.calls.push(format!("allowlist:{subject}"));
        ready(Ok(self.allowlisted))
    }

    /// Capture the exact subscription query.
    fn find_subscriptions<'a>(
        &'a mut self,
        query: &'a SupporterManagementSubscriptionQuery,
    ) -> impl Future<Output = Result<Vec<SupporterManagementSubscription>, Self::Error>> + 'a {
        self.calls.push("subscriptions".into());
        self.query = Some(query.clone());
        ready(Ok(self.subscriptions.clone()))
    }

    /// Return deterministic fresh clocks.
    fn now_millis(&mut self) -> i64 {
        self.calls.push("clock".into());
        self.clocks.pop_front().expect("fixture clock")
    }
}

/// Build the valid current authority policy.
fn policy() -> SupporterManagementAuthorityPolicy {
    SupporterManagementAuthorityPolicy {
        authority_set: SupporterManagementAuthoritySet::Entries(vec![
            SupporterManagementAuthorityEntry {
                environment: SupporterManagementAuthorityEnvironment::Production,
                provider_project_key: Some("production-project".into()),
                runtime_authorized: true,
            },
            SupporterManagementAuthorityEntry {
                environment: SupporterManagementAuthorityEnvironment::Sandbox,
                provider_project_key: Some("sandbox-project".into()),
                runtime_authorized: true,
            },
            SupporterManagementAuthorityEntry {
                environment: SupporterManagementAuthorityEnvironment::Invalid,
                provider_project_key: Some("ignored".into()),
                runtime_authorized: true,
            },
        ]),
    }
}

/// Build a policy whose only usable scope depends on sandbox authorization.
fn sandbox_policy() -> SupporterManagementAuthorityPolicy {
    SupporterManagementAuthorityPolicy {
        authority_set: SupporterManagementAuthoritySet::Entries(vec![
            SupporterManagementAuthorityEntry {
                environment: SupporterManagementAuthorityEnvironment::Sandbox,
                provider_project_key: Some("sandbox-project".into()),
                runtime_authorized: true,
            },
        ]),
    }
}

#[derive(Default)]
struct Provider {
    project: Option<String>,
    secret: Option<String>,
    attempts: Vec<(String, String, String, u32, String)>,
    receipts: Vec<SupporterManagementProviderReceipt>,
    reject: bool,
}

impl SupporterManagementProviderConfig for Provider {
    /// Return synthetic project configuration.
    fn project_id(&mut self) -> Option<String> {
        self.project.clone()
    }

    /// Return synthetic secret configuration.
    fn secret_api_key(&mut self) -> Option<String> {
        self.secret.clone()
    }
}

impl SupporterManagementProviderPort for Provider {
    type Error = &'static str;

    /// Copy request evidence and retain the opaque receipt.
    fn start_management_url(
        &mut self,
        request: SupporterManagementProviderRequest,
        receipt: SupporterManagementProviderReceipt,
    ) -> Result<(), Self::Error> {
        assert!(!format!("{request:?}").contains("synthetic-secret"));
        self.attempts.push((
            request.method().into(),
            request.accept().into(),
            request.url().into(),
            request.timeout_ms(),
            request.authorization().expose_to_transport().into(),
        ));
        if self.reject {
            return Err("local-refusal");
        }
        self.receipts.push(receipt);
        Ok(())
    }
}

/// Build one complete successful route fixture.
fn successful_ports() -> (ReadPort, AdmissionDatabase, Secrets, Hasher, Provider) {
    (
        ReadPort {
            customer: Some("customer-1".into()),
            policy: Some(policy()),
            allowlisted: true,
            subscriptions: vec![SupporterManagementSubscription {
                current_period_ends_at_ms: None,
                provider_subscription_id: "subscription / one".into(),
            }],
            clocks: [15_250].into(),
            ..ReadPort::default()
        },
        AdmissionDatabase::default(),
        Secrets::default(),
        Hasher::default(),
        Provider {
            project: Some(" project / one ".into()),
            secret: Some(" synthetic-secret ".into()),
            ..Provider::default()
        },
    )
}

/// Extract one error from either public envelope ordering.
fn error(response: &SupporterManagementResponse) -> Option<SupporterManagementErrorBody> {
    let body = match &response.envelope {
        SupporterManagementApiEnvelope::Route { body, .. }
        | SupporterManagementApiEnvelope::ErrorHandler { body, .. } => body,
    };
    match body {
        SupporterManagementResponseBody::Error(error) => Some(*error),
        SupporterManagementResponseBody::Management(_) => None,
    }
}

/// Prepare and start one successful fixture provider request.
fn start_fixture(
    service: &mut SupporterManagementService,
    user: &AuthorizedUser<'_>,
    reads: &mut ReadPort,
    database: &mut AdmissionDatabase,
    secrets: &mut Secrets,
    hasher: &mut Hasher,
    provider: &mut Provider,
) -> SupporterManagementStart<
    SupporterManagementStartFailure<
        SupporterManagementPreparationFailure<&'static str, &'static str, &'static str>,
        &'static str,
    >,
> {
    let preparation = settle(SupporterManagementService::prepare(
        user,
        None,
        SupporterManagementPreparationPorts {
            reads,
            admission: database,
            secrets,
            hasher,
        },
    ));
    service.start_provider(preparation, provider, || WSF_STATUS)
}

/// Require one accepted provider operation and retain its exact pending identity.
fn expect_pending(
    start: SupporterManagementStart<
        SupporterManagementStartFailure<
            SupporterManagementPreparationFailure<&'static str, &'static str, &'static str>,
            &'static str,
        >,
    >,
) -> SupporterManagementPending {
    // only successful fixture preparation may reach deferred provider custody
    match start {
        SupporterManagementStart::Pending(pending) => pending,
        SupporterManagementStart::Complete(_) => panic!("fixture provider did not stay pending"),
    }
}

#[test]
fn route_uses_verified_subject_then_commits_before_exact_provider_request() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut service = SupporterManagementService::new();
    let preparation = settle(SupporterManagementService::prepare(
        &user,
        None,
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    let status_read = std::cell::Cell::new(false);
    let start = service.start_provider(preparation, &mut provider, || {
        status_read.set(true);
        WSF_STATUS
    });
    assert!(matches!(start, SupporterManagementStart::Pending(_)));
    assert!(!status_read.get());
    assert_eq!(reads.calls[0], "customer:auth0|supporter");
    assert_eq!(
        database.calls,
        ["begin", "upsert:account", "upsert:ip", "commit"]
    );
    assert_eq!(
        hasher.messages,
        ["secret=synthetic-primary;message=supporter-management-ip-v1:unknown"]
    );
    let query = reads.query.expect("subscription query");
    assert_eq!(query.customer_id, "customer-1");
    assert_eq!(query.store, SupporterManagementStore::RevenueCatBilling);
    assert!(query.current_period_ends_at_desc_with_database_null_order);
    assert_eq!(
        query.lifecycle_states,
        [
            SupporterManagementLifecycleState::Active,
            SupporterManagementLifecycleState::BillingIssue,
            SupporterManagementLifecycleState::CancelledActive,
            SupporterManagementLifecycleState::Grace,
        ]
    );
    assert_eq!(query.scopes.len(), 2);
    assert_eq!(
        query.scopes[0].environment,
        SupporterManagementEnvironment::Production
    );
    assert_eq!(
        query.scopes[1].environment,
        SupporterManagementEnvironment::Sandbox
    );
    assert_eq!(provider.attempts, [(
        "GET".into(),
        "application/json".into(),
        "https://api.revenuecat.com/v2/projects/project%20%2F%20one/subscriptions/subscription%20%2F%20one/authenticated_management_url".into(),
        10_000,
        "Bearer synthetic-secret".into(),
    )]);
    assert!(!format!("{:?}", provider.receipts).contains("synthetic-secret"));
}

#[test]
fn route_selects_source_order_and_treats_equal_expiry_as_expired() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    reads.subscriptions = vec![
        SupporterManagementSubscription {
            current_period_ends_at_ms: Some(100),
            provider_subscription_id: "equal".into(),
        },
        SupporterManagementSubscription {
            current_period_ends_at_ms: Some(102),
            provider_subscription_id: "future".into(),
        },
    ];
    reads.clocks = [100, 101, 15_250].into();
    let mut service = SupporterManagementService::new();
    let preparation = settle(SupporterManagementService::prepare(
        &user,
        Some("198.51.100.2"),
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    let start = service.start_provider(preparation, &mut provider, || WSF_STATUS);
    assert!(matches!(start, SupporterManagementStart::Pending(_)));
    assert_eq!(
        reads.calls.iter().filter(|value| *value == "clock").count(),
        3
    );
    assert!(provider.attempts[0].2.contains("/subscriptions/future/"));
    assert_eq!(
        hasher.messages,
        ["secret=synthetic-primary;message=supporter-management-ip-v1:198.51.100.2"]
    );
}

/// Match JavaScript trim and empty-subject sandbox authorization exactly.
#[test]
fn route_matches_javascript_trim_and_empty_subject_sandbox_guards() {
    let empty_user = verified_user_for("");
    let (mut reads, mut database, mut secrets, mut hasher, _) = successful_ports();
    reads.policy = Some(sandbox_policy());
    reads.allowlisted = true;
    let preparation = settle(SupporterManagementService::prepare(
        &empty_user,
        None,
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    assert!(matches!(
        preparation,
        supporter_management::SupporterManagementPreparation::Failed(
            SupporterManagementPreparationFailure::EmptyAuthority
        )
    ));
    assert!(
        !reads
            .calls
            .iter()
            .any(|call| call.starts_with("allowlist:"))
    );

    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, _) = successful_ports();
    reads.policy = Some(sandbox_policy());
    reads.sandbox_raw = Some("\u{0085}true\u{0085}".into());
    reads.allowlisted = false;
    let preparation = settle(SupporterManagementService::prepare(
        &user,
        None,
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    assert!(matches!(
        preparation,
        supporter_management::SupporterManagementPreparation::Failed(
            SupporterManagementPreparationFailure::EmptyAuthority
        )
    ));
    assert!(
        reads
            .calls
            .iter()
            .any(|call| call.starts_with("allowlist:"))
    );

    let (mut reads, mut database, mut secrets, mut hasher, _) = successful_ports();
    reads.policy = Some(sandbox_policy());
    reads.sandbox_raw = Some("\u{FEFF}true\u{FEFF}".into());
    reads.allowlisted = false;
    let preparation = settle(SupporterManagementService::prepare(
        &user,
        None,
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    assert!(matches!(
        preparation,
        supporter_management::SupporterManagementPreparation::Admitted(_)
    ));
    assert!(
        !reads
            .calls
            .iter()
            .any(|call| call.starts_with("allowlist:"))
    );

    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    provider.project = Some("\u{0085}project\u{0085}".into());
    provider.secret = Some("\u{0085}secret\u{0085}".into());
    let mut service = SupporterManagementService::new();
    let _pending = expect_pending(start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    assert!(provider.attempts[0].2.contains("/%C2%85project%C2%85/"));
    assert_eq!(provider.attempts[0].4, "Bearer \u{0085}secret\u{0085}");

    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    provider.project = Some("\u{FEFF}project\u{FEFF}".into());
    provider.secret = Some("\u{FEFF}secret\u{FEFF}".into());
    let mut service = SupporterManagementService::new();
    let _pending = expect_pending(start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    assert!(provider.attempts[0].2.contains("/project/"));
    assert_eq!(provider.attempts[0].4, "Bearer secret");
}

#[test]
fn route_rate_limit_and_uncertainty_never_start_provider() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    database.results.push_back(Ok(denied()));
    let mut service = SupporterManagementService::new();
    let preparation = settle(SupporterManagementService::prepare(
        &user,
        None,
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    let SupporterManagementStart::Complete(completion) =
        service.start_provider(preparation, &mut provider, || WSF_STATUS)
    else {
        panic!("rate limit must be immediate")
    };
    assert_eq!(completion.response.metadata.status, 429);
    assert_eq!(completion.response.metadata.cache_control, "no-store");
    assert_eq!(completion.response.metadata.cdn_cache_control, "no-store");
    assert_eq!(completion.response.metadata.surrogate_control, "no-store");
    assert_eq!(
        completion.response.metadata.content_type,
        "application/json; charset=utf-8"
    );
    assert_eq!(completion.response.metadata.retry_after, Some(45));
    assert_eq!(
        completion.response.metadata.x_robots_tag,
        "noindex, noarchive"
    );
    assert_eq!(
        error(&completion.response),
        Some(SupporterManagementErrorBody::RateLimited)
    );
    assert!(matches!(
        completion.failure,
        Some(SupporterManagementStartFailure::RateLimited {
            principal_kind: SupporterManagementPrincipalKind::Account
        })
    ));
    assert!(provider.attempts.is_empty());

    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    database.commit_error = Some("commit-unknown");
    let preparation = settle(SupporterManagementService::prepare(
        &user,
        None,
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    let SupporterManagementStart::Complete(completion) =
        service.start_provider(preparation, &mut provider, || WSF_STATUS)
    else {
        panic!("uncertain commit must be immediate")
    };
    assert_eq!(completion.response.metadata.status, 500);
    assert_eq!(completion.response.metadata.cache_control, "no-store");
    assert_eq!(completion.response.metadata.cdn_cache_control, "no-store");
    assert_eq!(completion.response.metadata.surrogate_control, "no-store");
    assert_eq!(completion.response.metadata.retry_after, None);
    assert_eq!(
        completion.response.metadata.x_robots_tag,
        "noindex, noarchive"
    );
    assert!(matches!(
        completion.response.envelope,
        SupporterManagementApiEnvelope::ErrorHandler {
            body: SupporterManagementResponseBody::Error(
                SupporterManagementErrorBody::InternalError
            ),
            ..
        }
    ));
    assert!(matches!(
        completion.failure,
        Some(SupporterManagementStartFailure::Preparation(
            SupporterManagementPreparationFailure::Admission(
                SupporterManagementAdmissionError::CommitUnknown { .. }
            )
        ))
    ));
    assert!(provider.attempts.is_empty());

    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    database.results.push_back(Err("account-write-failed"));
    database.rollback_error = Some("rollback-unknown");
    let preparation = settle(SupporterManagementService::prepare(
        &user,
        None,
        SupporterManagementPreparationPorts {
            reads: &mut reads,
            admission: &mut database,
            secrets: &mut secrets,
            hasher: &mut hasher,
        },
    ));
    let SupporterManagementStart::Complete(completion) =
        service.start_provider(preparation, &mut provider, || WSF_STATUS)
    else {
        panic!("uncertain rollback must be immediate")
    };
    assert_eq!(completion.response.metadata.status, 500);
    assert!(matches!(
        completion.failure,
        Some(SupporterManagementStartFailure::Preparation(
            SupporterManagementPreparationFailure::Admission(
                SupporterManagementAdmissionError::RollbackUnknown { .. }
            )
        ))
    ));
    assert!(provider.attempts.is_empty());
}

#[test]
fn provider_delivery_is_one_shot_and_preserves_nullish_url_fallback() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut service = SupporterManagementService::new();
    let pending = expect_pending(start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    let receipt = provider.receipts.remove(0);
    let response = service
        .deliver(
            &pending,
            &receipt,
            SupporterManagementProviderDelivery::<&'static str>::Response { status: 200 },
            || {
                Ok(SupporterManagementProviderBody {
                    url: SupporterManagementProviderField::Nullish,
                    management_url: SupporterManagementProviderField::String(
                        "https://billing.example.invalid/manage".into(),
                    ),
                })
            },
            || WSF_STATUS,
        )
        .expect("valid receipt");
    assert_eq!(response.failure, None);
    assert_eq!(response.response.metadata.status, 200);
    assert_eq!(response.response.metadata.cache_control, "no-store");
    assert_eq!(response.response.metadata.cdn_cache_control, "no-store");
    assert_eq!(response.response.metadata.surrogate_control, "no-store");
    assert_eq!(response.response.metadata.retry_after, None);
    assert_eq!(
        response.response.metadata.x_robots_tag,
        "noindex, noarchive, nofollow"
    );
    let SupporterManagementApiEnvelope::Route { body, .. } = response.response.envelope else {
        panic!("success is route-owned")
    };
    let SupporterManagementResponseBody::Management(value) = body else {
        panic!("expected management body")
    };
    assert_eq!(value.url, "https://billing.example.invalid/manage");
    assert_eq!(value.expires_at, None);
    assert!(value.one_time);
    let read = std::cell::Cell::new(false);
    assert!(matches!(
        service.deliver(
            &pending,
            &receipt,
            SupporterManagementProviderDelivery::<&'static str>::Response { status: 200 },
            || {
                read.set(true);
                Err("must-not-read")
            },
            || WSF_STATUS,
        ),
        Err(SupporterManagementDeliveryError::ReplayedReceipt)
    ));
    assert!(!read.get());
}

#[test]
fn provider_foreign_pending_rejects_body_and_status_sampling() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut owner = SupporterManagementService::new();
    let pending = expect_pending(start_fixture(
        &mut owner,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    let receipt = provider.receipts.remove(0);
    let mut foreign = SupporterManagementService::new();
    let body_read = std::cell::Cell::new(false);
    let status_read = std::cell::Cell::new(false);
    assert!(matches!(
        foreign.deliver(
            &pending,
            &receipt,
            SupporterManagementProviderDelivery::<&'static str>::Response { status: 200 },
            || {
                body_read.set(true);
                Err("must-not-read")
            },
            || {
                status_read.set(true);
                WSF_STATUS
            },
        ),
        Err(SupporterManagementDeliveryError::ForeignPending)
    ));
    assert!(!body_read.get());
    assert!(!status_read.get());
    assert_eq!(owner.pending_requests(), 1);
}

#[test]
fn provider_foreign_receipt_rejects_body_and_status_sampling() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut local = SupporterManagementService::new();
    let pending = expect_pending(start_fixture(
        &mut local,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    let _local_receipt = provider.receipts.remove(0);
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut foreign = SupporterManagementService::new();
    let _foreign_pending = expect_pending(start_fixture(
        &mut foreign,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    let foreign_receipt = provider.receipts.remove(0);
    let body_read = std::cell::Cell::new(false);
    let status_read = std::cell::Cell::new(false);
    assert!(matches!(
        local.deliver(
            &pending,
            &foreign_receipt,
            SupporterManagementProviderDelivery::<&'static str>::Response { status: 200 },
            || {
                body_read.set(true);
                Err("must-not-read")
            },
            || {
                status_read.set(true);
                WSF_STATUS
            },
        ),
        Err(SupporterManagementDeliveryError::ForeignReceipt)
    ));
    assert!(!body_read.get());
    assert!(!status_read.get());
    assert_eq!(local.pending_requests(), 1);
    assert_eq!(foreign.pending_requests(), 1);
}

#[test]
fn provider_pending_and_receipt_identity_match_before_consumption() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut service = SupporterManagementService::new();
    let first = expect_pending(start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    reads.clocks.push_back(15_251);
    let second = expect_pending(start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    let first_receipt = provider.receipts.remove(0);
    let second_receipt = provider.receipts.remove(0);
    let body_read = std::cell::Cell::new(false);
    let status_read = std::cell::Cell::new(false);
    assert!(matches!(
        service.deliver(
            &first,
            &second_receipt,
            SupporterManagementProviderDelivery::<&'static str>::Response { status: 200 },
            || {
                body_read.set(true);
                Err("must-not-read")
            },
            || {
                status_read.set(true);
                WSF_STATUS
            },
        ),
        Err(SupporterManagementDeliveryError::PendingReceiptMismatch)
    ));
    assert!(!body_read.get());
    assert!(!status_read.get());
    assert_eq!(service.pending_requests(), 2);
    service
        .deliver(
            &first,
            &first_receipt,
            SupporterManagementProviderDelivery::<&'static str>::Timeout,
            || Err("must-not-read"),
            || WSF_STATUS,
        )
        .expect("first opaque identity remains pending");
    service
        .deliver(
            &second,
            &second_receipt,
            SupporterManagementProviderDelivery::<&'static str>::Timeout,
            || Err("must-not-read"),
            || WSF_STATUS,
        )
        .expect("second opaque identity remains pending");
    assert_eq!(service.pending_requests(), 0);
}

/// Distinguish definite local refusal from accepted transport uncertainty.
#[test]
fn provider_failures_preserve_custody_evidence_without_replay() {
    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    provider.reject = true;
    let mut service = SupporterManagementService::new();
    let SupporterManagementStart::Complete(completion) = start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ) else {
        panic!("local refusal must complete immediately")
    };
    assert_eq!(completion.response.metadata.status, 500);
    assert!(matches!(
        completion.failure,
        Some(SupporterManagementStartFailure::ProviderRefused(
            "local-refusal"
        ))
    ));
    assert_eq!(service.pending_requests(), 0);

    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut service = SupporterManagementService::new();
    let pending = expect_pending(start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    let receipt = provider.receipts.remove(0);
    let body_read = std::cell::Cell::new(false);
    let completion = service
        .deliver(
            &pending,
            &receipt,
            SupporterManagementProviderDelivery::Transport("transport-unknown"),
            || {
                body_read.set(true);
                Err("must-not-read")
            },
            || WSF_STATUS,
        )
        .expect("owned receipt");
    assert_eq!(completion.response.metadata.status, 500);
    assert_eq!(
        completion.failure,
        Some(SupporterManagementProviderFailure::AcceptedTransport(
            "transport-unknown"
        ))
    );
    assert!(!body_read.get());
    assert!(matches!(
        service.deliver(
            &pending,
            &receipt,
            SupporterManagementProviderDelivery::Timeout,
            || Err::<SupporterManagementProviderBody, _>("must-not-read"),
            || WSF_STATUS,
        ),
        Err(SupporterManagementDeliveryError::ReplayedReceipt)
    ));
}

#[test]
fn provider_status_and_url_validation_use_shared_error_policy() {
    for (status, expected) in [
        (400, SupporterManagementErrorBody::InvalidRequest),
        (401, SupporterManagementErrorBody::Unauthorized),
        (413, SupporterManagementErrorBody::PayloadTooLarge),
        (415, SupporterManagementErrorBody::UnsupportedMediaType),
        (404, SupporterManagementErrorBody::InternalError),
        (503, SupporterManagementErrorBody::InternalError),
    ] {
        let user = verified_user();
        let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
        let mut service = SupporterManagementService::new();
        let pending = expect_pending(start_fixture(
            &mut service,
            &user,
            &mut reads,
            &mut database,
            &mut secrets,
            &mut hasher,
            &mut provider,
        ));
        let receipt = provider.receipts.remove(0);
        let read = std::cell::Cell::new(false);
        let response = service
            .deliver(
                &pending,
                &receipt,
                SupporterManagementProviderDelivery::<&'static str>::Response { status },
                || {
                    read.set(true);
                    Err("must-not-read")
                },
                || WSF_STATUS,
            )
            .expect("valid status receipt");
        assert_eq!(error(&response.response), Some(expected));
        assert_eq!(
            response.failure,
            Some(SupporterManagementProviderFailure::HttpStatus(status))
        );
        assert!(!read.get());
    }

    let user = verified_user();
    let (mut reads, mut database, mut secrets, mut hasher, mut provider) = successful_ports();
    let mut service = SupporterManagementService::new();
    let pending = expect_pending(start_fixture(
        &mut service,
        &user,
        &mut reads,
        &mut database,
        &mut secrets,
        &mut hasher,
        &mut provider,
    ));
    let receipt = provider.receipts.remove(0);
    let response = service
        .deliver(
            &pending,
            &receipt,
            SupporterManagementProviderDelivery::<&'static str>::Response { status: 200 },
            || {
                Ok(SupporterManagementProviderBody {
                    url: SupporterManagementProviderField::String(format!(
                        "https://{}",
                        "x".repeat(4_090)
                    )),
                    management_url: SupporterManagementProviderField::String(
                        "https://ignored.invalid".into(),
                    ),
                })
            },
            || WSF_STATUS,
        )
        .expect("valid receipt");
    assert_eq!(
        error(&response.response),
        Some(SupporterManagementErrorBody::InternalError)
    );
    assert_eq!(
        response.failure,
        Some(SupporterManagementProviderFailure::InvalidUrl)
    );
}

#[test]
fn pre_router_auth_failures_preserve_private_metadata() {
    for (failure, status, expected) in [
        (
            SupporterManagementPreRouterFailure::Rejected {
                www_authenticate: Some("Bearer challenge".into()),
            },
            401,
            SupporterManagementErrorBody::Unauthorized,
        ),
        (
            SupporterManagementPreRouterFailure::Unauthorized,
            401,
            SupporterManagementErrorBody::Unauthorized,
        ),
        (
            SupporterManagementPreRouterFailure::Failed,
            500,
            SupporterManagementErrorBody::InternalError,
        ),
    ] {
        let response = supporter_management_pre_router_failure(failure, WSF_STATUS);
        assert_eq!(response.metadata.status, status);
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(error(&response), Some(expected));
    }
}
