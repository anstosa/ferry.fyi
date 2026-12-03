use std::{
    cell::RefCell,
    collections::BTreeSet,
    fmt::Write as _,
    future::{Future, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        leaderboards::{PublicLeaderboardProfile, PublicLeaderboardRow},
        public_content_read::StartedPublicRead,
        public_feature_read::PublicFeatureReadEffects,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
        public_leaderboard_read::{PublicLeaderboardReadEffects, PublicLeaderboardRowsRead},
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

/// One already-started feature result retained independently of its observer.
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

/// Actual route-effect fixture spanning only global feature and public read capabilities.
struct RouteEffects<'a> {
    feature: &'a str,
    profiles: &'a str,
    rows: &'a str,
    supporters: &'a str,
    trace: Rc<RefCell<Vec<&'static str>>>,
}

impl PublicFeatureReadEffects for RouteEffects<'_> {
    type Error = &'static str;
    type Read = StartedFeature;

    /// Start only the global parent flag used by public leaderboard admission.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        assert_eq!(request.name, FeatureFlagName::Leaderboards);
        self.trace.borrow_mut().push("feature");
        let result = match self.feature {
            "enabled" => Ok(FeatureFlagRow {
                enabled: true,
                kill_switch: false,
            }),
            "disabled" => Ok(FeatureFlagRow {
                enabled: false,
                kill_switch: false,
            }),
            "error" => Err("private feature database detail"),
            _ => panic!("unknown leaderboard feature state"),
        };
        StartedFeature { result }
    }
}

impl PublicLeaderboardReadEffects for RouteEffects<'_> {
    type Error = &'static str;

    /// Return one reviewed clock after feature admission succeeds.
    fn sample_period_now_millis(&mut self) -> i64 {
        1_795_637_700_000
    }

    /// Return the exact ordered aggregate fixture or one private failure.
    fn read_grouped_rows<'a>(
        &'a mut self,
        _read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        self.trace.borrow_mut().push("rows");
        let rows = match self.rows {
            "empty" => Ok(Vec::new()),
            "mixed" => Ok((0..12)
                .map(|index| PublicLeaderboardRow {
                    score: f64::from(20 - index),
                    subject: format!("subject-{index}"),
                })
                .collect()),
            "simple" => Ok(vec![PublicLeaderboardRow {
                score: 3.0,
                subject: "subject-vessel".into(),
            }]),
            "error" => Err("private leaderboard database detail"),
            _ => panic!("unused leaderboard row state reached"),
        };
        ready(rows)
    }

    /// Return only the presentation/privacy fields consumed by the public projection.
    fn read_profiles<'a>(
        &'a mut self,
        _subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        self.trace.borrow_mut().push("profiles");
        let profiles = match self.profiles {
            "mixed" => Ok(vec![
                PublicLeaderboardProfile {
                    display_name: "Ada Lovelace".into(),
                    opted_out: false,
                    subject: "subject-0".into(),
                    supporter_badge_preference_set: false,
                    supporter_badge_visible: false,
                },
                PublicLeaderboardProfile {
                    display_name: "Hidden Person".into(),
                    opted_out: true,
                    subject: "subject-1".into(),
                    supporter_badge_preference_set: false,
                    supporter_badge_visible: true,
                },
                PublicLeaderboardProfile {
                    display_name: "   ".into(),
                    opted_out: false,
                    subject: "subject-2".into(),
                    supporter_badge_preference_set: true,
                    supporter_badge_visible: false,
                },
            ]),
            "none" => Ok(Vec::new()),
            "simple" => Ok(vec![PublicLeaderboardProfile {
                display_name: "  Grace   Hopper ".into(),
                opted_out: false,
                subject: "subject-vessel".into(),
                supporter_badge_preference_set: true,
                supporter_badge_visible: true,
            }]),
            "error" => Err("private profile database detail"),
            _ => panic!("unused leaderboard profile state reached"),
        };
        ready(profiles)
    }

    /// Return supporter membership only for the privacy-filtered subjects.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        self.trace.borrow_mut().push("supporters");
        // prove the mixed fixture removes opted-out and explicit badge-off subjects
        if self.profiles == "mixed" {
            assert_eq!(subjects, ["subject-0"]);
        }
        let supporters = match self.supporters {
            "active" => Ok(BTreeSet::from([
                "subject-0".to_owned(),
                "subject-vessel".to_owned(),
            ])),
            "none" => Ok(BTreeSet::new()),
            "error" => Err("private supporter database detail"),
            _ => panic!("unused supporter state reached"),
        };
        ready(supporters)
    }
}

/// Parse the exact fixture query shape without treating repeated values as scalar.
fn period_query(path: &str) -> PublicLeaderboardPeriodQuery<'_> {
    let Some(query) = path.split_once('?').map(|(_, query)| query) else {
        return PublicLeaderboardPeriodQuery::Missing;
    };
    let mut periods = query
        .split('&')
        .filter_map(|part| part.strip_prefix("period="));
    let Some(first) = periods.next() else {
        return PublicLeaderboardPeriodQuery::Missing;
    };
    // express exposes repeated query keys as a nonscalar array
    if periods.next().is_some() {
        PublicLeaderboardPeriodQuery::NonScalar
    } else {
        PublicLeaderboardPeriodQuery::Scalar(first)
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
    response: &PublicLeaderboardWireResponse,
    plan: &BufferedPlan<'_, '_>,
) -> String {
    let content_length = match plan.content_length {
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => String::new(),
        ContentLengthPlan::Set(length) => length.to_string(),
    };
    // a conditional empty response removes the representation content type
    let content_type = if plan.strip_content_type {
        ""
    } else {
        response.metadata.content_type
    };
    format!(
        "case;{name};{};{};{};{};{};{};{content_type};{content_length};{};{}",
        trace.join(","),
        plan.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.x_robots_tag.unwrap_or(""),
        plan.etag.as_deref().unwrap_or(""),
        plan.body.map_or_else(String::new, bytes_hex),
    )
}

/// Match all actual public leaderboard bytes, headers, and effect ordering.
#[test]
fn emits_public_leaderboard_route_oracle() {
    let fixture = include_str!("leaderboards_cases.tsv");
    let mut lines = Vec::new();
    // execute every representative source case in declared order
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 16);
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut effects = RouteEffects {
            feature: fields[4],
            profiles: fields[6],
            rows: fields[5],
            supporters: fields[7],
            trace: Rc::clone(&trace),
        };
        let path = fields[2];
        let entity_id = path
            .split('?')
            .next()
            .expect("fixture path should exist")
            .rsplit('/')
            .next()
            .expect("fixture entity should exist");
        let status_trace = Rc::clone(&trace);
        let status = move || {
            status_trace.borrow_mut().push("status");
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }
        };
        let response = match fields[3] {
            "terminal" => settle(read_public_terminal_leaderboard_route(
                entity_id,
                period_query(path),
                &mut effects,
                status,
            )),
            "vessel" => settle(read_public_vessel_leaderboard_route(
                entity_id,
                period_query(path),
                &mut effects,
                status,
            )),
            _ => panic!("unknown leaderboard fixture kind"),
        }
        .expect("canonical leaderboard values should serialize");
        assert_eq!(trace.borrow().first(), Some(&"feature"));
        assert_eq!(trace.borrow().last(), Some(&"status"));
        let method = match fields[1] {
            "GET" => PublicLeaderboardReadMethod::Get,
            "HEAD" => PublicLeaderboardReadMethod::Head,
            _ => panic!("unknown leaderboard route method"),
        };
        let plan = response.plan_read(method, Freshness::default());
        lines.push(protocol_line(fields[0], &trace.borrow(), &response, &plan));
    }
    println!(
        "public leaderboard route oracle begin\n{}\npublic leaderboard route oracle end",
        lines.join("\n")
    );
}
