//! public terminal and vessel leaderboard projection and route decisions

extern crate alloc;

use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    string::String,
    vec::Vec,
};

use crate::contract::{HttpMethod, Leaderboard, LeaderboardPeriod, LeaderboardRank, WsfStatus};

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

pub const MAX_PUBLIC_LEADERBOARD_RANKS: usize = 10;

/// public entity kind admitted by the current read service
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicLeaderboardKind {
    Terminal,
    Vessel,
}

impl PublicLeaderboardKind {
    /// return the exact database discriminator
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Vessel => "vessel",
        }
    }
}

/// express query shape before the strict public period parser
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicLeaderboardPeriodQuery<'a> {
    Missing,
    Scalar(&'a str),
    NonScalar,
}

/// apply the route default while rejecting arrays and unknown literals
pub fn parse_public_leaderboard_period(
    query: PublicLeaderboardPeriodQuery<'_>,
) -> Option<LeaderboardPeriod> {
    match query {
        PublicLeaderboardPeriodQuery::Missing => Some(LeaderboardPeriod::All),
        PublicLeaderboardPeriodQuery::Scalar(value) => LeaderboardPeriod::parse(value),
        PublicLeaderboardPeriodQuery::NonScalar => None,
    }
}

/// global feature result before any query parsing or ranking read
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicLeaderboardFeatureOutcome {
    Enabled,
    Disabled,
    Failed,
}

/// exact typed input for the injected aggregate ranking read
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicLeaderboardReadRequest {
    pub entity_id: String,
    pub kind: PublicLeaderboardKind,
    pub period: LeaderboardPeriod,
}

/// one grouped check-in row after the database adapter normalizes count
#[derive(Clone, Debug, PartialEq)]
pub struct PublicLeaderboardRow {
    pub score: f64,
    pub subject: String,
}

/// privacy and presentation fields read for a ranked subject
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicLeaderboardProfile {
    pub display_name: String,
    pub opted_out: bool,
    pub subject: String,
    pub supporter_badge_preference_set: bool,
    pub supporter_badge_visible: bool,
}

/// return only subjects whose badge preference permits a supporter lookup
pub fn eligible_supporter_subjects(profiles: &[PublicLeaderboardProfile]) -> Vec<String> {
    profiles
        .iter()
        .filter(|profile| {
            !profile.opted_out
                && (!profile.supporter_badge_preference_set || profile.supporter_badge_visible)
        })
        .map(|profile| profile.subject.clone())
        .collect()
}

/// match the public label trim and whitespace-collapse boundary
pub fn public_leaderboard_label(display_name: &str) -> String {
    let mut normalized = String::with_capacity(display_name.len());
    let mut separator = false;
    // collapse the exact JavaScript whitespace set without allocating word slices
    for character in display_name.chars() {
        // defer separators until the next retained character so trailing whitespace disappears
        if js_whitespace::is_js_whitespace(character) {
            separator = !normalized.is_empty();
            continue;
        }
        // emit at most one ASCII space between retained runs
        if separator {
            normalized.push(' ');
            separator = false;
        }
        normalized.push(character);
    }
    // replace an empty profile label without exposing its subject
    if normalized.is_empty() {
        "Anonymous".into()
    } else {
        normalized
    }
}

/// assemble the ordered privacy-filtered board from injected read effects
pub fn assemble_public_leaderboard(
    request: PublicLeaderboardReadRequest,
    rows: Vec<PublicLeaderboardRow>,
    profiles: Vec<PublicLeaderboardProfile>,
    supporter_subjects: &BTreeSet<String>,
) -> Leaderboard {
    let profile_by_subject = profiles
        .iter()
        .map(|profile| (profile.subject.as_str(), profile))
        .collect::<BTreeMap<_, _>>();
    let mut ranks = Vec::new();
    // retain database order and rerank only after privacy filtering
    for row in rows {
        let profile = profile_by_subject.get(row.subject.as_str()).copied();
        // remove an opted-out subject before applying the public cap
        if profile.is_some_and(|profile| profile.opted_out) {
            continue;
        }
        let label = profile.map_or_else(
            || String::from("Anonymous"),
            |profile| public_leaderboard_label(&profile.display_name),
        );
        ranks.push(LeaderboardRank {
            label,
            rank: (ranks.len() + 1) as f64,
            score: row.score,
            supporter_badge: supporter_subjects.contains(&row.subject),
        });
        // apply the canonical cap after excluding private profiles
        if ranks.len() == MAX_PUBLIC_LEADERBOARD_RANKS {
            break;
        }
    }
    Leaderboard {
        entity_id: request.entity_id,
        period: request.period,
        ranks,
    }
}

/// completed ranking read or one private rejected effect
#[derive(Clone, Debug, PartialEq)]
pub enum PublicLeaderboardReadOutcome {
    Completed(Leaderboard),
    Failed,
}

/// exact fixed error values returned by the api boundary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicLeaderboardErrorBody {
    InternalError,
    InvalidPeriod,
    ResourceNotFound,
}

impl PublicLeaderboardErrorBody {
    /// return the exact public error field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::InvalidPeriod => "Invalid leaderboard period",
            Self::ResourceNotFound => "resource_not_found",
        }
    }
}

/// canonical leaderboard body inside the ordinary api envelope
#[derive(Clone, Debug, PartialEq)]
pub enum PublicLeaderboardResponseBody {
    Error(PublicLeaderboardErrorBody),
    Leaderboard(Box<Leaderboard>),
}

/// preserve current route and shared error-handler envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum PublicLeaderboardApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: PublicLeaderboardResponseBody,
    },
    ErrorHandler {
        body: PublicLeaderboardResponseBody,
        wsf_status: WsfStatus,
    },
}

/// handler-adjacent metadata for both public leaderboard routes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicLeaderboardResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral public leaderboard response
#[derive(Clone, Debug, PartialEq)]
pub struct PublicLeaderboardResponse {
    pub envelope: PublicLeaderboardApiEnvelope,
    pub metadata: PublicLeaderboardResponseMetadata,
}

impl PublicLeaderboardResponse {
    /// preserve express implicit head while retaining semantic headers
    pub const fn emits_body(&self, method: HttpMethod) -> bool {
        !matches!(method, HttpMethod::Head)
    }
}

/// feature/query decision before an injected ranking read is allowed
#[derive(Clone, Debug, PartialEq)]
pub enum PublicLeaderboardRequestDecision {
    Read(PublicLeaderboardReadRequest),
    Respond(PublicLeaderboardResponse),
}

/// preserve global feature-first ordering for terminal and vessel reads
pub fn begin_get_public_leaderboard(
    entity_id: &str,
    kind: PublicLeaderboardKind,
    period_query: PublicLeaderboardPeriodQuery<'_>,
    feature: PublicLeaderboardFeatureOutcome,
    wsf_status: WsfStatus,
) -> PublicLeaderboardRequestDecision {
    match feature {
        PublicLeaderboardFeatureOutcome::Disabled => {
            PublicLeaderboardRequestDecision::Respond(route_error_response(
                404,
                PublicLeaderboardErrorBody::ResourceNotFound,
                wsf_status,
            ))
        }
        PublicLeaderboardFeatureOutcome::Failed => {
            PublicLeaderboardRequestDecision::Respond(failed_response(wsf_status))
        }
        PublicLeaderboardFeatureOutcome::Enabled => {
            match parse_public_leaderboard_period(period_query) {
                Some(period) => {
                    PublicLeaderboardRequestDecision::Read(PublicLeaderboardReadRequest {
                        entity_id: entity_id.into(),
                        kind,
                        period,
                    })
                }
                None => PublicLeaderboardRequestDecision::Respond(route_error_response(
                    400,
                    PublicLeaderboardErrorBody::InvalidPeriod,
                    wsf_status,
                )),
            }
        }
    }
}

/// map one injected ranking read through the current api boundary
pub fn complete_get_public_leaderboard(
    outcome: PublicLeaderboardReadOutcome,
    wsf_status: WsfStatus,
) -> PublicLeaderboardResponse {
    match outcome {
        PublicLeaderboardReadOutcome::Completed(leaderboard) => PublicLeaderboardResponse {
            envelope: PublicLeaderboardApiEnvelope::Route {
                wsf_status,
                body: PublicLeaderboardResponseBody::Leaderboard(Box::new(leaderboard)),
            },
            metadata: metadata(200, None),
        },
        PublicLeaderboardReadOutcome::Failed => failed_response(wsf_status),
    }
}

/// build one route-owned fixed error response
fn route_error_response(
    status: u16,
    error: PublicLeaderboardErrorBody,
    wsf_status: WsfStatus,
) -> PublicLeaderboardResponse {
    PublicLeaderboardResponse {
        envelope: PublicLeaderboardApiEnvelope::Route {
            wsf_status,
            body: PublicLeaderboardResponseBody::Error(error),
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// hide one rejected feature or read effect behind the shared error handler
fn failed_response(wsf_status: WsfStatus) -> PublicLeaderboardResponse {
    PublicLeaderboardResponse {
        envelope: PublicLeaderboardApiEnvelope::ErrorHandler {
            body: PublicLeaderboardResponseBody::Error(PublicLeaderboardErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// bind live no-store metadata from the outer api cache policy
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> PublicLeaderboardResponseMetadata {
    PublicLeaderboardResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
