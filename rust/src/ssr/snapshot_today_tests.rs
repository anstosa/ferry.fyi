#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod document_cache;
mod pacific_projection;
mod query_policy;
mod route_match;
mod snapshot_identity;
mod snapshot_today;

use document_cache::HostProfile;
use route_match::{ROUTES, RouteDefinition};
use snapshot_today::{
    REVIEWED_PACIFIC_END_MILLIS, TODAY_GROUP_EFFECT_ORDER, TODAY_SOURCE_ORDER, TodayGroupEffect,
    TodayNoticesState, TodayScheduleStatus, TodaySettledGroup, TodaySnapshotPlanError,
    TodaySourceOutcome, TodayTerminalIdentity, TodayTransientReason, TodayWsfStatus,
    compose_today_sources, plan_today_load,
};

const EMPTY_MATES: &[&str] = &[];

/// select the generated Today route.
fn today_route() -> &'static RouteDefinition {
    ROUTES
        .iter()
        .find(|route| route.id == "today")
        .expect("generated Today route")
}

/// construct one minimal record-shaped terminal store.
fn terminals<'a>(mates: &'a [&'a str]) -> [TodayTerminalIdentity<'a>; 4] {
    [
        TodayTerminalIdentity {
            id: "5",
            mate_ids: mates,
        },
        TodayTerminalIdentity {
            id: "10",
            mate_ids: EMPTY_MATES,
        },
        TodayTerminalIdentity {
            id: "246",
            mate_ids: EMPTY_MATES,
        },
        TodayTerminalIdentity {
            id: "14",
            mate_ids: EMPTY_MATES,
        },
    ]
}

/// preserve exact host profiles and source/effect order.
#[test]
fn plans_both_today_host_profiles() {
    let records = terminals(&["14", "246", "10"]);
    let status = plan_today_load(
        today_route(),
        HostProfile::HowManyBoatsToday,
        1_785_240_000_000,
        &records,
    )
    .expect("status plan");
    assert_eq!(status.mate_id, "246");
    assert_eq!(status.profile.canonical_host, "howmanyboats.today");
    assert_eq!(status.profile.canonical_path, "/");
    assert!(status.profile.metadata.indexable);
    assert_eq!(status.service_day, "2026-07-28");
    assert_eq!(status.next_service_day, "2026-07-29");
    assert_eq!(status.current_schedule_request().departing_id, "5");
    assert_eq!(status.current_schedule_request().arriving_id, "246");
    assert_eq!(TODAY_SOURCE_ORDER, today_route().required_sources);
    assert_eq!(
        TODAY_GROUP_EFFECT_ORDER,
        [
            TodayGroupEffect::CurrentSchedule,
            TodayGroupEffect::NextSchedule,
            TodayGroupEffect::Wsf,
            TodayGroupEffect::Notices,
        ]
    );

    let ferry = plan_today_load(
        today_route(),
        HostProfile::FerryFyi,
        1_785_240_000_000,
        &records,
    )
    .expect("ferry plan");
    assert_eq!(ferry.profile.canonical_host, "ferry.fyi");
    assert_eq!(ferry.profile.canonical_path, "/today");
    assert!(!ferry.profile.metadata.indexable);
}

/// select the first eligible identity in mate order, then the first fallback.
#[test]
fn follows_today_mate_priority_and_fallback() {
    let eligible = terminals(&["14", "10", "246"]);
    let plan = plan_today_load(
        today_route(),
        HostProfile::FerryFyi,
        1_785_240_000_000,
        &eligible,
    )
    .expect("eligible mate");
    assert_eq!(plan.mate_id, "10");

    let fallback = terminals(&["14"]);
    let plan = plan_today_load(
        today_route(),
        HostProfile::FerryFyi,
        1_785_240_000_000,
        &fallback,
    )
    .expect("fallback mate");
    assert_eq!(plan.mate_id, "14");
}

/// retain the local 03:00 service boundary across year and DST changes.
#[test]
fn computes_pacific_service_days() {
    // exercise the prior day and both sides of the spring transition boundary
    for (clock, current, next) in [
        (1_767_263_400_000, "2025-12-31", "2026-01-01"),
        (1_772_963_999_999, "2026-03-07", "2026-03-08"),
        (1_772_964_000_000, "2026-03-08", "2026-03-09"),
    ] {
        let records = terminals(&["10"]);
        let plan = plan_today_load(today_route(), HostProfile::FerryFyi, clock, &records)
            .expect("reviewed Pacific instant");
        assert_eq!(plan.service_day, current);
        assert_eq!(plan.next_service_day, next);
    }
}

/// map schedule and notice states without collapsing transient reasons.
#[test]
fn maps_grouped_source_outcomes() {
    let wsf = TodayWsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: None,
    };
    let plan = compose_today_sources(TodaySettledGroup {
        current_schedule: TodayScheduleStatus::NotFound,
        next_schedule: TodayScheduleStatus::Refreshing,
        notices: TodayNoticesState {
            announcement_count: 0,
            maintenance_enabled: false,
            maintenance_message_empty: true,
        },
        wsf,
    });
    assert_eq!(plan.route, TodaySourceOutcome::Value);
    assert_eq!(
        plan.schedule,
        TodaySourceOutcome::AuthoritativelyUnavailable
    );
    assert_eq!(
        plan.next_schedule,
        TodaySourceOutcome::TransientlyUnavailable(TodayTransientReason::Refreshing)
    );
    assert_eq!(plan.notices, TodaySourceOutcome::Empty);
    assert_eq!(plan.wsf, wsf);
    assert_eq!(plan.ordered_outcomes()[3].1, TodaySourceOutcome::Value);

    let value = compose_today_sources(TodaySettledGroup {
        current_schedule: TodayScheduleStatus::Available,
        next_schedule: TodayScheduleStatus::Warming,
        notices: TodayNoticesState {
            announcement_count: 0,
            maintenance_enabled: false,
            maintenance_message_empty: false,
        },
        wsf,
    });
    assert_eq!(value.schedule, TodaySourceOutcome::Value);
    assert_eq!(
        value.next_schedule,
        TodaySourceOutcome::TransientlyUnavailable(TodayTransientReason::Warming)
    );
    assert_eq!(value.notices, TodaySourceOutcome::Value);
}

/// reject ambiguous stores, missing selections, clocks, and route projections.
#[test]
fn rejects_unproven_today_inputs() {
    let duplicate = [
        TodayTerminalIdentity {
            id: "5",
            mate_ids: &["10"],
        },
        TodayTerminalIdentity {
            id: "5",
            mate_ids: &["10"],
        },
        TodayTerminalIdentity {
            id: "10",
            mate_ids: EMPTY_MATES,
        },
    ];
    assert_eq!(
        plan_today_load(
            today_route(),
            HostProfile::FerryFyi,
            1_785_240_000_000,
            &duplicate
        ),
        Err(TodaySnapshotPlanError::DuplicateTerminalId)
    );
    let missing_terminal = [TodayTerminalIdentity {
        id: "10",
        mate_ids: EMPTY_MATES,
    }];
    assert_eq!(
        plan_today_load(
            today_route(),
            HostProfile::FerryFyi,
            1_785_240_000_000,
            &missing_terminal
        ),
        Err(TodaySnapshotPlanError::MissingTerminal)
    );
    let missing_identity = [TodayTerminalIdentity {
        id: "5",
        mate_ids: EMPTY_MATES,
    }];
    assert_eq!(
        plan_today_load(
            today_route(),
            HostProfile::FerryFyi,
            1_785_240_000_000,
            &missing_identity
        ),
        Err(TodaySnapshotPlanError::MissingMateIdentity)
    );
    let missing_mate = [TodayTerminalIdentity {
        id: "5",
        mate_ids: &["10"],
    }];
    assert_eq!(
        plan_today_load(
            today_route(),
            HostProfile::FerryFyi,
            1_785_240_000_000,
            &missing_mate
        ),
        Err(TodaySnapshotPlanError::MissingMate)
    );
    let records = terminals(&["10"]);
    assert_eq!(
        plan_today_load(
            today_route(),
            HostProfile::FerryFyi,
            REVIEWED_PACIFIC_END_MILLIS,
            &records
        ),
        Err(TodaySnapshotPlanError::OutsideReviewedPacificRange)
    );
    assert_eq!(
        plan_today_load(
            ROUTES
                .iter()
                .find(|route| route.id == "home")
                .expect("home route"),
            HostProfile::FerryFyi,
            1_785_240_000_000,
            &records
        ),
        Err(TodaySnapshotPlanError::InvalidRoutePolicy)
    );
}
