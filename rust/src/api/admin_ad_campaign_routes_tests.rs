//! direct owner ad campaign route tests with inert typed service ports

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

pub mod admin_ad_campaign_routes;

use admin_ad_campaign_routes::{
    AdminAdCampaignMutationFailure, AdminAdCampaignObject, AdminAdCampaignPlacementFilter,
    AdminAdCampaignRoutesEffects, AdminAdCampaignRoutesEnvelope, AdminAdCampaignRoutesErrorBody,
    AdminAdCampaignRoutesResponse, AdminAdCampaignRoutesResponseBody,
    handle_get_admin_ad_campaign_report, handle_get_admin_ad_campaign_report_csv,
    handle_get_admin_ad_campaign_report_csv_with_status, handle_get_admin_ad_campaigns,
    handle_get_admin_ad_campaigns_with_status, handle_get_admin_ad_report_shares,
    handle_post_admin_ad_campaign, handle_post_admin_ad_campaign_with_status,
    handle_post_admin_ad_report_share, handle_post_end_admin_ad_campaign,
    handle_post_revoke_admin_ad_report_share,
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
    AdCampaign, AdCampaignReport, AdCampaignReportTotals, AdDailyMetrics, AdReportShareCreated,
    AdReportShareSummary, AdSlotId,
};
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000001";
const SHARE_ID: &str = "00000000-0000-4000-8000-000000000002";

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

struct ProofEffects {
    subject: String,
}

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
            subject: Some(self.subject.clone()),
            issued_at_seconds: Some(100.0),
            access_token: Some("owner-token"),
        }))
    }

    /// retain the fixture token as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable verified-user proof
fn verified_user(subject: &str) -> AuthorizedUser<'static> {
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
        &mut ProofEffects {
            subject: subject.into(),
        },
    ))
    .expect("verified fixture");
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// build stable ferry status for response-envelope assertions
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// build one generated campaign fixture
fn campaign() -> AdCampaign {
    AdCampaign {
        advertiser_name: "Island Coffee".into(),
        arrival_terminal_id: Some("7".into()),
        body: "Open early".into(),
        departure_terminal_id: Some("3".into()),
        ended_early_at: None,
        ends_at: "2026-09-01T07:00:00.000Z".into(),
        headline: "Coffee nearby".into(),
        id: CAMPAIGN_ID.into(),
        placement_key: "schedule--3--7".into(),
        report_name: "September sponsor".into(),
        slot: AdSlotId::Schedule,
        starts_at: "2026-08-05T07:00:00.000Z".into(),
        target_url: "https://example.invalid/menu".into(),
    }
}

/// build one generated aggregate report fixture
fn report() -> AdCampaignReport {
    AdCampaignReport {
        campaign: campaign(),
        daily: vec![AdDailyMetrics {
            business_date: "2026-08-05".into(),
            click_count: "7".into(),
            opportunity_count: "123".into(),
            served_count: "229".into(),
            viewable_count: "183".into(),
        }],
        methodology: "Aggregate only".into(),
        totals: AdCampaignReportTotals {
            click_count: "7".into(),
            opportunity_count: "123".into(),
            served_count: "229".into(),
            viewable_count: "183".into(),
            click_through_rate: Some("3.06%".into()),
            viewable_click_through_rate: Some("3.83%".into()),
            viewability_rate: Some("79.91%".into()),
        },
    }
}

/// build one inert share summary
fn share_summary() -> AdReportShareSummary {
    AdReportShareSummary {
        campaign_id: CAMPAIGN_ID.into(),
        created_at: "2026-08-28T12:00:00.000Z".into(),
        id: SHARE_ID.into(),
        revoked_at: None,
    }
}

/// build one inert created share with a non-secret sentinel
fn created_share() -> AdReportShareCreated {
    AdReportShareCreated {
        campaign_id: CAMPAIGN_ID.into(),
        created_at: "2026-08-28T12:00:00.000Z".into(),
        id: SHARE_ID.into(),
        revoked_at: None,
        url: "https://example.invalid/ad-reports/#adr_inert-sentinel".into(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    ListCampaigns(Option<String>),
    Schedule(Vec<String>),
    End(String),
    Report(String),
    Csv,
    ListShares(String),
    CreateShare(String),
    RevokeShare(String),
}

struct FixtureEffects {
    calls: Mutex<Vec<Call>>,
    identity: &'static str,
    mutation_failure: Mutex<Option<AdminAdCampaignMutationFailure>>,
    read_failure: bool,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one owner fixture with successful inert service results
    fn owner() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            identity: "owner",
            mutation_failure: Mutex::new(None),
            read_failure: false,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// return one selected caught mutation outcome
    fn mutation<T>(&self, value: T) -> Result<T, AdminAdCampaignMutationFailure> {
        self.mutation_failure
            .lock()
            .expect("mutation failure poisoned")
            .clone()
            .map_or(Ok(value), Err)
    }

    /// record one service call after authorization
    fn record(&self, call: Call) {
        self.trace.lock().expect("trace poisoned").push("service");
        self.calls.lock().expect("calls poisoned").push(call);
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// use one stable positive-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the selected token-bound owner identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().expect("trace poisoned").push("user-info");
        ready(match self.identity {
            "owner" => Ok(OwnerIdentity {
                email: Some("ANSTOSA@gmail.com".into()),
                subject: "auth0|owner".into(),
            }),
            "other" => Ok(OwnerIdentity {
                email: Some("other@example.com".into()),
                subject: "auth0|other".into(),
            }),
            value => panic!("unknown identity fixture {value}"),
        })
    }

    /// keep compatibility lookup unreachable after authoritative identity
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err("unreachable compatibility lookup"))
    }
}

impl AdminConfirmationComparison for FixtureEffects {
    /// compare every equal-length byte without an early content return
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace
            .lock()
            .expect("trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // retain a fixed amount of byte work for the accepted fixture
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminAdCampaignRoutesEffects for FixtureEffects {
    type ReadError = &'static str;

    /// delegate only the two canonical synthetic placement fixtures
    fn is_canonical_placement_key(&self, placement_key: &str) -> bool {
        self.trace
            .lock()
            .expect("trace poisoned")
            .push("canonical-placement");
        matches!(placement_key, "schedule--3--7" | "navigation--3")
    }

    /// list campaigns without live storage
    fn list_ad_campaigns<'effect>(
        &'effect self,
        placement_key: Option<&'effect str>,
    ) -> impl Future<Output = Result<Vec<AdCampaign>, Self::ReadError>> + Send + 'effect {
        self.record(Call::ListCampaigns(placement_key.map(String::from)));
        ready(
            self.read_failure
                .then_some("read failure")
                .map_or_else(|| Ok(vec![campaign()]), Err),
        )
    }

    /// record only phrase-free schedule field names
    fn schedule_ad_campaign(
        &self,
        body: AdminAdCampaignObject,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send {
        self.record(Call::Schedule(
            body.into_iter().map(|(key, _)| key).collect(),
        ));
        ready(self.mutation(campaign()))
    }

    /// record one confirmed campaign id
    fn end_ad_campaign<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send + 'effect
    {
        self.record(Call::End(campaign_id.into()));
        ready(self.mutation(campaign()))
    }

    /// return one inert aggregate report
    fn get_ad_campaign_report<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdCampaignReport, Self::ReadError>> + Send + 'effect {
        self.record(Call::Report(campaign_id.into()));
        ready(
            self.read_failure
                .then_some("read failure")
                .map_or_else(|| Ok(report()), Err),
        )
    }

    /// return one inert canonical CSV projection
    fn campaign_report_csv(&self, report: &AdCampaignReport) -> String {
        assert_eq!(report.campaign.id, CAMPAIGN_ID);
        self.record(Call::Csv);
        "date,clicks\n2026-08-05,7".into()
    }

    /// list one inert share summary
    fn list_ad_report_shares<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<AdReportShareSummary>, Self::ReadError>> + Send + 'effect
    {
        self.record(Call::ListShares(campaign_id.into()));
        ready(
            self.read_failure
                .then_some("read failure")
                .map_or_else(|| Ok(vec![share_summary()]), Err),
        )
    }

    /// return one inert created share
    fn create_ad_report_share<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareCreated, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        self.record(Call::CreateShare(campaign_id.into()));
        ready(self.mutation(created_share()))
    }

    /// return one inert revoked share summary
    fn revoke_ad_report_share<'effect>(
        &'effect self,
        share_id: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareSummary, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        self.record(Call::RevokeShare(share_id.into()));
        let mut share = share_summary();
        share.revoked_at = Some("2026-08-29T12:00:00.000Z".into());
        ready(self.mutation(share))
    }
}

/// build one exact confirmed body while retaining source field order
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

/// assert and return one ordinary route body
fn route_body(response: &AdminAdCampaignRoutesResponse) -> &AdminAdCampaignRoutesResponseBody {
    let AdminAdCampaignRoutesEnvelope::Route { body, .. } = &response.envelope else {
        panic!("expected ordinary route envelope");
    };
    body
}

#[test]
/// authorizes every read and preserves filter, report, CSV, and share arguments
fn owner_reads_preserve_route_inputs_and_attachment_metadata() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let effects = FixtureEffects::owner();

    let campaigns = settle(handle_get_admin_ad_campaigns(
        &authorizer,
        &user,
        AdminAdCampaignPlacementFilter::String("schedule--3--7"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(campaigns.metadata.status, 200);
    assert!(matches!(
        route_body(&campaigns),
        AdminAdCampaignRoutesResponseBody::Campaigns(values) if values.len() == 1
    ));
    let unfiltered = settle(handle_get_admin_ad_campaigns(
        &authorizer,
        &user,
        AdminAdCampaignPlacementFilter::MissingOrOther,
        wsf_status(),
        &effects,
    ));
    assert_eq!(unfiltered.metadata.status, 200);
    let report_response = settle(handle_get_admin_ad_campaign_report(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        wsf_status(),
        &effects,
    ));
    assert!(matches!(
        route_body(&report_response),
        AdminAdCampaignRoutesResponseBody::Report(value) if value.campaign.id == CAMPAIGN_ID
    ));
    let csv = settle(handle_get_admin_ad_campaign_report_csv(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        wsf_status(),
        &effects,
    ));
    assert_eq!(csv.metadata.content_type, "application/json; charset=utf-8");
    assert_eq!(csv.metadata.content_length, None);
    assert_eq!(
        csv.metadata.content_disposition.as_deref(),
        Some("attachment; filename=ad-campaign-00000000-0000-4000-8000-000000000001.csv")
    );
    assert!(matches!(
        csv.envelope,
        AdminAdCampaignRoutesEnvelope::Csv {
            ref body,
            wsf_status: status,
        } if body == "date,clicks\n2026-08-05,7" && status == wsf_status()
    ));
    let shares = settle(handle_get_admin_ad_report_shares(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        wsf_status(),
        &effects,
    ));
    assert!(matches!(
        route_body(&shares),
        AdminAdCampaignRoutesResponseBody::Shares(values) if values[0].id == SHARE_ID
    ));
    assert_eq!(
        *effects.calls.lock().expect("calls poisoned"),
        [
            Call::ListCampaigns(Some("schedule--3--7".into())),
            Call::ListCampaigns(None),
            Call::Report(CAMPAIGN_ID.into()),
            Call::Report(CAMPAIGN_ID.into()),
            Call::Csv,
            Call::ListShares(CAMPAIGN_ID.into()),
        ]
    );
    assert_eq!(csv.metadata.cache_control, "no-store");
}

#[test]
/// confirms a canonical placement once and forwards only the phrase-free body
fn schedule_confirmation_is_owner_first_and_phrase_free() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let effects = FixtureEffects::owner();
    let target = "ad-campaign:schedule--3--7";
    let body = confirmed_body(
        AdminConfirmationAction::ScheduleAdCampaign,
        target,
        vec![
            (
                "placementKey".into(),
                AdminConfirmationJsonValue::String("schedule--3--7".into()),
            ),
            (
                "reportName".into(),
                AdminConfirmationJsonValue::String("September sponsor".into()),
            ),
        ],
    );
    let response = settle(handle_post_admin_ad_campaign(
        &authorizer,
        &user,
        body,
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 201);
    assert_eq!(
        *effects.calls.lock().expect("calls poisoned"),
        [Call::Schedule(vec![
            "placementKey".into(),
            "reportName".into(),
            "action".into(),
            "target".into(),
        ])]
    );
    assert_eq!(
        *effects.trace.lock().expect("trace poisoned"),
        [
            "user-info",
            "canonical-placement",
            "timing-safe-equal",
            "service",
        ]
    );
}

#[test]
/// rejects noncanonical placements after owner proof and before scheduling
fn invalid_placement_never_reaches_schedule_service() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let effects = FixtureEffects::owner();
    let key = "schedule--9999--7";
    let target = format!("ad-campaign:{key}");
    let body = confirmed_body(
        AdminConfirmationAction::ScheduleAdCampaign,
        &target,
        vec![(
            "placementKey".into(),
            AdminConfirmationJsonValue::String(key.into()),
        )],
    );
    let response = settle(handle_post_admin_ad_campaign(
        &authorizer,
        &user,
        body,
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 400);
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Error(
            AdminAdCampaignRoutesErrorBody::InvalidTypedConfirmation
        )
    ));
    assert!(effects.calls.lock().expect("calls poisoned").is_empty());
    assert_eq!(
        *effects.trace.lock().expect("trace poisoned"),
        ["user-info", "canonical-placement"]
    );
}

#[test]
/// binds ending, share creation, and revocation to separate safe route targets
fn confirmed_id_mutations_use_distinct_actions_targets_and_statuses() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let effects = FixtureEffects::owner();
    let ended = settle(handle_post_end_admin_ad_campaign(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{CAMPAIGN_ID}:end"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));
    let created = settle(handle_post_admin_ad_report_share(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        confirmed_body(
            AdminConfirmationAction::CreateAdReportShare,
            &format!("ad-campaign:{CAMPAIGN_ID}:share"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));
    let revoked = settle(handle_post_revoke_admin_ad_report_share(
        &authorizer,
        &user,
        SHARE_ID,
        confirmed_body(
            AdminConfirmationAction::RevokeAdReportShare,
            &format!("ad-report-share:{SHARE_ID}"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));

    assert_eq!(ended.metadata.status, 200);
    assert_eq!(created.metadata.status, 201);
    assert_eq!(revoked.metadata.status, 200);
    assert_eq!(
        *effects.calls.lock().expect("calls poisoned"),
        [
            Call::End(CAMPAIGN_ID.into()),
            Call::CreateShare(CAMPAIGN_ID.into()),
            Call::RevokeShare(SHARE_ID.into()),
        ]
    );
}

#[test]
/// rejects an unsafe source-regex id before any confirmed mutation effect
fn unsafe_id_never_reaches_mutation_service() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let effects = FixtureEffects::owner();
    let unsafe_id = "00000000x0000-4000-8000-000000000001";
    let response = settle(handle_post_end_admin_ad_campaign(
        &authorizer,
        &user,
        unsafe_id,
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{unsafe_id}:end"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 400);
    assert!(effects.calls.lock().expect("calls poisoned").is_empty());
}

#[test]
/// preserves caught Error.message and non-Error fallback behavior
fn caught_mutation_failures_return_exact_400_messages() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let effects = FixtureEffects::owner();
    *effects
        .mutation_failure
        .lock()
        .expect("mutation failure poisoned") = Some(AdminAdCampaignMutationFailure::ErrorMessage(
        "Campaign overlaps".into(),
    ));
    let response = settle(handle_post_end_admin_ad_campaign(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{CAMPAIGN_ID}:end"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Error(AdminAdCampaignRoutesErrorBody::Mutation(message))
            if message == "Campaign overlaps"
    ));
    *effects
        .mutation_failure
        .lock()
        .expect("mutation failure poisoned") = Some(AdminAdCampaignMutationFailure::NonError);
    let response = settle(handle_post_end_admin_ad_campaign(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{CAMPAIGN_ID}:end"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Error(AdminAdCampaignRoutesErrorBody::Mutation(message))
            if message == "Invalid ad campaign"
    ));
    let response = settle(handle_post_admin_ad_report_share(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        confirmed_body(
            AdminConfirmationAction::CreateAdReportShare,
            &format!("ad-campaign:{CAMPAIGN_ID}:share"),
            Vec::new(),
        ),
        wsf_status(),
        &effects,
    ));
    assert!(matches!(
        route_body(&response),
        AdminAdCampaignRoutesResponseBody::Error(AdminAdCampaignRoutesErrorBody::Mutation(message))
            if message == "Invalid report share"
    ));
}

#[test]
/// forwards uncaught read failures through the shared error envelope
fn read_failure_is_hidden_by_shared_error_handler() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|owner");
    let mut effects = FixtureEffects::owner();
    effects.read_failure = true;
    let response = settle(handle_get_admin_ad_campaign_report(
        &authorizer,
        &user,
        CAMPAIGN_ID,
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 500);
    assert!(matches!(
        response.envelope,
        AdminAdCampaignRoutesEnvelope::ErrorHandler {
            body: AdminAdCampaignRoutesResponseBody::Error(
                AdminAdCampaignRoutesErrorBody::InternalError
            ),
            ..
        }
    ));
}

#[test]
/// rejects a non-owner before query parsing or campaign service effects
fn non_owner_stops_before_every_domain_effect() {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user("auth0|other");
    let mut effects = FixtureEffects::owner();
    effects.identity = "other";
    let response = settle(handle_get_admin_ad_campaigns(
        &authorizer,
        &user,
        AdminAdCampaignPlacementFilter::MissingOrOther,
        wsf_status(),
        &effects,
    ));

    assert_eq!(response.metadata.status, 403);
    assert!(effects.calls.lock().expect("calls poisoned").is_empty());
    assert_eq!(response.metadata.cache_control, "no-store");
}

#[test]
fn samples_status_once_after_campaign_read_write_and_csv_effects() {
    let read_effects = FixtureEffects::owner();
    let mut read_status_calls = 0;
    let response = settle(handle_get_admin_ad_campaigns_with_status(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        AdminAdCampaignPlacementFilter::MissingOrOther,
        || {
            read_status_calls += 1;
            assert_eq!(
                *read_effects.trace.lock().expect("trace poisoned"),
                ["user-info", "service"]
            );
            wsf_status()
        },
        &read_effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(read_status_calls, 1);

    let write_effects = FixtureEffects::owner();
    let mut write_status_calls = 0;
    let response = settle(handle_post_admin_ad_campaign_with_status(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            AdminConfirmationAction::ScheduleAdCampaign,
            "ad-campaign:schedule--3--7",
            vec![(
                "placementKey".into(),
                AdminConfirmationJsonValue::String("schedule--3--7".into()),
            )],
        ),
        || {
            write_status_calls += 1;
            assert_eq!(
                *write_effects.trace.lock().expect("trace poisoned"),
                [
                    "user-info",
                    "canonical-placement",
                    "timing-safe-equal",
                    "service",
                ]
            );
            wsf_status()
        },
        &write_effects,
    ));
    assert_eq!(response.metadata.status, 201);
    assert_eq!(write_status_calls, 1);

    let csv_effects = FixtureEffects::owner();
    let mut csv_status_calls = 0;
    let response = settle(handle_get_admin_ad_campaign_report_csv_with_status(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        CAMPAIGN_ID,
        || {
            csv_status_calls += 1;
            assert_eq!(
                *csv_effects.trace.lock().expect("trace poisoned"),
                ["user-info", "service", "service"]
            );
            wsf_status()
        },
        &csv_effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(csv_status_calls, 1);
}
