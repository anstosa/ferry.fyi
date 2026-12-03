use std::{
    cell::Cell,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::admin_ad_campaign_routes::{AdminAdCampaignMutationFailure, AdminAdCampaignObject},
    contract::{
        generated_admin::AdminConfirmationAction,
        generated_ads::{AdCampaign, AdCampaignReport, AdReportShareCreated, AdReportShareSummary},
    },
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminConfirmationJsonValue},
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
            OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryDecoded, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000001";
const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected campaign mutation codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected campaign mutation codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while typed body construction remains outside the application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// complete ordinary ingress and parsing before admission.
fn decoded(method: &'static str, target: &'static str) -> BoundOrdinaryDecoded<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let has_body = method == "POST";
    let preparation = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body,
            application_json: has_body,
            charset: None,
            // retain the original POST body length while OPTIONS remains bodyless
            declared: if has_body {
                DeclaredLength::Decimal(BODY.len() as u64)
            } else {
                DeclaredLength::Absent
            },
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    );
    let representation = match preparation {
        OrdinaryBodyPreparation::Complete(representation) => representation,
        OrdinaryBodyPreparation::Read(mut reader) => {
            reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
            reader
                .end()
                .unwrap_or_else(|_| panic!("campaign mutation framing failed"))
        }
        _ => panic!("campaign mutation did not reach an ordinary body state"),
    };
    // parse only the POST representation and leave preflight body ownership untouched
    // retain the selected body profile through its exact decoder
    if has_body {
        representation
            .decode(&mut Parser)
            .unwrap_or_else(|_| panic!("campaign mutation parsing failed"))
    } else {
        struct Bodyless;

        impl OrdinaryCommonJsonDecoder for Bodyless {
            type Decoded = ();

            /// reject JSON parsing for the bodyless preflight.
            fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
                panic!("bodyless campaign preflight parsed JSON")
            }
        }

        representation
            .decode(&mut Bodyless)
            .unwrap_or_else(|_| panic!("bodyless campaign decoding failed"))
    }
}

/// admit one parsed request with stable ordinary policy inputs.
fn parsed(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
    decoded(method, target)
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.72").unwrap(),
                now_ms: 1_000,
                partition_digest: [7, 2, 7, 2, 7, 2],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// produce the exact second-request ordinary quota terminal used by parser tests.
fn quota_terminal() -> OrdinaryParsedDispatch<'static, ()> {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: Some("1"),
        ..Default::default()
    });
    let origin = OrdinaryApiOriginInput {
        origin_header: Some("https://ferry.fyi"),
        requested_method: None,
        requested_headers: None,
        trusted_origins: &[],
    };
    let rate = || OrdinaryApiRateInput {
        partition: IpPartition::from_trusted_text("192.0.2.72").unwrap(),
        now_ms: 1_000,
        partition_digest: [7, 2, 7, 2, 7, 2],
    };
    let first = decoded("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap();
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    decoded("POST", "/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap()
}

/// extract one admitted POST for the existing direct application fixtures.
fn admitted(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed("POST", target) else {
        panic!("campaign mutation did not reach the application")
    };
    request
}

/// retain one inert effect for a poll before publishing its controlled result.
struct HeldOnce<T> {
    value: Option<T>,
    yielded: bool,
}

impl<T> HeldOnce<T> {
    /// construct one deliberately held result.
    const fn new(value: T) -> Self {
        Self {
            value: Some(value),
            yielded: false,
        }
    }
}

impl<T: Unpin> Future for HeldOnce<T> {
    type Output = T;

    /// publish only after one observable pending poll.
    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        // preserve one held persistence turn before settlement
        if !self.yielded {
            self.yielded = true;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(self.value.take().expect("held result already consumed"))
    }
}

/// poll only controlled fixture futures with a bounded pending allowance.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit auth, owner and held persistence ports to advance without an executor
    for _ in 0..24 {
        // return the first controlled terminal value
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("campaign mutation fixture remained pending")
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated owner subject through the existing auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain one verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/ads/campaigns",
        },
        &mut Proof,
    ))
    .unwrap();
    // retain only an actual verified user decision
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("owner fixture did not produce a verified user")
        }
    }
}

struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// build one isolated owner or nonowner mutation fixture.
    const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// copy the current observable call order.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().unwrap().clone()
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic mutations.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return one held token-bound owner or nonowner identity.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push("owner".into());
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        HeldOnce::new(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative identity.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare only controlled fixture bytes through the required confirmation port.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation".into());
        provided == expected
    }
}

impl AdminAdCampaignRoutesEffects for Effects {
    type ReadError = ();

    /// admit only the canonical synthetic placement fixture.
    fn is_canonical_placement_key(&self, placement_key: &str) -> bool {
        self.trace.lock().unwrap().push("placement".into());
        placement_key == "schedule--3--7"
    }

    /// reject campaign reads from this mutation-only fixture.
    fn list_ad_campaigns<'effect>(
        &'effect self,
        _: Option<&'effect str>,
    ) -> impl Future<Output = Result<Vec<AdCampaign>, Self::ReadError>> + Send + 'effect {
        ready(Err(()))
    }

    /// retain phrase-free create fields and return a held persistence failure.
    fn schedule_ad_campaign(
        &self,
        body: AdminAdCampaignObject,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send {
        let keys = body
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<_>>()
            .join(",");
        self.trace.lock().unwrap().push(format!("create:{keys}"));
        HeldOnce::new(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// retain the decoded campaign id and return a held persistence failure.
    fn end_ad_campaign<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send + 'effect
    {
        self.trace
            .lock()
            .unwrap()
            .push(format!("disable:{campaign_id}"));
        HeldOnce::new(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// reject campaign report reads from this mutation-only fixture.
    fn get_ad_campaign_report<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdCampaignReport, Self::ReadError>> + Send + 'effect {
        ready(Err(()))
    }

    /// reject CSV serialization from this mutation-only fixture.
    fn campaign_report_csv(&self, _: &AdCampaignReport) -> String {
        panic!("campaign mutation fixture serialized a report")
    }

    /// reject report-share reads from this mutation-only fixture.
    fn list_ad_report_shares<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Vec<AdReportShareSummary>, Self::ReadError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// reject report-share creation from this campaign-only fixture.
    fn create_ad_report_share<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareCreated, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }

    /// reject report-share revocation from this campaign-only fixture.
    fn revoke_ad_report_share<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdReportShareSummary, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        ready(Err(AdminAdCampaignMutationFailure::NonError))
    }
}

/// build one exact confirmed body while retaining source field order.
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

/// build one distinguishable body for custody assertions
fn custody_body(marker: &str) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )])
}

/// execute one selected route with inert ports and a stable final status.
fn execute(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> OrdinaryAdminAdsCampaignMutationApplication<'static, ()> {
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let status_calls = Cell::new(0);
    let mut status = || {
        status_calls.set(status_calls.get() + 1);
        STATUS
    };
    let result = settle(execute_ordinary_admin_ads_campaign_mutation(
        admitted(target),
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminAdsCampaignMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
    ))
    .unwrap();
    assert_eq!(status_calls.get(), 1);
    result
}

/// invalid create confirmation stops before the campaign effect.
#[test]
fn create_preserves_owner_and_confirmation_rejection() {
    let effects = Effects::new(true);
    let result = execute(
        "/api/admin/ads/campaigns",
        AdminTypedConfirmationBody::Other,
        &effects,
    );
    let OrdinaryAdminAdsCampaignMutationApplication::Response(response) = result else {
        panic!("canonical campaign create was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinaryAdminAdsCampaignMutationKind::Create);
    assert_eq!(effects.trace(), ["owner"]);
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
}

/// confirmed create reaches only the held phrase-free campaign effect.
#[test]
fn create_preserves_typed_business_body_without_persistence() {
    let effects = Effects::new(true);
    let result = execute(
        "/api/admin/ads/campaigns",
        confirmed_body(
            AdminConfirmationAction::ScheduleAdCampaign,
            "ad-campaign:schedule--3--7",
            vec![
                (
                    "placementKey".into(),
                    AdminConfirmationJsonValue::String("schedule--3--7".into()),
                ),
                (
                    "reportName".into(),
                    AdminConfirmationJsonValue::String("Winter sponsor".into()),
                ),
            ],
        ),
        &effects,
    );
    let OrdinaryAdminAdsCampaignMutationApplication::Response(response) = result else {
        panic!("canonical campaign create was not consumed")
    };
    assert_eq!(
        effects.trace(),
        [
            "owner",
            "placement",
            "confirmation",
            "create:placementKey,reportName,action,target"
        ]
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
}

/// confirmed disable retains the decoded route id without persistence.
#[test]
fn disable_preserves_route_id_and_confirmation() {
    let effects = Effects::new(true);
    let result = execute(
        "/api/admin/ads/campaigns/00000000-0000-4000-8000-000000000001/end",
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{CAMPAIGN_ID}:end"),
            Vec::new(),
        ),
        &effects,
    );
    let OrdinaryAdminAdsCampaignMutationApplication::Response(response) = result else {
        panic!("canonical campaign disable was not consumed")
    };
    assert_eq!(response.kind, OrdinaryAdminAdsCampaignMutationKind::Disable);
    assert_eq!(
        effects.trace(),
        [
            "owner",
            "confirmation",
            "disable:00000000-0000-4000-8000-000000000001"
        ]
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("Invalid ad campaign")
    );
}

/// nonowner identity stops before confirmation and campaign effects.
#[test]
fn nonowner_stops_before_confirmation_and_persistence() {
    let effects = Effects::new(false);
    let result = execute(
        "/api/admin/ads/campaigns",
        confirmed_body(
            AdminConfirmationAction::ScheduleAdCampaign,
            "ad-campaign:schedule--3--7",
            vec![(
                "placementKey".into(),
                AdminConfirmationJsonValue::String("schedule--3--7".into()),
            )],
        ),
        &effects,
    );
    let OrdinaryAdminAdsCampaignMutationApplication::Response(response) = result else {
        panic!("canonical campaign create was not consumed")
    };
    assert_eq!(effects.trace(), ["owner"]);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
}

/// report-share issuance remains with its credential-owning application.
#[test]
fn report_share_route_is_returned_unchanged() {
    let effects = Effects::new(true);
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = || panic!("report-share handoff sampled status");
    let result = settle(execute_ordinary_admin_ads_campaign_mutation(
        admitted("/api/admin/ads/campaigns/campaign-fixture/shares"),
        OrdinaryRuntimeEnvironment::Production,
        AdminTypedConfirmationBody::Other,
        OrdinaryAdminAdsCampaignMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: &mut status,
        },
    ))
    .unwrap();
    let OrdinaryAdminAdsCampaignMutationApplication::Other { request, body } = result else {
        panic!("campaign application consumed report-share issuance")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/ads/campaigns/campaign-fixture/shares"
    );
    assert!(body == AdminTypedConfirmationBody::Other);
    assert!(effects.trace().is_empty());
}

/// absent update and clone registrations remain nonterminal handoffs.
#[test]
fn unregistered_update_and_clone_routes_are_returned_unchanged() {
    let effects = Effects::new(true);
    // exercise both absent route shapes without inventing an owner
    for target in [
        "/api/admin/ads/campaigns/campaign-fixture/update",
        "/api/admin/ads/campaigns/campaign-fixture/clone",
    ] {
        let user = verified_user();
        let authorizer = OwnerAuthorizer::new();
        let mut status = || panic!("unregistered handoff sampled status");
        let result = settle(execute_ordinary_admin_ads_campaign_mutation(
            admitted(target),
            OrdinaryRuntimeEnvironment::Production,
            AdminTypedConfirmationBody::Other,
            OrdinaryAdminAdsCampaignMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: &mut status,
            },
        ))
        .unwrap();
        let OrdinaryAdminAdsCampaignMutationApplication::Other { request, body } = result else {
            panic!("campaign application invented an absent route")
        };
        assert_eq!(request.ingress().request().target, target);
        assert!(body == AdminTypedConfirmationBody::Other);
    }
    assert!(effects.trace().is_empty());
}

#[derive(Default)]
struct Sink {
    fail_status: bool,
    statuses: Vec<u16>,
    headers: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// retain final status selection or inject one output-only refusal.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail before recording any physical response operation
        if self.fail_status {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept existing removal ownership without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// execute one admitted campaign terminal with existing inert ports.
fn execute_terminal(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
    sink: &mut Sink,
) -> Result<
    Option<OrdinaryAdminAdsCampaignMutationHandoff<'static, ()>>,
    OrdinaryTerminalError<&'static str>,
> {
    let user = verified_user();
    let authorizer = OwnerAuthorizer::new();
    let mut status = || STATUS;
    settle(execute_ordinary_admin_ads_campaign_mutation_terminal(
        parsed("POST", target),
        OrdinaryRuntimeEnvironment::Production,
        body,
        OrdinaryAdminAdsCampaignMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
        Freshness::default(),
        sink,
    ))
}

/// campaign create and disable handoffs write only their existing owner responses.
#[test]
fn terminal_writes_create_and_disable_responses() {
    let create_effects = Effects::new(true);
    let mut create_sink = Sink::default();
    let create_remaining = execute_terminal(
        "/api/admin/ads/campaigns",
        AdminTypedConfirmationBody::Other,
        &create_effects,
        &mut create_sink,
    )
    .unwrap();
    assert!(create_remaining.is_none());
    assert_eq!(create_effects.trace(), ["owner"]);
    assert_eq!(create_sink.statuses, [400]);
    assert_eq!(create_sink.bodies.len(), 1);

    let disable_effects = Effects::new(true);
    let mut disable_sink = Sink::default();
    let disable_remaining = execute_terminal(
        "/api/admin/ads/campaigns/00000000-0000-4000-8000-000000000001/end",
        confirmed_body(
            AdminConfirmationAction::EndAdCampaign,
            &format!("ad-campaign:{CAMPAIGN_ID}:end"),
            Vec::new(),
        ),
        &disable_effects,
        &mut disable_sink,
    )
    .unwrap();
    assert!(disable_remaining.is_none());
    assert_eq!(
        disable_effects.trace(),
        [
            "owner",
            "confirmation",
            "disable:00000000-0000-4000-8000-000000000001"
        ]
    );
    assert_eq!(disable_sink.statuses, [400]);
}

/// report-share and held-preflight dispatches retain their existing distinct owners.
#[test]
fn terminal_preserves_report_share_and_preflight() {
    let cases = [
        (
            "report-share",
            parsed("POST", "/api/admin/ads/campaigns/campaign-fixture/shares"),
        ),
        (
            "malformed",
            parsed("POST", "/api/admin/ads/campaigns/campaign%ZZ/end"),
        ),
        ("preflight", parsed("OPTIONS", "/api/admin/ads/campaigns")),
        ("terminal", quota_terminal()),
        (
            "inconsistent",
            OrdinaryParsedDispatch::InconsistentSelection(decoded(
                "GET",
                "/api/admin/ads/campaigns",
            )),
        ),
    ];
    // exercise every parser and route-selection handoff independently
    for (marker, dispatch) in cases {
        let effects = Effects::new(true);
        let user = verified_user();
        let authorizer = OwnerAuthorizer::new();
        let mut status = || panic!("unselected campaign terminal sampled status");
        let mut sink = Sink::default();
        let remaining = settle(execute_ordinary_admin_ads_campaign_mutation_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_body(marker),
            OrdinaryAdminAdsCampaignMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: &mut status,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .expect("unselected campaign dispatch disappeared");

        assert!(remaining.body == custody_body(marker));
        assert!(effects.trace().is_empty());
        assert!(sink.statuses.is_empty());
    }
}

/// a held sink refusal returns through the common output error without branch fallback.
#[test]
fn terminal_types_sink_failure() {
    let effects = Effects::new(true);
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = execute_terminal(
        "/api/admin/ads/campaigns",
        AdminTypedConfirmationBody::Other,
        &effects,
        &mut sink,
    );
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert_eq!(effects.trace(), ["owner"]);
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
