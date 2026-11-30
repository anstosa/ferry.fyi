#![allow(dead_code)]

// the standalone root mounts the canonical generated ad contract
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;

mod admission;
mod canonical_resolver;
mod document_admission;
mod document_cache;
mod document_render;
mod pacific_projection;
mod protocol;
mod query_policy;
mod render_request;
mod route_match;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_schedule_projection;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod snapshot_today_loader;
mod supervisor;

#[path = "snapshot_today_loader_fixture.rs"]
mod full_document;

use document_cache::HostProfile;
use route_match::{PublicSsrSourceKey, ROUTES, RouteDefinition};
pub use snapshot_json::scalars as snapshot_scalars;
use snapshot_scalars::push_json_string;
use snapshot_terminal_projection::{
    TerminalIdentity, TerminalLocationInput, TerminalProjectionInput,
};
use snapshot_today::{
    TODAY_GROUP_EFFECT_ORDER, TodayGroupEffect, TodayNoticesState, TodayScheduleStatus,
    TodaySettledGroup, TodaySourceOutcome, TodayTerminalIdentity, TodayTransientReason,
    TodayWsfStatus, compose_today_sources, plan_today_load,
};
use std::io::{self, BufRead, Write};

/// one static differential scenario.
#[derive(Clone, Copy)]
struct Scenario {
    clock: i64,
    current: TodayScheduleStatus,
    host: HostProfile,
    mate_ids: &'static [&'static str],
    next: TodayScheduleStatus,
    notices: TodayNoticesState,
    wsf: TodayWsfStatus,
    freshness_edges: bool,
}

/// select the generated canonical Today route.
fn today_route() -> &'static RouteDefinition {
    ROUTES
        .iter()
        .find(|route| route.id == "today")
        .expect("generated Today route")
}

/// return one reviewed host, clock, mate, and source-status scenario.
fn scenario(name: &str) -> Scenario {
    match name {
        "status-available-first-eligible" => Scenario {
            freshness_edges: false,
            clock: 1_785_240_000_000,
            current: TodayScheduleStatus::Available,
            host: HostProfile::HowManyBoatsToday,
            mate_ids: &["14", "246", "10"],
            next: TodayScheduleStatus::Available,
            notices: TodayNoticesState {
                announcement_count: 0,
                maintenance_enabled: false,
                maintenance_message_empty: true,
            },
            wsf: TodayWsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: None,
            },
        },
        "ferry-transient-priority" => Scenario {
            freshness_edges: false,
            clock: 1_767_263_400_000,
            current: TodayScheduleStatus::Warming,
            host: HostProfile::FerryFyi,
            mate_ids: &["14", "10", "246"],
            next: TodayScheduleStatus::Refreshing,
            notices: TodayNoticesState {
                announcement_count: 1,
                maintenance_enabled: false,
                maintenance_message_empty: true,
            },
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: true,
                warming: Some(true),
            },
        },
        "spring-before-boundary" => Scenario {
            freshness_edges: false,
            clock: 1_772_963_999_999,
            current: TodayScheduleStatus::NotFound,
            host: HostProfile::HowManyBoatsToday,
            mate_ids: &["14"],
            next: TodayScheduleStatus::Available,
            notices: TodayNoticesState {
                announcement_count: 0,
                maintenance_enabled: true,
                maintenance_message_empty: true,
            },
            wsf: TodayWsfStatus {
                core_ready: Some(false),
                offline: false,
                warming: Some(false),
            },
        },
        "spring-at-boundary" => Scenario {
            freshness_edges: false,
            clock: 1_772_964_000_000,
            current: TodayScheduleStatus::Available,
            host: HostProfile::FerryFyi,
            mate_ids: &["14"],
            next: TodayScheduleStatus::NotFound,
            notices: TodayNoticesState {
                announcement_count: 0,
                maintenance_enabled: false,
                maintenance_message_empty: false,
            },
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            },
        },
        "freshness-outer-edge" => Scenario {
            freshness_edges: true,
            ..scenario("status-available-first-eligible")
        },
        _ => panic!("unsupported scenario: {name}"),
    }
}

/// construct the record-shaped terminal identities consumed by the plan.
fn terminals<'a>(mate_ids: &'a [&'a str]) -> [TodayTerminalIdentity<'a>; 4] {
    [
        TodayTerminalIdentity { id: "5", mate_ids },
        TodayTerminalIdentity {
            id: "10",
            mate_ids: &[],
        },
        TodayTerminalIdentity {
            id: "246",
            mate_ids: &[],
        },
        TodayTerminalIdentity {
            id: "14",
            mate_ids: &[],
        },
    ]
}

/// return the contract spelling of one host profile.
const fn host_name(host: HostProfile) -> &'static str {
    match host {
        HostProfile::FerryFyi => "ferry.fyi",
        HostProfile::HowManyBoatsToday => "howmanyboats.today",
    }
}

/// return the contract spelling of one source key.
const fn source_name(source: PublicSsrSourceKey) -> &'static str {
    match source {
        PublicSsrSourceKey::Route => "route",
        PublicSsrSourceKey::Schedule => "schedule",
        PublicSsrSourceKey::NextSchedule => "nextSchedule",
        PublicSsrSourceKey::Wsf => "wsf",
        PublicSsrSourceKey::Notices => "notices",
        _ => panic!("unsupported Today source"),
    }
}

/// return the fixture spelling of one grouped effect.
const fn effect_name(effect: TodayGroupEffect) -> &'static str {
    match effect {
        TodayGroupEffect::CurrentSchedule => "currentSchedule",
        TodayGroupEffect::NextSchedule => "nextSchedule",
        TodayGroupEffect::Wsf => "wsf",
        TodayGroupEffect::Notices => "notices",
    }
}

/// split one typed source outcome into wire outcome and optional reason.
const fn outcome_name(outcome: TodaySourceOutcome) -> (&'static str, Option<&'static str>) {
    match outcome {
        TodaySourceOutcome::Value => ("value", None),
        TodaySourceOutcome::Empty => ("empty", None),
        TodaySourceOutcome::AuthoritativelyUnavailable => {
            ("authoritatively-unavailable", Some("source-unavailable"))
        }
        TodaySourceOutcome::TransientlyUnavailable(reason) => {
            ("transiently-unavailable", Some(reason_name(reason)))
        }
    }
}

/// return the wire spelling of one unavailable reason.
const fn reason_name(reason: TodayTransientReason) -> &'static str {
    match reason {
        TodayTransientReason::Refreshing => "refreshing",
        TodayTransientReason::Warming => "warming",
    }
}

/// append one nullable boolean.
fn push_nullable_bool(output: &mut Vec<u8>, value: Option<bool>) {
    match value {
        Some(true) => output.extend_from_slice(b"true"),
        Some(false) => output.extend_from_slice(b"false"),
        None => output.extend_from_slice(b"null"),
    }
}

/// append one boolean.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    output.extend_from_slice(match value {
        true => b"true",
        false => b"false",
    });
}

/// serialize one request in canonical service argument order.
fn push_request(output: &mut Vec<u8>, request: snapshot_today::TodayScheduleRequest<'_>) {
    output.extend_from_slice(br#"{"arrivingId":"#);
    push_json_string(output, request.arriving_id);
    output.extend_from_slice(br#","date":"#);
    push_json_string(output, request.date);
    output.extend_from_slice(br#","departingId":"#);
    push_json_string(output, request.departing_id);
    output.push(b'}');
}

/// serialize one source outcome projection.
fn push_outcome(output: &mut Vec<u8>, source: PublicSsrSourceKey, outcome: TodaySourceOutcome) {
    let (outcome, reason) = outcome_name(outcome);
    output.extend_from_slice(br#"{"key":"#);
    push_json_string(output, source_name(source));
    output.extend_from_slice(br#","outcome":"#);
    push_json_string(output, outcome);
    output.extend_from_slice(br#","reason":"#);
    match reason {
        Some(reason) => push_json_string(output, reason),
        None => output.extend_from_slice(b"null"),
    }
    output.push(b'}');
}

/// execute and serialize one typed Today orchestration observation.
fn observe(name: &str) -> Vec<u8> {
    let fixture = scenario(name);
    let records = terminals(fixture.mate_ids);
    let plan = plan_today_load(today_route(), fixture.host, fixture.clock, &records)
        .expect("canonical Today plan");
    let sources = compose_today_sources(TodaySettledGroup {
        current_schedule: fixture.current,
        next_schedule: fixture.next,
        notices: fixture.notices,
        wsf: fixture.wsf,
    });
    let ordered = sources.ordered_outcomes();
    let mut output = Vec::with_capacity(2_048);
    output.extend_from_slice(br#"{"canonicalHost":"#);
    push_json_string(&mut output, plan.profile.canonical_host);
    output.extend_from_slice(br#","canonicalPath":"#);
    push_json_string(&mut output, plan.profile.canonical_path);
    output.extend_from_slice(br#","hostProfile":"#);
    push_json_string(&mut output, host_name(plan.profile.host_profile));
    output.extend_from_slice(br#","indexability":"#);
    push_json_string(
        &mut output,
        match plan.profile.metadata.indexable {
            true => "indexable",
            false => "noindex",
        },
    );
    output.extend_from_slice(br#","metadata":{"canonicalPath":"#);
    push_json_string(&mut output, plan.profile.metadata.canonical_path);
    output.extend_from_slice(br#","description":"#);
    push_json_string(&mut output, plan.profile.metadata.description);
    output.extend_from_slice(br#","robots":"#);
    push_json_string(
        &mut output,
        match plan.profile.metadata.indexable {
            true => "index,follow",
            false => "noindex,follow",
        },
    );
    output.extend_from_slice(br#","title":"#);
    push_json_string(&mut output, plan.profile.metadata.title);
    output.extend_from_slice(br#"},"normalizedPath":"#);
    push_json_string(&mut output, plan.profile.normalized_path);
    output.extend_from_slice(br#","fixedClockMillis":"#);
    output.extend_from_slice(plan.fixed_clock_millis.to_string().as_bytes());
    output.extend_from_slice(br#","terminalId":"#);
    push_json_string(&mut output, plan.terminal_id);
    output.extend_from_slice(br#","mateId":"#);
    push_json_string(&mut output, plan.mate_id);
    output.extend_from_slice(br#","scheduleRequests":["#);
    push_request(&mut output, plan.current_schedule_request());
    output.push(b',');
    push_request(&mut output, plan.next_schedule_request());
    output.extend_from_slice(br#"],"groupEffectOrder":["#);
    // preserve the concurrent group invocation order
    for (index, effect) in TODAY_GROUP_EFFECT_ORDER.iter().enumerate() {
        // delimit effect names after the first
        if index > 0 {
            output.push(b',');
        }
        push_json_string(&mut output, effect_name(*effect));
    }
    output.extend_from_slice(br#"],"sourceOrder":["#);
    // preserve canonical source insertion order
    for (index, (source, _)) in ordered.iter().enumerate() {
        // delimit source names after the first
        if index > 0 {
            output.push(b',');
        }
        push_json_string(&mut output, source_name(*source));
    }
    output.extend_from_slice(br#"],"outcomes":["#);
    // preserve each source's aligned outcome
    for (index, (source, outcome)) in ordered.iter().enumerate() {
        // delimit outcomes after the first
        if index > 0 {
            output.push(b',');
        }
        push_outcome(&mut output, *source, *outcome);
    }
    output.extend_from_slice(br#"],"wsf":{"coreReady":"#);
    push_nullable_bool(&mut output, sources.wsf.core_ready);
    output.extend_from_slice(br#","offline":"#);
    push_bool(&mut output, sources.wsf.offline);
    output.extend_from_slice(br#","warming":"#);
    push_nullable_bool(&mut output, sources.wsf.warming);
    output.extend_from_slice(br#"},"noticeAnnouncementCount":"#);
    output.extend_from_slice(fixture.notices.announcement_count.to_string().as_bytes());
    output.extend_from_slice(br#","noticeMaintenanceEnabled":"#);
    push_bool(&mut output, fixture.notices.maintenance_enabled);
    output.extend_from_slice(br#","noticeMaintenanceMessageEmpty":"#);
    push_bool(&mut output, fixture.notices.maintenance_message_empty);
    output.push(b'}');
    output
}

/// Construct the same typed route terminal the actual Node loader receives.
fn terminal_input<'a>(
    id: &'a str,
    mates: &'a [TerminalIdentity<'a>],
) -> TerminalProjectionInput<'a> {
    TerminalProjectionInput {
        identity: TerminalIdentity {
            abbreviation: id,
            id,
            name: id,
        },
        bulletins: &[],
        cameras: &[],
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        info: &[],
        location: TerminalLocationInput {
            address: None,
            latitude: 47.9,
            link: None,
            longitude: -122.3,
        },
        mates: Some(mates),
        popularity: 1.0,
        routes: Some(&[]),
        terminal_url: None,
        vessel_watch_url: None,
        wait_times: &[],
    }
}

/// stream one exact observation per named scenario.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let document = match std::env::args().nth(1).as_deref() {
        None => false,
        Some("--document") => true,
        _ => panic!("unexpected oracle option"),
    };
    let stdin = io::stdin();
    let mut output = io::BufWriter::new(io::stdout().lock());
    // retain caller scenario order
    for line in stdin.lock().lines() {
        let name = line?;
        let observed = if document {
            full_document::observe(&name)
        } else {
            observe(&name)
        };
        output.write_all(&observed)?;
        output.write_all(b"\n")?;
    }
    output.flush()?;
    Ok(())
}
