//! Authenticated Supporter billing-management orchestration.

use std::{
    collections::HashSet,
    fmt,
    future::Future,
    sync::{Arc, Weak},
};

use crate::{
    contract::WsfStatus,
    http::application_auth::AuthorizedUser,
    persistence::supporter_management_admission::{
        SupporterManagementAdmissionDatabase, SupporterManagementAdmissionError,
        SupporterManagementIpHasher, SupporterManagementIpSecretSource,
        SupporterManagementPrincipalKind, admit_supporter_management,
    },
};

// reuse the canonical generated contract across all supporter routes
pub use crate::contract::generated_supporter;

pub use generated_supporter::SupporterManagementResult;

/// Preserve the fixed RevenueCat v2 origin.
pub const REVENUECAT_MANAGEMENT_ORIGIN: &str = "https://api.revenuecat.com";

/// Preserve the provider request deadline.
pub const REVENUECAT_MANAGEMENT_TIMEOUT_MS: u32 = 10_000;

/// Identify one database-authorized provider environment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementEnvironment {
    Production,
    Sandbox,
}

/// Retain invalid policy entries without letting them become scopes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementAuthorityEnvironment {
    Production,
    Sandbox,
    Invalid,
}

/// Carry one raw-typed authority entry after database JSON projection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementAuthorityEntry {
    pub environment: SupporterManagementAuthorityEnvironment,
    pub provider_project_key: Option<String>,
    pub runtime_authorized: bool,
}

/// Distinguish malformed authority JSON from one valid entry collection.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupporterManagementAuthoritySet {
    Invalid,
    Entries(Vec<SupporterManagementAuthorityEntry>),
}

/// Carry the singleton authority policy fields used by this action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementAuthorityPolicy {
    pub authority_set: SupporterManagementAuthoritySet,
}

/// Carry one permitted authority scope in stored source order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementAuthorityScope {
    pub environment: SupporterManagementEnvironment,
    pub provider_project_key: String,
}

/// Identify the lifecycle states in the source database predicate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementLifecycleState {
    Active,
    BillingIssue,
    CancelledActive,
    Grace,
}

/// Require the existing RevenueCat Billing store.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementStore {
    RevenueCatBilling,
}

/// Bind exact subscription filtering and database ordering to one read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementSubscriptionQuery {
    pub customer_id: String,
    pub scopes: Vec<SupporterManagementAuthorityScope>,
    pub lifecycle_states: [SupporterManagementLifecycleState; 4],
    pub store: SupporterManagementStore,
    pub current_period_ends_at_desc_with_database_null_order: bool,
}

/// Carry one row in the order returned by the exact database query.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementSubscription {
    pub current_period_ends_at_ms: Option<i64>,
    pub provider_subscription_id: String,
}

/// Supply database reads and clocks without selecting a runtime or ORM.
pub trait SupporterManagementReadPort {
    type Error: 'static;

    /// Find the billing customer mapped to the verified subject.
    fn find_customer_id<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + 'a;

    /// Read the singleton runtime-authority policy.
    fn find_authority_policy(
        &mut self,
    ) -> impl Future<Output = Result<Option<SupporterManagementAuthorityPolicy>, Self::Error>> + '_;

    /// Return the raw environment switch used by the current source.
    fn sandbox_runtime_enabled_value(&mut self) -> Option<String>;

    /// Read the subject-specific sandbox allowlist only when the switch is off.
    fn sandbox_allowlisted<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + 'a;

    /// Execute the exact scoped and ordered subscription read.
    fn find_subscriptions<'a>(
        &'a mut self,
        query: &'a SupporterManagementSubscriptionQuery,
    ) -> impl Future<Output = Result<Vec<SupporterManagementSubscription>, Self::Error>> + 'a;

    /// Sample a fresh JavaScript-compatible wall clock value.
    fn now_millis(&mut self) -> i64;
}

/// Carry only provider configuration that the source reads after admission.
pub trait SupporterManagementProviderConfig {
    /// Return the untrusted raw project identifier environment value.
    fn project_id(&mut self) -> Option<String>;

    /// Return the untrusted raw secret environment value.
    fn secret_api_key(&mut self) -> Option<String>;
}

/// Hold one required secret while redacting every diagnostic formatter.
pub struct SupporterManagementBearer(String);

impl SupporterManagementBearer {
    /// Expose the bearer value only at the selected transport boundary.
    pub fn expose_to_transport(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SupporterManagementBearer {
    /// Redact the complete provider credential.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SupporterManagementBearer([redacted])")
    }
}

/// Carry one exact RevenueCat management request.
pub struct SupporterManagementProviderRequest {
    url: String,
    authorization: SupporterManagementBearer,
}

impl SupporterManagementProviderRequest {
    /// Return the exact provider request method.
    pub const fn method(&self) -> &'static str {
        "GET"
    }

    /// Return the requested provider response media type.
    pub const fn accept(&self) -> &'static str {
        "application/json"
    }

    /// Return the fixed provider timeout.
    pub const fn timeout_ms(&self) -> u32 {
        REVENUECAT_MANAGEMENT_TIMEOUT_MS
    }

    /// Expose the already-encoded URL to the transport.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Expose the opaque authorization only to the transport.
    pub fn authorization(&self) -> &SupporterManagementBearer {
        &self.authorization
    }
}

impl fmt::Debug for SupporterManagementProviderRequest {
    /// Keep the URL while redacting provider authorization.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SupporterManagementProviderRequest")
            .field("method", &self.method())
            .field("url", &self.url)
            .field("accept", &self.accept())
            .field("authorization", &self.authorization)
            .field("timeout_ms", &self.timeout_ms())
            .finish()
    }
}

/// Transfer one opaque request identity to the provider runtime.
pub struct SupporterManagementProviderReceipt {
    owner: Weak<()>,
    request_id: u64,
}

impl fmt::Debug for SupporterManagementProviderReceipt {
    /// Hide the request generation from diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SupporterManagementProviderReceipt")
            .finish()
    }
}

/// Supply synchronous custody transfer to the caller-selected HTTP runtime.
pub trait SupporterManagementProviderPort: SupporterManagementProviderConfig {
    type Error: 'static;

    /// Copy or retain the request and own its receipt before success returns.
    ///
    /// `Ok(())` means the physical attempt was accepted and its timeout remains active through
    /// response JSON consumption. The runtime delivers `Response` only after it has staged the
    /// decoded fields, or `Timeout` if the same deadline fires first. `Err` is a definite local
    /// refusal with no physical handoff. An uncertain accepted outcome stays on the receipt path.
    fn start_management_url(
        &mut self,
        request: SupporterManagementProviderRequest,
        receipt: SupporterManagementProviderReceipt,
    ) -> Result<(), Self::Error>;
}

/// Preserve JSON nullish-coalescing without accepting other field types.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupporterManagementProviderField {
    Nullish,
    String(String),
    Other,
}

/// Carry only the provider fields used by `url ?? management_url`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementProviderBody {
    pub url: SupporterManagementProviderField,
    pub management_url: SupporterManagementProviderField,
}

/// Name one deferred provider terminal without starting a retry.
#[derive(Debug, Eq, PartialEq)]
pub enum SupporterManagementProviderDelivery<E> {
    Transport(E),
    Timeout,
    /// Carry a terminal status after any required JSON body has been staged.
    Response {
        status: u16,
    },
}

/// Reject a deferred event before its body closure is invoked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementDeliveryError {
    ForeignPending,
    ForeignReceipt,
    PendingReceiptMismatch,
    ReplayedReceipt,
}

/// Confirm that one physical provider attempt is externally pending.
#[must_use = "the provider receipt must be delivered exactly once"]
pub struct SupporterManagementPending {
    owner: Weak<()>,
    request_id: u64,
}

impl SupporterManagementPending {
    /// Expose a telemetry-only request identity.
    pub const fn request_id(&self) -> u64 {
        self.request_id
    }
}

impl fmt::Debug for SupporterManagementPending {
    /// Hide the request generation and owner identity from diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SupporterManagementPending")
            .finish()
    }
}

/// Fixed public management errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementErrorBody {
    InvalidRequest,
    InternalError,
    PayloadTooLarge,
    RateLimited,
    Unauthorized,
    UnsupportedMediaType,
}

impl SupporterManagementErrorBody {
    /// Return the exact public error value.
    pub const fn value(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::InternalError => "internal_error",
            Self::PayloadTooLarge => "payload_too_large",
            Self::RateLimited => "rate_limited",
            Self::Unauthorized => "unauthorized",
            Self::UnsupportedMediaType => "unsupported_media_type",
        }
    }
}

/// Preserve route and shared-error-handler envelope ordering.
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterManagementApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: SupporterManagementResponseBody,
    },
    ErrorHandler {
        body: SupporterManagementResponseBody,
        wsf_status: WsfStatus,
    },
}

/// Carry either the one-time URL or one fixed public error.
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterManagementResponseBody {
    Management(SupporterManagementResult),
    Error(SupporterManagementErrorBody),
}

/// Bind private response metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterManagementResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub retry_after: Option<u32>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
}

/// Return a completed route response or one externally pending provider attempt.
#[derive(Clone, Debug, PartialEq)]
pub struct SupporterManagementResponse {
    pub envelope: SupporterManagementApiEnvelope,
    pub metadata: SupporterManagementResponseMetadata,
}

/// Couple the public response to optional typed internal evidence.
#[derive(Debug)]
pub struct SupporterManagementCompletion<F> {
    pub response: SupporterManagementResponse,
    pub failure: Option<F>,
}

/// Preserve pre-provider failures without changing their public envelope.
#[derive(Debug)]
pub enum SupporterManagementStartFailure<F, P> {
    Preparation(F),
    RateLimited {
        principal_kind: SupporterManagementPrincipalKind,
    },
    MissingProjectId,
    MissingSecretApiKey,
    RequestIdentityExhausted,
    ProviderRefused(P),
}

/// Preserve accepted provider terminal evidence for reconciliation.
#[derive(Debug, Eq, PartialEq)]
pub enum SupporterManagementProviderFailure<E> {
    AcceptedTransport(E),
    Timeout,
    HttpStatus(u16),
    Body(E),
    InvalidBody,
    InvalidUrl,
}

/// Distinguish an immediate completion from accepted external provider custody.
#[derive(Debug)]
pub enum SupporterManagementStart<F> {
    Pending(SupporterManagementPending),
    Complete(SupporterManagementCompletion<F>),
}

/// Common required-auth failures before the supporter router.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupporterManagementPreRouterFailure {
    Rejected { www_authenticate: Option<String> },
    Unauthorized,
    Failed,
}

/// Coordinate one-shot provider requests after exact source-owned reads and admission.
pub struct SupporterManagementService {
    owner: Arc<()>,
    next_request_id: u64,
    active: HashSet<u64>,
}

/// Borrow only the effect owners needed during asynchronous preparation.
pub struct SupporterManagementPreparationPorts<'a, R, D, S, H> {
    pub reads: &'a mut R,
    pub admission: &'a mut D,
    pub secrets: &'a mut S,
    pub hasher: &'a mut H,
}

/// Seal one committed admission so callers cannot mint or replay provider authority.
#[derive(Eq, PartialEq)]
pub struct SupporterManagementAdmitted {
    provider_subscription_id: String,
}

impl fmt::Debug for SupporterManagementAdmitted {
    /// Hide the provider subscription identifier while retaining proof shape.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SupporterManagementAdmitted")
            .finish()
    }
}

/// Retain one local preparation failure for diagnostics and reconciliation.
#[derive(Debug, Eq, PartialEq)]
pub enum SupporterManagementPreparationFailure<R, D, H> {
    CustomerRead(R),
    MissingCustomer,
    AuthorityRead(R),
    MissingAuthorityPolicy,
    SandboxAllowlistRead(R),
    InvalidAuthoritySet,
    EmptyAuthority,
    SubscriptionRead(R),
    NoManageableSubscription,
    Admission(SupporterManagementAdmissionError<D, H>),
}

/// Retain the exact outcome of reads and durable admission without sampling response state.
#[derive(Debug, Eq, PartialEq)]
pub enum SupporterManagementPreparation<R, D, H> {
    Admitted(SupporterManagementAdmitted),
    RateLimited {
        principal_kind: SupporterManagementPrincipalKind,
        retry_after_seconds: u8,
    },
    Failed(SupporterManagementPreparationFailure<R, D, H>),
}

impl SupporterManagementService {
    /// Construct one empty management service.
    pub fn new() -> Self {
        Self {
            owner: Arc::new(()),
            next_request_id: 0,
            active: HashSet::new(),
        }
    }

    /// Return the number of accepted provider calls still awaiting delivery.
    pub fn pending_requests(&self) -> usize {
        self.active.len()
    }

    /// Execute exact reads and durable admission without borrowing a shared provider actor.
    pub async fn prepare<R, D, S, H>(
        user: &AuthorizedUser<'_>,
        caller_ip: Option<&str>,
        ports: SupporterManagementPreparationPorts<'_, R, D, S, H>,
    ) -> SupporterManagementPreparation<R::Error, D::Error, H::Error>
    where
        R: SupporterManagementReadPort,
        D: SupporterManagementAdmissionDatabase,
        S: SupporterManagementIpSecretSource,
        H: SupporterManagementIpHasher,
    {
        // only the verified subject reaches the customer lookup
        let customer_id = match ports.reads.find_customer_id(user.subject()).await {
            Ok(Some(value)) => value,
            Ok(None) => {
                return SupporterManagementPreparation::Failed(
                    SupporterManagementPreparationFailure::MissingCustomer,
                );
            }
            Err(source) => {
                return SupporterManagementPreparation::Failed(
                    SupporterManagementPreparationFailure::CustomerRead(source),
                );
            }
        };
        // a missing authority policy exposes no runtime scope
        let policy = match ports.reads.find_authority_policy().await {
            Ok(Some(value)) => value,
            Ok(None) => {
                return SupporterManagementPreparation::Failed(
                    SupporterManagementPreparationFailure::MissingAuthorityPolicy,
                );
            }
            Err(source) => {
                return SupporterManagementPreparation::Failed(
                    SupporterManagementPreparationFailure::AuthorityRead(source),
                );
            }
        };
        let sandbox_enabled = raw_enabled(ports.reads.sandbox_runtime_enabled_value().as_deref());
        // the source checks the allowlist whenever its global sandbox switch is off
        let sandbox_allowed = if sandbox_enabled {
            true
        } else if user.subject().is_empty() {
            // the source subject guard skips its allowlist read for an empty verified string
            false
        } else {
            match ports.reads.sandbox_allowlisted(user.subject()).await {
                Ok(value) => value,
                Err(source) => {
                    return SupporterManagementPreparation::Failed(
                        SupporterManagementPreparationFailure::SandboxAllowlistRead(source),
                    );
                }
            }
        };
        let scopes = match policy.authority_set {
            SupporterManagementAuthoritySet::Invalid => {
                return SupporterManagementPreparation::Failed(
                    SupporterManagementPreparationFailure::InvalidAuthoritySet,
                );
            }
            SupporterManagementAuthoritySet::Entries(entries) => {
                authority_scopes(entries, sandbox_allowed)
            }
        };
        // empty runtime authority stops before subscription work
        if scopes.is_empty() {
            return SupporterManagementPreparation::Failed(
                SupporterManagementPreparationFailure::EmptyAuthority,
            );
        }
        let query = SupporterManagementSubscriptionQuery {
            customer_id: customer_id.clone(),
            scopes,
            lifecycle_states: [
                SupporterManagementLifecycleState::Active,
                SupporterManagementLifecycleState::BillingIssue,
                SupporterManagementLifecycleState::CancelledActive,
                SupporterManagementLifecycleState::Grace,
            ],
            store: SupporterManagementStore::RevenueCatBilling,
            current_period_ends_at_desc_with_database_null_order: true,
        };
        let subscriptions = match ports.reads.find_subscriptions(&query).await {
            Ok(value) => value,
            Err(source) => {
                return SupporterManagementPreparation::Failed(
                    SupporterManagementPreparationFailure::SubscriptionRead(source),
                );
            }
        };
        let mut selected = None;
        // preserve database row order and sample a new clock only for dated rows
        for subscription in subscriptions {
            let current = subscription.current_period_ends_at_ms;
            // null periods are source-manageable without reading the clock
            if current.is_none_or(|ends_at| ends_at > ports.reads.now_millis()) {
                selected = Some(subscription.provider_subscription_id);
                break;
            }
        }
        let Some(subscription_id) = selected else {
            return SupporterManagementPreparation::Failed(
                SupporterManagementPreparationFailure::NoManageableSubscription,
            );
        };
        let admission_now_ms = ports.reads.now_millis();
        let ip = caller_ip.unwrap_or("unknown");
        let admitted = admit_supporter_management(
            ports.admission,
            ports.secrets,
            ports.hasher,
            &customer_id,
            ip,
            admission_now_ms,
        )
        .await;
        // provider work requires a committed dual-principal admission
        match admitted {
            Ok(_) => SupporterManagementPreparation::Admitted(SupporterManagementAdmitted {
                provider_subscription_id: subscription_id,
            }),
            Err(SupporterManagementAdmissionError::RateLimited {
                principal_kind,
                retry_after_seconds,
            }) => SupporterManagementPreparation::RateLimited {
                principal_kind,
                retry_after_seconds,
            },
            Err(source) => SupporterManagementPreparation::Failed(
                SupporterManagementPreparationFailure::Admission(source),
            ),
        }
    }

    /// Read provider configuration and synchronously transfer one admitted request.
    pub fn start_provider<R, D, H, P, Status>(
        &mut self,
        preparation: SupporterManagementPreparation<R, D, H>,
        provider: &mut P,
        status: Status,
    ) -> SupporterManagementStart<
        SupporterManagementStartFailure<SupporterManagementPreparationFailure<R, D, H>, P::Error>,
    >
    where
        P: SupporterManagementProviderPort,
        Status: FnOnce() -> WsfStatus,
    {
        let subscription_id = match preparation {
            SupporterManagementPreparation::Admitted(proof) => proof.provider_subscription_id,
            SupporterManagementPreparation::RateLimited {
                principal_kind,
                retry_after_seconds,
            } => {
                return SupporterManagementStart::Complete(SupporterManagementCompletion {
                    response: rate_limited(status(), retry_after_seconds),
                    failure: Some(SupporterManagementStartFailure::RateLimited { principal_kind }),
                });
            }
            SupporterManagementPreparation::Failed(source) => {
                return SupporterManagementStart::Complete(SupporterManagementCompletion {
                    response: failure(status()),
                    failure: Some(SupporterManagementStartFailure::Preparation(source)),
                });
            }
        };
        // source configuration is intentionally read only after durable admission
        let Some(project_id) = required_value(provider.project_id()) else {
            return SupporterManagementStart::Complete(SupporterManagementCompletion {
                response: failure(status()),
                failure: Some(SupporterManagementStartFailure::MissingProjectId),
            });
        };
        let Some(secret) = required_value(provider.secret_api_key()) else {
            return SupporterManagementStart::Complete(SupporterManagementCompletion {
                response: failure(status()),
                failure: Some(SupporterManagementStartFailure::MissingSecretApiKey),
            });
        };
        let Some(request_id) = self.next_request_id.checked_add(1) else {
            return SupporterManagementStart::Complete(SupporterManagementCompletion {
                response: failure(status()),
                failure: Some(SupporterManagementStartFailure::RequestIdentityExhausted),
            });
        };
        self.next_request_id = request_id;
        let request = SupporterManagementProviderRequest {
            url: management_url(&project_id, &subscription_id),
            authorization: SupporterManagementBearer(format!("Bearer {secret}")),
        };
        let receipt = SupporterManagementProviderReceipt {
            owner: Arc::downgrade(&self.owner),
            request_id,
        };
        self.active.insert(request_id);
        // a definite local refusal is terminal and never retried
        if let Err(source) = provider.start_management_url(request, receipt) {
            self.active.remove(&request_id);
            return SupporterManagementStart::Complete(SupporterManagementCompletion {
                response: failure(status()),
                failure: Some(SupporterManagementStartFailure::ProviderRefused(source)),
            });
        }
        SupporterManagementStart::Pending(SupporterManagementPending {
            owner: Arc::downgrade(&self.owner),
            request_id,
        })
    }

    /// Validate one pending token and provider receipt without consuming either owner.
    pub fn validate_delivery(
        &self,
        pending: &SupporterManagementPending,
        receipt: &SupporterManagementProviderReceipt,
    ) -> Result<(), SupporterManagementDeliveryError> {
        // a pending token from another service cannot identify local active state
        if !pending.owner.ptr_eq(&Arc::downgrade(&self.owner)) {
            return Err(SupporterManagementDeliveryError::ForeignPending);
        }
        // a foreign service never inspects deferred provider state
        if !receipt.owner.ptr_eq(&Arc::downgrade(&self.owner)) {
            return Err(SupporterManagementDeliveryError::ForeignReceipt);
        }
        // a same-service receipt must identify the exact outer pending operation
        if pending.request_id != receipt.request_id {
            return Err(SupporterManagementDeliveryError::PendingReceiptMismatch);
        }
        // an already-consumed generation cannot regain provider authority
        if !self.active.contains(&pending.request_id) {
            return Err(SupporterManagementDeliveryError::ReplayedReceipt);
        }
        Ok(())
    }

    /// Finish one exact pending provider receipt without replay or pre-admission body access.
    pub fn deliver<E, Body, Status>(
        &mut self,
        pending: &SupporterManagementPending,
        receipt: &SupporterManagementProviderReceipt,
        delivery: SupporterManagementProviderDelivery<E>,
        body: Body,
        status: Status,
    ) -> Result<
        SupporterManagementCompletion<SupporterManagementProviderFailure<E>>,
        SupporterManagementDeliveryError,
    >
    where
        Body: FnOnce() -> Result<SupporterManagementProviderBody, E>,
        Status: FnOnce() -> WsfStatus,
    {
        self.validate_delivery(pending, receipt)?;
        // consume the validated generation before any external closure can reenter
        let removed = self.active.remove(&pending.request_id);
        debug_assert!(
            removed,
            "validated management generation must remain active"
        );
        let response = match delivery {
            SupporterManagementProviderDelivery::Response {
                status: response_status,
            } if (200..300).contains(&response_status) => match body() {
                Ok(value) => match provider_management_url(value) {
                    Ok(url) => SupporterManagementCompletion {
                        response: management_response(url, status()),
                        failure: None,
                    },
                    Err(SupporterManagementProviderValidationFailure::InvalidBody) => {
                        SupporterManagementCompletion {
                            response: failure(status()),
                            failure: Some(SupporterManagementProviderFailure::InvalidBody),
                        }
                    }
                    Err(SupporterManagementProviderValidationFailure::InvalidUrl) => {
                        SupporterManagementCompletion {
                            response: failure(status()),
                            failure: Some(SupporterManagementProviderFailure::InvalidUrl),
                        }
                    }
                },
                Err(source) => SupporterManagementCompletion {
                    response: failure(status()),
                    failure: Some(SupporterManagementProviderFailure::Body(source)),
                },
            },
            SupporterManagementProviderDelivery::Response {
                status: response_status,
            } => SupporterManagementCompletion {
                response: provider_status_failure(response_status, status()),
                failure: Some(SupporterManagementProviderFailure::HttpStatus(
                    response_status,
                )),
            },
            SupporterManagementProviderDelivery::Transport(source) => {
                SupporterManagementCompletion {
                    response: failure(status()),
                    failure: Some(SupporterManagementProviderFailure::AcceptedTransport(
                        source,
                    )),
                }
            }
            SupporterManagementProviderDelivery::Timeout => SupporterManagementCompletion {
                response: failure(status()),
                failure: Some(SupporterManagementProviderFailure::Timeout),
            },
        };
        Ok(response)
    }
}

impl Default for SupporterManagementService {
    /// Construct one empty management service.
    fn default() -> Self {
        Self::new()
    }
}

/// Map one common auth failure before any supporter effects are admitted.
pub fn supporter_management_pre_router_failure(
    failure: SupporterManagementPreRouterFailure,
    wsf_status: WsfStatus,
) -> SupporterManagementResponse {
    match failure {
        SupporterManagementPreRouterFailure::Rejected { www_authenticate } => shared_error(
            401,
            SupporterManagementErrorBody::Unauthorized,
            wsf_status,
            www_authenticate,
        ),
        SupporterManagementPreRouterFailure::Unauthorized => route_error(
            401,
            SupporterManagementErrorBody::Unauthorized,
            wsf_status,
            None,
        ),
        SupporterManagementPreRouterFailure::Failed => shared_error(
            500,
            SupporterManagementErrorBody::InternalError,
            wsf_status,
            None,
        ),
    }
}

/// Interpret the source's trimmed case-insensitive boolean switch.
fn raw_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|raw| javascript_trim(raw).eq_ignore_ascii_case("true"))
}

/// Retain only valid authorized entries while preserving stored order and duplicates.
fn authority_scopes(
    entries: Vec<SupporterManagementAuthorityEntry>,
    sandbox_allowed: bool,
) -> Vec<SupporterManagementAuthorityScope> {
    entries
        .into_iter()
        .filter_map(|entry| {
            // invalid shape and false authorization cannot become a scope
            if !entry.runtime_authorized {
                return None;
            }
            let provider_project_key = entry.provider_project_key?;
            let environment = match entry.environment {
                SupporterManagementAuthorityEnvironment::Production => {
                    SupporterManagementEnvironment::Production
                }
                SupporterManagementAuthorityEnvironment::Sandbox if sandbox_allowed => {
                    SupporterManagementEnvironment::Sandbox
                }
                SupporterManagementAuthorityEnvironment::Sandbox
                | SupporterManagementAuthorityEnvironment::Invalid => return None,
            };
            Some(SupporterManagementAuthorityScope {
                environment,
                provider_project_key,
            })
        })
        .collect()
}

/// Reproduce the required environment value's trim and nonempty guard.
fn required_value(value: Option<String>) -> Option<String> {
    let value = value?;
    let trimmed = javascript_trim(&value);
    // empty configuration remains unavailable
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_owned())
}

/// Trim exactly the whitespace set used by ECMAScript `String.trim`.
fn javascript_trim(value: &str) -> &str {
    value.trim_matches(is_javascript_whitespace)
}

/// Identify one ECMAScript whitespace or line-terminator code point.
const fn is_javascript_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'
            ..='\u{000D}'
                | '\u{0020}'
                | '\u{00A0}'
                | '\u{1680}'
                | '\u{2000}'..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// Build the exact encoded provider management path.
fn management_url(project_id: &str, subscription_id: &str) -> String {
    format!(
        "{REVENUECAT_MANAGEMENT_ORIGIN}/v2/projects/{}/subscriptions/{}/authenticated_management_url",
        encode_uri_component(project_id),
        encode_uri_component(subscription_id)
    )
}

/// Encode UTF-8 bytes with JavaScript encodeURIComponent's exact safe set.
fn encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    // encode every byte without locale or form encoding
    for byte in value.bytes() {
        // preserve only encodeURIComponent's safe ASCII set
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    encoded
}

/// Distinguish provider shape from URL-policy validation failures.
enum SupporterManagementProviderValidationFailure {
    InvalidBody,
    InvalidUrl,
}

/// Select `url ?? management_url` and enforce the source URL guard.
fn provider_management_url(
    body: SupporterManagementProviderBody,
) -> Result<String, SupporterManagementProviderValidationFailure> {
    let selected = match body.url {
        SupporterManagementProviderField::Nullish => body.management_url,
        value => value,
    };
    let SupporterManagementProviderField::String(url) = selected else {
        return Err(SupporterManagementProviderValidationFailure::InvalidBody);
    };
    // parseUrl counts JavaScript UTF-16 code units and the service requires HTTPS text
    if url.is_empty() || url.encode_utf16().count() > 4_096 || !url.starts_with("https://") {
        return Err(SupporterManagementProviderValidationFailure::InvalidUrl);
    }
    Ok(url)
}

/// Build one successful one-time management response after provider validation.
fn management_response(url: String, wsf_status: WsfStatus) -> SupporterManagementResponse {
    SupporterManagementResponse {
        envelope: SupporterManagementApiEnvelope::Route {
            wsf_status,
            body: SupporterManagementResponseBody::Management(SupporterManagementResult {
                expires_at: None,
                one_time: true,
                url,
            }),
        },
        metadata: metadata(200, None, None, "noindex, noarchive, nofollow"),
    }
}

/// Build the durable rate-limit response at the route boundary.
fn rate_limited(wsf_status: WsfStatus, retry_after_seconds: u8) -> SupporterManagementResponse {
    route_error(
        429,
        SupporterManagementErrorBody::RateLimited,
        wsf_status,
        Some(u32::from(retry_after_seconds)),
    )
}

/// Apply the shared API error handler's status mapping to provider HTTP failures.
fn provider_status_failure(status: u16, wsf_status: WsfStatus) -> SupporterManagementResponse {
    match status {
        400 => shared_error(
            400,
            SupporterManagementErrorBody::InvalidRequest,
            wsf_status,
            None,
        ),
        401 => shared_error(
            401,
            SupporterManagementErrorBody::Unauthorized,
            wsf_status,
            None,
        ),
        413 => shared_error(
            413,
            SupporterManagementErrorBody::PayloadTooLarge,
            wsf_status,
            None,
        ),
        415 => shared_error(
            415,
            SupporterManagementErrorBody::UnsupportedMediaType,
            wsf_status,
            None,
        ),
        // 404 becomes the management service's ordinary unavailable error
        _ => failure(wsf_status),
    }
}

/// Hide any unexpected service or provider failure behind the shared boundary.
fn failure(wsf_status: WsfStatus) -> SupporterManagementResponse {
    shared_error(
        500,
        SupporterManagementErrorBody::InternalError,
        wsf_status,
        None,
    )
}

/// Build one route-owned error response.
fn route_error(
    status: u16,
    error: SupporterManagementErrorBody,
    wsf_status: WsfStatus,
    retry_after: Option<u32>,
) -> SupporterManagementResponse {
    SupporterManagementResponse {
        envelope: SupporterManagementApiEnvelope::Route {
            wsf_status,
            body: SupporterManagementResponseBody::Error(error),
        },
        metadata: metadata(status, retry_after, None, "noindex, noarchive"),
    }
}

/// Build one common error-handler response.
fn shared_error(
    status: u16,
    error: SupporterManagementErrorBody,
    wsf_status: WsfStatus,
    www_authenticate: Option<String>,
) -> SupporterManagementResponse {
    SupporterManagementResponse {
        envelope: SupporterManagementApiEnvelope::ErrorHandler {
            body: SupporterManagementResponseBody::Error(error),
            wsf_status,
        },
        metadata: metadata(status, None, www_authenticate, "noindex, noarchive"),
    }
}

/// Bind exact private cache and indexing headers.
const fn metadata(
    status: u16,
    retry_after: Option<u32>,
    www_authenticate: Option<String>,
    x_robots_tag: &'static str,
) -> SupporterManagementResponseMetadata {
    SupporterManagementResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        retry_after,
        status,
        surrogate_control: "no-store",
        www_authenticate,
        x_robots_tag,
    }
}
