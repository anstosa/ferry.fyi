use std::{
    future::{Future, ready},
    marker::PhantomData,
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_ad_campaign_routes::{
            AdminAdCampaignMutationFailure, AdminAdCampaignObject, AdminAdCampaignPlacementFilter,
        },
        admin_ad_configuration_routes::{
            AdminAdConfigurationMutationFailure, AdminAdConfigurationObject,
        },
        admin_ad_inventory_route::{AdminAdInventoryEffectFailure, AdminAdInventoryRequest},
        admin_content_policy::{
            AdminAnnouncement, AdminContent, AdminContentMutationFailure, AdminContentObject,
            CrawlerPolicy, LeaderboardDiscovery, MaintenanceBanner, SiteSettings,
        },
        admin_feature_policy::{AdminFeaturePolicyState, AdminFeaturePolicyUpdate},
        admin_leaderboard_moderation::{
            AdminLeaderboardDeleteResult, AdminLeaderboardHiddenResult, AdminLeaderboardMetrics,
            AdminLeaderboardResetResult, AdminLeaderboardSubjectRequest,
            AdminLeaderboardSubjectState,
        },
        admin_notification_policy::{
            AdminNotificationPreview, AdminNotificationPreviewInput, NotificationDashboard,
            NotificationPolicy,
        },
        admin_openai_camera::{AdminOpenaiCameraStatusInputs, OpenaiCameraPipelineState},
        admin_operations_route::{
            AdminOperationName, AdminOperationRunResult, AdminOperationState,
        },
        admin_terminal_locations::AdminTerminalLocationSaveFailure,
        admin_ticket_settings::{AdminTicketLookupSettings, AdminTicketSettingsMutationFailure},
        admin_user_support::AdminUserSupportIdentity,
        admin_users_list::{
            AdminUserList, AdminUsersListQuery, AdminUsersListRequest, AdminUsersQueryValue,
        },
        public_content_read::StartedPublicRead,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
    },
    contract::{
        AdminTerminalLocation, AdminTerminalLocationsResponse, TerminalLocationPoints, WsfStatus,
        generated_ads::{
            AdCampaign, AdCampaignReport, AdConfiguration, AdInventoryReport, AdReportShareCreated,
            AdReportShareSummary,
        },
    },
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminConfirmationJsonValue},
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
    persistence::admin_user_support_sql::{
        AdminUserSupportProfileRow, AdminUserSupportSettingsRow, AdminUserSupportSettled,
        AdminUserSupportSqlError, AdminUserSupportSubjectBind, StartedAdminUserSupportRead,
    },
};

const SUBJECT: &str = "auth0|admin-read-composition";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every composition fixture is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected composition codec")
    }

    /// Reject codec completion because every composition fixture is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected composition codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because decoded sidecars remain independently supplied.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected composition parser")
    }
}

/// Complete real bodyless ordinary parsing and policy admission.
pub(in crate::api) fn parsed(
    method: &'static str,
    target: &'static str,
) -> OrdinaryParsedDispatch<'static, ()> {
    parsed_in_environment(method, target, OrdinaryRuntimeEnvironment::Production)
}

/// Admit a bodyless fixture with the exact runtime-owned production flag.
pub(in crate::api) fn parsed_in_environment(
    method: &'static str,
    target: &'static str,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryParsedDispatch<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: environment == OrdinaryRuntimeEnvironment::Production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("composition fixture did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("composition parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.77").unwrap(),
                now_ms: 1_000,
                partition_digest: [7, 7, 7, 7, 7, 7],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// Poll one deliberately ready source-only graph without an async runtime.
pub(in crate::api) fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every fixture effect is deliberately ready on its first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("composition fixture remained pending"),
    }
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// Return one validated synthetic identity only through required authentication.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(100.0),
            access_token: input.authorization,
        }))
    }

    /// Keep the fixture identity outside the inert revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// Obtain the opaque user only through the existing required-auth owner.
pub(in crate::api) fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer composition-owner"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://ferry.fyi/api/admin/content",
    };
    // retain only the verified user variant
    match settle(authorize(AuthMode::Required, input, &mut RequiredAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required auth did not produce a composition user")
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::api) enum IdentityResult {
    Other,
    Unavailable,
}

pub(in crate::api) struct Effects {
    identity: IdentityResult,
    trace: Mutex<Vec<&'static str>>,
}

impl Effects {
    /// Build one fail-closed owner boundary with no reachable business effect.
    pub(in crate::api) fn new(identity: IdentityResult) -> Self {
        Self {
            identity,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// copy the observed owner effect order for sibling composition tests.
    pub(in crate::api) fn trace(&self) -> Vec<&'static str> {
        self.trace.lock().unwrap().clone()
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze owner cache time for deterministic refusal behavior.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return either a nonowner or an unavailable identity decision.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "Bearer composition-owner");
        self.trace.lock().unwrap().push("owner");
        // choose the exact fail-closed owner outcome requested by the fixture
        match self.identity {
            IdentityResult::Other => ready(Ok(OwnerIdentity {
                email: Some("other@example.invalid".into()),
                subject: SUBJECT.into(),
            })),
            IdentityResult::Unavailable => ready(Err(())),
        }
    }

    /// Keep compatibility lookup unavailable for both refusal fixtures.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// Reject mutation confirmation at the read-only composition boundary.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("read composition reached confirmation")
    }
}

impl AdminFeaturePolicyEffects for Effects {
    type FeatureError = ();

    /// Keep feature effects unreachable after owner refusal.
    fn read_feature(
        &self,
        _: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        ready(Err(()))
    }

    /// Keep feature mutations outside this composition.
    fn update_feature(
        &self,
        _: FeatureFlagName,
        _: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, Self::FeatureError>> + Send {
        ready(Err(()))
    }
}

impl AdminTerminalLocationEffects for Effects {
    type ListError = ();

    /// Keep terminal reads unreachable after owner refusal.
    fn list_locations(
        &self,
    ) -> impl Future<Output = Result<AdminTerminalLocationsResponse, Self::ListError>> + Send {
        ready(Err(()))
    }

    /// Keep terminal mutations outside this composition.
    fn save_locations<'effect>(
        &'effect self,
        _: &'effect str,
        _: TerminalLocationPoints,
    ) -> impl Future<Output = Result<AdminTerminalLocation, AdminTerminalLocationSaveFailure>>
    + Send
    + 'effect {
        ready(Err(AdminTerminalLocationSaveFailure::Private))
    }
}

impl AdminOperationsEffects for Effects {
    type ServiceError = ();

    /// Keep operation registry reads unreachable after owner refusal.
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// Keep operation execution outside this composition.
    fn run_operation(
        &self,
        _: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

impl AdminTicketSettingsEffects for Effects {
    type ReadError = ();

    /// Keep settings persistence unreachable after owner refusal.
    fn read_settings(
        &self,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, Self::ReadError>> + Send {
        ready(Err(()))
    }

    /// Keep settings mutations outside this composition.
    fn save_settings(
        &self,
        _: Vec<(String, AdminConfirmationJsonValue)>,
    ) -> impl Future<Output = Result<AdminTicketLookupSettings, AdminTicketSettingsMutationFailure>> + Send
    {
        ready(Err(AdminTicketSettingsMutationFailure::NonError))
    }

    /// Keep runtime resets outside this composition.
    fn reset_lookup_runtime(&self) -> Result<(), AdminTicketSettingsMutationFailure> {
        Err(AdminTicketSettingsMutationFailure::NonError)
    }
}

impl AdminUsersListEffects for Effects {
    type ListError = ();

    /// Keep directory reads unreachable after owner refusal.
    fn list_ferry_users<'effect>(
        &'effect self,
        _: AdminUsersListRequest<'effect>,
    ) -> impl Future<Output = Result<AdminUserList, Self::ListError>> + Send + 'effect {
        ready(Err(()))
    }
}

#[derive(Clone, Copy)]
pub(in crate::api) struct Failure;

impl AdminUserSupportPublicFailure for Failure {
    /// Expose one bounded public failure value for the unused support port.
    fn javascript_error_message(&self) -> Option<&str> {
        Some("unreachable support effect")
    }
}

impl AdminUserSupportIdentityEffects for Effects {
    type LookupError = Failure;

    /// Keep support email lookup unreachable after owner refusal.
    fn find_by_exact_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<AdminUserSupportIdentity>, Self::LookupError>> + Send + 'effect
    {
        ready(Err(Failure))
    }

    /// Keep support subject lookup unreachable after owner refusal.
    fn email_for_subject<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::LookupError>> + Send + 'effect {
        ready(Err(Failure))
    }
}

impl AdminContentPolicyEffects for Effects {
    type ReadError = ();

    /// Keep content reads unreachable after owner refusal.
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send {
        ready(Err(()))
    }

    /// Keep announcement creation outside this composition.
    fn create_announcement(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep announcement updates outside this composition.
    fn save_announcement<'effect>(
        &'effect self,
        _: &'effect str,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect
    {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep maintenance mutation outside this composition.
    fn set_maintenance(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep site settings mutation outside this composition.
    fn save_site_settings(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep crawler mutation outside this composition.
    fn set_crawler_policy(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep leaderboard discovery mutation outside this composition.
    fn set_leaderboard_discovery(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send
    {
        ready(Err(AdminContentMutationFailure::NonError))
    }
}

impl AdminNotificationPolicyEffects for Effects {
    type ServiceError = ();

    /// Keep notification reads unreachable after owner refusal.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// Keep notification mutation outside this composition.
    fn set_notifications_paused(
        &self,
        _: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// Keep notification preview outside this read composition.
    fn preview_notification(
        &self,
        _: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

impl AdminLeaderboardModerationEffects for Effects {
    type ServiceError = ();

    /// Keep metrics reads unreachable after owner refusal.
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// Keep subject reads unreachable after owner refusal.
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        _: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep deletion outside this composition.
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep profile hiding outside this composition.
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        _: &'effect str,
        _: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep profile reset outside this composition.
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Reject mutation operation membership at the read boundary.
    fn is_admin_operation_name(&self, _: AdminOperationName) -> bool {
        false
    }

    /// Keep operation execution outside this composition.
    fn run_admin_operation(
        &self,
        _: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

impl AdminOpenaiCameraEffects for Effects {
    type CacheError = ();

    /// Keep camera input assembly unreachable after owner refusal.
    fn status_inputs(&self) -> AdminOpenaiCameraStatusInputs {
        panic!("owner refusal reached camera inputs")
    }

    /// Keep cached camera reads unreachable after owner refusal.
    fn read_cached_state(
        &self,
    ) -> impl Future<Output = Result<OpenaiCameraPipelineState, Self::CacheError>> + Send {
        ready(Err(()))
    }
}

impl AdminAdConfigurationEffects for Effects {
    type ReadError = ();

    /// Reject mutation placement validation at the read boundary.
    fn is_safe_placement_key(&self, _: &str) -> bool {
        false
    }

    /// Keep ad configuration reads unreachable after owner refusal.
    fn get_admin_ads(
        &self,
    ) -> impl Future<Output = Result<AdConfiguration, Self::ReadError>> + Send {
        ready(Err(()))
    }

    /// Keep global ad mutation outside this composition.
    fn set_ads_enabled(
        &self,
        _: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>> + Send
    {
        ready(Err(AdminAdConfigurationMutationFailure::NonError))
    }

    /// Keep placement mutation outside this composition.
    fn save_ad_placement<'effect>(
        &'effect self,
        _: &'effect str,
        _: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdConfigurationMutationFailure::NonError))
    }
}

impl AdminAdCampaignRoutesEffects for Effects {
    type ReadError = ();

    /// Reject mutation placement validation at the read boundary.
    fn is_canonical_placement_key(&self, _: &str) -> bool {
        false
    }

    /// Keep campaign reads unreachable after owner refusal.
    fn list_ad_campaigns<'effect>(
        &'effect self,
        _: Option<&'effect str>,
    ) -> impl Future<Output = Result<Vec<AdCampaign>, Self::ReadError>> + Send + 'effect {
        ready(Err(()))
    }

    /// Keep campaign scheduling outside this composition.
    fn schedule_ad_campaign(
        &self,
        _: AdminAdCampaignObject,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// Keep campaign ending outside this composition.
    fn end_ad_campaign<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send + 'effect
    {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// Keep campaign reports unreachable after owner refusal.
    fn get_ad_campaign_report<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdCampaignReport, Self::ReadError>> + Send + 'effect {
        ready(Err(()))
    }

    /// Reject CSV projection because no report can be read.
    fn campaign_report_csv(&self, _: &AdCampaignReport) -> String {
        panic!("owner refusal reached campaign CSV")
    }

    /// Keep report shares unreachable after owner refusal.
    fn list_ad_report_shares<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Vec<AdReportShareSummary>, Self::ReadError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep share creation outside this composition.
    fn create_ad_report_share<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareCreated, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// Keep share revocation outside this composition.
    fn revoke_ad_report_share<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareSummary, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }
}

impl AdminAdInventoryEffects for Effects {
    /// Keep inventory reads unreachable after owner refusal.
    fn get_inventory_report<'effect>(
        &'effect self,
        _: AdminAdInventoryRequest<'effect>,
    ) -> impl Future<Output = Result<AdInventoryReport, AdminAdInventoryEffectFailure>> + Send + 'effect
    {
        ready(Err(AdminAdInventoryEffectFailure::NonError))
    }
}

pub(in crate::api) struct NoPublicRead;

impl StartedPublicRead for NoPublicRead {
    type Output = FeatureFlagRow;
    type Error = ();

    /// Keep legacy public feature reads unreachable for ticket settings requests.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Err(()))
    }
}

pub(in crate::api) struct PublicReads;

impl PublicFeatureReadEffects for PublicReads {
    type Error = ();
    type Read = NoPublicRead;

    /// Keep legacy public feature reads unreachable for ticket settings requests.
    fn start_public_flag(&mut self, _: FeatureFlagReadRequest) -> Self::Read {
        NoPublicRead
    }
}

struct NoSqlTransport;

impl AdminUserSupportSqlTransport for NoSqlTransport {
    type Error = Failure;

    /// Keep support settings SQL unreachable for directory reads.
    fn read_settings(
        &mut self,
        _: &'static str,
        _: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportSettingsRow>, Self::Error>> + Send {
        ready(Err(Failure))
    }

    /// Keep support profile SQL unreachable for directory reads.
    fn read_profile(
        &mut self,
        _: &'static str,
        _: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportProfileRow>, Self::Error>> + Send {
        ready(Err(Failure))
    }

    /// Keep support count SQL unreachable for directory reads.
    fn read_count(
        &mut self,
        _: &'static str,
        _: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send {
        ready(Err(Failure))
    }
}

struct NoSqlReceipt<T>(PhantomData<T>);

impl<T: Send + 'static> StartedAdminUserSupportRead for NoSqlReceipt<T> {
    type Error = AdminUserSupportSqlError<Failure>;
    type Output = T;

    /// Reject support receipt settlement because directory reads never issue SQL.
    fn settle(
        self,
    ) -> impl Future<Output = AdminUserSupportSettled<Self::Output, Self::Error>> + Send {
        std::future::pending()
    }
}

struct NoSqlOwner;

impl AdminUserSupportSqlTaskOwner for NoSqlOwner {
    type Transport = NoSqlTransport;
    type Read<T: Send + 'static> = NoSqlReceipt<T>;

    /// Return an inert support transport that must remain unused.
    fn transport(&mut self) -> Self::Transport {
        NoSqlTransport
    }

    /// Retain no SQL operation because directory fixtures never enter support lookup.
    fn issue<T: Send + 'static>(
        &mut self,
        _: impl Future<Output = Result<T, AdminUserSupportSqlError<Failure>>> + Send + 'static,
    ) -> Self::Read<T> {
        NoSqlReceipt(PhantomData)
    }
}

pub(in crate::api) struct OperationsStatus;

impl AdminOperationsRouteStatusPort for OperationsStatus {
    /// Return the stable source-only status if an operation read reaches its owner.
    fn wsf_status(&mut self) -> WsfStatus {
        status()
    }
}

#[derive(Default)]
pub(in crate::api) struct Sink {
    pub(in crate::api) fail_status: bool,
    pub(in crate::api) statuses: Vec<u16>,
    pub(in crate::api) bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// Retain final status without physical response transmission.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // inject one output-only refusal before any response field is retained
        if self.fail_status {
            return Err(());
        }
        self.statuses.push(status);
        Ok(())
    }

    /// Accept typed set headers without formatting or transmission.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept typed append headers without formatting or transmission.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept Vary ownership without physical transmission.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept header removal without physical transmission.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy response bytes into the bounded test sink only.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Return one stable final ferry status for every refusal response.
pub(in crate::api) const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Construct the only decoded owner query needed by the selected directory read.
fn owner_input(directory: bool) -> OwnerAdminDispatchInput {
    // retain default input for every route without a user query
    if directory {
        OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
            page: AdminUsersQueryValue::Missing,
            query: AdminUsersQueryValue::Missing,
        })
    } else {
        OwnerAdminDispatchInput::None
    }
}

/// Focused terminal result retained beside its observable owner trace.
type CompositionResult =
    Result<Option<OrdinaryParsedDispatch<'static, ()>>, OrdinaryTerminalError<()>>;

/// Execute one complete composition with inert source-only ports.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    target: &str,
    identity: IdentityResult,
    sink: &mut Sink,
) -> (CompositionResult, Vec<&'static str>) {
    let user = authorized_user();
    let authorizer = OwnerAuthorizer::new();
    let effects = Effects::new(identity);
    let mut public_reads = PublicReads;
    let mut sql_owner = NoSqlOwner;
    let mut operations_status = OperationsStatus;
    let result = settle(execute_ordinary_admin_read_composition_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminReadCompositionInput {
            user: owner_input(target == "/api/admin/users"),
            leaderboard: AdminBusinessDispatchInput::without_body(),
            ads: AdsOrdinaryDispatchInput {
                campaign_placement_filter: AdminAdCampaignPlacementFilter::MissingOrOther,
                inventory_query: crate::api::admin_ad_inventory_route::AdminAdInventoryQuery {
                    end_date:
                        crate::api::admin_ad_inventory_route::AdminAdInventoryQueryValue::Missing,
                    placement_key:
                        crate::api::admin_ad_inventory_route::AdminAdInventoryQueryValue::Missing,
                    start_date:
                        crate::api::admin_ad_inventory_route::AdminAdInventoryQueryValue::Missing,
                },
            },
        },
        OrdinaryAdminReadCompositionPorts {
            authorizer: &authorizer,
            user: &user,
            feature_effects: &effects,
            terminal_effects: &effects,
            operations_effects: &effects,
            operations_status: &mut operations_status,
            identity: &effects,
            legacy_feature_reads: &mut public_reads,
            ticket_effects: &effects,
            directory_effects: &effects,
            support_identity_effects: &effects,
            support_sql_owner: &mut sql_owner,
            content_effects: &effects,
            notification_effects: &effects,
            leaderboard_effects: &effects,
            camera_effects: &effects,
            ad_configuration_effects: &effects,
            ad_campaign_effects: &effects,
            ad_inventory_effects: &effects,
            status: &mut || status(),
        },
        Freshness::default(),
        sink,
    ));
    let trace = effects.trace.lock().unwrap().clone();
    (result, trace)
}

/// Every compatible read family reaches exactly one selected owner and stops the chain.
#[test]
fn representative_reads_stop_at_each_selected_stage() {
    for target in [
        "/api/admin/features/leaderboards",
        "/api/admin/tickets",
        "/api/admin/users",
        "/api/admin/content",
        "/api/admin/leaderboards/metrics",
        "/api/admin/ads",
        "/api/admin/ads/campaigns",
    ] {
        let mut sink = Sink::default();
        let (result, trace) = execute(
            parsed("GET", target),
            target,
            IdentityResult::Other,
            &mut sink,
        );
        assert!(
            result.unwrap().is_none(),
            "selected read remained for {target}"
        );
        assert_eq!(trace, ["owner"], "unexpected effect order for {target}");
        assert_eq!(sink.statuses, [403], "unexpected refusal for {target}");
        assert_eq!(sink.bodies.len(), 1, "missing response for {target}");
    }
}

/// Unrelated, mutation, and preflight custody remain unchanged and effect-free.
#[test]
fn unrelated_mutation_and_preflight_dispatches_remain_untouched() {
    for (method, target) in [
        ("GET", "/api/vessels"),
        ("POST", "/api/admin/operations/rebuild-leaderboards"),
        ("OPTIONS", "/api/admin/content"),
    ] {
        let mut sink = Sink::default();
        let (result, trace) = execute(
            parsed(method, target),
            target,
            IdentityResult::Other,
            &mut sink,
        );
        let remaining = result
            .unwrap()
            .expect("unselected composition dispatch disappeared");
        // retain the exact parser-owned variant and target
        match remaining {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert_eq!(request.ingress().request().target, target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => assert_eq!(method, "OPTIONS"),
            OrdinaryParsedDispatch::Terminal { .. }
            | OrdinaryParsedDispatch::InconsistentSelection(_) => {
                panic!("unselected composition dispatch changed custody")
            }
        }
        assert!(trace.is_empty());
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}

/// Identity unavailability fails closed at the selected owner and never reaches business effects.
#[test]
fn owner_identity_unavailability_is_terminal() {
    let target = "/api/admin/content";
    let mut sink = Sink::default();
    let (result, trace) = execute(
        parsed("GET", target),
        target,
        IdentityResult::Unavailable,
        &mut sink,
    );
    assert!(result.unwrap().is_none());
    assert_eq!(trace, ["owner", "owner"]);
    assert_eq!(sink.statuses, [503]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Output refusal stops the aggregate immediately without reaching a later read owner.
#[test]
fn output_refusal_stops_before_later_stages() {
    let target = "/api/admin/content";
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let (result, trace) = execute(
        parsed("GET", target),
        target,
        IdentityResult::Other,
        &mut sink,
    );
    assert!(matches!(result, Err(OrdinaryTerminalError::Output(()))));
    assert_eq!(trace, ["owner"]);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}

// share the inert authenticated-owner fixture with the sibling mutation composition
#[path = "ordinary_admin_business_mutation_composition_application_tests.rs"]
mod business_mutation_tests;
