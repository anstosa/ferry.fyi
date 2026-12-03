use std::fmt::Write as _;

use super::*;
use crate::{
    api::{
        current_schedule::{CurrentServiceDate, ExplicitScheduleDate},
        public_schedule_service::PublicSchedulePayload,
    },
    contract::{Schedule, WsfStatus},
    http::{
        api_policy::ChallengeHint,
        buffered_response::{BufferedPlan, ContentLengthPlan},
        freshness::Freshness,
    },
    jobs::forecast_exact_async_custody::{
        ExactForecastLiveSchedule, ExactForecastLiveScheduleHandle,
    },
};

// build the exact empty schedule used by the node route oracle
fn schedule_fixture() -> Schedule {
    Schedule {
        date: "2026-11-24".into(),
        key: "5-14-2026-11-24".into(),
        mate_id: "14".into(),
        slots: Vec::new(),
        terminal_id: "5".into(),
        valid_range: None,
        source_updated_at: None,
    }
}

// retain the ordinary full wsf status for the first twelve cases
const fn ordinary_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

// build the service success shared by the route-oracle cases
fn available_result() -> PublicScheduleServiceResult<Schedule> {
    PublicScheduleServiceResult::Available {
        schedule: PublicSchedulePayload::Live(schedule_fixture()),
        timestamp: 1_795_521_600.25,
    }
}

// render bytes with the same lowercase hex spelling as buffer
fn bytes_hex(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // append exactly two digits for every emitted byte
    for byte in bytes {
        write!(&mut encoded, "{byte:02x}").expect("writing to a string cannot fail");
    }
    encoded
}

// project the finalized rust sender plan into the node oracle protocol
fn protocol_line(
    name: &str,
    response: &PublicScheduleWireResponse,
    plan: &BufferedPlan<'_, '_>,
) -> String {
    // apply the sender's final content-length operation
    let content_length = match plan.content_length {
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => String::new(),
        ContentLengthPlan::Set(length) => length.to_string(),
    };
    // a 304 strips the response content type after serialization
    let content_type = if plan.strip_content_type {
        ""
    } else {
        response.metadata.content_type
    };
    let body = plan.body.map_or_else(String::new, bytes_hex);
    format!(
        "case;{name};{};{};{};{};{};{content_type};{content_length};{};{};{body}",
        plan.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.x_robots_tag.unwrap_or(""),
        plan.etag.as_deref().unwrap_or(""),
        response.www_authenticate.as_deref().unwrap_or(""),
    )
}

// append one finalized protocol record without hiding the sender plan
fn push_case(
    lines: &mut Vec<String>,
    name: &str,
    response: &PublicScheduleWireResponse,
    plan: BufferedPlan<'_, '_>,
) {
    lines.push(protocol_line(name, response, &plan));
}

// match the thirteen actual controller and express sender observations byte for byte
#[test]
fn emits_public_schedule_route_wire_oracle() {
    let available = available_result();
    let mut lines = Vec::with_capacity(13);

    let response = encode_public_schedule_response(&available, ordinary_status()).unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Get, Freshness::default());
    let tag = plan.etag.as_deref().unwrap().to_owned();
    push_case(&mut lines, "current-get", &response, plan);

    let response = encode_public_schedule_response(&available, ordinary_status()).unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Head, Freshness::default());
    assert_eq!(plan.body, None);
    push_case(&mut lines, "dated-head", &response, plan);

    let weak_tag = format!("W/{tag}");
    let response = encode_public_schedule_response(&available, ordinary_status()).unwrap();
    let plan = response.plan_read(
        PublicScheduleReadMethod::Get,
        Freshness {
            if_none_match: Some(&weak_tag),
            ..Freshness::default()
        },
    );
    assert_eq!(plan.body, None);
    push_case(&mut lines, "fresh-get", &response, plan);

    let response = encode_public_schedule_response(&available, ordinary_status()).unwrap();
    let plan = response.plan_read(
        PublicScheduleReadMethod::Get,
        Freshness {
            if_none_match: Some(&tag),
            cache_control: Some("no-cache"),
            ..Freshness::default()
        },
    );
    push_case(&mut lines, "no-cache-get", &response, plan);

    let refreshing = PublicScheduleServiceResult::<Schedule>::Refreshing;
    let response = encode_public_schedule_response(&refreshing, ordinary_status()).unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Get, Freshness::default());
    push_case(&mut lines, "refreshing-get", &response, plan);

    let warming = PublicScheduleServiceResult::<Schedule>::Warming;
    let response = encode_public_schedule_response(&warming, ordinary_status()).unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Head, Freshness::default());
    assert_eq!(plan.body, None);
    push_case(&mut lines, "warming-head", &response, plan);

    let missing = PublicScheduleServiceResult::<Schedule>::NotFound;
    let response = encode_public_schedule_response(&missing, ordinary_status()).unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Get, Freshness::default());
    push_case(&mut lines, "missing-get", &response, plan);

    let response = encode_public_schedule_response(&available, ordinary_status()).unwrap();
    let plan = response.plan_post(Freshness {
        if_none_match: Some(&tag),
        ..Freshness::default()
    });
    push_case(&mut lines, "cached-post", &response, plan);

    let response = encode_public_schedule_response(&missing, ordinary_status()).unwrap();
    let plan = response.plan_post(Freshness::default());
    push_case(&mut lines, "missing-post", &response, plan);

    let response = encode_public_schedule_exception(
        ErrorHints {
            status: None,
            status_code: None,
            canonical_challenge: ChallengeHint::Nullish,
            lowercase_challenge: ChallengeHint::Nullish,
        },
        ordinary_status(),
    )
    .unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Get, Freshness::default());
    push_case(&mut lines, "exception-internal", &response, plan);

    let response = encode_public_schedule_exception(
        ErrorHints {
            status: Some(415.0),
            status_code: Some(400.0),
            canonical_challenge: ChallengeHint::Nullish,
            lowercase_challenge: ChallengeHint::Nullish,
        },
        ordinary_status(),
    )
    .unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Get, Freshness::default());
    push_case(&mut lines, "exception-precedence", &response, plan);

    let response = encode_public_schedule_exception(
        ErrorHints {
            status: None,
            status_code: Some(401.0),
            canonical_challenge: ChallengeHint::Nullish,
            lowercase_challenge: ChallengeHint::Text("Bearer test"),
        },
        ordinary_status(),
    )
    .unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Get, Freshness::default());
    push_case(&mut lines, "exception-challenge", &response, plan);

    let response = encode_public_schedule_response(
        &available,
        WsfStatus {
            core_ready: None,
            offline: true,
            warming: None,
        },
    )
    .unwrap();
    let plan = response.plan_read(PublicScheduleReadMethod::Get, Freshness::default());
    push_case(&mut lines, "optional-status", &response, plan);

    assert_eq!(lines.len(), 13);
    println!("public schedule route wire oracle begin");
    // preserve the controller oracle's case order
    for line in lines {
        println!("{line}");
    }
    println!("public schedule route wire oracle end");
}

// expose only the two capabilities accepted by the cache-only post route
struct CacheOnlyPort {
    live: ExactForecastLiveScheduleHandle,
    trace: Vec<String>,
}

impl CacheOnlyPort {
    // create a fresh cache owner for one route observation
    fn new() -> Self {
        Self {
            live: ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
                schedule: schedule_fixture(),
                forecast_source_updated_at: None,
            }),
            trace: Vec::new(),
        }
    }
}

impl PublicScheduleCachePort for CacheOnlyPort {
    type LiveHandle = ExactForecastLiveScheduleHandle;
    type LiveSnapshot = Schedule;

    // record the exact raw cache key before returning the source object
    fn cached_schedule(&mut self, key: &str) -> Option<ExactForecastLiveScheduleHandle> {
        self.trace.push(format!("cache:{key}"));
        Some(self.live.clone())
    }

    // record projection before the response timestamp is sampled
    fn project_live_schedule(
        &mut self,
        original: &ExactForecastLiveScheduleHandle,
    ) -> Self::LiveSnapshot {
        self.trace.push("project".into());
        original.read(|value| value.schedule.clone())
    }

    // supply the fixed oracle timestamp after projection
    fn now_milliseconds(&mut self) -> f64 {
        self.trace.push("clock".into());
        1_795_521_600_250.0
    }
}

impl PublicScheduleRouteStatusPort for CacheOnlyPort {
    // record that status is sampled only after the cache result is complete
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.push("status".into());
        ordinary_status()
    }
}

// prove cache-only post keeps raw keys and never requires active-read capabilities
#[test]
fn cached_post_uses_only_cache_status_and_stamps_after_projection() {
    let service = PublicScheduleService::default();
    let current_date = CurrentServiceDate::new("2026-11-24").unwrap();
    let current = CurrentScheduleRequest::from_route("5", "14", current_date).unwrap();
    let mut current_port = CacheOnlyPort::new();
    let response = read_cached_public_schedule_route(
        &service,
        PublicScheduleInput::from(current),
        &mut current_port,
    )
    .unwrap();
    assert_eq!(
        current_port.trace,
        ["cache:5-14-2026-11-24", "project", "clock", "status"]
    );
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"timestamp\":1795521600.25")
    );

    let explicit_date = ExplicitScheduleDate::new("2026-W48-2").unwrap();
    let dated = DatedScheduleRequest::from_route("5", "14", explicit_date).unwrap();
    let mut dated_port = CacheOnlyPort::new();
    read_cached_public_schedule_route(&service, PublicScheduleInput::from(dated), &mut dated_port)
        .unwrap();
    assert_eq!(
        dated_port.trace,
        ["cache:5-14-2026-W48-2", "project", "clock", "status"]
    );
}
