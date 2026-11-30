use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        admin_ad_campaign_routes::{
            AdminAdCampaignMutationFailure, AdminAdCampaignObject, AdminAdCampaignPlacementFilter,
        },
        admin_ad_inventory_route::{
            AdminAdInventoryEffectFailure, AdminAdInventoryQuery, AdminAdInventoryQueryValue,
            AdminAdInventoryRequest,
        },
    },
    contract::{
        WsfStatus,
        generated_ads::{
            AdCampaign, AdCampaignReport, AdCampaignReportTotals, AdDailyMetrics,
            AdInventoryReport, AdReportShareCreated, AdReportShareSummary, AdSlotId,
        },
    },
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        early_policy::PeerTransport,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

use super::*;

const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000001";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because read fixtures have no request body.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// Reject codec completion because read fixtures have no request body.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Reject JSON parsing because every composed owner-admin route is a read.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected read body")
    }
}

/// Complete real ordinary ingress and admission for one bodyless owner-admin read.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(representation) = prepare_ordinary_request_body(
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
        panic!("owner-admin ads read did not select bodyless admission")
    };
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("bodyless read decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.55").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 5, 4, 3, 2, 1],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("owner-admin ads read did not reach the application")
    };
    request
}

/// Poll one source-only future whose inert effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("owner-admin ads read fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated owner subject through the existing auth boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// Keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain one verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/ads/campaigns",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

/// Build one minimal canonical campaign used by both report read owners.
fn campaign() -> AdCampaign {
    AdCampaign {
        advertiser_name: "Island Coffee".into(),
        arrival_terminal_id: Some("7".into()),
        body: "Open early".into(),
        departure_terminal_id: Some("3".into()),
        ended_early_at: None,
        ends_at: "2027-02-01T08:00:00.000Z".into(),
        headline: "Coffee nearby".into(),
        id: CAMPAIGN_ID.into(),
        placement_key: "schedule--3--7".into(),
        report_name: "Winter sponsor".into(),
        slot: AdSlotId::Schedule,
        starts_at: "2027-01-01T08:00:00.000Z".into(),
        target_url: "https://example.invalid/menu".into(),
    }
}

/// Build one minimal aggregate report used by JSON and CSV owners.
fn report() -> AdCampaignReport {
    AdCampaignReport {
        campaign: campaign(),
        daily: vec![AdDailyMetrics {
            business_date: "2027-01-01".into(),
            click_count: "1".into(),
            opportunity_count: "4".into(),
            served_count: "3".into(),
            viewable_count: "2".into(),
        }],
        methodology: "Aggregate only".into(),
        totals: AdCampaignReportTotals {
            click_count: "1".into(),
            opportunity_count: "4".into(),
            served_count: "3".into(),
            viewable_count: "2".into(),
            click_through_rate: Some("33.33%".into()),
            viewable_click_through_rate: Some("50.00%".into()),
            viewability_rate: Some("66.67%".into()),
        },
    }
}

#[derive(Default)]
struct Effects {
    trace: Mutex<Vec<String>>,
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze the owner-cache clock for each inert read.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the configured owner identity before any read effect.
    fn user_info<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner".into());
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Preserve fail-closed compatibility behavior if token identity is unavailable.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// Reject confirmation use because this application exposes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("unexpected confirmation comparison")
    }
}

impl AdminAdCampaignRoutesEffects for Effects {
    type ReadError = ();

    /// Reject placement mutation validation because this application exposes reads only.
    fn is_canonical_placement_key(&self, _: &str) -> bool {
        panic!("unexpected placement mutation validation")
    }

    /// Preserve the already-decoded optional placement filter.
    fn list_ad_campaigns<'effect>(
        &'effect self,
        placement_key: Option<&'effect str>,
    ) -> impl Future<Output = Result<Vec<AdCampaign>, Self::ReadError>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("campaigns:{}", placement_key.unwrap_or("missing")));
        ready(Ok(vec![campaign()]))
    }

    /// Keep campaign creation unreachable from this read-only application.
    fn schedule_ad_campaign(
        &self,
        _: AdminAdCampaignObject,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// Keep campaign ending unreachable from this read-only application.
    fn end_ad_campaign<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send + 'effect
    {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// Preserve the route-decoded campaign identifier for both report readers.
    fn get_ad_campaign_report<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdCampaignReport, Self::ReadError>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("report:{campaign_id}"));
        ready(Ok(report()))
    }

    /// Retain the existing CSV projection after the report read completes.
    fn campaign_report_csv(&self, _: &AdCampaignReport) -> String {
        self.trace.lock().unwrap().push("csv".into());
        "date,clicks\n2027-01-01,1".into()
    }

    /// Preserve the route-decoded campaign identifier for share listing.
    fn list_ad_report_shares<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<AdReportShareSummary>, Self::ReadError>> + Send + 'effect
    {
        self.trace
            .lock()
            .unwrap()
            .push(format!("shares:{campaign_id}"));
        ready(Ok(Vec::new()))
    }

    /// Keep share creation unreachable from this read-only application.
    fn create_ad_report_share<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareCreated, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// Keep share revocation unreachable from this read-only application.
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
    /// Preserve all three raw inventory query shapes without normalizing them here.
    fn get_inventory_report<'effect>(
        &'effect self,
        request: AdminAdInventoryRequest<'effect>,
    ) -> impl Future<Output = Result<AdInventoryReport, AdminAdInventoryEffectFailure>> + Send + 'effect
    {
        assert_eq!(
            request.start_date,
            &AdminAdInventoryQueryValue::String("2027-01-01".into())
        );
        assert_eq!(
            request.end_date,
            &AdminAdInventoryQueryValue::Strings(vec!["2027-01-31".into()])
        );
        assert_eq!(request.placement_key, &AdminAdInventoryQueryValue::Other);
        self.trace.lock().unwrap().push("inventory".into());
        ready(Ok(AdInventoryReport {
            daily: Vec::new(),
            end_date: "2027-01-31".into(),
            placements: Vec::new(),
            selected_placement: None,
            start_date: "2027-01-01".into(),
            total_opportunity_count: "0".into(),
        }))
    }
}

/// Construct one missing inventory query beside a selected campaign filter.
fn campaign_input(filter: AdminAdCampaignPlacementFilter<'_>) -> AdsOrdinaryDispatchInput<'_> {
    AdsOrdinaryDispatchInput {
        campaign_placement_filter: filter,
        inventory_query: AdminAdInventoryQuery {
            end_date: AdminAdInventoryQueryValue::Missing,
            placement_key: AdminAdInventoryQueryValue::Missing,
            start_date: AdminAdInventoryQueryValue::Missing,
        },
    }
}

/// Construct the three nonnormalized inventory query values used by the fixture.
fn inventory_input() -> AdsOrdinaryDispatchInput<'static> {
    AdsOrdinaryDispatchInput {
        campaign_placement_filter: AdminAdCampaignPlacementFilter::MissingOrOther,
        inventory_query: AdminAdInventoryQuery {
            end_date: AdminAdInventoryQueryValue::Strings(vec!["2027-01-31".into()]),
            placement_key: AdminAdInventoryQueryValue::Other,
            start_date: AdminAdInventoryQueryValue::String("2027-01-01".into()),
        },
    }
}

/// Execute one admitted read through the actual owner and return its completed response.
fn execute(
    method: &'static str,
    target: &'static str,
    input: AdsOrdinaryDispatchInput<'static>,
    effects: &Effects,
) -> OrdinaryAdminAdsReadResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_ads_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryAdminAdsReadPorts {
            authorizer: &authorizer,
            user: &user,
            campaign_effects: effects,
            inventory_effects: effects,
            status: &mut status,
        },
    ))
    .expect("ordinary admin ads read wire");
    let OrdinaryAdminAdsReadApplication::Response(response) = result else {
        panic!("owner-admin ads read was not selected")
    };
    response
}

/// Campaign listing preserves the decoded placement filter and outer read policy.
#[test]
fn campaign_list_executes_with_decoded_filter() {
    let effects = Effects::default();
    let response = execute(
        "GET",
        "/api/admin/ads/campaigns",
        campaign_input(AdminAdCampaignPlacementFilter::String("schedule--3--7")),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminAdsReadKind::Campaigns);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
    // the authenticated admin class has no ordinary public quota
    assert!(response.rate.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "campaigns:schedule--3--7"]
    );
}

/// Inventory retains raw query shapes until the existing service owner consumes them.
#[test]
fn inventory_executes_with_raw_query_shapes() {
    let effects = Effects::default();
    let response = execute(
        "GET",
        "/api/admin/ads/reports/inventory",
        inventory_input(),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminAdsReadKind::Inventory);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "inventory"]
    );
}

/// CSV report HEAD preserves decoded identity, attachment metadata, and body suppression.
#[test]
fn csv_report_head_retains_attachment_policy() {
    let effects = Effects::default();
    let response = execute(
        "HEAD",
        "/api/admin/ads/reports/campaigns/00000000-0000-4000-8000-000000000001.csv",
        campaign_input(AdminAdCampaignPlacementFilter::MissingOrOther),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminAdsReadKind::CampaignReportCsv);
    let plan = response.plan(Freshness::default());
    assert!(plan.buffered.body.is_none());
    assert!(plan.content_disposition.is_some());
    // Express sends CSV bytes through the buffered sender, not a route length override
    assert_eq!(plan.route_content_length, None);
    // the shared sink keeps the route attachment and the selected HEAD end
    let mut sink = crate::http::buffered_response_writer::tests::Sink::default();
    response.write(Freshness::default(), &mut sink).unwrap();
    assert!(
        sink.events
            .contains(&crate::http::buffered_response_writer::tests::Event::Set(
                crate::http::buffered_response_writer::BufferedHeaderName::ContentDisposition,
                plan.content_disposition.unwrap().into()
            ))
    );
    assert_eq!(
        sink.events.last(),
        Some(&crate::http::buffered_response_writer::tests::Event::End(
            None
        ))
    );
    assert_eq!(
        plan.buffered.content_length,
        crate::http::buffered_response::ContentLengthPlan::Set(response.representation().len())
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        [
            "owner".to_string(),
            format!("report:{CAMPAIGN_ID}"),
            "csv".to_string()
        ]
    );
}

/// JSON report uses the decoded route identifier and existing report serialization.
#[test]
fn json_report_executes_actual_report_owner() {
    let effects = Effects::default();
    let response = execute(
        "GET",
        "/api/admin/ads/reports/campaigns/00000000-0000-4000-8000-000000000001",
        campaign_input(AdminAdCampaignPlacementFilter::MissingOrOther),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminAdsReadKind::CampaignReport);
    assert!(String::from_utf8_lossy(response.representation()).contains("Winter sponsor"));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner".to_string(), format!("report:{CAMPAIGN_ID}")]
    );
}

/// Report-share listing retains the route-decoded campaign identity after authorization.
#[test]
fn report_shares_execute_actual_read_owner() {
    let effects = Effects::default();
    let response = execute(
        "GET",
        "/api/admin/ads/campaigns/00000000-0000-4000-8000-000000000001/shares",
        campaign_input(AdminAdCampaignPlacementFilter::MissingOrOther),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminAdsReadKind::ReportShares);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner".to_string(), format!("shares:{CAMPAIGN_ID}")]
    );
}

/// connect the admitted CSV HEAD owner to the exact attachment and bodyless output.
#[test]
fn admitted_ads_read_terminal_writes_csv_head() {
    use crate::http::buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink},
    };
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let effects = Effects::default();
    let mut status = || STATUS;
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_ads_read_terminal(
        OrdinaryParsedDispatch::Admitted(admitted(
            "HEAD",
            "/api/admin/ads/reports/campaigns/00000000-0000-4000-8000-000000000001.csv",
        )),
        OrdinaryRuntimeEnvironment::Production,
        campaign_input(AdminAdCampaignPlacementFilter::MissingOrOther),
        OrdinaryAdminAdsReadPorts {
            authorizer: &authorizer,
            user: &user,
            campaign_effects: &effects,
            inventory_effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(
        sink.events
            .iter()
            .any(|event| matches!(event, Event::Set(Name::ContentDisposition, _)))
    );
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        [
            "owner".to_string(),
            format!("report:{CAMPAIGN_ID}"),
            "csv".to_string()
        ]
    );
}
