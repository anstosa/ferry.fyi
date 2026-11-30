//! route-to-service composition tests with inert mutation transactions

#![forbid(unsafe_code)]

#[path = "../http/admin_typed_confirmation.rs"]
pub mod admin_typed_confirmation;
#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[allow(dead_code)] // the shared owner module exposes cancellation-only test probes
#[path = "../http/application_owner.rs"]
pub mod application_owner;

pub mod http {
    pub use crate::admin_typed_confirmation;
    pub use crate::application_auth;
    pub use crate::application_owner;
}

#[path = "../contract/generated_admin.rs"]
pub mod generated_admin;
#[path = "../contract/generated_ads.rs"]
pub mod generated_ads;

pub mod contract {
    pub use crate::generated_admin;
    pub use crate::generated_ads;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod admin_ad_campaign_mutations;
pub mod admin_ad_campaign_routes;
pub mod admin_ad_campaign_schedule;
pub mod admin_ad_campaign_service;

use admin_ad_campaign_mutations::{
    end_admin_ad_campaign_mutation, schedule_admin_ad_campaign_mutation,
};
use admin_ad_campaign_routes::{
    AdminAdCampaignMutationFailure, AdminAdCampaignObject, AdminAdCampaignRoutesEffects,
    AdminAdCampaignRoutesEnvelope, AdminAdCampaignRoutesErrorBody, AdminAdCampaignRoutesResponse,
    AdminAdCampaignRoutesResponseBody, handle_post_admin_ad_campaign,
    handle_post_end_admin_ad_campaign,
};
use admin_ad_campaign_schedule::{
    AdminAdCampaignScheduleEffects, AdminAdCampaignScheduleTransaction, NewStoredAdminAdCampaign,
    NormalizedAdminAdCampaignInstant, StoredAdminAdCampaignPlacement,
};
use admin_ad_campaign_service::{
    AdminAdCampaignEndTransaction, AdminAdCampaignServiceEffects, StoredAdminAdCampaign,
};
use admin_typed_confirmation::{
    AdminConfirmationAction, AdminConfirmationComparison, AdminConfirmationJsonValue,
    AdminTypedConfirmationBody,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::WsfStatus;
use generated_ads::{
    AdCampaign, AdCampaignReport, AdReportShareCreated, AdReportShareSummary, AdSlotId,
};
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000001";
const PLACEMENT_KEY: &str = "schedule--3--7";
const STARTS_AT: i64 = 1_775_000_000_000;
const ENDS_AT: i64 = 1_777_592_000_000;

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint a subject only through the real required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|fixture".into()),
            issued_at_seconds: Some(100.0),
            access_token: Some("owner-token"),
        }))
    }

    /// keep the fixture token as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one verified-user proof through the application auth boundary
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://fixture.invalid/api/admin/ads/campaigns",
        },
        &mut ProofEffects,
    ))
    .expect("verified fixture");
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// build stable ferry status for response assertions
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// build one immutable generated campaign projection
fn campaign() -> AdCampaign {
    AdCampaign {
        advertiser_name: "Island Coffee".into(),
        arrival_terminal_id: Some("7".into()),
        body: "Open early".into(),
        departure_terminal_id: Some("3".into()),
        ended_early_at: None,
        ends_at: "2026-05-01T23:33:20.000Z".into(),
        headline: "Coffee near the terminal".into(),
        id: CAMPAIGN_ID.into(),
        placement_key: PLACEMENT_KEY.into(),
        report_name: "Spring sponsor".into(),
        slot: AdSlotId::Schedule,
        starts_at: "2026-03-31T23:33:20.000Z".into(),
        target_url: "https://example.invalid/menu".into(),
    }
}

/// build one complete placement snapshot
fn placement() -> StoredAdminAdCampaignPlacement {
    StoredAdminAdCampaignPlacement {
        advertiser_name: "Island Coffee".into(),
        arrival_terminal_id: Some("7".into()),
        body: "Open early".into(),
        cta_label: "Visit the cafe".into(),
        departure_terminal_id: Some("3".into()),
        headline: "Coffee near the terminal".into(),
        key: PLACEMENT_KEY.into(),
        slot: AdSlotId::Schedule,
        target_url: "https://example.invalid/menu".into(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Owner,
    CanonicalPlacement,
    ConfirmationComparison,
    Normalize(String),
    ScheduleBegin,
    PlacementLock,
    Overlap,
    Identifier,
    Insert,
    ScheduleCommit,
    EndBegin,
    FindCampaign,
    PlacementEndLock,
    CampaignLock,
    DatabaseNow,
    UpdateEnd,
    EndCommit,
}

#[derive(Clone, Copy)]
enum ScheduleMode {
    Success,
    Overlap,
    OpaqueTransactionFailure,
}

struct ScheduleTransaction {
    mode: ScheduleMode,
    trace: Arc<Mutex<Vec<Call>>>,
}

impl AdminAdCampaignScheduleTransaction for ScheduleTransaction {
    type Error = &'static str;

    /// return one locked placement or opaque transaction failure
    fn find_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaignPlacement>, Self::Error>> + Send + 'effect
    {
        assert_eq!(placement_key, PLACEMENT_KEY);
        self.trace.lock().unwrap().push(Call::PlacementLock);
        ready(match self.mode {
            ScheduleMode::OpaqueTransactionFailure => Err("private database row detail"),
            ScheduleMode::Success | ScheduleMode::Overlap => Ok(Some(placement())),
        })
    }

    /// return the selected strict-overlap outcome
    fn has_schedule_overlap<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
        starts_at_epoch_millis: i64,
        ends_at_epoch_millis: i64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(placement_key, PLACEMENT_KEY);
        assert_eq!(starts_at_epoch_millis, STARTS_AT);
        assert_eq!(ends_at_epoch_millis, ENDS_AT);
        self.trace.lock().unwrap().push(Call::Overlap);
        ready(Ok(matches!(self.mode, ScheduleMode::Overlap)))
    }

    /// accept one immutable insert without persistence
    fn insert_campaign(
        &mut self,
        campaign: NewStoredAdminAdCampaign,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(campaign.id, CAMPAIGN_ID);
        self.trace.lock().unwrap().push(Call::Insert);
        ready(Ok(()))
    }
}

struct ScheduleEffects {
    mode: ScheduleMode,
    trace: Arc<Mutex<Vec<Call>>>,
}

impl AdminAdCampaignScheduleEffects for ScheduleEffects {
    type Error = &'static str;
    type Transaction = ScheduleTransaction;

    /// normalize the two fixed fixture instants
    fn normalize_schedule_instant(&self, value: &str) -> Option<NormalizedAdminAdCampaignInstant> {
        self.trace
            .lock()
            .unwrap()
            .push(Call::Normalize(value.into()));
        match value {
            "start" => Some(NormalizedAdminAdCampaignInstant {
                epoch_millis: STARTS_AT,
                iso: "2026-03-31T23:33:20.000Z".into(),
            }),
            "end" => Some(NormalizedAdminAdCampaignInstant {
                epoch_millis: ENDS_AT,
                iso: "2026-05-01T23:33:20.000Z".into(),
            }),
            _ => None,
        }
    }

    /// begin one inert schedule transaction
    fn begin_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.lock().unwrap().push(Call::ScheduleBegin);
        ready(Ok(ScheduleTransaction {
            mode: self.mode,
            trace: Arc::clone(&self.trace),
        }))
    }

    /// return one fixed inert campaign identifier
    fn new_campaign_id(&mut self) -> String {
        self.trace.lock().unwrap().push(Call::Identifier);
        CAMPAIGN_ID.into()
    }

    /// commit one completed inert schedule transaction
    fn commit_transaction(
        &mut self,
        _transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push(Call::ScheduleCommit);
        ready(Ok(()))
    }
}

#[derive(Clone, Copy)]
enum EndMode {
    Success,
    Missing,
}

struct EndTransaction {
    mode: EndMode,
    trace: Arc<Mutex<Vec<Call>>>,
}

impl AdminAdCampaignEndTransaction for EndTransaction {
    type Error = &'static str;

    /// find the selected campaign without storage
    fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaign>, Self::Error>> + Send + 'effect
    {
        assert_eq!(campaign_id, CAMPAIGN_ID);
        self.trace.lock().unwrap().push(Call::FindCampaign);
        ready(match self.mode {
            EndMode::Success => Ok(Some(stored_campaign())),
            EndMode::Missing => Ok(None),
        })
    }

    /// record the placement update lock
    fn lock_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        assert_eq!(placement_key, PLACEMENT_KEY);
        self.trace.lock().unwrap().push(Call::PlacementEndLock);
        ready(Ok(()))
    }

    /// reload one campaign under its update lock
    fn reload_campaign_for_update<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<StoredAdminAdCampaign, Self::Error>> + Send + 'effect {
        assert_eq!(campaign_id, CAMPAIGN_ID);
        self.trace.lock().unwrap().push(Call::CampaignLock);
        ready(Ok(stored_campaign()))
    }

    /// return one transaction-clock fixture
    fn database_now_epoch_millis(
        &mut self,
    ) -> impl Future<Output = Result<Option<i64>, Self::Error>> + Send {
        self.trace.lock().unwrap().push(Call::DatabaseNow);
        ready(Ok(Some(STARTS_AT + 1_000)))
    }

    /// return the canonical serialized end fixture
    fn update_ended_early_at<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
        ended_early_at_epoch_millis: i64,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send + 'effect {
        assert_eq!(campaign_id, CAMPAIGN_ID);
        assert_eq!(ended_early_at_epoch_millis, STARTS_AT + 1_000);
        self.trace.lock().unwrap().push(Call::UpdateEnd);
        ready(Ok("2026-03-31T23:33:21.000Z".into()))
    }
}

/// build one not-yet-ended persistence projection
fn stored_campaign() -> StoredAdminAdCampaign {
    StoredAdminAdCampaign {
        campaign: campaign(),
        ended_early_at_epoch_millis: None,
        ends_at_epoch_millis: ENDS_AT,
    }
}

struct EndEffects {
    mode: EndMode,
    trace: Arc<Mutex<Vec<Call>>>,
}

impl AdminAdCampaignServiceEffects for EndEffects {
    type Error = &'static str;
    type Transaction = EndTransaction;

    /// begin one inert end transaction
    fn begin_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.lock().unwrap().push(Call::EndBegin);
        ready(Ok(EndTransaction {
            mode: self.mode,
            trace: Arc::clone(&self.trace),
        }))
    }

    /// commit one completed inert end transaction
    fn commit_transaction(
        &mut self,
        _transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push(Call::EndCommit);
        ready(Ok(()))
    }
}

struct FixtureEffects {
    owner: bool,
    schedule: Mutex<Option<ScheduleEffects>>,
    end: Mutex<Option<EndEffects>>,
    trace: Arc<Mutex<Vec<Call>>>,
}

impl FixtureEffects {
    /// build one isolated composition fixture
    fn new(owner: bool, schedule_mode: ScheduleMode, end_mode: EndMode) -> Self {
        let trace = Arc::new(Mutex::new(Vec::new()));
        Self {
            owner,
            schedule: Mutex::new(Some(ScheduleEffects {
                mode: schedule_mode,
                trace: Arc::clone(&trace),
            })),
            end: Mutex::new(Some(EndEffects {
                mode: end_mode,
                trace: Arc::clone(&trace),
            })),
            trace,
        }
    }

    /// snapshot the complete boundary and transaction trace
    fn calls(&self) -> Vec<Call> {
        self.trace.lock().unwrap().clone()
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// return one stable owner-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the selected token-bound identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push(Call::Owner);
        ready(Ok(OwnerIdentity {
            // select owner membership without changing the authenticated subject
            email: Some(if self.owner {
                "ANSTOSA@gmail.com".into()
            } else {
                "other@example.com".into()
            }),
            subject: "auth0|fixture".into(),
        }))
    }

    /// keep the compatibility identity lookup unreachable
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err("unreachable compatibility lookup"))
    }
}

impl AdminConfirmationComparison for FixtureEffects {
    /// compare equal-length confirmation bytes without early content return
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace
            .lock()
            .unwrap()
            .push(Call::ConfirmationComparison);
        let mut difference = 0_u8;
        // retain fixed byte work for the accepted fixture
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminAdCampaignRoutesEffects for FixtureEffects {
    type ReadError = &'static str;

    /// recognize the one canonical fixture placement
    fn is_canonical_placement_key(&self, placement_key: &str) -> bool {
        self.trace.lock().unwrap().push(Call::CanonicalPlacement);
        placement_key == PLACEMENT_KEY
    }

    /// keep unrelated campaign reads unavailable
    fn list_ad_campaigns<'effect>(
        &'effect self,
        _placement_key: Option<&'effect str>,
    ) -> impl Future<Output = Result<Vec<AdCampaign>, Self::ReadError>> + Send + 'effect {
        ready(Err("unreachable campaign read"))
    }

    /// compose the confirmed route body with the schedule service
    async fn schedule_ad_campaign(
        &self,
        body: AdminAdCampaignObject,
    ) -> Result<AdCampaign, AdminAdCampaignMutationFailure> {
        let mut effects = {
            let mut slot = self.schedule.lock().unwrap();
            slot.take().expect("schedule effects already in use")
        };
        let result = schedule_admin_ad_campaign_mutation(body, &mut effects).await;
        self.schedule.lock().unwrap().replace(effects);
        result
    }

    /// compose the confirmed route id with the end service
    async fn end_ad_campaign<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> Result<AdCampaign, AdminAdCampaignMutationFailure> {
        let mut effects = {
            let mut slot = self.end.lock().unwrap();
            slot.take().expect("end effects already in use")
        };
        let result = end_admin_ad_campaign_mutation(campaign_id, &mut effects).await;
        self.end.lock().unwrap().replace(effects);
        result
    }

    /// keep unrelated campaign report reads unavailable
    fn get_ad_campaign_report<'effect>(
        &'effect self,
        _campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdCampaignReport, Self::ReadError>> + Send + 'effect {
        ready(Err("unreachable campaign report"))
    }

    /// reject unrelated CSV serialization
    fn campaign_report_csv(&self, _report: &AdCampaignReport) -> String {
        panic!("unreachable campaign CSV")
    }

    /// keep unrelated share reads unavailable
    fn list_ad_report_shares<'effect>(
        &'effect self,
        _campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<AdReportShareSummary>, Self::ReadError>> + Send + 'effect
    {
        ready(Err("unreachable share read"))
    }

    /// reject unrelated share creation
    fn create_ad_report_share<'effect>(
        &'effect self,
        _campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareCreated, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// reject unrelated share revocation
    fn revoke_ad_report_share<'effect>(
        &'effect self,
        _share_id: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareSummary, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }
}

/// build one exact confirmed body while retaining route field order
fn confirmed_body(
    action: AdminConfirmationAction,
    target: &str,
    mut fields: AdminAdCampaignObject,
) -> AdminTypedConfirmationBody {
    fields.push((
        "action".into(),
        AdminConfirmationJsonValue::String(action.as_str().into()),
    ));
    fields.push((
        "target".into(),
        AdminConfirmationJsonValue::String(target.into()),
    ));
    fields.push((
        "confirmation".into(),
        AdminConfirmationJsonValue::String(format!("CONFIRM {} {target}", action.as_str())),
    ));
    AdminTypedConfirmationBody::Object(fields)
}

/// build one fully valid schedule request
fn schedule_body(target: &str) -> AdminTypedConfirmationBody {
    confirmed_body(
        AdminConfirmationAction::ScheduleAdCampaign,
        target,
        vec![
            (
                "placementKey".into(),
                AdminConfirmationJsonValue::String(PLACEMENT_KEY.into()),
            ),
            (
                "reportName".into(),
                AdminConfirmationJsonValue::String("Spring sponsor".into()),
            ),
            (
                "startsAt".into(),
                AdminConfirmationJsonValue::String("start".into()),
            ),
            (
                "endsAt".into(),
                AdminConfirmationJsonValue::String("end".into()),
            ),
        ],
    )
}

/// return one ordinary route response body
fn route_body(response: &AdminAdCampaignRoutesResponse) -> &AdminAdCampaignRoutesResponseBody {
    let AdminAdCampaignRoutesEnvelope::Route { body, .. } = &response.envelope else {
        panic!("expected ordinary route envelope");
    };
    body
}

#[test]
/// composes schedule only after exact owner and confirmation checks
fn schedule_route_reaches_transaction_after_confirmation() {
    let authorizer = OwnerAuthorizer::new();
    let effects = FixtureEffects::new(true, ScheduleMode::Success, EndMode::Success);
    let response = settle(handle_post_admin_ad_campaign(
        &authorizer,
        &verified_user(),
        schedule_body(&format!("ad-campaign:{PLACEMENT_KEY}")),
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 201);
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Campaign(value) if value.id == CAMPAIGN_ID
    ));
    assert_eq!(
        effects.calls(),
        [
            Call::Owner,
            Call::CanonicalPlacement,
            Call::ConfirmationComparison,
            Call::Normalize("start".into()),
            Call::Normalize("end".into()),
            Call::ScheduleBegin,
            Call::PlacementLock,
            Call::Overlap,
            Call::Identifier,
            Call::Insert,
            Call::ScheduleCommit,
        ]
    );
}

#[test]
/// stops nonowners and mismatched confirmations before every service effect
fn owner_and_confirmation_failures_never_reach_services() {
    let authorizer = OwnerAuthorizer::new();
    let nonowner = FixtureEffects::new(false, ScheduleMode::Success, EndMode::Success);
    let denied = settle(handle_post_admin_ad_campaign(
        &authorizer,
        &verified_user(),
        schedule_body(&format!("ad-campaign:{PLACEMENT_KEY}")),
        wsf_status(),
        &nonowner,
    ));
    assert_eq!(denied.metadata.status, 403);
    assert_eq!(nonowner.calls(), [Call::Owner]);

    let authorizer = OwnerAuthorizer::new();
    let mismatch = FixtureEffects::new(true, ScheduleMode::Success, EndMode::Success);
    let rejected = settle(handle_post_admin_ad_campaign(
        &authorizer,
        &verified_user(),
        schedule_body("ad-campaign:navigation--3"),
        wsf_status(),
        &mismatch,
    ));
    assert_eq!(rejected.metadata.status, 400);
    assert_eq!(mismatch.calls(), [Call::Owner, Call::CanonicalPlacement]);
}

#[test]
/// composes ending with the source lock order after exact confirmation
fn end_route_reaches_transaction_after_confirmation() {
    let authorizer = OwnerAuthorizer::new();
    let effects = FixtureEffects::new(true, ScheduleMode::Success, EndMode::Success);
    let response = settle(handle_post_end_admin_ad_campaign(
        &authorizer,
        &verified_user(),
        CAMPAIGN_ID,
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{CAMPAIGN_ID}:end"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 200);
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Campaign(value)
            if value.ended_early_at.as_deref() == Some("2026-03-31T23:33:21.000Z")
    ));
    assert_eq!(
        effects.calls(),
        [
            Call::Owner,
            Call::ConfirmationComparison,
            Call::EndBegin,
            Call::FindCampaign,
            Call::PlacementEndLock,
            Call::CampaignLock,
            Call::DatabaseNow,
            Call::UpdateEnd,
            Call::EndCommit,
        ]
    );
}

#[test]
/// preserves canonical service messages through the real route fallback
fn canonical_service_failures_retain_exact_messages() {
    let authorizer = OwnerAuthorizer::new();
    let overlap = FixtureEffects::new(true, ScheduleMode::Overlap, EndMode::Success);
    let response = settle(handle_post_admin_ad_campaign(
        &authorizer,
        &verified_user(),
        schedule_body(&format!("ad-campaign:{PLACEMENT_KEY}")),
        wsf_status(),
        &overlap,
    ));
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Error(AdminAdCampaignRoutesErrorBody::Mutation(message))
            if message == "Campaign schedule overlaps an existing campaign"
    ));

    let authorizer = OwnerAuthorizer::new();
    let missing = FixtureEffects::new(true, ScheduleMode::Success, EndMode::Missing);
    let response = settle(handle_post_end_admin_ad_campaign(
        &authorizer,
        &verified_user(),
        CAMPAIGN_ID,
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{CAMPAIGN_ID}:end"),
            Vec::new(),
        ),
        wsf_status(),
        &missing,
    ));
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Error(AdminAdCampaignRoutesErrorBody::Mutation(message))
            if message == "Ad campaign not found"
    ));
}

#[test]
/// maps arbitrary transaction data to the controller's non-Error fallback
fn opaque_transaction_failure_does_not_become_a_public_message() {
    let authorizer = OwnerAuthorizer::new();
    let effects = FixtureEffects::new(
        true,
        ScheduleMode::OpaqueTransactionFailure,
        EndMode::Success,
    );
    let response = settle(handle_post_admin_ad_campaign(
        &authorizer,
        &verified_user(),
        schedule_body(&format!("ad-campaign:{PLACEMENT_KEY}")),
        wsf_status(),
        &effects,
    ));

    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Error(AdminAdCampaignRoutesErrorBody::Mutation(message))
            if message == "Invalid ad campaign"
    ));
}
