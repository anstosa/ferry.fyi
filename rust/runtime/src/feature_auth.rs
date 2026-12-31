//! Isolate the authenticated feature route behind one configured signed-token authority.

use super::{
    auth0_fixture_https, dpop_fixture,
    fixture_https::{Authority, HttpsClient},
    postgres::ReadinessDatabase,
    production_http::{
        self, Auth0DirectoryPage, Auth0DirectoryUser, Auth0ManagementClient, Auth0Verifier,
    },
    revocation_sql::RevocationStore,
};
use ferry_application::http::{
    api_policy::{ChallengeHint, ErrorHints},
    application_auth::{
        AuthDecision, AuthEffects, AuthFailure, AuthInput, AuthMode, ValidatedJwt, authorize,
    },
    application_owner::OwnerIdentity,
    application_revocation::{RevocationScope, token_is_revoked},
    oauth_verification::{
        OAuthVerificationEffects, OAuthVerificationError, VerifiedAccessToken, VerifyProof,
        validate_oauth_request,
    },
};
use ferry_application::persistence::account_deletion_service::AccountDeletionIdentity;
use ferry_application::{
    api::{
        admin_force_sign_out_route::{
            AdminAuth0RevocationCapability, AdminAuth0RevocationResult,
            AdminForceSignOutAuth0Effects,
        },
        admin_user_support::AdminUserSupportIdentity,
        camera_capture_validation::valid_session_id,
        ios_migration::{
            AUTH0_DATABASE_CONNECTION, IosMigrationEffects, IosMigrationLinkResponseStatus,
            IosMigrationProfile, IosMigrationProviderIdentity, IosMigrationTokenProfile,
            IosMigrationVerificationOutcome,
        },
    },
    contract::generated_admin::{AdminUserList, AdminUserListItem},
};
use hyper::StatusCode;
use rustls::RootCertStore;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, env, net::SocketAddr, sync::Arc};
use tokio::time::{Duration, Instant};

const FIXTURE_NOW_MS: i64 = 1_800_000_000_000;
const FEATURE_TARGET: &str = "https://ferry.fyi/api/features/me";
const CURRENT_USER_TARGET: &str = "https://ferry.fyi/api/user";
const SUPPORTER_STATUS_TARGET: &str = "https://ferry.fyi/api/supporter";
const TICKET_ORIGIN: &str = "https://ferry.fyi/api/tickets/";
const DEVELOPMENT_TICKET_ORIGIN: &str = "https://dev.ferry.fyi/api/tickets/";
const ADS_ORIGIN: &str = "https://ferry.fyi/api/ads/";
// one mailbox may belong to a few login methods, never an unbounded directory page
const MAX_TICKET_EMAIL_SUBJECTS: usize = 8;
const DEVELOPMENT_ADS_ORIGIN: &str = "https://dev.ferry.fyi/api/ads/";
const LEADERBOARD_ORIGIN: &str = "https://ferry.fyi/api/leaderboards/";
const DEVELOPMENT_LEADERBOARD_ORIGIN: &str = "https://dev.ferry.fyi/api/leaderboards/";
const IOS_MIGRATION_ORIGIN: &str = "https://ferry.fyi/api/ios-migration/";
const ADMIN_ORIGIN: &str = "https://ferry.fyi";
pub(super) const FIXTURE_REVOCATION_SECRET: &[u8] = b"disposable-revocation-fixture-only";
const MAX_REVOCATION_SECRET_BYTES: usize = 16 * 1024;
const MAX_USER_INFO_BYTES: usize = 16 * 1024;
const MAX_MANAGEMENT_REVOCATION_ITEMS: usize = 128;
const USER_INFO_BUDGET: Duration = Duration::from_millis(1_500);
const MANAGEMENT_BUDGET: Duration = Duration::from_millis(3_000);
const FIXTURE_MANAGEMENT_CLIENT_ID: &str = "fixture-management-client";
const FIXTURE_MANAGEMENT_CLIENT_SECRET: &str = "fixture-management-secret";
const FIXTURE_MANAGEMENT_TOKEN: &str = "fixture-management-token";

/// Retain only fixed issuer, clock mode, and revocation-key capabilities between requests.
#[derive(Clone)]
pub(super) struct FeatureAuth {
    issuer: Issuer,
    management: ManagementIssuer,
    management_client_id: Option<Arc<str>>,
    management_client_secret: Option<Arc<str>>,
    production_clock: bool,
    development_host: bool,
    revocation_secret: Arc<[u8]>,
}

impl FeatureAuth {
    /// Construct an issuer that cannot leave the verified loopback TLS fixture.
    pub(super) fn new(
        endpoint: SocketAddr,
        roots: RootCertStore,
    ) -> Result<Self, FeatureAuthConfigurationError> {
        let issuer = HttpsClient::new(endpoint, roots, Authority::Auth0Fixture)
            .map_err(|_| FeatureAuthConfigurationError)?;
        Ok(Self {
            issuer: Issuer::Fixture(issuer.clone()),
            management: ManagementIssuer::Fixture(issuer),
            management_client_id: Some(Arc::from(FIXTURE_MANAGEMENT_CLIENT_ID)),
            management_client_secret: Some(Arc::from(FIXTURE_MANAGEMENT_CLIENT_SECRET)),
            production_clock: false,
            development_host: false,
            revocation_secret: Arc::from(FIXTURE_REVOCATION_SECRET),
        })
    }

    /// Construct the production issuer from the existing server environment contract.
    pub(super) fn production_from_environment() -> Result<Self, FeatureAuthConfigurationError> {
        let domain = env::var("AUTH0_DOMAIN").map_err(|_| FeatureAuthConfigurationError)?;
        let audience =
            env::var("AUTH0_CLIENT_AUDIENCE").map_err(|_| FeatureAuthConfigurationError)?;
        let secret = env::var("AUTH0_SERVER_SECRET").map_err(|_| FeatureAuthConfigurationError)?;
        let management_audience = match env::var("AUTH0_SERVER_AUDIENCE") {
            Ok(value) => value,
            Err(env::VarError::NotPresent) => format!("https://{domain}/api/v2/"),
            Err(env::VarError::NotUnicode(_)) => return Err(FeatureAuthConfigurationError),
        };
        let management_client_id = env::var("AUTH0_SERVER_ID")
            .ok()
            .filter(|value| valid_management_text(value));
        // preserve Node's existing HMAC key while bounding retained secret memory
        if secret.is_empty() || secret.len() > MAX_REVOCATION_SECRET_BYTES {
            return Err(FeatureAuthConfigurationError);
        }
        let roots =
            production_http::load_system_roots().map_err(|_| FeatureAuthConfigurationError)?;
        let management = Auth0ManagementClient::new(&management_audience, roots.clone())
            .map_err(|_| FeatureAuthConfigurationError)?;
        let primary = Auth0Verifier::new(&domain, &audience, roots.clone())
            .map_err(|_| FeatureAuthConfigurationError)?;
        let tenant = if management.domain().eq_ignore_ascii_case(&domain) {
            None
        } else {
            Some(
                Auth0Verifier::new(management.domain(), &audience, roots)
                    .map_err(|_| FeatureAuthConfigurationError)?,
            )
        };
        Ok(Self {
            issuer: Issuer::Production(ProductionIssuers { primary, tenant }),
            management: ManagementIssuer::Production(management),
            management_client_id: management_client_id.map(Arc::from),
            management_client_secret: Some(Arc::from(secret.as_str())),
            production_clock: true,
            development_host: false,
            revocation_secret: Arc::from(secret.into_bytes()),
        })
    }

    /// Bind the already gated development listener to its own browser proof origin.
    pub(super) const fn with_development_host(mut self, enabled: bool) -> Self {
        self.development_host = enabled;
        self
    }

    /// Choose the fixed proof URL without deriving it from request headers.
    const fn browser_target(
        &self,
        public: &'static str,
        development: &'static str,
    ) -> &'static str {
        if self.development_host {
            development
        } else {
            public
        }
    }

    /// Run required auth and close the request-private revocation pool before returning.
    pub(super) async fn authorize<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = self.browser_target(FEATURE_TARGET, "https://dev.ferry.fyi/api/features/me");
        self.authorize_target(database, input, target, AuthMode::Required)
            .await
    }

    /// authorize only the current-user route
    pub(super) async fn authorize_current_user<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = self.browser_target(CURRENT_USER_TARGET, "https://dev.ferry.fyi/api/user");
        self.authorize_target(database, input, target, AuthMode::Required)
            .await
    }

    /// authorize the exact account verification proof target
    pub(super) async fn authorize_email_verification<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = self.browser_target(
            "https://ferry.fyi/api/user/email-verification",
            "https://dev.ferry.fyi/api/user/email-verification",
        );
        self.authorize_target(database, input, target, AuthMode::Required)
            .await
    }

    /// read the signed-in account's current verification projection
    pub(super) async fn account_email_verification(
        &self,
        subject: &str,
    ) -> Result<super::account_email_verification::Verification, FeatureAuthFailure> {
        // bind a single bounded subject to the provider's fixed user resource
        if subject.is_empty() || subject.len() > 4 * 1024 {
            return Err(FeatureAuthFailure::internal());
        }
        let target: hyper::Uri = format!(
            "/api/v2/users/{}?fields=user_id%2Cemail%2Cemail_verified&include_fields=true",
            encode_uri_component(subject)
        )
        .parse()
        .map_err(|_| FeatureAuthFailure::internal())?;
        let (status, body) = self.ios_migration_effects().management_get(target).await?;
        // provider errors never become unverified status
        if status != StatusCode::OK {
            return Err(FeatureAuthFailure::internal());
        }
        let profile: serde_json::Value =
            serde_json::from_slice(&body).map_err(|_| FeatureAuthFailure::internal())?;
        // accept only the exact profile requested for the signed subject
        if profile.get("user_id").and_then(serde_json::Value::as_str) != Some(subject) {
            return Err(FeatureAuthFailure::internal());
        }
        let (email, verified) = match profile.get("email") {
            Some(serde_json::Value::String(email))
                if !email.trim().is_empty() && email.encode_utf16().count() <= 320 =>
            {
                (
                    Some(email.clone()),
                    profile
                        .get("email_verified")
                        .and_then(serde_json::Value::as_bool)
                        .ok_or_else(FeatureAuthFailure::internal)?,
                )
            }
            None | Some(serde_json::Value::Null) => (None, false),
            _ => return Err(FeatureAuthFailure::internal()),
        };
        Ok(super::account_email_verification::Verification { email, verified })
    }

    /// permit outbound jobs only in production and the synthetic issuer fixture
    pub(super) fn permits_account_verification_email(&self, deployed: bool) -> bool {
        !self.development_host
            && (deployed || matches!(self.management, ManagementIssuer::Fixture(_)))
    }

    /// submit one fixed job for the signed-in subject after its profile was checked
    pub(super) async fn send_account_verification_email(
        &self,
        subject: &str,
    ) -> Result<(), FeatureAuthFailure> {
        self.ios_migration_effects()
            .submit_verification_email(subject)
            .await
    }

    /// authorize only the device binding operation's exact proof target
    pub(super) async fn authorize_notification_binding<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = self.browser_target(
            "https://ferry.fyi/api/notifications/account",
            "https://dev.ferry.fyi/api/notifications/account",
        );
        self.authorize_target(database, input, target, AuthMode::Required).await
    }

    /// Authorize only the exact installed wallet and mailbox proof targets.
    pub(super) async fn authorize_ticket_wallet<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let Some(target) = approved_ticket_wallet_target(
            self.development_host,
            input.method,
            input.request_url,
        ) else {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        };
        self.authorize_target(database, input, target, AuthMode::Required)
            .await
    }

    /// authorize only the supporter status route
    pub(super) async fn authorize_supporter_status<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = self.browser_target(
            SUPPORTER_STATUS_TARGET,
            "https://dev.ferry.fyi/api/supporter",
        );
        self.authorize_target(database, input, target, AuthMode::Required)
            .await
    }

    /// authorize only one installed supporter mutation route
    pub(super) async fn authorize_supporter_mutation<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let canonical_target = canonical_proof_target(input.request_url);
        // reject sibling supporter paths before verification or revocation SQL
        let origin = self.browser_target(
            super::deployment_profile::BASE_ORIGIN,
            super::CAMERA_DEVELOPMENT_ORIGIN,
        );
        if !approved_supporter_mutation_target(canonical_target, origin) {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        self.authorize_target(database, input, canonical_target, AuthMode::Required)
            .await
    }

    /// Authorize only one exact installed iOS migration route target.
    pub(super) async fn authorize_ios_migration<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let canonical_target = input.request_url;
        // reject siblings before opening token verification or revocation storage
        if !matches!(
            canonical_target,
            "https://ferry.fyi/api/ios-migration/status"
                | "https://ferry.fyi/api/ios-migration/verification-email"
                | "https://ferry.fyi/api/ios-migration/link"
        ) && !matches!(
            canonical_target.split_once('?'),
            Some((
                "https://ferry.fyi/api/ios-migration/status"
                    | "https://ferry.fyi/api/ios-migration/verification-email"
                    | "https://ferry.fyi/api/ios-migration/link",
                _
            ))
        ) {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        debug_assert!(canonical_target.starts_with(IOS_MIGRATION_ORIGIN));
        self.authorize_target(database, input, canonical_target, AuthMode::Required)
            .await
    }

    /// Optionally authorize only one exact installed ad action target.
    pub(super) async fn authorize_ad_request<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let canonical_target = canonical_proof_target(input.request_url);
        // reject neighboring or foreign routes before token verification or revocation SQL
        let origin = self.browser_target(ADS_ORIGIN, DEVELOPMENT_ADS_ORIGIN);
        if !approved_ad_target(canonical_target, origin) {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        debug_assert!(canonical_target.starts_with(origin));
        self.authorize_target(database, input, canonical_target, AuthMode::Optional)
            .await
    }

    /// Permit the optional token contract only on an exact ticket DELETE.
    pub(super) async fn authorize_ticket_delete<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = canonical_proof_target(input.request_url);
        let ticket_origin = self.browser_target(TICKET_ORIGIN, DEVELOPMENT_TICKET_ORIGIN);
        // bind a delete to the configured ticket origin and one encoded id
        if input.method != "DELETE"
            || !target
                .strip_prefix(ticket_origin)
                .is_some_and(canonical_encoded_path_component)
        {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        self.authorize_target(database, input, target, AuthMode::Optional)
            .await
    }

    /// Permit optional authentication only on one exact ticket GET or HEAD.
    pub(super) async fn authorize_ticket_read<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = canonical_proof_target(input.request_url);
        let ticket_origin = self.browser_target(TICKET_ORIGIN, DEVELOPMENT_TICKET_ORIGIN);
        // refuse neighboring methods and malformed identifiers before opening auth effects
        if !matches!(input.method, "GET" | "HEAD")
            || !target
                .strip_prefix(ticket_origin)
                .is_some_and(canonical_encoded_path_component)
        {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        self.authorize_target(database, input, target, AuthMode::Optional)
            .await
    }

    /// Authorize only one installed authenticated foreground leaderboard target.
    pub(super) async fn authorize_foreground_leaderboard<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let canonical_target = canonical_proof_target(input.request_url);
        // reject automatic, public, neighboring, and foreign routes before verification
        let origin = self.browser_target(LEADERBOARD_ORIGIN, DEVELOPMENT_LEADERBOARD_ORIGIN);
        if !approved_foreground_leaderboard_target(input.method, canonical_target, origin) {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        debug_assert!(canonical_target.starts_with(origin));
        self.authorize_target(database, input, canonical_target, AuthMode::Required)
            .await
    }

    /// authorize one exact installed automatic-enrollment account target
    pub(super) async fn authorize_automatic_leaderboard<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let canonical_target = canonical_proof_target(input.request_url);
        // reject foreground, public, malformed, and foreign targets before verification
        if !approved_automatic_leaderboard_target(input.method, canonical_target) {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        debug_assert!(canonical_target.starts_with(LEADERBOARD_ORIGIN));
        self.authorize_target(database, input, canonical_target, AuthMode::Required)
            .await
    }

    /// authorize one exact installed owner-admin request target
    pub(super) async fn authorize_admin_request<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let canonical_target = canonical_proof_target(input.request_url);
        let admin_origin = self.browser_target(ADMIN_ORIGIN, super::CAMERA_DEVELOPMENT_ORIGIN);
        // refuse every empty, foreign-origin, or neighboring uninstalled admin target
        if !approved_admin_target(canonical_target, admin_origin) {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        self.authorize_target(database, input, canonical_target, AuthMode::Required)
            .await
    }

    /// Authorize only a sealed development camera AI registration.
    pub(super) async fn authorize_camera_ai<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        let target = canonical_proof_target(input.request_url);
        let expected_origin = if self.production_clock {
            super::CAMERA_DEVELOPMENT_ORIGIN
        } else {
            super::deployment_profile::BASE_ORIGIN
        };
        let selected = target
            .strip_prefix(expected_origin)
            .and_then(|path| path.strip_prefix("/api/admin/camera-detection"))
            .is_some_and(|path| match (input.method, path) {
                (
                    "POST",
                    "/crop-preview"
                    | "/ai/runs"
                    | "/ai/reset"
                    | "/save-annotations"
                    | "/save-benchmark-labels"
                    | "/detect-current-image"
                    | "/capture-runs",
                ) => true,
                (
                    "GET" | "HEAD",
                    "/ai"
                    | "/camera-detection-areas.json"
                    | "/camera-display-overrides.json"
                    | "/camera-benchmark.json"
                    | "/camera-benchmark-labels.json"
                    | "/capture-runs",
                ) => true,
                ("GET" | "HEAD", path) => {
                    let parts: Vec<_> = path.split('/').take(8).collect();
                    match parts.as_slice() {
                        ["", "ai", "runs", run] | ["", "ai", "runs", run, "artifacts", _]
                            if !run.is_empty() && path.len() <= 256 =>
                        {
                            true
                        }
                        ["", "camera-benchmark-frame", filename]
                            if !filename.is_empty()
                                && filename.len() <= 255
                                && !filename.contains(['\\', '\0']) =>
                        {
                            true
                        }
                        _ => false,
                    }
                }
                ("POST", path) => {
                    let parts: Vec<_> = path.split('/').take(6).collect();
                    matches!(
                        parts.as_slice(),
                        ["", "capture-runs", session_id, "stop" | "import"]
                            if valid_session_id(session_id)
                    )
                }
                ("DELETE", path) => {
                    let parts: Vec<_> = path.split('/').take(5).collect();
                    matches!(
                        parts.as_slice(),
                        ["", "capture-runs", session_id] if valid_session_id(session_id)
                    )
                }
                _ => false,
            });
        // a different scheme, authority, method, or owner cannot share this verifier
        if !selected {
            return Err(AuthFailure::Validation(FeatureAuthFailure::internal()));
        }
        self.authorize_target(database, input, target, AuthMode::Required)
            .await
    }

    /// expose the already-bounded key to application-owned SQL adapters
    pub(super) fn revocation_secret(&self) -> &[u8] {
        &self.revocation_secret
    }

    /// sample the same owner-cache clock mode as token verification
    pub(super) fn owner_now_ms(&self) -> u64 {
        // keep fixture time aligned with its signed token
        if self.production_clock {
            production_http::unix_time_milliseconds()
                .ok()
                .and_then(|value| value.try_into().ok())
                .unwrap_or(0)
        } else {
            FIXTURE_NOW_MS as u64
        }
    }

    /// resolve user-info through the token verifier's fixed Auth0 origin
    pub(super) async fn owner_identity(
        &self,
        access_token: &str,
    ) -> Result<OwnerIdentity, FeatureAuthFailure> {
        match &self.issuer {
            Issuer::Production(issuers) => issuers
                .select(access_token)
                .ok_or_else(FeatureAuthFailure::internal)?
                .user_info(access_token)
                .await
                .map_err(|_| FeatureAuthFailure::internal()),
            Issuer::Fixture(issuer) => {
                let deadline = Instant::now() + USER_INFO_BUDGET;
                let response = issuer
                    .get_auth0_user_info(access_token, deadline)
                    .await
                    .map_err(|_| FeatureAuthFailure::internal())?;
                // accept only the provider's successful identity response
                if response.status() != StatusCode::OK {
                    return Err(FeatureAuthFailure::internal());
                }
                let bytes = response
                    .body(MAX_USER_INFO_BYTES, deadline)
                    .await
                    .map_err(|_| FeatureAuthFailure::internal())?;
                let identity: UserInfoDocument =
                    serde_json::from_slice(&bytes).map_err(|_| FeatureAuthFailure::internal())?;
                // reject identities without the token subject join key
                if identity.subject.is_empty() {
                    return Err(FeatureAuthFailure::internal());
                }
                Ok(OwnerIdentity {
                    email: identity
                        .email
                        .and_then(|value| value.as_str().map(str::to_owned)),
                    subject: identity.subject,
                })
            }
        }
    }

    /// resolve an older-token owner email through Auth0 management compatibility
    pub(super) async fn owner_email(
        &self,
        subject: &str,
    ) -> Result<Option<String>, FeatureAuthFailure> {
        let (Some(client_id), Some(client_secret)) = (
            self.management_client_id.as_deref(),
            self.management_client_secret.as_deref(),
        ) else {
            return Err(FeatureAuthFailure::internal());
        };
        // fail closed before constructing a management path
        if subject.is_empty() || subject.len() > 4 * 1024 {
            return Err(FeatureAuthFailure::internal());
        }
        match &self.management {
            ManagementIssuer::Production(management) => management
                .user_email(client_id, client_secret, subject)
                .await
                .map_err(|_| FeatureAuthFailure::internal()),
            ManagementIssuer::Fixture(issuer) => {
                fixture_management_user_email(issuer, client_id, client_secret, subject).await
            }
        }
    }

    /// List one privacy-minimized Auth0 directory page through fixed management authority.
    pub(super) async fn admin_user_directory(
        &self,
        page: u64,
        query: Option<&str>,
    ) -> Result<AdminUserList, FeatureAuthFailure> {
        let (Some(client_id), Some(client_secret)) = (
            self.management_client_id.as_deref(),
            self.management_client_secret.as_deref(),
        ) else {
            return Err(FeatureAuthFailure::internal());
        };
        let directory = match &self.management {
            ManagementIssuer::Production(management) => management
                .list_users(client_id, client_secret, page, query)
                .await
                .map_err(|_| FeatureAuthFailure::internal())?,
            ManagementIssuer::Fixture(issuer) => {
                fixture_admin_user_directory(issuer, client_id, client_secret, page, query).await?
            }
        };
        Ok(AdminUserList {
            items: directory
                .items
                .into_iter()
                .map(|user| AdminUserListItem {
                    email: user.email,
                    subject: user.subject,
                })
                .collect(),
            page: page as f64,
            page_size: 25.0,
            total: directory.total,
        })
    }

    /// Resolve one exact normalized Auth0 email without exposing provider metadata.
    pub(super) async fn admin_user_by_exact_email(
        &self,
        email: &str,
    ) -> Result<Option<AdminUserSupportIdentity>, FeatureAuthFailure> {
        let (Some(client_id), Some(client_secret)) = (
            self.management_client_id.as_deref(),
            self.management_client_secret.as_deref(),
        ) else {
            return Err(FeatureAuthFailure::internal());
        };
        let user = match &self.management {
            ManagementIssuer::Production(management) => management
                .find_user_by_exact_email(client_id, client_secret, email)
                .await
                .map_err(|_| FeatureAuthFailure::internal())?,
            ManagementIssuer::Fixture(issuer) => {
                fixture_admin_user_by_email(issuer, client_id, client_secret, email).await?
            }
        };
        Ok(user.map(|user| AdminUserSupportIdentity {
            email: user.email,
            subject: user.subject,
        }))
    }

    /// resolve exactly one current verified subject for the receipt mailbox
    pub(super) async fn ticket_email_verified_subject(
        &self,
        address: &str,
    ) -> Result<Option<String>, FeatureAuthFailure> {
        let effects = self.ios_migration_effects();
        let target: hyper::Uri = format!(
            "/api/v2/users-by-email?email={}",
            encode_query_component(address)
        )
        .parse()
        .map_err(|_| FeatureAuthFailure::internal())?;
        let (status, body) = effects.management_get(target).await?;
        // unavailable identity transport never implies no account
        if status != StatusCode::OK {
            return Err(FeatureAuthFailure::internal());
        }
        let values: Vec<serde_json::Value> =
            serde_json::from_slice(&body).map_err(|_| FeatureAuthFailure::internal())?;
        let mut subjects = std::collections::BTreeSet::new();
        // ambiguity includes matching subjects which are not verified
        for value in &values {
            let email = value
                .get("email")
                .and_then(serde_json::Value::as_str)
                .and_then(super::ticket_email::canonical_address);
            // never collapse aliases or case-fold the stored local part
            if email.as_deref() == Some(address) {
                let subject = value
                    .get("user_id")
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty() && value.len() <= 4096)
                    .ok_or_else(FeatureAuthFailure::internal)?;
                subjects.insert(subject);
            }
        }
        // only one exact provider subject may reach the fresh profile projection
        if subjects.len() != 1 {
            return Ok(None);
        }
        let subject = *subjects.first().ok_or_else(FeatureAuthFailure::internal)?;
        Ok(self
            .ticket_email_verified_profile(subject, address)
            .await?
            .then(|| subject.to_owned()))
    }

    /// Resolve every verified account that owns exactly this mailbox for receipt imports.
    pub(super) async fn ticket_email_verified_subjects(
        &self,
        address: &str,
    ) -> Result<Vec<String>, FeatureAuthFailure> {
        let effects = self.ios_migration_effects();
        let target: hyper::Uri = format!(
            "/api/v2/users-by-email?email={}",
            encode_query_component(address)
        )
        .parse()
        .map_err(|_| FeatureAuthFailure::internal())?;
        let (status, body) = effects.management_get(target).await?;
        // unavailable identity transport never implies no account
        if status != StatusCode::OK {
            return Err(FeatureAuthFailure::internal());
        }
        let values: Vec<serde_json::Value> =
            serde_json::from_slice(&body).map_err(|_| FeatureAuthFailure::internal())?;
        let mut subjects = std::collections::BTreeSet::new();
        // require complete candidate data before treating the lookup as exhaustive
        for value in &values {
            let email = value
                .get("email")
                .and_then(serde_json::Value::as_str)
                .and_then(super::ticket_email::canonical_address)
                .ok_or_else(FeatureAuthFailure::internal)?;
            let subject = value
                .get("user_id")
                .and_then(serde_json::Value::as_str)
                .filter(|value| !value.is_empty() && value.len() <= 4096)
                .ok_or_else(FeatureAuthFailure::internal)?;
            // never collapse aliases or case-fold the stored local part
            if email == address {
                subjects.insert(subject.to_owned());
            }
        }
        // reaching the profile budget leaves the mailbox unresolved
        if subjects.len() > MAX_TICKET_EMAIL_SUBJECTS {
            return Err(FeatureAuthFailure::internal());
        }
        let mut verified = Vec::with_capacity(subjects.len());
        // each account must independently prove this verified address
        for subject in subjects {
            let profile = self.account_email_verification(&subject).await?;
            let email = profile
                .email
                .as_deref()
                .and_then(super::ticket_email::canonical_address)
                .ok_or_else(FeatureAuthFailure::internal)?;
            // a current explicit false or changed address is a definitive negative
            if profile.verified && email == address {
                verified.push(subject);
            }
        }
        Ok(verified)
    }

    /// read the current verified mailbox without exposing another profile field
    pub(super) async fn ticket_email_subject_address(
        &self,
        subject: &str,
    ) -> Result<Option<String>, FeatureAuthFailure> {
        let target: hyper::Uri = format!(
            "/api/v2/users/{}?fields=user_id%2Cemail%2Cemail_verified%2Cidentities&include_fields=true",
            encode_uri_component(subject)
        ).parse().map_err(|_|FeatureAuthFailure::internal())?;
        let (status, body) = self.ios_migration_effects().management_get(target).await?;
        // owner cleanup may target a local account whose provider is already gone
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        // failed provider calls do not prove there is no retained mailbox
        if status != StatusCode::OK {
            return Err(FeatureAuthFailure::internal());
        }
        let dto: serde_json::Value =
            serde_json::from_slice(&body).map_err(|_| FeatureAuthFailure::internal())?;
        let profile =
            project_migration_profile(&dto, subject).ok_or_else(FeatureAuthFailure::internal)?;
        Ok(profile
            .email
            .filter(|_| profile.email_verified)
            .as_deref()
            .and_then(super::ticket_email::canonical_address))
    }

    /// recheck the provider's current email verification for the locked subject
    pub(super) async fn ticket_email_verified_profile(
        &self,
        subject: &str,
        address: &str,
    ) -> Result<bool, FeatureAuthFailure> {
        let profile = self.ios_migration_effects().read_profile(subject).await?;
        Ok(profile.email_verified
            && profile
                .email
                .as_deref()
                .and_then(super::ticket_email::canonical_address)
                .as_deref()
                == Some(address))
    }

    /// Clone only the fixed Auth0 management capability needed by account deletion.
    pub(super) fn account_deletion_identity(&self) -> AccountDeletionIdentityCapability {
        AccountDeletionIdentityCapability {
            management: self.management.clone(),
            management_client_id: self.management_client_id.clone(),
            management_client_secret: self.management_client_secret.clone(),
        }
    }

    /// Clone only the fixed Auth0 capability used after committed application revocation.
    pub(super) fn admin_force_sign_out_auth0(&self) -> AdminForceSignOutAuth0Capability {
        AdminForceSignOutAuth0Capability {
            management: self.management.clone(),
            management_client_id: self.management_client_id.clone(),
            management_client_secret: self.management_client_secret.clone(),
        }
    }

    /// Clone only the fixed Auth0 capabilities required by iOS identity migration.
    pub(super) fn ios_migration_effects(&self) -> IosMigrationEffectsCapability {
        IosMigrationEffectsCapability {
            issuer: self.issuer.clone(),
            management: self.management.clone(),
            management_client_id: self.management_client_id.clone(),
            management_client_secret: self.management_client_secret.clone(),
        }
    }

    /// Run the selected authentication mode against one fixed route target.
    async fn authorize_target<'request>(
        &self,
        database: &ReadinessDatabase,
        input: AuthInput<'request>,
        canonical_target: &'request str,
        mode: AuthMode,
    ) -> Result<AuthDecision<'request>, AuthFailure<FeatureAuthFailure>> {
        // production authorization shares one real wall-clock sample across every guard
        let now_milliseconds = if self.production_clock {
            production_http::unix_time_milliseconds()
                .map_err(|_| AuthFailure::Validation(FeatureAuthFailure::internal()))?
        } else {
            FIXTURE_NOW_MS
        };
        let mut guard = Guard {
            canonical_target,
            issuer: self.issuer.clone(),
            now_milliseconds,
            revocation: RevocationStore::new(database, Some(&self.revocation_secret)),
        };
        let decision = authorize(mode, input, &mut guard).await;
        guard.revocation.close().await;
        decision
    }
}

/// Admit only the three installed optional-auth ad action targets.
fn approved_ad_target(target: &str, origin: &str) -> bool {
    matches!(
        target.strip_prefix(origin),
        Some("exposures" | "measure" | "click")
    )
}

/// Admit only installed foreground leaderboard methods and bounded route parameters.
fn approved_foreground_leaderboard_target(method: &str, target: &str, origin: &str) -> bool {
    let Some(path) = target.strip_prefix(origin) else {
        return false;
    };
    if matches!(
        (method, path),
        ("DELETE", "account")
            | ("GET" | "HEAD", "preferences")
            | ("PUT", "preferences")
            | ("POST", "checkins/vessels")
            | ("POST", "checkins/terminals")
            | ("POST", "presence/terminals")
    ) {
        return true;
    }
    let status_component = path
        .strip_prefix("checkins/terminals/")
        .and_then(|value| value.strip_suffix("/status"))
        .or_else(|| {
            path.strip_prefix("checkins/vessels/")
                .and_then(|value| value.strip_suffix("/status"))
        });
    matches!(method, "GET" | "HEAD")
        && status_component.is_some_and(canonical_encoded_path_component)
}

/// admit only installed automatic-enrollment methods and canonical enrollment identities
fn approved_automatic_leaderboard_target(method: &str, target: &str) -> bool {
    let Some(path) = target.strip_prefix(LEADERBOARD_ORIGIN) else {
        return false;
    };
    if matches!(
        (method, path),
        ("POST", "automatic/disable") | ("GET" | "HEAD" | "POST", "automatic/enrollments")
    ) {
        return true;
    }
    let Some(remaining) = path.strip_prefix("automatic/enrollments/") else {
        return false;
    };
    if method == "DELETE" {
        return canonical_uuid(remaining);
    }
    let enrollment_id = match method {
        "PUT" => remaining.strip_suffix("/health"),
        "POST" => remaining
            .strip_suffix("/rotate")
            .or_else(|| remaining.strip_suffix("/rotation/acknowledge")),
        _ => None,
    };
    enrollment_id.is_some_and(canonical_uuid)
}

/// admit only exact owner-admin paths at the configured origin
fn approved_admin_target(target: &str, origin: &str) -> bool {
    // foreign origins cannot authorize admin routes
    let Some(target) = target.strip_prefix(origin) else {
        return false;
    };
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    // keep static paths separate from the one numeric terminal parameter
    if matches!(
        path,
        "/api/admin"
            | "/api/admin/ads"
            | "/api/admin/ads/global"
            | "/api/admin/ads/campaigns"
            | "/api/admin/ads/reports/inventory"
            | "/api/admin/content"
            | "/api/admin/content/announcements"
            | "/api/admin/content/maintenance"
            | "/api/admin/content/settings"
            | "/api/admin/content/crawler-policy"
            | "/api/admin/content/leaderboard-discovery"
            | "/api/admin/features"
            | "/api/admin/features/leaderboards"
            | "/api/admin/features/automaticLeaderboardCheckins"
            | "/api/admin/features/leaderboards/kill-switch"
            | "/api/admin/features/automaticLeaderboardCheckins/kill-switch"
            | "/api/admin/operations"
            | "/api/admin/leaderboards/metrics"
            | "/api/admin/leaderboards/rebuild"
            | "/api/admin/notifications"
            | "/api/admin/notifications/pause"
            | "/api/admin/notifications/resume"
            | "/api/admin/notifications/broadcast/preview"
            | "/api/admin/notifications/broadcast/send"
            | "/api/admin/notifications/test/preview"
            | "/api/admin/notifications/test/send"
            | "/api/admin/openai-cameras"
            | "/api/admin/tickets"
            | "/api/admin/tickets/settings"
            | super::ticket_email::RECONCILE_PATH
            | "/api/admin/terminal-locations"
            | "/api/admin/users"
            | "/api/admin/users/lookup"
    ) {
        return true;
    }
    // accept only canonical UUID-shaped announcement identifiers
    if let Some(id) = path.strip_prefix("/api/admin/content/announcements/") {
        return canonical_uuid(id);
    }
    // accept only canonical ad route parameter shapes
    if approved_admin_ad_parameter_path(path) {
        return true;
    }
    // accept only installed leaderboard paths and bounded route parameters
    if approved_admin_leaderboard_parameter_path(path) {
        return true;
    }
    // accept only a canonical targeted subject on the preview or final send route
    if let Some(subject) = path
        .strip_prefix("/api/admin/notifications/targeted/")
        .and_then(|remaining| {
            remaining
                .strip_suffix("/preview")
                .or_else(|| remaining.strip_suffix("/send"))
        })
    {
        return canonical_encoded_path_component(subject);
    }
    // authorize the exact operation route before its owner resolves names or sends effects
    if let Some(operation) = path
        .strip_prefix("/api/admin/operations/")
        .and_then(|remaining| remaining.strip_suffix("/run"))
    {
        return !operation.is_empty()
            && operation.len() <= 64
            && operation
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    }
    // accept only one canonical subject for data deletion or force-sign-out
    if let Some(subject) = path.strip_prefix("/api/admin/users/") {
        let subject = subject.strip_suffix("/force-sign-out").unwrap_or(subject);
        return canonical_encoded_path_component(subject);
    }
    // accept only the route parser's bounded decimal terminal identifier
    path.strip_prefix("/api/admin/terminal-locations/")
        .is_some_and(|id| {
            !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Map only sealed wallet routes to their literal DPoP htu.
fn approved_ticket_wallet_target<'a>(development: bool, method: &str, target: &'a str) -> Option<&'a str> {
    let approved = matches!(
        (development, method, target),
        (
            true,
            "POST",
            "https://dev.ferry.fyi/api/user/tickets"
                | "https://dev.ferry.fyi/api/tickets/import-pdf-v1"
                | "https://dev.ferry.fyi/api/user/tickets/email/enable"
                | "https://dev.ferry.fyi/api/user/tickets/email/erase"
        ) | (
            false,
            "POST",
            "https://ferry.fyi/api/user/tickets"
                | "https://ferry.fyi/api/tickets/import-pdf-v1"
                | "https://ferry.fyi/api/user/tickets/email/enable"
                | "https://ferry.fyi/api/user/tickets/email/erase"
        )
    );
    approved.then_some(target)
}

/// remove query text from the DPoP htu target after route approval
fn canonical_proof_target(target: &str) -> &str {
    target.split_once('?').map_or(target, |(path, _)| path)
}

/// admit only installed dynamic owner-ad paths with canonical parameters
fn approved_admin_ad_parameter_path(path: &str) -> bool {
    if let Some(key) = path.strip_prefix("/api/admin/ads/placements/") {
        return super::admin_ads_sql::is_canonical_placement_key(key);
    }
    if let Some(id) = path
        .strip_prefix("/api/admin/ads/campaigns/")
        .and_then(|remaining| remaining.strip_suffix("/end"))
    {
        return canonical_uuid(id);
    }
    if let Some(id) = path
        .strip_prefix("/api/admin/ads/campaigns/")
        .and_then(|remaining| remaining.strip_suffix("/shares"))
    {
        return canonical_uuid(id);
    }
    if let Some(id) = path
        .strip_prefix("/api/admin/ads/shares/")
        .and_then(|remaining| remaining.strip_suffix("/revoke"))
    {
        return canonical_uuid(id);
    }
    if let Some(remaining) = path.strip_prefix("/api/admin/ads/reports/campaigns/") {
        let id = remaining.strip_suffix(".csv").unwrap_or(remaining);
        return canonical_uuid(id);
    }
    false
}

/// admit installed leaderboard moderation paths without widening their parameters
fn approved_admin_leaderboard_parameter_path(path: &str) -> bool {
    if let Some(id) = path.strip_prefix("/api/admin/leaderboards/checkins/") {
        return !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit());
    }
    let Some(remaining) = path.strip_prefix("/api/admin/leaderboards/subjects/") else {
        return false;
    };
    let subject = ["/hide", "/opt-out", "/reset"]
        .into_iter()
        .find_map(|suffix| remaining.strip_suffix(suffix))
        .unwrap_or(remaining);
    canonical_encoded_path_component(subject)
}

/// validate one percent-aware path component while keeping encoded separators closed
fn canonical_encoded_path_component(value: &str) -> bool {
    if value.is_empty() || value.len() > 768 {
        return false;
    }
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        // validate each escape and forbid decoded path/control separators
        if byte == b'%' {
            let Some(high) = bytes.get(index + 1).copied().and_then(hex_value) else {
                return false;
            };
            let Some(low) = bytes.get(index + 2).copied().and_then(hex_value) else {
                return false;
            };
            let decoded = (high << 4) | low;
            if matches!(decoded, b'/' | b'?' | b'#' | 0..=31 | 127) {
                return false;
            }
            index += 3;
            continue;
        }
        // raw components are limited to URI pchar without percent or slash
        if !(byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
                    | b'|'
            ))
        {
            return false;
        }
        index += 1;
    }
    true
}

/// decode one hexadecimal nibble without accepting malformed escapes
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// admit only the three exact supporter mutation targets with optional query text
fn approved_supporter_mutation_target(target: &str, origin: &str) -> bool {
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    matches!(
        path.strip_prefix(origin),
        Some(
            "/api/supporter/preferences" | "/api/supporter/reconcile" | "/api/supporter/management"
        )
    )
}

/// validate one lowercase or uppercase hyphenated UUID without allocating
fn canonical_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

/// perform the two fixed-origin fixture management requests
async fn fixture_management_user_email(
    issuer: &HttpsClient,
    client_id: &str,
    client_secret: &str,
    subject: &str,
) -> Result<Option<String>, FeatureAuthFailure> {
    let deadline = Instant::now() + MANAGEMENT_BUDGET;
    let body = serde_json::to_vec(&ManagementTokenRequest {
        audience: "https://fixture-auth0.invalid/api/v2/",
        client_id,
        client_secret,
        grant_type: "client_credentials",
    })
    .map_err(|_| FeatureAuthFailure::internal())?;
    let response = issuer
        .post_auth0_management_token(body, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    // accept only one successful credential exchange
    if response.status() != StatusCode::OK {
        return Err(FeatureAuthFailure::internal());
    }
    let bytes = response
        .body(MAX_USER_INFO_BYTES, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    let token: ManagementTokenDocument =
        serde_json::from_slice(&bytes).map_err(|_| FeatureAuthFailure::internal())?;
    if token.access_token != FIXTURE_MANAGEMENT_TOKEN {
        return Err(FeatureAuthFailure::internal());
    }
    let target: hyper::Uri = format!(
        "/api/v2/users/{}?fields=email&include_fields=true",
        encode_uri_component(subject)
    )
    .parse()
    .map_err(|_| FeatureAuthFailure::internal())?;
    let response = issuer
        .get_auth0_management_user(target, &token.access_token, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    // match the source's successful-only user lookup
    if response.status() != StatusCode::OK {
        return Err(FeatureAuthFailure::internal());
    }
    let bytes = response
        .body(MAX_USER_INFO_BYTES, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    let user: ManagementUserDocument =
        serde_json::from_slice(&bytes).map_err(|_| FeatureAuthFailure::internal())?;
    Ok(user
        .email
        .and_then(|value| value.as_str().map(str::to_owned)))
}

/// Perform one credential exchange and exact destructive fixture management request.
async fn fixture_delete_management_user(
    issuer: &HttpsClient,
    client_id: &str,
    client_secret: &str,
    subject: &str,
) -> Result<(), FeatureAuthFailure> {
    let deadline = Instant::now() + MANAGEMENT_BUDGET;
    let body = serde_json::to_vec(&ManagementTokenRequest {
        audience: "https://fixture-auth0.invalid/api/v2/",
        client_id,
        client_secret,
        grant_type: "client_credentials",
    })
    .map_err(|_| FeatureAuthFailure::internal())?;
    let response = issuer
        .post_auth0_management_token(body, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    // accept only one successful credential exchange
    if response.status() != StatusCode::OK {
        return Err(FeatureAuthFailure::internal());
    }
    let bytes = response
        .body(MAX_USER_INFO_BYTES, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    let token: ManagementTokenDocument =
        serde_json::from_slice(&bytes).map_err(|_| FeatureAuthFailure::internal())?;
    if token.access_token != FIXTURE_MANAGEMENT_TOKEN {
        return Err(FeatureAuthFailure::internal());
    }
    let target: hyper::Uri = format!("/api/v2/users/{}", encode_uri_component(subject))
        .parse()
        .map_err(|_| FeatureAuthFailure::internal())?;
    let response = issuer
        .delete_auth0_management_user(target, &token.access_token, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    // deletion is complete when Auth0 confirms success or the identity is already absent
    if !response.status().is_success() && response.status() != StatusCode::NOT_FOUND {
        return Err(FeatureAuthFailure::internal());
    }
    Ok(())
}

/// Best-effort revoke the two fixed fixture credential collections.
async fn fixture_revoke_user_credentials(
    issuer: &HttpsClient,
    client_id: &str,
    client_secret: &str,
    subject: &str,
) -> (bool, bool) {
    let deadline = Instant::now() + MANAGEMENT_BUDGET;
    let Ok(token) =
        fixture_management_access_token(issuer, client_id, client_secret, deadline).await
    else {
        return (false, false);
    };
    let subject = encode_uri_component(subject);
    let device_credentials = fixture_revoke_collection(
        issuer,
        &token,
        format!("/api/v2/device-credentials?user_id={subject}"),
        "/api/v2/device-credentials/",
        deadline,
    )
    .await;
    let sessions = fixture_revoke_collection(
        issuer,
        &token,
        format!("/api/v2/users/{subject}/sessions"),
        "/api/v2/sessions/",
        deadline,
    )
    .await;
    (device_credentials, sessions)
}

/// List and delete one synthetic credential collection under one bounded deadline.
async fn fixture_revoke_collection(
    issuer: &HttpsClient,
    token: &str,
    list_target: String,
    delete_prefix: &'static str,
    deadline: Instant,
) -> bool {
    let Ok(target) = list_target.parse() else {
        return false;
    };
    let Ok(response) = issuer
        .get_auth0_revocation_collection(target, token, deadline)
        .await
    else {
        return false;
    };
    // unsupported fixture collections remain truthfully unavailable
    if !response.status().is_success() {
        return false;
    }
    let Ok(bytes) = response.body(MAX_USER_INFO_BYTES, deadline).await else {
        return false;
    };
    let Ok(items) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(items) = items.as_array() else {
        return false;
    };
    // bound fixture fan-out independently of response byte limits
    if items.len() > MAX_MANAGEMENT_REVOCATION_ITEMS {
        return false;
    }
    let mut complete = true;
    // attempt every bounded fixture item before reporting collection capability
    for id in items
        .iter()
        .filter_map(|item| item.get("id").and_then(serde_json::Value::as_str))
    {
        let Ok(target) = format!("{delete_prefix}{}", encode_uri_component(id)).parse() else {
            complete = false;
            continue;
        };
        let response = issuer
            .delete_auth0_revocation_resource(target, token, deadline)
            .await;
        complete &= response.is_ok_and(|response| response.status().is_success());
    }
    complete
}

/// Exchange the fixed fixture client credential for its one expected management token.
async fn fixture_management_access_token(
    issuer: &HttpsClient,
    client_id: &str,
    client_secret: &str,
    deadline: Instant,
) -> Result<String, FeatureAuthFailure> {
    let body = serde_json::to_vec(&ManagementTokenRequest {
        audience: "https://fixture-auth0.invalid/api/v2/",
        client_id,
        client_secret,
        grant_type: "client_credentials",
    })
    .map_err(|_| FeatureAuthFailure::internal())?;
    let response = issuer
        .post_auth0_management_token(body, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    // accept only the synthetic fixture's exact successful credential exchange
    if response.status() != StatusCode::OK {
        return Err(FeatureAuthFailure::internal());
    }
    let bytes = response
        .body(MAX_USER_INFO_BYTES, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    let token: ManagementTokenDocument =
        serde_json::from_slice(&bytes).map_err(|_| FeatureAuthFailure::internal())?;
    (token.access_token == FIXTURE_MANAGEMENT_TOKEN)
        .then_some(token.access_token)
        .ok_or_else(FeatureAuthFailure::internal)
}

/// List one synthetic privacy-minimized directory page through exact fixture egress.
async fn fixture_admin_user_directory(
    issuer: &HttpsClient,
    client_id: &str,
    client_secret: &str,
    page: u64,
    query: Option<&str>,
) -> Result<Auth0DirectoryPage, FeatureAuthFailure> {
    let deadline = Instant::now() + MANAGEMENT_BUDGET;
    let token = fixture_management_access_token(issuer, client_id, client_secret, deadline).await?;
    let mut target = format!(
        "/api/v2/users?fields=user_id%2Cemail&include_fields=true&include_totals=true&page={page}&per_page=25"
    );
    if let Some(query) = query.map(str::trim).filter(|value| !value.is_empty()) {
        let expression = format!("email:*{query}* OR user_id:*{query}*");
        target.push_str("&q=");
        target.push_str(&encode_query_component(&expression));
        target.push_str("&search_engine=v3");
    }
    let target = target.parse().map_err(|_| FeatureAuthFailure::internal())?;
    let response = issuer
        .get_auth0_admin_directory(target, &token, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    if response.status() != StatusCode::OK {
        return Err(FeatureAuthFailure::internal());
    }
    let bytes = response
        .body(MAX_USER_INFO_BYTES, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    parse_fixture_directory_page(&bytes)
}

/// Resolve one exact email from the synthetic management fixture.
async fn fixture_admin_user_by_email(
    issuer: &HttpsClient,
    client_id: &str,
    client_secret: &str,
    email: &str,
) -> Result<Option<Auth0DirectoryUser>, FeatureAuthFailure> {
    let normalized = email.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized.len() > 320 {
        return Ok(None);
    }
    let deadline = Instant::now() + MANAGEMENT_BUDGET;
    let token = fixture_management_access_token(issuer, client_id, client_secret, deadline).await?;
    let target = format!(
        "/api/v2/users-by-email?email={}",
        encode_query_component(email.trim())
    )
    .parse()
    .map_err(|_| FeatureAuthFailure::internal())?;
    let response = issuer
        .get_auth0_admin_directory(target, &token, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    if response.status() != StatusCode::OK {
        return Err(FeatureAuthFailure::internal());
    }
    let bytes = response
        .body(MAX_USER_INFO_BYTES, deadline)
        .await
        .map_err(|_| FeatureAuthFailure::internal())?;
    let users: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| FeatureAuthFailure::internal())?;
    let Some(users) = users.as_array() else {
        return Ok(None);
    };
    Ok(users.iter().find_map(|user| {
        let subject = user.get("user_id")?.as_str()?;
        let email = user.get("email")?.as_str()?;
        (email.trim().to_ascii_lowercase() == normalized).then(|| Auth0DirectoryUser {
            email: Some(email.to_owned()),
            subject: subject.to_owned(),
        })
    }))
}

/// Decode only the bounded identity fields returned by the fixture directory.
fn parse_fixture_directory_page(bytes: &[u8]) -> Result<Auth0DirectoryPage, FeatureAuthFailure> {
    let body: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| FeatureAuthFailure::internal())?;
    let users = body
        .get("users")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if users.len() > 25 {
        return Err(FeatureAuthFailure::internal());
    }
    let items = users
        .iter()
        .filter_map(|user| {
            Some(Auth0DirectoryUser {
                email: user
                    .get("email")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned),
                subject: user.get("user_id")?.as_str()?.to_owned(),
            })
        })
        .collect::<Vec<_>>();
    let total = body
        .get("total")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(items.len() as f64);
    Ok(Auth0DirectoryPage { items, total })
}

/// Percent-encode one query value without allowing structural separators.
fn encode_query_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[(byte >> 4) as usize]));
            encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    encoded
}

/// Decode only the Auth0 profile fields consumed by migration decisions.
fn project_migration_profile(
    value: &serde_json::Value,
    expected_subject: &str,
) -> Option<IosMigrationProfile> {
    let subject = value.get("user_id")?.as_str()?;
    // the Management API lookup must join back to its exact requested subject
    if subject != expected_subject {
        return None;
    }
    let identities = value
        .get("identities")
        .and_then(serde_json::Value::as_array)
        .map(|identities| {
            identities
                .iter()
                .filter_map(|identity| {
                    Some(IosMigrationProviderIdentity {
                        connection: identity.get("connection")?.as_str()?.to_owned(),
                        provider: identity.get("provider")?.as_str()?.to_owned(),
                        user_id: identity.get("user_id")?.as_str()?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(IosMigrationProfile {
        email: value
            .get("email")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        email_verified: value
            .get("email_verified")
            .and_then(serde_json::Value::as_bool)
            == Some(true),
        identities,
        subject: subject.to_owned(),
    })
}

/// Decode only the fixed-origin user-info fields consumed by secondary verification.
fn project_migration_token_profile(value: &serde_json::Value) -> Option<IosMigrationTokenProfile> {
    let subject = value.get("sub")?.as_str()?;
    (!subject.is_empty()).then(|| IosMigrationTokenProfile {
        email: value
            .get("email")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        email_verified: value
            .get("email_verified")
            .and_then(serde_json::Value::as_bool)
            == Some(true),
        subject: subject.to_owned(),
    })
}

/// Match Auth0 link idempotency by provider and provider-local user identity.
fn profile_has_identity(
    profile: &IosMigrationProfile,
    identity: &IosMigrationProviderIdentity,
) -> bool {
    profile.identities.iter().any(|candidate| {
        candidate.provider == identity.provider && candidate.user_id == identity.user_id
    })
}

/// bound one management credential before retaining or transmitting it
fn valid_management_text(value: &str) -> bool {
    !value.is_empty() && value.len() <= 4 * 1024 && !value.contains(['\r', '\n'])
}

/// apply JavaScript encodeURIComponent semantics to one Auth0 subject
fn encode_uri_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    // retain only encodeURIComponent's unescaped ASCII set
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[(byte >> 4) as usize]));
            encoded.push(char::from(HEX[(byte & 0x0f) as usize]));
        }
    }
    encoded
}

#[derive(Clone)]
enum Issuer {
    Fixture(HttpsClient),
    Production(ProductionIssuers),
}

#[derive(Clone)]
struct ProductionIssuers {
    primary: Auth0Verifier,
    tenant: Option<Auth0Verifier>,
}

impl ProductionIssuers {
    /// select one closed-list verifier from the untrusted issuer claim
    fn select(&self, compact: &str) -> Option<&Auth0Verifier> {
        if self.primary.accepts_untrusted_token(compact) {
            Some(&self.primary)
        } else {
            self.tenant
                .as_ref()
                .filter(|tenant| tenant.accepts_untrusted_token(compact))
        }
    }
}

#[derive(Clone)]
enum ManagementIssuer {
    Fixture(HttpsClient),
    Production(Auth0ManagementClient),
}

/// A narrow cloneable Auth0 management identity with no token-verification authority.
#[derive(Clone)]
pub(super) struct AccountDeletionIdentityCapability {
    management: ManagementIssuer,
    management_client_id: Option<Arc<str>>,
    management_client_secret: Option<Arc<str>>,
}

/// Fixed-origin best-effort Auth0 credential revocation after application commit.
pub(super) struct AdminForceSignOutAuth0Capability {
    management: ManagementIssuer,
    management_client_id: Option<Arc<str>>,
    management_client_secret: Option<Arc<str>>,
}

impl AdminForceSignOutAuth0Effects for AdminForceSignOutAuth0Capability {
    /// Report only complete or unavailable capabilities without provider details.
    async fn revoke_auth0_user_credentials<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> AdminAuth0RevocationResult {
        let unavailable = || AdminAuth0RevocationResult {
            device_credentials: AdminAuth0RevocationCapability::Unavailable,
            sessions: AdminAuth0RevocationCapability::Unavailable,
        };
        let (Some(client_id), Some(client_secret)) = (
            self.management_client_id.as_deref(),
            self.management_client_secret.as_deref(),
        ) else {
            return unavailable();
        };
        // reject ambiguous subjects before constructing provider paths
        if subject.is_empty() || subject.len() > 4 * 1024 {
            return unavailable();
        }
        let (device_credentials, sessions) = match &self.management {
            ManagementIssuer::Production(management) => {
                let result = management
                    .revoke_user_credentials(client_id, client_secret, subject)
                    .await;
                (result.device_credentials, result.sessions)
            }
            ManagementIssuer::Fixture(issuer) => {
                fixture_revoke_user_credentials(issuer, client_id, client_secret, subject).await
            }
        };
        AdminAuth0RevocationResult {
            // map only observed completion into the public capability
            device_credentials: if device_credentials {
                AdminAuth0RevocationCapability::Complete
            } else {
                AdminAuth0RevocationCapability::Unavailable
            },
            // keep the session capability independent from refresh credentials
            sessions: if sessions {
                AdminAuth0RevocationCapability::Complete
            } else {
                AdminAuth0RevocationCapability::Unavailable
            },
        }
    }
}

impl AccountDeletionIdentity for AccountDeletionIdentityCapability {
    type Error = FeatureAuthFailure;

    /// Delete only the verified subject supplied by the admitted account route.
    async fn delete_auth0_user<'a>(&'a mut self, subject: &'a str) -> Result<(), Self::Error> {
        let (Some(client_id), Some(client_secret)) = (
            self.management_client_id.as_deref(),
            self.management_client_secret.as_deref(),
        ) else {
            return Err(FeatureAuthFailure::internal());
        };
        // fail closed before constructing a destructive management path
        if subject.is_empty() || subject.len() > 4 * 1024 {
            return Err(FeatureAuthFailure::internal());
        }
        match &self.management {
            ManagementIssuer::Production(management) => management
                .delete_user(client_id, client_secret, subject)
                .await
                .map_err(|_| FeatureAuthFailure::internal()),
            ManagementIssuer::Fixture(issuer) => {
                fixture_delete_management_user(issuer, client_id, client_secret, subject).await
            }
        }
    }
}

/// Cloneable fixed-origin Auth0 capabilities used by the three migration routes.
#[derive(Clone)]
pub(super) struct IosMigrationEffectsCapability {
    issuer: Issuer,
    management: ManagementIssuer,
    management_client_id: Option<Arc<str>>,
    management_client_secret: Option<Arc<str>>,
}

impl IosMigrationEffectsCapability {
    /// Borrow configured management credentials or fail without provider traffic.
    fn credentials(&self) -> Result<(&str, &str), FeatureAuthFailure> {
        match (
            self.management_client_id.as_deref(),
            self.management_client_secret.as_deref(),
        ) {
            (Some(client_id), Some(client_secret)) => Ok((client_id, client_secret)),
            _ => Err(FeatureAuthFailure::internal()),
        }
    }

    /// Read one fixed-origin management JSON document and retain its provider status.
    async fn management_get(
        &self,
        target: hyper::Uri,
    ) -> Result<(StatusCode, Vec<u8>), FeatureAuthFailure> {
        let (client_id, client_secret) = self.credentials()?;
        match &self.management {
            ManagementIssuer::Production(management) => management
                .migration_get(client_id, client_secret, target)
                .await
                .map(|(status, bytes)| (status, bytes.to_vec()))
                .map_err(|_| FeatureAuthFailure::internal()),
            ManagementIssuer::Fixture(issuer) => {
                let deadline = Instant::now() + MANAGEMENT_BUDGET;
                let token =
                    fixture_management_access_token(issuer, client_id, client_secret, deadline)
                        .await?;
                let response = issuer
                    .get_auth0_migration_management(target, &token, deadline)
                    .await
                    .map_err(|_| FeatureAuthFailure::internal())?;
                let status = response.status();
                let body = response
                    .body(MAX_USER_INFO_BYTES, deadline)
                    .await
                    .map_err(|_| FeatureAuthFailure::internal())?;
                Ok((status, body.to_vec()))
            }
        }
    }

    /// Write one fixed-origin management JSON document and retain its provider status.
    async fn management_post(
        &self,
        target: hyper::Uri,
        body: Vec<u8>,
    ) -> Result<StatusCode, FeatureAuthFailure> {
        let (client_id, client_secret) = self.credentials()?;
        match &self.management {
            ManagementIssuer::Production(management) => management
                .migration_post(client_id, client_secret, target, body)
                .await
                .map_err(|_| FeatureAuthFailure::internal()),
            ManagementIssuer::Fixture(issuer) => {
                let deadline = Instant::now() + MANAGEMENT_BUDGET;
                let token =
                    fixture_management_access_token(issuer, client_id, client_secret, deadline)
                        .await?;
                issuer
                    .post_auth0_migration_management(target, &token, body, deadline)
                    .await
                    .map(|response| response.status())
                    .map_err(|_| FeatureAuthFailure::internal())
            }
        }
    }

    /// Read and validate one exact management profile projection.
    async fn read_profile(&self, subject: &str) -> Result<IosMigrationProfile, FeatureAuthFailure> {
        // bound the encoded path before selecting a management request
        if subject.is_empty() || subject.len() > 4 * 1024 {
            return Err(FeatureAuthFailure::internal());
        }
        let target: hyper::Uri = format!(
            "/api/v2/users/{}?fields=user_id%2Cemail%2Cemail_verified%2Cidentities&include_fields=true",
            encode_uri_component(subject)
        )
        .parse()
        .map_err(|_| FeatureAuthFailure::internal())?;
        let (status, body) = self.management_get(target).await?;
        if !status.is_success() {
            return Err(FeatureAuthFailure::internal());
        }
        let value: serde_json::Value =
            serde_json::from_slice(&body).map_err(|_| FeatureAuthFailure::internal())?;
        project_migration_profile(&value, subject).ok_or_else(FeatureAuthFailure::internal)
    }

    /// send the provider job with only the previously established subject
    async fn submit_verification_email(&self, subject: &str) -> Result<(), FeatureAuthFailure> {
        let target = "/api/v2/jobs/verification-email"
            .parse()
            .map_err(|_| FeatureAuthFailure::internal())?;
        let body = serde_json::to_vec(&serde_json::json!({ "user_id": subject }))
            .map_err(|_| FeatureAuthFailure::internal())?;
        // keep unsuccessful or uncertain provider results out of the success response
        if !self.management_post(target, body).await?.is_success() {
            return Err(FeatureAuthFailure::internal());
        }
        Ok(())
    }
}

impl IosMigrationEffects for IosMigrationEffectsCapability {
    type Error = FeatureAuthFailure;

    /// Reproduce the source trim and en-US lowercase behavior for ordinary email text.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        let normalized = email?.trim().to_lowercase();
        (!normalized.is_empty()).then_some(normalized)
    }

    /// Read one exact management profile for the requested authenticated subject.
    async fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> Result<IosMigrationProfile, Self::Error> {
        self.read_profile(subject).await
    }

    /// Resolve an opaque secondary token only through its selected fixed Auth0 origin.
    async fn token_profile<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> Result<IosMigrationTokenProfile, Self::Error> {
        let value = match &self.issuer {
            Issuer::Production(issuers) => issuers
                .select(access_token)
                .ok_or_else(FeatureAuthFailure::internal)?
                .migration_user_info(access_token)
                .await
                .map_err(|_| FeatureAuthFailure::internal())?,
            Issuer::Fixture(issuer) => {
                let deadline = Instant::now() + USER_INFO_BUDGET;
                let response = issuer
                    .get_auth0_user_info(access_token, deadline)
                    .await
                    .map_err(|_| FeatureAuthFailure::internal())?;
                if !response.status().is_success() {
                    return Err(FeatureAuthFailure::internal());
                }
                let body = response
                    .body(MAX_USER_INFO_BYTES, deadline)
                    .await
                    .map_err(|_| FeatureAuthFailure::internal())?;
                serde_json::from_slice(&body).map_err(|_| FeatureAuthFailure::internal())?
            }
        };
        project_migration_token_profile(&value).ok_or_else(FeatureAuthFailure::internal)
    }

    /// Find the exact database identity and submit one verification-email job.
    async fn send_verification<'effect>(
        &'effect self,
        connection: &'static str,
        email: &'effect str,
        provider: &'static str,
    ) -> Result<IosMigrationVerificationOutcome, Self::Error> {
        // only the installed database identity selector may reach Auth0 search
        if connection != AUTH0_DATABASE_CONNECTION || provider != "auth0" {
            return Err(FeatureAuthFailure::internal());
        }
        let normalized = self.normalize_email_en_us(Some(email));
        let Some(normalized) = normalized.filter(|value| value.encode_utf16().count() <= 320)
        else {
            return Ok(IosMigrationVerificationOutcome::UserNotFound);
        };
        let target: hyper::Uri = format!(
            "/api/v2/users-by-email?email={}",
            encode_uri_component(email.trim())
        )
        .parse()
        .map_err(|_| FeatureAuthFailure::internal())?;
        let (status, body) = self.management_get(target).await?;
        if !status.is_success() {
            return Err(FeatureAuthFailure::internal());
        }
        let users: serde_json::Value =
            serde_json::from_slice(&body).map_err(|_| FeatureAuthFailure::internal())?;
        let Some(users) = users.as_array() else {
            return Ok(IosMigrationVerificationOutcome::UserNotFound);
        };
        let candidate = users.iter().find_map(|value| {
            let subject = value.get("user_id")?.as_str()?;
            let candidate_email = value.get("email")?.as_str()?;
            let profile = project_migration_profile(value, subject)?;
            (self.normalize_email_en_us(Some(candidate_email)).as_deref() == Some(&normalized)
                && profile.identities.iter().any(|identity| {
                    identity.connection == connection && identity.provider == provider
                }))
            .then_some((subject.to_owned(), profile.email_verified))
        });
        let Some((subject, verified)) = candidate else {
            return Ok(IosMigrationVerificationOutcome::UserNotFound);
        };
        if verified {
            return Ok(IosMigrationVerificationOutcome::AlreadyVerified);
        }
        self.submit_verification_email(&subject).await?;
        Ok(IosMigrationVerificationOutcome::Sent)
    }

    /// Re-read idempotency, submit one link, and recover only a confirmed link race.
    async fn link_identity<'effect>(
        &'effect self,
        primary_subject: &'effect str,
        secondary: &'effect IosMigrationProviderIdentity,
    ) -> Result<IosMigrationLinkResponseStatus, Self::Error> {
        let primary = self.read_profile(primary_subject).await?;
        if profile_has_identity(&primary, secondary) {
            return Ok(IosMigrationLinkResponseStatus::AlreadyLinked);
        }
        let target: hyper::Uri = format!(
            "/api/v2/users/{}/identities",
            encode_uri_component(primary_subject)
        )
        .parse()
        .map_err(|_| FeatureAuthFailure::internal())?;
        let body = serde_json::to_vec(&serde_json::json!({
            "provider": secondary.provider,
            "user_id": secondary.user_id,
        }))
        .map_err(|_| FeatureAuthFailure::internal())?;
        let status = self.management_post(target, body).await?;
        if status.is_success() {
            return Ok(IosMigrationLinkResponseStatus::Linked);
        }
        // only Auth0's conflict statuses permit one idempotency re-read
        if matches!(status, StatusCode::BAD_REQUEST | StatusCode::CONFLICT)
            && profile_has_identity(&self.read_profile(primary_subject).await?, secondary)
        {
            return Ok(IosMigrationLinkResponseStatus::AlreadyLinked);
        }
        Err(FeatureAuthFailure::internal())
    }
}

#[derive(Deserialize)]
struct UserInfoDocument {
    email: Option<serde_json::Value>,
    #[serde(rename = "sub")]
    subject: String,
}

#[derive(Serialize)]
struct ManagementTokenRequest<'request> {
    audience: &'static str,
    client_id: &'request str,
    client_secret: &'request str,
    grant_type: &'static str,
}

#[derive(Deserialize)]
struct ManagementTokenDocument {
    access_token: String,
}

#[derive(Deserialize)]
struct ManagementUserDocument {
    email: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct FeatureAuthConfigurationError;

/// Preserve only the public middleware status and generated challenge.
#[derive(Debug)]
pub(super) struct FeatureAuthFailure {
    status: Option<u16>,
    challenge: Option<Cow<'static, str>>,
}

impl FeatureAuthFailure {
    /// Project the same fields consumed by the ordinary API error owner.
    pub(super) fn hints(&self) -> ErrorHints<'_> {
        ErrorHints {
            status: self.status.map(f64::from),
            status_code: None,
            canonical_challenge: ChallengeHint::Nullish,
            lowercase_challenge: self
                .challenge
                .as_deref()
                .map_or(ChallengeHint::Nullish, ChallengeHint::Text),
        }
    }

    /// Fail closed without exposing provider, proof, or persistence details.
    fn internal() -> Self {
        Self {
            status: None,
            challenge: None,
        }
    }
}

struct Guard<'target> {
    canonical_target: &'target str,
    issuer: Issuer,
    now_milliseconds: i64,
    revocation: RevocationStore,
}

impl OAuthVerificationEffects for Guard<'_> {
    type Error = FeatureAuthFailure;

    /// accept only the selected exact TLS route
    fn canonical_target<'request>(
        &mut self,
        input: &AuthInput<'request>,
    ) -> Result<Cow<'request, str>, Self::Error> {
        let suffix = input
            .request_url
            .strip_prefix(self.canonical_target)
            .filter(|suffix| suffix.is_empty() || suffix.starts_with('?'))
            .ok_or_else(FeatureAuthFailure::internal)?;
        let canonical_length = input.request_url.len() - suffix.len();
        Ok(Cow::Borrowed(&input.request_url[..canonical_length]))
    }

    /// Verify the compact token through pinned loopback discovery and JWKS.
    async fn verify_access_token(
        &mut self,
        token: &str,
    ) -> Result<VerifiedAccessToken, Self::Error> {
        match &self.issuer {
            Issuer::Fixture(issuer) => auth0_fixture_https::verify_access_token(issuer, token)
                .await
                .map_err(|_| FeatureAuthFailure::internal()),
            Issuer::Production(issuers) => issuers
                .select(token)
                .ok_or_else(FeatureAuthFailure::internal)?
                .verify_access_token(token, self.now_milliseconds)
                .await
                .map_err(|_| FeatureAuthFailure::internal()),
        }
    }

    /// Require the signed proof to bind the selected token, method, and URL.
    async fn verify_proof(&mut self, proof: VerifyProof<'_>) -> Result<(), Self::Error> {
        dpop_fixture::verify_proof(dpop_fixture::DpopProofInput {
            access_token: proof.access_token,
            proof: proof.dpop_jws,
            confirmation_thumbprint: proof.thumbprint,
            method: proof.method,
            canonical_request_url: proof.canonical_request_url,
            now_milliseconds: self.now_milliseconds,
        })
        .map_err(|_| FeatureAuthFailure::internal())
    }
}

impl AuthEffects for Guard<'_> {
    type Error = FeatureAuthFailure;

    /// Retain token-selection status and challenges after cryptographic verification.
    async fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> Result<ValidatedJwt<'request>, Self::Error> {
        validate_oauth_request(mode, &request, self)
            .await
            .map_err(project_oauth_failure)
    }

    /// Admit no identity before its persisted inclusive watermark check completes.
    async fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> Result<bool, Self::Error> {
        token_is_revoked(
            &mut self.revocation,
            subject,
            issued_at_seconds,
            self.now_milliseconds,
            RevocationScope::Standalone,
        )
        .await
        .map_err(|_| FeatureAuthFailure::internal())
    }
}

/// Reduce verifier failures to the installed middleware's public error contract.
fn project_oauth_failure(
    failure: OAuthVerificationError<FeatureAuthFailure>,
) -> FeatureAuthFailure {
    match failure {
        OAuthVerificationError::Selection(rejection) => FeatureAuthFailure {
            status: Some(rejection.status()),
            challenge: Some(rejection.challenge()),
        },
        OAuthVerificationError::AccessToken { challenge, .. } => FeatureAuthFailure {
            status: Some(401),
            challenge: challenge.challenge(Some(("invalid_token", "Invalid JWT"))),
        },
        OAuthVerificationError::Proof { challenge, .. } => FeatureAuthFailure {
            status: Some(401),
            challenge: challenge.challenge(Some(("invalid_dpop_proof", "Invalid DPoP proof"))),
        },
        OAuthVerificationError::Target(_) => FeatureAuthFailure::internal(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    /// Erasure proofs bind to their own route and the configured origin.
    fn wallet_proofs_are_route_and_origin_bound() {
        let dev_erase = "https://dev.ferry.fyi/api/user/tickets/email/erase";
        assert_eq!(approved_ticket_wallet_target(true, "POST", dev_erase), Some(dev_erase));
        assert_eq!(approved_ticket_wallet_target(false, "POST", dev_erase), None);
        assert_eq!(approved_ticket_wallet_target(true, "GET", dev_erase), None);
        assert_eq!(approved_ticket_wallet_target(
            true, "POST", "https://outside.example/api/user/tickets/email/erase",
        ), None);
        assert_eq!(approved_ticket_wallet_target(
            true, "POST", "https://dev.ferry.fyi/api/user/tickets/email/erase?any=1",
        ), None);
        let import = "https://ferry.fyi/api/tickets/import-pdf-v1";
        assert_eq!(approved_ticket_wallet_target(false, "POST", import), Some(import));
        assert_eq!(approved_ticket_wallet_target(false, "GET", import), None);
        assert_eq!(approved_ticket_wallet_target(true, "POST", import), None);
        assert_eq!(approved_ticket_wallet_target(
            false, "POST", "https://ferry.fyi/api/tickets/render-pdf-v1",
        ), None);
    }

    /// keep dynamic owner targets inside the installed exact route set
    #[test]
    fn admin_target_allowlist_is_closed() {
        let approved_admin_target = |target| super::approved_admin_target(target, ADMIN_ORIGIN);
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/content/announcements/123e4567-e89b-12d3-a456-426614174000?draft=1"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/terminal-locations/12"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/ads/campaigns/123e4567-e89b-12d3-a456-426614174000/shares"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/ads/reports/campaigns/123e4567-e89b-12d3-a456-426614174000.csv"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/ads/placements/schedule--21--16"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/leaderboards/subjects/auth0%7Cfixture/reset"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/openai-cameras"
        ));
        assert!(!approved_admin_target(""));
        assert!(!approved_admin_target(
            "https://evil.invalid/api/admin/operations"
        ));
        assert!(!approved_admin_target(
            "https://ferry.fyi/api/admin/terminal-locations/12/extra"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/notifications"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/notifications/pause"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/notifications/resume"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/notifications/broadcast/preview"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/notifications/targeted/auth0%7Cfixture/preview"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/users/auth0%7Cfixture"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/users/auth0%7Cfixture/force-sign-out"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/notifications/broadcast/send"
        ));
        assert!(!approved_admin_target(
            "https://ferry.fyi/api/admin/notifications/broadcast/send/extra"
        ));
        assert!(approved_admin_target(
            "https://ferry.fyi/api/admin/operations/wsf-long-refresh/run"
        ));
        assert!(!approved_admin_target(
            "https://ferry.fyi/api/admin/operations/wsf%2Flong/run"
        ));
        assert!(!approved_admin_target(
            "https://ferry.fyi/api/admin/ads/campaigns/not-a-uuid/shares"
        ));
        assert!(!approved_admin_target(
            "https://ferry.fyi/api/admin/leaderboards/subjects/auth0%2Fescaped/reset"
        ));
        assert!(!approved_admin_target(
            "https://ferry.fyi/api/admin/users/auth0%2Fescaped"
        ));
        assert!(super::approved_admin_target(
            "https://dev.ferry.fyi/api/admin/features",
            super::super::CAMERA_DEVELOPMENT_ORIGIN,
        ));
        assert!(!approved_admin_target(
            "https://dev.ferry.fyi/api/admin/features"
        ));
        assert!(!super::approved_admin_target(
            "https://dev.ferry.fyi.invalid/api/admin/features",
            super::super::CAMERA_DEVELOPMENT_ORIGIN,
        ));
    }

    /// keep supporter mutation auth out of neighboring paths
    #[test]
    fn supporter_mutation_target_allowlist_is_closed() {
        let public = super::super::deployment_profile::BASE_ORIGIN;
        let development = super::super::CAMERA_DEVELOPMENT_ORIGIN;
        assert!(approved_supporter_mutation_target(
            "https://ferry.fyi/api/supporter/preferences?source=app",
            public,
        ));
        assert!(approved_supporter_mutation_target(
            "https://ferry.fyi/api/supporter/reconcile",
            public,
        ));
        assert!(approved_supporter_mutation_target(
            "https://ferry.fyi/api/supporter/management",
            public,
        ));
        assert!(!approved_supporter_mutation_target(
            "https://ferry.fyi/api/supporter/management/extra",
            public,
        ));
        assert!(approved_supporter_mutation_target(
            "https://dev.ferry.fyi/api/supporter/preferences",
            development,
        ));
        assert!(!approved_supporter_mutation_target(
            "https://dev.ferry.fyi/api/supporter/preferences",
            public,
        ));
    }

    /// Keep optional ad authentication out of neighboring and foreign routes.
    #[test]
    fn ad_target_allowlist_is_closed() {
        assert!(approved_ad_target(
            "https://ferry.fyi/api/ads/exposures",
            ADS_ORIGIN
        ));
        assert!(approved_ad_target(
            "https://ferry.fyi/api/ads/measure",
            ADS_ORIGIN
        ));
        assert!(approved_ad_target(
            "https://ferry.fyi/api/ads/click",
            ADS_ORIGIN
        ));
        assert!(approved_ad_target(
            "https://dev.ferry.fyi/api/ads/exposures",
            DEVELOPMENT_ADS_ORIGIN
        ));
        assert!(!approved_ad_target("https://ferry.fyi/api/ads", ADS_ORIGIN));
        assert!(!approved_ad_target(
            "https://ferry.fyi/api/ads/exposures/extra",
            ADS_ORIGIN
        ));
        assert!(!approved_ad_target(
            "https://evil.invalid/api/ads/exposures",
            ADS_ORIGIN
        ));
        assert!(!approved_ad_target(
            "https://dev.ferry.fyi/api/ads/exposures",
            ADS_ORIGIN
        ));
    }

    /// Keep foreground auth out of public, automatic, malformed, and wrong-method routes.
    #[test]
    fn foreground_leaderboard_target_allowlist_is_closed() {
        assert!(approved_foreground_leaderboard_target(
            "GET",
            "https://ferry.fyi/api/leaderboards/preferences",
            LEADERBOARD_ORIGIN
        ));
        assert!(approved_foreground_leaderboard_target(
            "POST",
            "https://ferry.fyi/api/leaderboards/checkins/terminals",
            LEADERBOARD_ORIGIN
        ));
        assert!(approved_foreground_leaderboard_target(
            "HEAD",
            "https://ferry.fyi/api/leaderboards/checkins/vessels/123/status",
            LEADERBOARD_ORIGIN
        ));
        assert!(approved_foreground_leaderboard_target(
            "PUT",
            "https://dev.ferry.fyi/api/leaderboards/preferences",
            DEVELOPMENT_LEADERBOARD_ORIGIN
        ));
        assert!(!approved_foreground_leaderboard_target(
            "POST",
            "https://ferry.fyi/api/leaderboards/preferences",
            LEADERBOARD_ORIGIN
        ));
        assert!(!approved_foreground_leaderboard_target(
            "GET",
            "https://ferry.fyi/api/leaderboards/automatic/enrollments",
            LEADERBOARD_ORIGIN
        ));
        assert!(!approved_foreground_leaderboard_target(
            "GET",
            "https://ferry.fyi/api/leaderboards/checkins/terminals/%2F/status",
            LEADERBOARD_ORIGIN
        ));
        assert!(!approved_foreground_leaderboard_target(
            "GET",
            "https://evil.invalid/api/leaderboards/preferences",
            LEADERBOARD_ORIGIN
        ));
        assert!(!approved_foreground_leaderboard_target(
            "GET",
            "https://dev.ferry.fyi/api/leaderboards/preferences",
            LEADERBOARD_ORIGIN
        ));
    }
}
