use std::{
    cell::RefCell,
    collections::BTreeSet,
    future::{Future, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        leaderboards::{
            PublicLeaderboardKind, PublicLeaderboardPeriodQuery, PublicLeaderboardProfile,
            PublicLeaderboardRow,
        },
        public_content_read::StartedPublicRead,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
        public_leaderboard_read::PublicLeaderboardRowsRead,
    },
    contract::{LeaderboardPeriod, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response::ContentLengthPlan,
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Bodyless reads never need a content decoder.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// Bodyless reads never complete a content decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Bodyless reads never invoke the common JSON parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

/// Obtain one real admitted ordinary request without a listener or external effect.
fn admitted<'a>(method: &'a str, target: &'a str) -> BoundOrdinaryApplicationRequest<'a, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("no codec") },
    ) else {
        panic!("read body ownership")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("read parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("normal admission must not sample status"),
        )
        .unwrap()
    else {
        panic!("ordinary read admission")
    };
    request
}

/// Poll one deliberately ready public-read graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every inert read settles during its first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert leaderboard fixture unexpectedly pending"),
    }
}

struct StartedFeature(FeatureFlagRow);

impl StartedPublicRead for StartedFeature {
    type Error = &'static str;
    type Output = FeatureFlagRow;

    /// Return one already-started global feature observation.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Ok(self.0))
    }
}

struct Effects {
    expected_entity: &'static str,
    expected_kind: PublicLeaderboardKind,
    expected_period: LeaderboardPeriod,
    trace: Rc<RefCell<Vec<String>>>,
}

impl Effects {
    /// Construct one privacy-sensitive in-memory public read fixture.
    fn new(
        expected_entity: &'static str,
        expected_kind: PublicLeaderboardKind,
        expected_period: LeaderboardPeriod,
    ) -> Self {
        Self {
            expected_entity,
            expected_kind,
            expected_period,
            trace: Rc::new(RefCell::new(Vec::new())),
        }
    }
}

impl PublicFeatureReadEffects for Effects {
    type Error = &'static str;
    type Read = StartedFeature;

    /// Admit only the existing public leaderboard parent flag.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        assert_eq!(request.name, FeatureFlagName::Leaderboards);
        self.trace.borrow_mut().push("feature".into());
        StartedFeature(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        })
    }
}

impl PublicLeaderboardReadEffects for Effects {
    type Error = &'static str;

    /// Sample one reviewed Pacific clock after feature admission.
    fn sample_period_now_millis(&mut self) -> i64 {
        self.trace.borrow_mut().push("clock".into());
        1_795_637_700_000
    }

    /// Return source-ordered aggregate rows without exposing a database driver.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        assert_eq!(read.request.entity_id, self.expected_entity);
        assert_eq!(read.request.kind, self.expected_kind);
        assert_eq!(read.request.period, self.expected_period);
        // non-all periods must retain a reviewed boundary while all omits one
        assert_eq!(
            read.start_at_millis.is_some(),
            self.expected_period != LeaderboardPeriod::All
        );
        self.trace.borrow_mut().push("rows".into());
        ready(Ok(vec![
            PublicLeaderboardRow {
                score: 10.0,
                subject: "subject-visible".into(),
            },
            PublicLeaderboardRow {
                score: 9.0,
                subject: "subject-private".into(),
            },
            PublicLeaderboardRow {
                score: 8.0,
                subject: "subject-anonymous".into(),
            },
        ]))
    }

    /// Return only public presentation and privacy fields for ranked subjects.
    fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        assert_eq!(
            subjects,
            ["subject-visible", "subject-private", "subject-anonymous"]
        );
        self.trace.borrow_mut().push("profiles".into());
        ready(Ok(vec![
            PublicLeaderboardProfile {
                display_name: "  Ada   Lovelace ".into(),
                opted_out: false,
                subject: "subject-visible".into(),
                supporter_badge_preference_set: false,
                supporter_badge_visible: false,
            },
            PublicLeaderboardProfile {
                display_name: "Private Name".into(),
                opted_out: true,
                subject: "subject-private".into(),
                supporter_badge_preference_set: false,
                supporter_badge_visible: true,
            },
            PublicLeaderboardProfile {
                display_name: "   ".into(),
                opted_out: false,
                subject: "subject-anonymous".into(),
                supporter_badge_preference_set: true,
                supporter_badge_visible: false,
            },
        ]))
    }

    /// Resolve supporter membership only for privacy-eligible subjects.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        assert_eq!(subjects, ["subject-visible"]);
        self.trace.borrow_mut().push("supporters".into());
        ready(Ok(BTreeSet::from(["subject-visible".into()])))
    }
}

/// Build one decoded public non-WSF input after the common query owner.
const fn input(period: PublicLeaderboardPeriodQuery<'_>) -> PublicNonWsfDispatchInput<'_> {
    PublicNonWsfDispatchInput {
        leaderboard_period_query: period,
        ..PublicNonWsfDispatchInput::without_query()
    }
}

/// Return one stable final WSF status for public route serialization.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Execute one canonical public leaderboard with retained outer admission.
fn execute<'request>(
    method: &'request str,
    target: &'request str,
    period: PublicLeaderboardPeriodQuery<'_>,
    effects: &mut Effects,
) -> OrdinaryPublicLeaderboardReadResponse<'request> {
    let status_trace = Rc::clone(&effects.trace);
    let result = settle(execute_ordinary_public_leaderboard_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        input(period),
        effects,
        move || {
            status_trace.borrow_mut().push("status".into());
            status()
        },
    ))
    .unwrap();
    let OrdinaryPublicLeaderboardRead::Response(response) = result else {
        panic!("canonical public leaderboard route was not consumed")
    };
    response
}

/// Terminal GET preserves privacy projection and every admitted outer response field.
#[test]
fn terminal_get_retains_privacy_and_outer_headers() {
    let mut effects = Effects::new("7", PublicLeaderboardKind::Terminal, LeaderboardPeriod::All);
    let response = execute(
        "GET",
        "/api/leaderboards/terminals/7",
        PublicLeaderboardPeriodQuery::Missing,
        &mut effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        *effects.trace.borrow(),
        [
            "feature",
            "clock",
            "rows",
            "profiles",
            "supporters",
            "status"
        ]
    );
    assert_eq!(response.allow_origin, Some("*"));
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert!(
        response
            .rate
            .as_ref()
            .is_some_and(|rate| rate.rate_limit.contains("anonymous-read"))
    );
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    assert!(plan.buffered.etag.is_some());
    assert!(plan.buffered.body.is_some());
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"label\":\"Ada Lovelace\""));
    assert!(body.contains("\"label\":\"Anonymous\""));
    assert!(!body.contains("Private Name"));
    assert!(!body.contains("subject-"));
    assert!(body.contains("\"supporterBadge\":true"));
}

/// Vessel HEAD retains the decoded period and exact body metadata without transmission.
#[test]
fn vessel_head_preserves_period_and_suppresses_body() {
    let mut effects = Effects::new(
        "144",
        PublicLeaderboardKind::Vessel,
        LeaderboardPeriod::Week,
    );
    let response = execute(
        "HEAD",
        "/api/leaderboards/vessels/144?period=week",
        PublicLeaderboardPeriodQuery::Scalar("week"),
        &mut effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.buffered.body, None);
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"period\":\"week\"")
    );
}

/// Invalid periods stop after feature admission and retain route-owned error metadata.
#[test]
fn invalid_period_never_reads_rankings() {
    let mut effects = Effects::new("7", PublicLeaderboardKind::Terminal, LeaderboardPeriod::All);
    let response = execute(
        "GET",
        "/api/leaderboards/terminals/7?period=week&period=month",
        PublicLeaderboardPeriodQuery::NonScalar,
        &mut effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(*effects.trace.borrow(), ["feature", "status"]);
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("Invalid leaderboard period")
    );
}

/// Conditional reads reuse the exact leaderboard representation and buffered sender.
#[test]
fn leaderboard_revalidation_strips_entity_fields() {
    let mut effects = Effects::new("7", PublicLeaderboardKind::Terminal, LeaderboardPeriod::All);
    let response = execute(
        "GET",
        "/api/leaderboards/terminals/7",
        PublicLeaderboardPeriodQuery::Missing,
        &mut effects,
    );
    let tag = response
        .plan(Freshness::default())
        .buffered
        .etag
        .expect("ordinary leaderboard generates a strong tag");
    let plan = response.plan(Freshness {
        if_none_match: Some(&tag),
        ..Freshness::default()
    });
    assert_eq!(plan.buffered.status, 304);
    assert_eq!(plan.buffered.body, None);
    assert_eq!(plan.content_type, None);
    assert_eq!(plan.buffered.content_length, ContentLengthPlan::Remove);
    assert_eq!(response.allow_origin, Some("*"));
    assert!(response.rate.is_some());
}

/// Unrelated admitted public reads retain their owner and start no leaderboard effects.
#[test]
fn unrelated_public_route_is_returned_unchanged() {
    let mut effects = Effects::new(
        "unused",
        PublicLeaderboardKind::Terminal,
        LeaderboardPeriod::All,
    );
    let result = settle(execute_ordinary_public_leaderboard_read(
        admitted("GET", "/api/features"),
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        &mut effects,
        || panic!("unrelated route sampled status"),
    ))
    .unwrap();
    let OrdinaryPublicLeaderboardRead::Other(request) = result else {
        panic!("leaderboard owner consumed public features")
    };
    assert_eq!(request.ingress().request().target, "/api/features");
    assert!(effects.trace.borrow().is_empty());
}
