//! Expose request-local authenticated account effect adapters to the HTTP owner.

use super::{
    account_sql, feature_auth::AccountDeletionIdentityCapability, postgres::ReadinessDatabase,
    revenuecat_production,
};
use ferry_application::js_json_text::{Json, Kind};
use ferry_application::{
    api::{
        account_deletion_effects::AccountDeletionApplication,
        ad_exposure_route::AdExposureSupporter,
        ios_migration_route_wire::{IosMigrationRequestJson, IosMigrationRoute},
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        ordinary_supporter_application::{
            OrdinarySupporterManagementDelivery, OrdinarySupporterManagementStart,
            OrdinarySupporterResponse, deliver_ordinary_supporter_management_body,
            start_ordinary_supporter_management,
        },
        supporter_management::{
            SupporterManagementProviderBody, SupporterManagementProviderConfig,
            SupporterManagementProviderDelivery, SupporterManagementProviderField,
            SupporterManagementProviderPort, SupporterManagementProviderReceipt,
            SupporterManagementProviderRequest,
        },
        supporter_management_application::{
            SupporterManagementApplication, SupporterManagementApplicationPorts,
        },
        supporter_management_route_wire::SupporterManagementRouteStatusPort,
        supporter_preferences::{SupporterPreferencesEffectOutcome, SupporterPreferencesEffects},
        supporter_status_route::{SupporterStatusEffectOutcome, SupporterStatusEffects},
        user_delete::{UserDeleteAcknowledgement, UserDeleteConfirmation, UserDeleteInput},
        user_settings_application::UserSettingsApplication,
        user_update::UserUpdateJson,
    },
    http::{
        application_auth::AuthorizedUser, ordinary_request_body::BoundOrdinaryApplicationRequest,
    },
    persistence::supporter_status_application::{
        CustomerAdmissionError, SupporterStatusReadError, supporter_status,
    },
    persistence::{
        supporter_preference_application::{SupporterPreferenceFailure, set_supporter_ads_enabled},
        supporter_reconcile_lease::{ReconcileLeaseKey, run_supporter_reconcile},
        supporter_reconcile_request::{SupporterReconcileScope, request_supporter_reconcile},
        supporter_runtime_read::{runtime_authority, supporter_summary},
        supporter_status_application::SupporterStatusRead,
    },
};
use rustls::RootCertStore;
use std::{future::Future, io, net::SocketAddr, sync::Arc};

/// Project the already-bounded ordinary JSON body into the typed update owner.
pub(super) fn user_update_json(value: &serde_json::Value) -> UserUpdateJson {
    match value {
        serde_json::Value::Null => UserUpdateJson::Null,
        serde_json::Value::Bool(value) => UserUpdateJson::Boolean(*value),
        serde_json::Value::Number(value) => {
            UserUpdateJson::Number(value.as_f64().expect("finite JSON number"))
        }
        serde_json::Value::String(value) => UserUpdateJson::String(value.clone()),
        serde_json::Value::Array(values) => {
            UserUpdateJson::Array(values.iter().map(user_update_json).collect())
        }
        serde_json::Value::Object(fields) => UserUpdateJson::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), user_update_json(value)))
                .collect(),
        ),
    }
}

/// Project only the two destructive-account confirmation fields from an ordinary JSON body.
pub(super) fn user_delete_input(value: &serde_json::Value) -> UserDeleteInput<'_> {
    let serde_json::Value::Object(fields) = value else {
        return UserDeleteInput {
            confirmation: if value.is_null() {
                UserDeleteConfirmation::Missing
            } else {
                UserDeleteConfirmation::Other
            },
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Missing,
        };
    };
    let confirmation = match fields.get("confirmation") {
        None => UserDeleteConfirmation::Missing,
        Some(serde_json::Value::String(value)) => UserDeleteConfirmation::String(value),
        Some(_) => UserDeleteConfirmation::Other,
    };
    let continuing_billing_acknowledged = match fields.get("continuingBillingAcknowledged") {
        None => UserDeleteAcknowledgement::Missing,
        Some(serde_json::Value::Bool(value)) => UserDeleteAcknowledgement::Boolean(*value),
        Some(_) => UserDeleteAcknowledgement::Other,
    };
    UserDeleteInput {
        confirmation,
        continuing_billing_acknowledged,
    }
}

/// Borrow an ordinary decoded JSON body through the migration route's exact own-key view.
pub(super) struct IosMigrationJson<'value>(&'value serde_json::Value);

impl<'value> IosMigrationJson<'value> {
    /// Wrap one already bounded ordinary JSON body without copying its token.
    pub(super) const fn new(value: &'value serde_json::Value) -> Self {
        Self(value)
    }

    /// Return the sole root node used by the migration link projector.
    pub(super) const fn root(&self) -> &'value serde_json::Value {
        self.0
    }
}

impl<'value> Json for IosMigrationJson<'value> {
    type Node = &'value serde_json::Value;

    /// Project one ordinary JSON value without JavaScript coercion.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            serde_json::Value::Null => Kind::Null,
            serde_json::Value::Bool(value) => Kind::Bool(*value),
            serde_json::Value::Number(value) => Kind::Number(value.as_f64().unwrap_or(f64::NAN)),
            serde_json::Value::String(value) => Kind::String(value),
            serde_json::Value::Array(_) => Kind::Array,
            serde_json::Value::Object(_) => Kind::Object,
        }
    }

    /// Read only one own decoded object field.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        node.as_object()?.get(name)
    }

    /// Return the dense decoded array length only for arrays.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        node.as_array().map(Vec::len)
    }

    /// Read one in-bounds dense decoded array item.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        node.as_array()?.get(index)
    }
}

impl IosMigrationRequestJson for IosMigrationJson<'_> {
    /// Return the exact own-key count only for decoded objects.
    fn object_len(&self, node: Self::Node) -> Option<usize> {
        node.as_object().map(serde_json::Map::len)
    }
}

/// Own the physical account pools for the complete runtime lifetime.
pub(super) struct Database {
    account: Arc<account_sql::Database>,
    ios_migration: IosMigrationRoute,
    revenuecat: Option<revenuecat_production::Runtime>,
}

impl Database {
    /// Create account effects from the vetted runtime database and shared revocation key.
    pub(super) fn new(database: &ReadinessDatabase, revocation_secret: Option<&[u8]>) -> Arc<Self> {
        Arc::new(Self {
            account: account_sql::Database::new(database, revocation_secret),
            ios_migration: IosMigrationRoute::default(),
            revenuecat: None,
        })
    }

    /// Create a production account owner with optional complete RevenueCat capability.
    pub(super) fn production(
        database: &ReadinessDatabase,
        revocation_secret: Option<&[u8]>,
        roots: RootCertStore,
    ) -> io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            account: account_sql::Database::new(database, revocation_secret),
            ios_migration: IosMigrationRoute::default(),
            revenuecat: revenuecat_production::Runtime::production(database, roots)?,
        }))
    }

    /// Create an end-to-end supporter fixture over disposable PostgreSQL and loopback TLS.
    pub(super) fn revenuecat_fixture(
        database: &ReadinessDatabase,
        revocation_secret: Option<&[u8]>,
        endpoint: SocketAddr,
        roots: RootCertStore,
        project_id: String,
        secret: String,
    ) -> io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            account: account_sql::Database::new(database, revocation_secret),
            ios_migration: IosMigrationRoute::default(),
            revenuecat: Some(revenuecat_production::Runtime::fixture(
                database, endpoint, roots, project_id, secret,
            )?),
        }))
    }

    /// include unclaimed receipt custody in the existing account deletion transaction
    pub(super) fn install_ticket_email_deletion(
        &self,
        runtime: Arc<super::ticket_email::Runtime>,
        auth: super::feature_auth::FeatureAuth,
    ) -> bool {
        self.account.install_ticket_email_deletion(runtime, auth)
    }

    /// Create one request-local current-user application with retained SQL custody.
    pub(super) fn user_effects(
        self: &Arc<Self>,
    ) -> UserSettingsApplication<account_sql::AccountOwner> {
        UserSettingsApplication::new(self.account.user_owner())
    }

    /// execute the closed wallet command for the verified caller
    pub(super) async fn mutate_ticket_wallet(
        &self,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
        value: &serde_json::Value,
    ) -> Result<(), super::ticket_wallet::CommandError> {
        self.account.mutate_ticket_wallet(user, value).await
    }

    /// keep provider verification requests inside the current account session fence
    pub(super) async fn with_account_session<T>(
        &self,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
        effect: impl std::future::Future<Output = T>,
    ) -> Result<Option<T>, account_sql::DatabaseError> {
        self.account.with_account_session(user, effect).await
    }

    /// Expose only a scoped cache deletion effect, never a ticket lookup provider.
    pub(super) fn ticket_delete_effects(&self) -> account_sql::AccountOwner {
        self.account.user_owner()
    }

    /// Create one retained self-deletion application bound to fixed Auth0 management identity.
    pub(super) fn deletion_effects(
        self: &Arc<Self>,
        identity: AccountDeletionIdentityCapability,
    ) -> AccountDeletionApplication<account_sql::DeletionOwner> {
        AccountDeletionApplication::new(self.account.deletion_owner(identity))
    }

    /// create one request-local force-sign-out application revocation owner
    pub(super) fn force_sign_out_database(self: &Arc<Self>) -> account_sql::DeletionDatabase {
        self.account.force_sign_out_database()
    }

    /// Borrow the process-owned nested iOS migration rate limiters.
    pub(super) const fn ios_migration_route(&self) -> &IosMigrationRoute {
        &self.ios_migration
    }

    /// Create one request-local supporter status adapter.
    pub(super) fn supporter_effects(self: &Arc<Self>) -> SupporterEffects {
        SupporterEffects {
            account: Arc::clone(&self.account),
            revenuecat: self.revenuecat.clone(),
        }
    }

    /// Read only the existing supporter projection needed by optional-auth ad policy.
    pub(super) async fn ad_supporter(&self, subject: &str) -> Result<AdExposureSupporter, ()> {
        let mut transport = self.account.supporter_transport();
        let summary = supporter_summary(&mut transport, subject)
            .await
            .map_err(|_| ())?;
        Ok(AdExposureSupporter {
            active: summary.active,
            ads_enabled: summary.ads_enabled,
        })
    }

    /// Run one bounded pending-work batch for the admitted scheduler callback.
    pub(super) async fn recover_pending(&self) -> io::Result<()> {
        match &self.revenuecat {
            Some(runtime) => runtime.recover_pending().await.map_err(Into::into),
            None => Ok(()),
        }
    }

    /// Delete one source-bounded provider-action-window batch for the hourly scheduler.
    pub(super) async fn cleanup_action_windows(&self) -> io::Result<u64> {
        self.account
            .cleanup_action_windows()
            .await
            .map_err(|_| io::Error::other("supporter action-window cleanup failed"))
    }

    /// Drain retained operations and close all account sessions.
    pub(super) async fn close(&self) {
        if let Some(revenuecat) = &self.revenuecat {
            revenuecat.close().await;
        }
        self.account.close().await;
    }

    /// Complete one admitted management route through durable admission and fixed HTTPS.
    pub(super) async fn management<'request, T, Status>(
        &self,
        request: BoundOrdinaryApplicationRequest<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        user: &AuthorizedUser<'_>,
        caller_ip: Option<&str>,
        status: &mut Status,
    ) -> Result<ManagementOutcome<'request, T>, ()>
    where
        Status: SupporterManagementRouteStatusPort,
    {
        let runtime = self.revenuecat.as_ref();
        let mut application = SupporterManagementApplication::new();
        let mut transport = self.account.supporter_transport();
        let mut admission = self.account.management_admission();
        let mut secrets = account_sql::ManagementSecrets;
        let mut hasher = account_sql::ManagementHasher;
        let mut provider = ManagementProvider::default();
        let started = start_ordinary_supporter_management(
            request,
            environment,
            &mut application,
            user,
            caller_ip,
            SupporterManagementApplicationPorts {
                transport: &mut transport,
                admission: &mut admission,
                secrets: &mut secrets,
                hasher: &mut hasher,
                provider: &mut provider,
            },
            status,
        )
        .await
        .map_err(|_| ())?;
        let pending = match started {
            OrdinarySupporterManagementStart::Complete(completion) => {
                return Ok(ManagementOutcome::Response(completion.response));
            }
            OrdinarySupporterManagementStart::Other(request) => {
                return Ok(ManagementOutcome::Other(request));
            }
            OrdinarySupporterManagementStart::Pending(pending) => pending,
        };
        let runtime = runtime.ok_or(())?;
        let (provider_request, receipt) = provider.pending.take().ok_or(())?;
        let result = runtime
            .management_request(
                provider_request.url(),
                provider_request.authorization().expose_to_transport(),
            )
            .await;
        let (delivery, body) = match result {
            Ok((status, url, management_url)) => (
                SupporterManagementProviderDelivery::Response { status },
                Ok(SupporterManagementProviderBody {
                    url: provider_field(url),
                    management_url: provider_field(management_url),
                }),
            ),
            Err(error) => (
                SupporterManagementProviderDelivery::Transport(error),
                Err(revenuecat_production::RuntimeError::Provider),
            ),
        };
        match deliver_ordinary_supporter_management_body(
            pending,
            &mut application,
            &receipt,
            delivery,
            body,
            status,
        )
        .map_err(|_| ())?
        {
            OrdinarySupporterManagementDelivery::Complete(completion) => {
                Ok(ManagementOutcome::Response(completion.response))
            }
            OrdinarySupporterManagementDelivery::Rejected { .. } => Err(()),
        }
    }
}

/// Return either the exact private response or the untouched unrelated request.
pub(super) enum ManagementOutcome<'request, T> {
    Response(OrdinarySupporterResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Hold one synchronous provider handoff until its async fixed-origin delivery.
#[derive(Default)]
struct ManagementProvider {
    pending: Option<(
        SupporterManagementProviderRequest,
        SupporterManagementProviderReceipt,
    )>,
}

impl SupporterManagementProviderConfig for ManagementProvider {
    /// Read the raw project identifier only after durable admission.
    fn project_id(&mut self) -> Option<String> {
        std::env::var("REVENUECAT_PROJECT_ID").ok()
    }

    /// Read the raw provider secret only after durable admission.
    fn secret_api_key(&mut self) -> Option<String> {
        std::env::var("REVENUECAT_V2_SECRET_API_KEY").ok()
    }
}

impl SupporterManagementProviderPort for ManagementProvider {
    type Error = revenuecat_production::RuntimeError;

    /// Retain one request and its unforgeable receipt before returning acceptance.
    fn start_management_url(
        &mut self,
        request: SupporterManagementProviderRequest,
        receipt: SupporterManagementProviderReceipt,
    ) -> Result<(), Self::Error> {
        if self.pending.is_some() {
            return Err(revenuecat_production::RuntimeError::Unavailable);
        }
        self.pending = Some((request, receipt));
        Ok(())
    }
}

/// Preserve provider nullish-coalescing for one decoded field.
fn provider_field(value: Option<String>) -> SupporterManagementProviderField {
    value.map_or(SupporterManagementProviderField::Nullish, |value| {
        SupporterManagementProviderField::String(value)
    })
}

/// Bind the typed supporter handler to a fresh physical read transport per call.
pub(super) struct SupporterEffects {
    account: Arc<account_sql::Database>,
    revenuecat: Option<revenuecat_production::Runtime>,
}

impl SupporterStatusEffects for SupporterEffects {
    /// Read one exact token-bound supporter projection.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        async move {
            let mut transport = self.account.supporter_transport();
            match supporter_status(&mut transport, subject, issued_at_seconds).await {
                Ok(status) => SupporterStatusEffectOutcome::Status(status),
                Err(SupporterStatusReadError::Admission(CustomerAdmissionError::Unauthorized)) => {
                    SupporterStatusEffectOutcome::Unauthorized
                }
                Err(_) => SupporterStatusEffectOutcome::Failed,
            }
        }
    }

    /// Request, run, and project every currently authorized RevenueCat scope.
    fn reconcile<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        async move {
            let Some(runtime) = &self.revenuecat else {
                return SupporterStatusEffectOutcome::Failed;
            };
            let mut transport = self.account.supporter_transport();
            let customer = match transport
                .admitted_customer(subject, issued_at_seconds)
                .await
            {
                Ok(customer) => customer,
                Err(CustomerAdmissionError::Unauthorized) => {
                    return SupporterStatusEffectOutcome::Unauthorized;
                }
                Err(_) => return SupporterStatusEffectOutcome::Failed,
            };
            let authority = match runtime_authority(&mut transport, Some(subject)).await {
                Ok(authority) => authority,
                Err(_) => return SupporterStatusEffectOutcome::Failed,
            };
            // preserve authority order and repeated scopes through request and run
            for scope in authority.scopes {
                let request_scope = SupporterReconcileScope {
                    customer_id: customer.id.clone(),
                    environment: scope.environment,
                    provider_project_key: scope.provider_project_key.clone(),
                };
                let mut request = runtime.store();
                if request_supporter_reconcile(&mut request, &request_scope)
                    .await
                    .is_err()
                {
                    return SupporterStatusEffectOutcome::Failed;
                }
                let key = ReconcileLeaseKey {
                    customer_id: customer.id.clone(),
                    environment: scope.environment,
                    provider_project_key: scope.provider_project_key,
                };
                let mut run = runtime.store();
                if run_supporter_reconcile(&mut run, &key).await.is_err() {
                    return SupporterStatusEffectOutcome::Failed;
                }
            }
            match supporter_status(&mut transport, subject, issued_at_seconds).await {
                Ok(status) => SupporterStatusEffectOutcome::Status(status),
                Err(SupporterStatusReadError::Admission(CustomerAdmissionError::Unauthorized)) => {
                    SupporterStatusEffectOutcome::Unauthorized
                }
                Err(_) => SupporterStatusEffectOutcome::Failed,
            }
        }
    }
}

impl SupporterPreferencesEffects for SupporterEffects {
    /// Apply one token-bound preference transaction and return its fresh status.
    fn set_ads_enabled<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
        ads_enabled: bool,
    ) -> impl Future<Output = SupporterPreferencesEffectOutcome> + Send + 'effect {
        async move {
            let mut transport = self.account.supporter_transport();
            match set_supporter_ads_enabled(&mut transport, subject, issued_at_seconds, ads_enabled)
                .await
            {
                Ok(status) => SupporterPreferencesEffectOutcome::Updated(status),
                Err(SupporterPreferenceFailure::Admission(
                    CustomerAdmissionError::Unauthorized,
                )) => SupporterPreferencesEffectOutcome::Unauthorized,
                Err(_) => SupporterPreferencesEffectOutcome::Failed,
            }
        }
    }
}
