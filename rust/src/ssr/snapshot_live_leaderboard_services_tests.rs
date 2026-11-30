use std::{
    cell::RefCell,
    collections::BTreeSet,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        leaderboards::{PublicLeaderboardProfile, PublicLeaderboardRow},
        public_leaderboard_read::{
            PublicLeaderboardReadEffects, PublicLeaderboardRowsRead, get_public_leaderboard,
        },
    },
    contract::LeaderboardPeriod,
    jobs::wsf_vessel_model_cache::WsfVesselModelCache,
    persistence::public_content_sql::tests::fixture_content_from_sql_owner,
    ssr::{
        document_admission::PublicDocumentPlan,
        document_cache::HostProfile,
        document_render::{DocumentLoad, SnapshotLoad},
        route_match::{ParsedPublicUrl, match_public_ssr_route},
        snapshot_leaderboard_loader::load_leaderboard_snapshot,
    },
};

struct ReadEffects {
    trace: Vec<&'static str>,
}

/// Settle only the typed source effect that is already ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert typed read must settle"),
    }
}

impl PublicLeaderboardReadEffects for ReadEffects {
    type Error = ();

    /// Retain the all-time clock effect before grouped reads.
    fn sample_period_now_millis(&mut self) -> i64 {
        self.trace.push("clock");
        1_775_000_000_000
    }

    /// Assert exact source-owned route identity and return ranked subjects.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        assert_eq!(read.request.entity_id, "5");
        assert_eq!(read.request.kind, PublicLeaderboardKind::Terminal);
        assert_eq!(read.request.period, LeaderboardPeriod::All);
        assert_eq!(read.start_at_millis, None);
        self.trace.push("rows");
        ready(Ok(vec![
            PublicLeaderboardRow {
                score: 9.0,
                subject: String::from("private"),
            },
            PublicLeaderboardRow {
                score: 7.0,
                subject: String::from("public"),
            },
        ]))
    }

    /// Return both private and visible rows to the real privacy owner.
    fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        assert_eq!(subjects, ["private", "public"]);
        self.trace.push("profiles");
        ready(Ok(vec![
            PublicLeaderboardProfile {
                display_name: String::from("Private"),
                opted_out: true,
                subject: String::from("private"),
                supporter_badge_preference_set: true,
                supporter_badge_visible: true,
            },
            PublicLeaderboardProfile {
                display_name: String::from("  Public   rider "),
                opted_out: false,
                subject: String::from("public"),
                supporter_badge_preference_set: true,
                supporter_badge_visible: true,
            },
        ]))
    }

    /// Assert private subjects are excluded before current supporter lookup.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        assert_eq!(subjects, ["public"]);
        self.trace.push("supporters");
        ready(Ok(BTreeSet::from([String::from("public")])))
    }
}

/// The actual result bridge uses the same owner request and no rank copy.
#[test]
fn actual_owned_leaderboard_result_borrows_privacy_filtered_ranks() {
    let terminals = WsfRefreshTerminalCache::new();
    let vessels = WsfVesselModelCache::new().read_view();
    let effects = RefCell::new(ReadEffects { trace: Vec::new() });
    let services = LiveLeaderboardSnapshotServices::new(
        &terminals,
        &vessels,
        || -> Result<bool, ()> { panic!("direct ranking read must not sample anonymous feature") },
        || -> Result<PublicContent, ()> { panic!("direct ranking read must not read content") },
        |request| settle(get_public_leaderboard(&mut *effects.borrow_mut(), request)),
    );
    let board = services
        .read_leaderboard(LeaderboardReadRequest {
            entity_id: "5",
            kind: LeaderboardEntityKind::Terminal,
            period: LeaderboardPeriod::All,
        })
        .expect("actual owner result");
    let ptr = board.ranks.as_ptr();
    board.with_public_value(|value| {
        assert_eq!(value.ranks.as_ptr(), ptr);
        assert_eq!(value.ranks.len(), 1);
        assert_eq!(value.ranks[0].label, "Public rider");
        assert_eq!(value.ranks[0].rank, 1.0);
        assert_eq!(value.ranks[0].score, 7.0);
        assert!(value.ranks[0].supporter_badge);
    });
    assert_eq!(
        effects.borrow().trace,
        ["clock", "rows", "profiles", "supporters"]
    );
}

/// Disabled and enabled index paths preserve actual feature/content invocation custody.
#[test]
fn actual_empty_directories_keep_feature_and_content_order() {
    let terminals = WsfRefreshTerminalCache::new();
    let vessels = WsfVesselModelCache::new().read_view();
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/leaderboards",
            raw_search: "",
        },
        None,
    )
    .expect("index route");
    let plan = PublicDocumentPlan {
        matched,
        host: HostProfile::FerryFyi,
        ad_placement_binding: None,
    };
    // disabled routes must not read content or ranking, enabled index reads content once
    for enabled in [false, true] {
        let trace = RefCell::new(Vec::new());
        let services = LiveLeaderboardSnapshotServices::new(
            &terminals,
            &vessels,
            || {
                trace.borrow_mut().push("feature");
                Ok::<_, ()>(enabled)
            },
            || {
                trace.borrow_mut().push("content");
                Ok::<_, ()>(fixture_content_from_sql_owner())
            },
            |_| -> Result<Leaderboard, ()> { panic!("index must not read a ranking") },
        );
        assert!(
            load_leaderboard_snapshot(
                SnapshotLoad {
                    selected: DocumentLoad::Public(&plan),
                    canonical_url: "https://ferry.fyi/leaderboards",
                    rendered_at_ms: 1_775_000_000_000,
                },
                &services
            )
            .is_ok()
        );
        let expected = if enabled {
            &["feature", "content"][..]
        } else {
            &["feature"][..]
        };
        assert_eq!(&*trace.borrow(), expected);
    }
}
