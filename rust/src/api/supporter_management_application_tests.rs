//! Exercise the actual management composition with inert SQL, transaction, and provider ports.

use super::*;
use crate::{
    api::supporter_management::{
        SupporterManagementApiEnvelope, SupporterManagementErrorBody,
        SupporterManagementPreparationFailure, SupporterManagementProviderConfig,
        SupporterManagementProviderField, SupporterManagementProviderRequest,
        SupporterManagementResponseBody,
    },
    http::application_auth::{
        AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
    },
    persistence::{
        supporter_management_admission::{
            SUPPORTER_MANAGEMENT_ACCOUNT_LIMIT, SUPPORTER_MANAGEMENT_ACTION,
            SUPPORTER_MANAGEMENT_IP_LIMIT, SUPPORTER_MANAGEMENT_IP_PURPOSE,
            SupporterManagementAdmissionError, SupporterManagementHmacSecret,
            SupporterManagementPrincipalKind, SupporterManagementWindowParams,
            SupporterManagementWindowResult, UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL,
        },
        supporter_management_read_sql::{
            SupporterManagementPreparedRead, SupporterManagementReadBind,
            SupporterManagementSubscriptionRow,
        },
        supporter_runtime_read::{
            AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement,
            RuntimeSubscription, ScopedRead,
        },
    },
};
use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "auth0|integrated-supporter";
const CUSTOMER_ID: &str = "00000000-0000-4000-8000-000000000042";
const CALLER_IP: &str = "203.0.113.17";
const NOW: i64 = 1_795_780_800_123;
const WSF_STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

type Trace = Arc<Mutex<Vec<String>>>;

/// Record one ordered effect without selecting an asynchronous runtime.
fn record(trace: &Trace, label: impl Into<String>) {
    trace.lock().expect("fixture trace lock").push(label.into());
}

/// Poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture future remained pending"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = &'static str;

    /// Return one cryptographically-validated fixture identity.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(input.method, "POST");
        assert_eq!(input.request_url, "/api/supporter/management");
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(123.0),
            access_token: input.authorization,
        }))
    }

    /// Keep the fixture identity admitted by the application watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!((subject, issued_at_seconds), (SUBJECT, 123.0));
        ready(Ok(false))
    }
}

/// Obtain an unforgeable subject proof through the accepted required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer validated"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: "/api/supporter/management",
    };
    match settle(authorize(AuthMode::Required, input, &mut AuthFixture)) {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("required authentication did not produce a user"),
    }
}

struct Driver {
    trace: Trace,
    subjects: Vec<String>,
    prepared: Vec<SupporterManagementPreparedRead>,
    fail_customer: bool,
}

impl Driver {
    /// Build one source-shaped management read transport.
    fn new(trace: Trace) -> Self {
        Self {
            trace,
            subjects: Vec::new(),
            prepared: Vec::new(),
            fail_customer: false,
        }
    }
}

impl SupporterRuntimeRead for Driver {
    type Error = &'static str;

    /// Read the customer using only the exact verified subject.
    fn customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
        assert_eq!(
            sql,
            crate::persistence::supporter_runtime_read::CUSTOMER_SQL
        );
        record(&self.trace, "read-customer");
        self.subjects.push(subject.into());
        // Exercise one typed driver failure without permitting dependent effects.
        if self.fail_customer {
            return ready(Err("customer-read"));
        }
        ready(Ok(Some(RuntimeCustomer {
            id: CUSTOMER_ID.into(),
            ads_enabled: false,
            generation: 1,
        })))
    }

    /// Return one exact production authority row.
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        assert_eq!(sql, crate::persistence::supporter_runtime_read::POLICY_SQL);
        assert_eq!(
            id,
            crate::persistence::supporter_runtime_read::AUTHORITY_POLICY_ID
        );
        record(&self.trace, "read-policy");
        ready(Ok(Some(AuthorityPolicy {
            generation: 7,
            authority_set: AuthorityJson::Array(vec![AuthorityJson::Object(vec![
                (
                    "environment".into(),
                    AuthorityJson::String("production".into()),
                ),
                (
                    "providerProjectKey".into(),
                    AuthorityJson::String("project-scope".into()),
                ),
                ("runtimeAuthorized".into(), AuthorityJson::Boolean(true)),
            ])]),
        })))
    }

    /// Admit no sandbox scope while recording the canonical switch read.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        record(&self.trace, "read-switch");
        Some("false".into())
    }

    /// Preserve the source allowlist read while denying sandbox authority.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(
            sql,
            crate::persistence::supporter_runtime_read::ALLOWLIST_SQL
        );
        assert_eq!(
            name,
            crate::persistence::supporter_runtime_read::SANDBOX_ALLOWLIST
        );
        assert_eq!(subject, SUBJECT);
        record(&self.trace, "read-allowlist");
        ready(Ok(false))
    }

    /// Reject an unexpected legacy JSON parser call.
    fn parse_serialized_authority(&mut self, _text: &str) -> Option<AuthorityJson> {
        None
    }

    /// Sample the admission clock after subscription selection.
    fn now_millis(&mut self) -> i64 {
        record(&self.trace, "read-clock");
        NOW
    }

    /// Reject projection entitlement work outside this route.
    fn entitlements<'a>(
        &'a mut self,
        _query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send + 'a {
        ready(Err("unexpected-entitlements"))
    }

    /// Reject projection subscription work outside this route.
    fn subscriptions<'a>(
        &'a mut self,
        _query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send + 'a {
        ready(Err("unexpected-runtime-subscriptions"))
    }
}

impl SupporterManagementSubscriptionSqlTransport for Driver {
    /// Retain the exact prepared statement and return one manageable row.
    fn management_subscriptions(
        &mut self,
        read: SupporterManagementPreparedRead,
    ) -> impl Future<Output = Result<Vec<SupporterManagementSubscriptionRow>, Self::Error>> + Send
    {
        record(&self.trace, "read-management-subscriptions");
        self.prepared.push(read);
        ready(Ok(vec![SupporterManagementSubscriptionRow {
            current_period_ends_at_ms: None,
            customer_id: CUSTOMER_ID.into(),
            environment:
                crate::api::supporter_management::SupporterManagementEnvironment::Production,
            lifecycle_state:
                crate::api::supporter_management::SupporterManagementLifecycleState::Active,
            provider_project_key: "project-scope".into(),
            provider_subscription_id: "subscription / actual".into(),
            store: crate::api::supporter_management::SupporterManagementStore::RevenueCatBilling,
        }]))
    }
}

struct Admission {
    trace: Trace,
    windows: Vec<(SupporterManagementPrincipalKind, String)>,
    fail_commit: bool,
}

impl Admission {
    /// Build one inert dual-principal transaction owner.
    fn new(trace: Trace) -> Self {
        Self {
            trace,
            windows: Vec::new(),
            fail_commit: false,
        }
    }
}

impl SupporterManagementAdmissionDatabase for Admission {
    type Error = &'static str;

    /// Begin one held transaction.
    fn begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        record(&self.trace, "admission-begin");
        ready(Ok(()))
    }

    /// Quarantine an unexpected failed begin.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        record(&self.trace, "admission-discard-begin");
        ready(Ok(()))
    }

    /// Admit one exact account or IP window inside the held transaction.
    fn upsert_window<'a>(
        &'a mut self,
        sql: &'static str,
        params: SupporterManagementWindowParams<'a>,
    ) -> impl Future<Output = Result<SupporterManagementWindowResult, Self::Error>> + 'a {
        assert_eq!(sql, UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL);
        assert_eq!(params.action, SUPPORTER_MANAGEMENT_ACTION);
        assert_eq!(params.window_start_millis, NOW - (NOW % 60_000));
        let expected_limit = match params.principal_kind {
            SupporterManagementPrincipalKind::Account => SUPPORTER_MANAGEMENT_ACCOUNT_LIMIT,
            SupporterManagementPrincipalKind::Ip => SUPPORTER_MANAGEMENT_IP_LIMIT,
        };
        assert_eq!(params.limit, expected_limit);
        record(
            &self.trace,
            format!("admission-upsert-{}", params.principal_kind.as_str()),
        );
        self.windows
            .push((params.principal_kind, params.principal_key.into()));
        ready(Ok(SupporterManagementWindowResult {
            affected_rows: 1,
            returned_count: Some(1),
        }))
    }

    /// Commit both admitted principals before provider configuration can be read.
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        record(&self.trace, "admission-commit");
        // Preserve uncertain commit evidence for the no-provider failure case.
        if self.fail_commit {
            return ready(Err("commit-unknown"));
        }
        ready(Ok(()))
    }

    /// Quarantine a transaction whose commit result is unknown.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        record(&self.trace, "admission-discard-commit");
        ready(Ok(()))
    }

    /// Roll back one certain pre-commit terminal.
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        record(&self.trace, "admission-rollback");
        ready(Ok(()))
    }

    /// Quarantine a transaction whose rollback result is unknown.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        record(&self.trace, "admission-discard-rollback");
        ready(Ok(()))
    }
}

struct Secrets;

impl SupporterManagementIpSecretSource for Secrets {
    /// Return the configured primary IP pseudonymization secret.
    fn supporter_action_hmac_secret(&mut self) -> Option<String> {
        Some("fixture-hmac-secret".into())
    }

    /// Leave the source fallback unused.
    fn auth0_server_secret(&mut self) -> Option<String> {
        None
    }
}

struct Hasher {
    trace: Trace,
    messages: Vec<String>,
}

impl SupporterManagementIpHasher for Hasher {
    type Error = &'static str;

    /// Retain only non-secret input evidence and return one exact lowercase digest.
    fn hmac_sha256_hex(
        &mut self,
        secret: &SupporterManagementHmacSecret,
        message: &str,
    ) -> Result<String, Self::Error> {
        assert_eq!(secret.expose_to_hasher(), "fixture-hmac-secret");
        record(&self.trace, "admission-hash-ip");
        self.messages.push(message.into());
        Ok("a".repeat(64))
    }
}

#[derive(Default)]
struct ProviderAttempt {
    method: String,
    accept: String,
    url: String,
    timeout_ms: u32,
    authorization: String,
}

struct Provider {
    trace: Trace,
    attempts: Vec<ProviderAttempt>,
    receipts: Vec<SupporterManagementProviderReceipt>,
}

impl Provider {
    /// Build one inert provider custody boundary.
    fn new(trace: Trace) -> Self {
        Self {
            trace,
            attempts: Vec::new(),
            receipts: Vec::new(),
        }
    }
}

impl SupporterManagementProviderConfig for Provider {
    /// Read provider project configuration only after committed admission.
    fn project_id(&mut self) -> Option<String> {
        record(&self.trace, "provider-project-config");
        Some(" project / actual ".into())
    }

    /// Read provider authorization only after committed admission.
    fn secret_api_key(&mut self) -> Option<String> {
        record(&self.trace, "provider-secret-config");
        Some(" provider-secret ".into())
    }
}

impl SupporterManagementProviderPort for Provider {
    type Error = &'static str;

    /// Retain the admitted request and opaque receipt before accepting custody.
    fn start_management_url(
        &mut self,
        request: SupporterManagementProviderRequest,
        receipt: SupporterManagementProviderReceipt,
    ) -> Result<(), Self::Error> {
        record(&self.trace, "provider-start");
        self.attempts.push(ProviderAttempt {
            method: request.method().into(),
            accept: request.accept().into(),
            url: request.url().into(),
            timeout_ms: request.timeout_ms(),
            authorization: request.authorization().expose_to_transport().into(),
        });
        self.receipts.push(receipt);
        Ok(())
    }
}

/// Build the six concrete effect owners used by one application call.
fn fixture() -> (Trace, Driver, Admission, Secrets, Hasher, Provider) {
    let trace = Arc::new(Mutex::new(Vec::new()));
    (
        trace.clone(),
        Driver::new(trace.clone()),
        Admission::new(trace.clone()),
        Secrets,
        Hasher {
            trace: trace.clone(),
            messages: Vec::new(),
        },
        Provider::new(trace),
    )
}

/// Compose exact authenticated reads, committed admission, provider custody, and source wire.
#[test]
fn actual_route_composition_retains_provider_operation_until_delivery() {
    let user = authorized_user();
    let (trace, mut driver, mut admission, mut secrets, mut hasher, mut provider) = fixture();
    let mut application = SupporterManagementApplication::new();
    let start = settle(application.start(
        &user,
        CALLER_IP,
        SupporterManagementApplicationPorts {
            transport: &mut driver,
            admission: &mut admission,
            secrets: &mut secrets,
            hasher: &mut hasher,
            provider: &mut provider,
        },
        || WSF_STATUS,
    ));
    let SupporterManagementStart::Pending(pending) = start else {
        panic!("successful composition did not retain a provider operation");
    };
    assert_eq!(pending.request_id(), 1);
    assert_eq!(application.pending_requests(), 1);
    assert_eq!(driver.subjects, [SUBJECT]);
    assert_eq!(
        hasher.messages,
        [format!("{SUPPORTER_MANAGEMENT_IP_PURPOSE}{CALLER_IP}")]
    );
    assert_eq!(admission.windows.len(), 2);
    assert_eq!(
        admission.windows[0].0,
        SupporterManagementPrincipalKind::Account
    );
    assert_eq!(admission.windows[0].1, CUSTOMER_ID);
    assert_eq!(admission.windows[1].0, SupporterManagementPrincipalKind::Ip);
    assert_eq!(admission.windows[1].1, format!("v1:{}", "a".repeat(64)));
    assert_eq!(driver.prepared.len(), 1);
    assert_eq!(
        driver.prepared[0].binds,
        [
            SupporterManagementReadBind::Text("production".into()),
            SupporterManagementReadBind::Text("project-scope".into()),
            SupporterManagementReadBind::Text(CUSTOMER_ID.into()),
            SupporterManagementReadBind::Text("active".into()),
            SupporterManagementReadBind::Text("billing-issue".into()),
            SupporterManagementReadBind::Text("cancelled-active".into()),
            SupporterManagementReadBind::Text("grace".into()),
            SupporterManagementReadBind::Text("rc_billing".into()),
        ]
    );
    assert_eq!(provider.attempts.len(), 1);
    assert_eq!(provider.attempts[0].method, "GET");
    assert_eq!(provider.attempts[0].accept, "application/json");
    assert_eq!(provider.attempts[0].timeout_ms, 10_000);
    assert_eq!(
        provider.attempts[0].url,
        "https://api.revenuecat.com/v2/projects/project%20%2F%20actual/subscriptions/subscription%20%2F%20actual/authenticated_management_url"
    );
    assert_eq!(provider.attempts[0].authorization, "Bearer provider-secret");
    assert_eq!(
        *trace.lock().expect("fixture trace lock"),
        [
            "read-customer",
            "read-policy",
            "read-switch",
            "read-allowlist",
            "read-management-subscriptions",
            "read-clock",
            "admission-begin",
            "admission-upsert-account",
            "admission-hash-ip",
            "admission-upsert-ip",
            "admission-commit",
            "provider-project-config",
            "provider-secret-config",
            "provider-start",
        ]
    );
    let receipt = provider.receipts.remove(0);
    let completion = application
        .deliver(
            &pending,
            &receipt,
            SupporterManagementProviderDelivery::<&'static str>::Response { status: 200 },
            || {
                Ok(SupporterManagementProviderBody {
                    url: SupporterManagementProviderField::String(
                        "https://billing.example.invalid/one-time".into(),
                    ),
                    management_url: SupporterManagementProviderField::Nullish,
                })
            },
            || WSF_STATUS,
        )
        .expect("retained provider receipt");
    assert_eq!(application.pending_requests(), 0);
    assert!(completion.failure.is_none());
    assert_eq!(completion.response.metadata.status, 200);
    assert_eq!(completion.response.metadata.cache_control, "no-store");
    assert_eq!(
        completion.response.metadata.x_robots_tag,
        "noindex, noarchive, nofollow"
    );
    let SupporterManagementApiEnvelope::Route { body, .. } = completion.response.envelope else {
        panic!("management success was not route-owned");
    };
    let SupporterManagementResponseBody::Management(result) = body else {
        panic!("management success did not preserve the source wire");
    };
    assert_eq!(result.url, "https://billing.example.invalid/one-time");
    assert_eq!(result.expires_at, None);
    assert!(result.one_time);
}

/// Keep same-application pending identities paired with their exact provider receipts.
#[test]
fn application_rejects_mismatched_opaque_identity_without_consumption() {
    let user = authorized_user();
    let (_trace, mut driver, mut admission, mut secrets, mut hasher, mut provider) = fixture();
    let mut application = SupporterManagementApplication::new();
    let first = settle(application.start(
        &user,
        CALLER_IP,
        SupporterManagementApplicationPorts {
            transport: &mut driver,
            admission: &mut admission,
            secrets: &mut secrets,
            hasher: &mut hasher,
            provider: &mut provider,
        },
        || WSF_STATUS,
    ));
    let SupporterManagementStart::Pending(first) = first else {
        panic!("first provider operation did not remain pending")
    };
    let second = settle(application.start(
        &user,
        CALLER_IP,
        SupporterManagementApplicationPorts {
            transport: &mut driver,
            admission: &mut admission,
            secrets: &mut secrets,
            hasher: &mut hasher,
            provider: &mut provider,
        },
        || WSF_STATUS,
    ));
    let SupporterManagementStart::Pending(second) = second else {
        panic!("second provider operation did not remain pending")
    };
    let first_receipt = provider.receipts.remove(0);
    let second_receipt = provider.receipts.remove(0);
    let body_read = std::cell::Cell::new(false);
    let status_read = std::cell::Cell::new(false);
    assert!(matches!(
        application.deliver(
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
    assert_eq!(application.pending_requests(), 2);
    application
        .deliver(
            &first,
            &first_receipt,
            SupporterManagementProviderDelivery::<&'static str>::Timeout,
            || Err("must-not-read"),
            || WSF_STATUS,
        )
        .expect("first opaque identity remains pending");
    application
        .deliver(
            &second,
            &second_receipt,
            SupporterManagementProviderDelivery::<&'static str>::Timeout,
            || Err("must-not-read"),
            || WSF_STATUS,
        )
        .expect("second opaque identity remains pending");
    assert_eq!(application.pending_requests(), 0);
}

/// Keep a concrete SQL driver failure typed and stop before admission or provider work.
#[test]
fn concrete_read_failure_preserves_typed_failure_and_source_error_wire() {
    let user = authorized_user();
    let (trace, mut driver, mut admission, mut secrets, mut hasher, mut provider) = fixture();
    driver.fail_customer = true;
    let mut application = SupporterManagementApplication::new();
    let start = settle(application.start(
        &user,
        CALLER_IP,
        SupporterManagementApplicationPorts {
            transport: &mut driver,
            admission: &mut admission,
            secrets: &mut secrets,
            hasher: &mut hasher,
            provider: &mut provider,
        },
        || WSF_STATUS,
    ));
    let SupporterManagementStart::Complete(completion) = start else {
        panic!("failed SQL read became a provider operation");
    };
    assert!(matches!(
        completion.failure,
        Some(SupporterManagementStartFailure::Preparation(
            SupporterManagementPreparationFailure::CustomerRead(
                SupporterManagementReadSqlError::Driver("customer-read")
            )
        ))
    ));
    assert_eq!(completion.response.metadata.status, 500);
    assert_eq!(completion.response.metadata.cache_control, "no-store");
    let SupporterManagementApiEnvelope::ErrorHandler { body, .. } = completion.response.envelope
    else {
        panic!("pre-provider failure did not use the shared error boundary");
    };
    assert!(matches!(
        body,
        SupporterManagementResponseBody::Error(SupporterManagementErrorBody::InternalError)
    ));
    assert_eq!(application.pending_requests(), 0);
    assert!(provider.attempts.is_empty());
    assert_eq!(
        *trace.lock().expect("fixture trace lock"),
        ["read-customer"]
    );
}

/// Refuse provider configuration and custody while durable commit state is unknown.
#[test]
fn provider_never_starts_before_durable_admission_commit() {
    let user = authorized_user();
    let (trace, mut driver, mut admission, mut secrets, mut hasher, mut provider) = fixture();
    admission.fail_commit = true;
    let mut application = SupporterManagementApplication::new();
    let start = settle(application.start(
        &user,
        CALLER_IP,
        SupporterManagementApplicationPorts {
            transport: &mut driver,
            admission: &mut admission,
            secrets: &mut secrets,
            hasher: &mut hasher,
            provider: &mut provider,
        },
        || WSF_STATUS,
    ));
    let SupporterManagementStart::Complete(completion) = start else {
        panic!("unknown commit state reached provider custody");
    };
    assert!(matches!(
        completion.failure,
        Some(SupporterManagementStartFailure::Preparation(
            SupporterManagementPreparationFailure::Admission(
                SupporterManagementAdmissionError::CommitUnknown {
                    source: "commit-unknown",
                    discard_failure: None
                }
            )
        ))
    ));
    assert_eq!(completion.response.metadata.status, 500);
    assert_eq!(application.pending_requests(), 0);
    assert!(provider.attempts.is_empty());
    assert!(provider.receipts.is_empty());
    let effects = trace.lock().expect("fixture trace lock");
    assert_eq!(
        effects.last().map(String::as_str),
        Some("admission-discard-commit")
    );
    assert!(!effects.iter().any(|effect| effect.starts_with("provider-")));
}
