use std::{
    cell::RefCell,
    fmt::Write as _,
    future::{Future, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        public_content_read::StartedPublicRead,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
    },
    http::{buffered_response::ContentLengthPlan, freshness::Freshness},
};

/// Settle one inert future without choosing an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert route future must settle"),
    }
}

/// One already-started feature result with custody independent of the observer future.
struct StartedFeature {
    result: Result<FeatureFlagRow, &'static str>,
}

impl StartedPublicRead for StartedFeature {
    type Output = FeatureFlagRow;
    type Error = &'static str;

    /// Return the held result without starting another operation.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(self.result)
    }
}

/// Deterministic public feature port used by the actual route composition.
struct FeatureEffects<'a> {
    automatic: &'a str,
    leaderboards: &'a str,
    trace: Rc<RefCell<Vec<&'static str>>>,
}

impl PublicFeatureReadEffects for FeatureEffects<'_> {
    type Error = &'static str;
    type Read = StartedFeature;

    /// Start the requested flag in source Promise-all order.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        let (label, state) = match request.name {
            FeatureFlagName::Leaderboards => ("leaderboards", self.leaderboards),
            FeatureFlagName::AutomaticLeaderboardCheckins => {
                ("automaticLeaderboardCheckins", self.automatic)
            }
        };
        self.trace.borrow_mut().push(label);
        StartedFeature {
            result: feature_row(state),
        }
    }
}

/// Map one source fixture state to its persisted public row or private failure.
fn feature_row(state: &str) -> Result<FeatureFlagRow, &'static str> {
    match state {
        "on" => Ok(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        }),
        "off" | "missing" => Ok(FeatureFlagRow {
            enabled: false,
            kill_switch: false,
        }),
        "kill" => Ok(FeatureFlagRow {
            enabled: true,
            kill_switch: true,
        }),
        "error" => Err("private feature database detail"),
        _ => panic!("unknown feature fixture state"),
    }
}

/// Render bytes with the same lowercase hex spelling used by the Node fixture.
fn bytes_hex(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // append exactly two digits for every response byte
    for byte in bytes {
        write!(&mut encoded, "{byte:02x}").expect("writing to a string cannot fail");
    }
    encoded
}

/// Project the finalized sender state into the shared source-oracle protocol.
fn protocol_line(
    name: &str,
    trace: &[&str],
    response: &PublicFeatureRouteResponse,
    plan: &BufferedPlan<'_, '_>,
) -> String {
    let metadata = response.response();
    let content_length = match plan.content_length {
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => String::new(),
        ContentLengthPlan::Set(length) => length.to_string(),
    };
    // a conditional empty response removes the representation content type
    let content_type = if plan.strip_content_type {
        ""
    } else {
        metadata.content_type
    };
    format!(
        "case;{name};{};{};{};{};{};{};{content_type};{content_length};{};{}",
        trace.join(","),
        plan.status,
        metadata.cache_control,
        metadata.cdn_cache_control,
        metadata.surrogate_control,
        metadata.x_robots_tag.unwrap_or(""),
        plan.etag.as_deref().unwrap_or(""),
        plan.body.map_or_else(String::new, bytes_hex),
    )
}

/// Match all actual global feature controller bytes, headers, and operation ordering.
#[test]
fn emits_public_feature_route_oracle() {
    let fixture = include_str!("public_features_cases.tsv");
    let mut lines = Vec::new();
    // execute every representative source case in declared order
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 8);
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut effects = FeatureEffects {
            automatic: fields[3],
            leaderboards: fields[2],
            trace: Rc::clone(&trace),
        };
        let status_trace = Rc::clone(&trace);
        let response = settle(read_public_feature_route(&mut effects, move || {
            status_trace.borrow_mut().push("status");
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }
        }));
        assert_eq!(trace.borrow().last(), Some(&"status"));
        let method = match fields[1] {
            "GET" => PublicFeatureReadMethod::Get,
            "HEAD" => PublicFeatureReadMethod::Head,
            _ => panic!("unknown feature route method"),
        };
        let plan = response.plan_read(method, Freshness::default());
        lines.push(protocol_line(fields[0], &trace.borrow(), &response, &plan));
    }
    println!(
        "public feature route oracle begin\n{}\npublic feature route oracle end",
        lines.join("\n")
    );
}
