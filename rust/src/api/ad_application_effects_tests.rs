use super::*;
use crate::{
    ad_exposure_route::{
        AdExposureApiEnvelope, AdExposureAuth, AdExposureInput, AdExposureOrigin,
        AdExposurePlacementKey, AdExposureResponseBody,
    },
    ad_mutation_route::{
        AdClickInput, AdMeasureInput, AdMutationApiEnvelope, AdMutationEventInput,
        AdMutationResponseBody, AdMutationStringField,
    },
    contract::{WsfStatus, generated_supporter::SupporterLifecycleState},
    http::application_auth::{
        self, AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
    },
    persistence::{
        ad_exposure_claim::{
            AdAccountingTerminal, AdClaimError, AdClaimTransaction, AdClaimTransport,
            AdClickTransport, CampaignIncrement, ClaimExposure, ClaimUpdate,
        },
        ad_exposure_issue::{
            AdExposureCampaign, AdExposureCampaignRead, AdExposureInsertBind,
            AdExposureInsertStarted, AdExposurePacificBucket, AdExposurePlacement,
            AdExposurePlacementRead, AdExposureSettled, AdExposureSiteControl,
            AdExposureSiteControlRead, AdExposureStarted,
        },
        supporter_runtime_read::{
            AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement,
            RuntimeSubscription, ScopedRead,
        },
    },
};
use std::{
    future::{Future, Pending, Ready, pending, ready},
    marker::PhantomData,
    pin::{Pin, pin},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
};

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
        request_url: "https://fixture.invalid/api/ads",
    };
    let mut effects = ProofEffects;
    match settle(application_auth::authorize(
        AuthMode::Optional,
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

/// return one inert public status fixture.
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// return the trusted same-origin fixture.
const fn origin() -> AdExposureOrigin<'static> {
    AdExposureOrigin {
        configured_origins: &[],
        origin: None,
        production: true,
        request_origin: "https://fixture.invalid",
    }
}

/// build the canonical generated exposure that crosses the route type boundary.
fn canonical_exposure() -> canonical_ads::AdExposure {
    canonical_ads::AdExposure {
        creative: Some(canonical_ads::AdCampaignCreative {
            advertiser_name: "Ferry Coffee".into(),
            body: "Sail awake".into(),
            campaign_id: "00000000-0000-4000-8000-000000000007".into(),
            headline: "Coffee aboard".into(),
            placement_key: "home".into(),
            target_url: "https://example.test/coffee".into(),
        }),
        expires_at: Some("2026-11-25T12:00:00.000Z".into()),
        token: Some("adx_fixture".into()),
    }
}

/// build the compact supporter result consumed by suppression.
fn supporter_summary_value(
    active: bool,
    ads_enabled: bool,
) -> canonical_supporter::SupporterSummary {
    canonical_supporter::SupporterSummary {
        active,
        active_until: None,
        ads_enabled,
        lifecycle_state: SupporterLifecycleState::None,
        resolved: true,
        revision: "v1:1:1".into(),
    }
}

/// a closed compact-read transport satisfies actual source bounds without opening storage.
struct DummySupporterTransport;

impl SupporterRuntimeRead for DummySupporterTransport {
    type Error = &'static str;

    /// reject an unexpected customer read.
    fn customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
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

    /// return no sandbox switch for the ignored source operation.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        None
    }

    /// reject an unexpected allowlist read.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        _: &'static str,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        ready(Err("unused allowlist"))
    }

    /// reject an unexpected legacy policy parse.
    fn parse_serialized_authority(&mut self, _: &str) -> Option<AuthorityJson> {
        None
    }

    /// return an inert source clock.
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

struct SupporterTerminal;

impl AdSupporterTerminal<&'static str> for SupporterTerminal {
    /// the fixture receipt already owns its selected terminal.
    fn retain_terminal(&mut self, _: &SupporterResult<SupporterOwner>) {}
}

#[derive(Clone, Copy)]
enum SupporterCase {
    Value { active: bool, ads_enabled: bool },
    Failed,
}

struct SupporterOwner {
    admitted: Arc<AtomicBool>,
    case: SupporterCase,
}

impl AdSupporterTaskOwner for SupporterOwner {
    type Transport = DummySupporterTransport;
    type Terminal = SupporterTerminal;
    type Receipt = Ready<SupporterResult<Self>>;

    /// return one inert compact-source capability.
    fn transport(&self) -> Self::Transport {
        DummySupporterTransport
    }

    /// reserve one inert terminal sink.
    fn terminal(&self, subject: &str) -> Self::Terminal {
        assert_eq!(subject, "auth0|supporter");
        SupporterTerminal
    }

    /// return the selected already-retained supporter terminal.
    fn issue(
        &self,
        _: impl Future<Output = SupporterResult<Self>> + Send + 'static,
    ) -> Self::Receipt {
        self.admitted.store(true, Ordering::SeqCst);
        ready(match self.case {
            SupporterCase::Value {
                active,
                ads_enabled,
            } => Ok(supporter_summary_value(active, ads_enabled)),
            SupporterCase::Failed => Err(SupporterRuntimeReadError::Customer("customer")),
        })
    }
}

/// a never-polled read receipt satisfies the actual exposure owner contract.
struct UnusedRead<T, E>(PhantomData<(T, E)>);

impl<T: Send, E: Send> AdExposureStarted<T, E> for UnusedRead<T, E> {
    /// reject any unexpected poll of the ignored source operation.
    async fn settle(self) -> AdExposureSettled<T, E> {
        panic!("unused exposure read")
    }
}

/// a never-polled insert receipt satisfies the actual exposure owner contract.
struct UnusedInsert<E>(PhantomData<E>);

impl<E: Send> AdExposureInsertStarted<E> for UnusedInsert<E> {
    /// reject any unexpected poll of the ignored source operation.
    async fn settle(self) -> Result<(), E> {
        panic!("unused exposure insert")
    }
}

struct DummyExposureSource;

impl AdExposureIssueOwner for DummyExposureSource {
    type Error = &'static str;
    type Read<T: Send + 'static> = UnusedRead<T, Self::Error>;
    type Insert = UnusedInsert<Self::Error>;

    /// return one inert source clock.
    fn sample_default_now_millis(&mut self) -> i64 {
        0
    }

    /// return no measurement override.
    fn measurement_enabled_value(&mut self) -> Option<String> {
        None
    }

    /// reject any unexpected placement parse.
    fn parse_placement_key(&mut self, _: &str) -> Option<canonical_ads::ParsedAdPlacementKey> {
        None
    }

    /// return one unpolled placement receipt.
    fn start_placement(
        &mut self,
        _: Result<AdExposurePlacementRead, AdExposureIssueError<Self::Error>>,
    ) -> Self::Read<AdExposurePlacement> {
        UnusedRead(PhantomData)
    }

    /// return one unpolled site-control receipt.
    fn start_site_control(
        &mut self,
        _: AdExposureSiteControlRead,
    ) -> Self::Read<AdExposureSiteControl> {
        UnusedRead(PhantomData)
    }

    /// return one unpolled campaign receipt.
    fn start_campaign(
        &mut self,
        _: AdExposureCampaignRead,
    ) -> Self::Read<Option<AdExposureCampaign>> {
        UnusedRead(PhantomData)
    }

    /// reject unexpected random generation.
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Self::Error> {
        Err("unused random")
    }

    /// reject unexpected hashing.
    fn sha256(&mut self, _: &str) -> Result<[u8; 32], Self::Error> {
        Err("unused hash")
    }

    /// reject unexpected Pacific projection.
    fn pacific_bucket(&mut self, _: i64) -> Result<Option<AdExposurePacificBucket>, Self::Error> {
        Err("unused bucket")
    }

    /// return one inert model clock.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        0
    }

    /// return one unpolled insert receipt.
    fn start_exposure_insert(&mut self, _: &'static str, _: AdExposureInsertBind) -> Self::Insert {
        UnusedInsert(PhantomData)
    }
}

struct ExposureTerminal;

impl AdExposureTerminal<&'static str> for ExposureTerminal {
    /// the fixture receipt already owns its selected terminal.
    fn retain_terminal(&mut self, _: &ExposureResult<ExposureOwner>) {}
}

struct ExposureOwner {
    admitted: Arc<AtomicBool>,
    succeed: bool,
}

impl AdExposureTaskOwner for ExposureOwner {
    type Source = DummyExposureSource;
    type Terminal = ExposureTerminal;
    type Receipt = Ready<ExposureResult<Self>>;

    /// return one inert issue-source capability.
    fn source(&self) -> Self::Source {
        DummyExposureSource
    }

    /// reserve one inert issue terminal sink.
    fn terminal(&self, placement_key: &str) -> Self::Terminal {
        assert_eq!(placement_key, "home");
        ExposureTerminal
    }

    /// return the selected already-retained issue terminal.
    fn issue(
        &self,
        _: impl Future<Output = ExposureResult<Self>> + Send + 'static,
    ) -> Self::Receipt {
        self.admitted.store(true, Ordering::SeqCst);
        // preserve the selected issue terminal without polling the source fixture
        ready(if self.succeed {
            Ok(canonical_exposure())
        } else {
            Err(AdExposureIssueError::InvalidPlacement)
        })
    }
}

/// a closed transaction type satisfies accounting bounds without opening storage.
struct DummyTransaction;

impl AdClaimTransaction for DummyTransaction {
    type Error = &'static str;

    /// reject an unexpected token hash.
    fn token_hash(&mut self, _: &str) -> Result<String, Self::Error> {
        Err("unused hash")
    }

    /// reject an unexpected exposure lock.
    fn lock_exposure<'a>(
        &'a mut self,
        _: &'static str,
        _: i64,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<ClaimExposure>, Self::Error>> + Send + 'a {
        ready(Err("unused lock"))
    }

    /// reject an unexpected placement increment.
    fn increment_placement<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
        _: i16,
        _: &'a str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        ready(Err("unused placement"))
    }

    /// reject an unexpected campaign increment.
    fn increment_campaign(
        &mut self,
        _: &'static str,
        _: CampaignIncrement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unused campaign"))
    }

    /// return one inert model clock.
    fn model_timestamp_millis(&mut self) -> i64 {
        0
    }

    /// reject an unexpected claim update.
    fn update_claim(
        &mut self,
        _: ClaimUpdate,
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

#[derive(Clone, Copy)]
struct DummyAccountingTransport;

impl AdClaimTransport for DummyAccountingTransport {
    type Error = &'static str;
    type Transaction = DummyTransaction;

    /// return one inert source clock.
    fn source_now_millis(&mut self) -> i64 {
        0
    }

    /// disable ignored accounting work before storage.
    fn measurement_enabled_value(&mut self) -> Option<String> {
        Some("false".into())
    }

    /// reject an unexpected transaction start.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        ready(Err("unused begin"))
    }
}

impl AdClickTransport for DummyAccountingTransport {
    /// reject an unexpected destination read.
    fn destination<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'a {
        ready(Err("unused destination"))
    }

    /// ignore an unreachable measurement warning.
    fn warn_measurement_failure(&mut self, _: &AdClaimError<Self::Error>) {}
}

struct AccountingTerminal;

impl AdAccountingTerminal<&'static str> for AccountingTerminal {
    /// the fixture receipt already owns its selected terminal.
    fn retain_terminal(&mut self, _: &AdAccountingOutcome<&'static str>) {}
}

#[derive(Clone, Copy)]
enum AccountingCase {
    ClaimOk,
    ClaimFailed,
    ClickOk,
    ClickMissing,
    ClickFailed,
}

struct AccountingOwner {
    admitted: Arc<AtomicBool>,
    case: AccountingCase,
}

impl AdAccountingTaskOwner for AccountingOwner {
    type Transport = DummyAccountingTransport;
    type Terminal = AccountingTerminal;
    type Receipt = Ready<AdAccountingOutcome<&'static str>>;

    /// return one inert accounting transport.
    fn transport(&self) -> Self::Transport {
        DummyAccountingTransport
    }

    /// reserve one inert accounting terminal.
    fn terminal(&self) -> Self::Terminal {
        AccountingTerminal
    }

    /// return the selected already-retained accounting terminal.
    fn issue(
        &self,
        _: impl Future<Output = AdAccountingOutcome<&'static str>> + Send + 'static,
    ) -> Self::Receipt {
        self.admitted.store(true, Ordering::SeqCst);
        ready(match self.case {
            AccountingCase::ClaimOk => AdAccountingOutcome::Claim(Ok(())),
            AccountingCase::ClaimFailed => {
                AdAccountingOutcome::Claim(Err(AdClaimError::Begin("begin")))
            }
            AccountingCase::ClickOk => {
                AdAccountingOutcome::ResolveClick(Ok(Some("https://example.test/coffee".into())))
            }
            AccountingCase::ClickMissing => AdAccountingOutcome::ResolveClick(Ok(None)),
            AccountingCase::ClickFailed => AdAccountingOutcome::ResolveClick(Err("destination")),
        })
    }
}

type EffectsFixture = (
    AdApplicationEffects<SupporterOwner, ExposureOwner, AccountingOwner>,
    Arc<AtomicBool>,
    Arc<AtomicBool>,
    Arc<AtomicBool>,
);

/// compose one route bridge fixture and retain admission observations.
fn effects(
    supporter_case: SupporterCase,
    exposure_success: bool,
    accounting_case: AccountingCase,
) -> EffectsFixture {
    let supporter = Arc::new(AtomicBool::new(false));
    let exposure = Arc::new(AtomicBool::new(false));
    let accounting = Arc::new(AtomicBool::new(false));
    (
        AdApplicationEffects::new(
            SupporterOwner {
                admitted: supporter.clone(),
                case: supporter_case,
            },
            ExposureOwner {
                admitted: exposure.clone(),
                succeed: exposure_success,
            },
            AccountingOwner {
                admitted: accounting.clone(),
                case: accounting_case,
            },
        ),
        supporter,
        exposure,
        accounting,
    )
}

#[test]
fn paid_supporter_suppresses_exposure_before_issue() {
    let user = verified_user("POST");
    let (effects, supporter, exposure, _) = effects(
        SupporterCase::Value {
            active: true,
            ads_enabled: false,
        },
        true,
        AccountingCase::ClaimOk,
    );
    let response = settle(ad_exposure_route::handle_post_ad_exposure(
        AdExposureAuth::Decision(&AuthDecision::User(user)),
        origin(),
        AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::String("home"),
        },
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert!(supporter.load(Ordering::SeqCst));
    assert!(!exposure.load(Ordering::SeqCst));
    match response.envelope {
        AdExposureApiEnvelope::Route {
            body: AdExposureResponseBody::Exposure(value),
            ..
        } => {
            assert_eq!(value.creative, None);
            assert_eq!(value.expires_at, None);
            assert_eq!(value.token, None);
        }
        _ => panic!("paid supporter did not receive an empty exposure"),
    }
}

#[test]
fn anonymous_exposure_converts_every_generated_field() {
    let (effects, supporter, exposure, _) =
        effects(SupporterCase::Failed, true, AccountingCase::ClaimOk);
    let response = settle(ad_exposure_route::handle_post_ad_exposure(
        AdExposureAuth::Decision(&AuthDecision::Anonymous),
        origin(),
        AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::String("home"),
        },
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert!(!supporter.load(Ordering::SeqCst));
    assert!(exposure.load(Ordering::SeqCst));
    let AdExposureApiEnvelope::Route {
        body: AdExposureResponseBody::Exposure(value),
        ..
    } = response.envelope
    else {
        panic!("anonymous issue did not return an exposure")
    };
    let creative = value.creative.expect("fixture creative");
    assert_eq!(creative.advertiser_name, "Ferry Coffee");
    assert_eq!(creative.body, "Sail awake");
    assert_eq!(creative.campaign_id, "00000000-0000-4000-8000-000000000007");
    assert_eq!(creative.headline, "Coffee aboard");
    assert_eq!(creative.placement_key, "home");
    assert_eq!(creative.target_url, "https://example.test/coffee");
    assert_eq!(
        value.expires_at.as_deref(),
        Some("2026-11-25T12:00:00.000Z")
    );
    assert_eq!(value.token.as_deref(), Some("adx_fixture"));
}

#[test]
fn source_failures_remain_private_route_failures() {
    let user = verified_user("POST");
    let (supporter_failure, _, exposure, _) =
        effects(SupporterCase::Failed, true, AccountingCase::ClickFailed);
    let response = settle(ad_exposure_route::handle_post_ad_exposure(
        AdExposureAuth::Decision(&AuthDecision::User(user)),
        origin(),
        AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::String("home"),
        },
        wsf_status(),
        &supporter_failure,
    ));
    assert_eq!(response.metadata.status, 500);
    assert!(!exposure.load(Ordering::SeqCst));
    assert!(matches!(
        response.envelope,
        AdExposureApiEnvelope::ErrorHandler { .. }
    ));
    let (issue_failure, _, issue_admitted, _) =
        effects(SupporterCase::Failed, false, AccountingCase::ClaimOk);
    let response = settle(ad_exposure_route::handle_post_ad_exposure(
        AdExposureAuth::Decision(&AuthDecision::Anonymous),
        origin(),
        AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::String("home"),
        },
        wsf_status(),
        &issue_failure,
    ));
    assert_eq!(response.metadata.status, 500);
    assert!(issue_admitted.load(Ordering::SeqCst));
    let (claim_failure, _, _, _) =
        effects(SupporterCase::Failed, true, AccountingCase::ClaimFailed);
    assert_eq!(
        settle(ad_mutation_route::AdMutationEffects::claim(
            &claim_failure,
            "adx_fixture",
            ForwardedAdMeasurementEvent::String(canonical_ads::AdMeasurementEvent::Served,),
        )),
        Err(())
    );
    assert_eq!(
        settle(ad_mutation_route::AdMutationEffects::resolve_click(
            &supporter_failure,
            "00000000-0000-4000-8000-000000000007",
            "adx_fixture",
        )),
        Err(())
    );
    let (click_missing, _, _, _) =
        effects(SupporterCase::Failed, true, AccountingCase::ClickMissing);
    assert_eq!(
        settle(ad_mutation_route::AdMutationEffects::resolve_click(
            &click_missing,
            "00000000-0000-4000-8000-000000000007",
            "adx_fixture",
        )),
        Ok(None)
    );
}

#[test]
fn raw_nonstring_events_use_the_strict_source_fallback() {
    use canonical_ads::AdMeasurementEvent::{Opportunity, Served, Viewable};
    assert_eq!(
        claim_event(ForwardedAdMeasurementEvent::String(Opportunity)),
        ClaimEvent::Opportunity
    );
    assert_eq!(
        claim_event(ForwardedAdMeasurementEvent::String(Served)),
        ClaimEvent::Served
    );
    assert_eq!(
        claim_event(ForwardedAdMeasurementEvent::String(Viewable)),
        ClaimEvent::Viewable
    );
    assert_eq!(
        claim_event(ForwardedAdMeasurementEvent::Array(Opportunity)),
        ClaimEvent::Other
    );
    assert_eq!(
        claim_event(ForwardedAdMeasurementEvent::Array(Served)),
        ClaimEvent::Other
    );
    assert_eq!(
        claim_event(ForwardedAdMeasurementEvent::Other(Viewable)),
        ClaimEvent::Other
    );
}

#[test]
fn actual_measure_and_click_routes_use_retained_accounting_receipts() {
    let (measure_effects, _, _, measure_admitted) =
        effects(SupporterCase::Failed, true, AccountingCase::ClaimOk);
    let measured = settle(ad_mutation_route::handle_post_ad_measure(
        AdExposureAuth::Decision(&AuthDecision::Anonymous),
        origin(),
        AdMeasureInput::Object {
            event: AdMutationEventInput::Array("served"),
            token: AdMutationStringField::String("adx_fixture"),
        },
        wsf_status(),
        &measure_effects,
    ));
    assert_eq!(measured.metadata.status, 204);
    assert_eq!(measured.envelope, AdMutationApiEnvelope::NoBody);
    assert!(measure_admitted.load(Ordering::SeqCst));

    let (click_effects, _, _, click_admitted) =
        effects(SupporterCase::Failed, true, AccountingCase::ClickOk);
    let clicked = settle(ad_mutation_route::handle_post_ad_click(
        AdExposureAuth::Decision(&AuthDecision::Anonymous),
        origin(),
        AdClickInput::Object {
            campaign_id: AdMutationStringField::String("00000000-0000-4000-8000-000000000007"),
            token: AdMutationStringField::String("adx_fixture"),
        },
        wsf_status(),
        &click_effects,
    ));
    assert_eq!(clicked.metadata.status, 200);
    assert!(click_admitted.load(Ordering::SeqCst));
    assert!(matches!(
        clicked.envelope,
        AdMutationApiEnvelope::Route {
            body: AdMutationResponseBody::TargetUrl(ref value),
            ..
        } if value == "https://example.test/coffee"
    ));
}

type HeldSupporter = Pin<Box<dyn Future<Output = SupporterResult<CustodySupporterOwner>> + Send>>;

struct CustodySupporterTerminal;

impl AdSupporterTerminal<&'static str> for CustodySupporterTerminal {
    /// retain no duplicate fixture terminal.
    fn retain_terminal(&mut self, _: &SupporterResult<CustodySupporterOwner>) {}
}

struct CustodySupporterOwner(Arc<Mutex<Option<HeldSupporter>>>);

impl AdSupporterTaskOwner for CustodySupporterOwner {
    type Transport = DummySupporterTransport;
    type Terminal = CustodySupporterTerminal;
    type Receipt = Pending<SupporterResult<Self>>;

    /// return one inert compact-source capability.
    fn transport(&self) -> Self::Transport {
        DummySupporterTransport
    }

    /// reserve one inert terminal sink.
    fn terminal(&self, _: &str) -> Self::Terminal {
        CustodySupporterTerminal
    }

    /// retain the source future before returning its droppable observer.
    fn issue(
        &self,
        operation: impl Future<Output = SupporterResult<Self>> + Send + 'static,
    ) -> Self::Receipt {
        assert!(
            self.0
                .lock()
                .unwrap()
                .replace(Box::pin(operation))
                .is_none()
        );
        pending()
    }
}

type HeldExposure = Pin<Box<dyn Future<Output = ExposureResult<CustodyExposureOwner>> + Send>>;

struct CustodyExposureTerminal;

impl AdExposureTerminal<&'static str> for CustodyExposureTerminal {
    /// retain no duplicate fixture terminal.
    fn retain_terminal(&mut self, _: &ExposureResult<CustodyExposureOwner>) {}
}

struct CustodyExposureOwner(Arc<Mutex<Option<HeldExposure>>>);

impl AdExposureTaskOwner for CustodyExposureOwner {
    type Source = DummyExposureSource;
    type Terminal = CustodyExposureTerminal;
    type Receipt = Pending<ExposureResult<Self>>;

    /// return one inert issue-source capability.
    fn source(&self) -> Self::Source {
        DummyExposureSource
    }

    /// reserve one inert issue terminal sink.
    fn terminal(&self, _: &str) -> Self::Terminal {
        CustodyExposureTerminal
    }

    /// retain the issue future before returning its droppable observer.
    fn issue(
        &self,
        operation: impl Future<Output = ExposureResult<Self>> + Send + 'static,
    ) -> Self::Receipt {
        assert!(
            self.0
                .lock()
                .unwrap()
                .replace(Box::pin(operation))
                .is_none()
        );
        pending()
    }
}

type HeldAccounting = Pin<Box<dyn Future<Output = AdAccountingOutcome<&'static str>> + Send>>;

struct CustodyAccountingOwner(Arc<Mutex<Option<HeldAccounting>>>);

impl AdAccountingTaskOwner for CustodyAccountingOwner {
    type Transport = DummyAccountingTransport;
    type Terminal = AccountingTerminal;
    type Receipt = Pending<AdAccountingOutcome<&'static str>>;

    /// return one inert accounting transport.
    fn transport(&self) -> Self::Transport {
        DummyAccountingTransport
    }

    /// reserve one inert accounting terminal.
    fn terminal(&self) -> Self::Terminal {
        AccountingTerminal
    }

    /// retain the accounting future before returning its droppable observer.
    fn issue(
        &self,
        operation: impl Future<Output = AdAccountingOutcome<&'static str>> + Send + 'static,
    ) -> Self::Receipt {
        assert!(
            self.0
                .lock()
                .unwrap()
                .replace(Box::pin(operation))
                .is_none()
        );
        pending()
    }
}

#[test]
fn dropped_route_observers_leave_all_admitted_tasks_in_owner_custody() {
    let supporter = Arc::new(Mutex::new(None));
    let exposure = Arc::new(Mutex::new(None));
    let accounting = Arc::new(Mutex::new(None));
    let effects = AdApplicationEffects::new(
        CustodySupporterOwner(supporter.clone()),
        CustodyExposureOwner(exposure.clone()),
        CustodyAccountingOwner(accounting.clone()),
    );
    drop(ad_exposure_route::AdExposureEffects::supporter(
        &effects,
        "auth0|supporter",
    ));
    drop(ad_exposure_route::AdExposureEffects::issue(
        &effects, "home",
    ));
    drop(ad_mutation_route::AdMutationEffects::claim(
        &effects,
        "adx_fixture",
        ForwardedAdMeasurementEvent::String(canonical_ads::AdMeasurementEvent::Served),
    ));
    assert!(supporter.lock().unwrap().is_some());
    assert!(exposure.lock().unwrap().is_some());
    assert!(accounting.lock().unwrap().is_some());
}
