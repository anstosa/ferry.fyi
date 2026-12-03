//! Direct held public leaderboard service and prepared SQL tests.

#![forbid(unsafe_code)]

#[path = "../contract/mod.rs"]
pub mod contract;
#[path = "leaderboards.rs"]
pub mod leaderboards;
#[path = "../ssr/pacific_projection.rs"]
pub mod pacific_projection;
#[path = "public_leaderboard_read.rs"]
pub mod public_leaderboard_read;

pub mod api {
    pub use crate::leaderboards;
    pub use crate::public_leaderboard_read;
}

#[path = "../persistence/public_leaderboard_sql.rs"]
pub mod public_leaderboard_sql;

use std::{
    collections::BTreeSet,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use contract::LeaderboardPeriod;
use leaderboards::{
    PublicLeaderboardKind, PublicLeaderboardProfile, PublicLeaderboardReadRequest,
    PublicLeaderboardRow,
};
use public_leaderboard_read::{
    PublicLeaderboardPeriodError, PublicLeaderboardReadEffects, PublicLeaderboardRowsRead,
    PublicLeaderboardServiceError, get_public_leaderboard, public_leaderboard_period_start,
};
use public_leaderboard_sql::*;

/// Settle one inert future without selecting a runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert future must settle"),
    }
}

/// Construct the ordered source rows used by both source and Rust observations.
fn source_rows() -> Vec<PublicLeaderboardRow> {
    [
        ("private", 100.0),
        ("badge", 90.0),
        ("missing", 80.0),
        ("hidden", 70.0),
        ("empty", 60.0),
        ("u5", 50.0),
        ("u6", 40.0),
        ("u7", 30.0),
        ("u8", 20.0),
        ("u9", 10.0),
        ("u10", 9.0),
        ("u11", 8.0),
    ]
    .into_iter()
    .map(|(subject, score)| PublicLeaderboardRow {
        score,
        subject: subject.to_owned(),
    })
    .collect()
}

/// Construct the exact profile privacy and preference cases.
fn source_profiles() -> Vec<PublicLeaderboardProfile> {
    vec![
        PublicLeaderboardProfile {
            display_name: "Private".into(),
            opted_out: true,
            subject: "private".into(),
            supporter_badge_preference_set: false,
            supporter_badge_visible: true,
        },
        PublicLeaderboardProfile {
            display_name: "  B\t Name  ".into(),
            opted_out: false,
            subject: "badge".into(),
            supporter_badge_preference_set: false,
            supporter_badge_visible: true,
        },
        PublicLeaderboardProfile {
            display_name: "Hidden".into(),
            opted_out: false,
            subject: "hidden".into(),
            supporter_badge_preference_set: true,
            supporter_badge_visible: false,
        },
        PublicLeaderboardProfile {
            display_name: " \n ".into(),
            opted_out: false,
            subject: "empty".into(),
            supporter_badge_preference_set: false,
            supporter_badge_visible: true,
        },
    ]
}

/// Render only public rank data for exact source comparison.
fn rank_trace(board: &contract::Leaderboard) -> String {
    board
        .ranks
        .iter()
        .map(|rank| {
            format!(
                "{}:{}:{}:{}",
                rank.rank, rank.label, rank.score, rank.supporter_badge
            )
        })
        .collect::<Vec<_>>()
        .join("|")
}

struct SourceEffects {
    rows: Vec<PublicLeaderboardRow>,
    profiles: Vec<PublicLeaderboardProfile>,
    trace: Vec<&'static str>,
}

impl SourceEffects {
    /// Build one deterministic exact-service fixture.
    fn new(rows: Vec<PublicLeaderboardRow>) -> Self {
        Self {
            rows,
            profiles: source_profiles(),
            trace: Vec::new(),
        }
    }
}

impl PublicLeaderboardReadEffects for SourceEffects {
    type Error = &'static str;

    /// Record the source period clock position.
    fn sample_period_now_millis(&mut self) -> i64 {
        self.trace.push("period");
        1_795_637_700_000
    }

    /// Return the preordered grouped rows.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        assert_eq!(read.request.entity_id, "7");
        assert_eq!(read.request.kind, PublicLeaderboardKind::Terminal);
        assert_eq!(read.start_at_millis, Some(1_793_516_400_000));
        self.trace.push("checkins");
        ready(Ok(self.rows.clone()))
    }

    /// Return the typed profile projection only for nonempty row subjects.
    fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        assert_eq!(subjects.len(), self.rows.len());
        self.trace.push("profiles");
        ready(Ok(self.profiles.clone()))
    }

    /// Assert preference filtering before returning one active supporter.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        self.trace.push("supporters");
        // match the source helper input on each conditional branch
        let expected = if self.rows.is_empty() {
            Vec::new()
        } else {
            vec!["badge".to_owned(), "empty".to_owned()]
        };
        assert_eq!(subjects, expected);
        ready(Ok(BTreeSet::from(["badge".to_owned()])))
    }
}

/// Match source read ordering, privacy filtering, badge eligibility, and final cap.
#[test]
fn actual_service_order_and_public_projection_match_source() {
    let request = PublicLeaderboardReadRequest {
        entity_id: "7".into(),
        kind: PublicLeaderboardKind::Terminal,
        period: LeaderboardPeriod::Month,
    };
    let mut populated = SourceEffects::new(source_rows());
    let board = settle(get_public_leaderboard(&mut populated, request.clone())).unwrap();
    assert_eq!(board.ranks.len(), 10);
    assert_eq!(board.ranks[0].label, "B Name");
    assert!(board.ranks[0].supporter_badge);
    assert_eq!(board.ranks[1].label, "Anonymous");
    assert_eq!(board.ranks[2].label, "Hidden");
    assert!(!board.ranks[2].supporter_badge);
    assert_eq!(board.ranks[3].label, "Anonymous");
    println!(
        "PUBLIC_LEADERBOARD_SOURCE\tpopulated\t{}\t{}",
        populated.trace.join(","),
        rank_trace(&board)
    );

    let mut empty = SourceEffects::new(Vec::new());
    let board = settle(get_public_leaderboard(&mut empty, request)).unwrap();
    assert!(board.ranks.is_empty());
    println!(
        "PUBLIC_LEADERBOARD_SOURCE\tempty\t{}\t{}",
        empty.trace.join(","),
        rank_trace(&board)
    );
}

/// Match Luxon start-of-period results and retain the explicit reviewed-range gap.
#[test]
fn actual_pacific_period_starts_match_source() {
    assert_eq!(pacific_projection::offset_at_utc(1_795_637_700), -28_800);
    // retain declared case order in the exact source output
    for (name, period, now, expected) in [
        ("all", LeaderboardPeriod::All, i64::MIN, Ok(None)),
        (
            "november-month",
            LeaderboardPeriod::Month,
            1_795_637_700_000,
            Ok(Some(1_793_516_400_000)),
        ),
        (
            "november-week",
            LeaderboardPeriod::Week,
            1_795_637_700_000,
            Ok(Some(1_795_420_800_000)),
        ),
        (
            "spring-month",
            LeaderboardPeriod::Month,
            1_773_045_000_000,
            Ok(Some(1_772_352_000_000)),
        ),
        (
            "spring-week",
            LeaderboardPeriod::Week,
            1_773_045_000_000,
            Ok(Some(1_773_039_600_000)),
        ),
        (
            "outside",
            LeaderboardPeriod::Month,
            pacific_projection::REVIEWED_END_MILLIS,
            Err(PublicLeaderboardPeriodError::OutsideReviewedPacificRange),
        ),
    ] {
        let actual = public_leaderboard_period_start(period, now);
        assert_eq!(actual, expected);
        let value = match actual {
            Ok(Some(value)) => value.to_string(),
            Ok(None) => "none".to_owned(),
            Err(PublicLeaderboardPeriodError::OutsideReviewedPacificRange) => {
                "outside-reviewed-range".to_owned()
            }
            Err(PublicLeaderboardPeriodError::InvalidPacificOffset) => "invalid-offset".to_owned(),
        };
        println!("PUBLIC_LEADERBOARD_PERIOD\t{name}\t{now}\t{value}");
    }
}

#[derive(Clone)]
struct SqlTransport {
    rows: Vec<PublicLeaderboardRow>,
    profiles: Vec<PublicLeaderboardProfile>,
    policy: Option<PublicSupporterAuthorityPolicy>,
    customers: Vec<PublicSupporterCustomer>,
    entitlements: Vec<PublicSupporterEntitlement>,
    sandbox: Option<String>,
    trace: Vec<String>,
    entitlement_bind: Option<PublicSupporterEntitlementBind>,
}

impl Default for SqlTransport {
    /// Build one inert empty database adapter.
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            profiles: Vec::new(),
            policy: None,
            customers: Vec::new(),
            entitlements: Vec::new(),
            sandbox: None,
            trace: Vec::new(),
            entitlement_bind: None,
        }
    }
}

impl PublicLeaderboardSqlTransport for SqlTransport {
    type Error = &'static str;

    /// Record one period clock sample.
    fn sample_period_now_millis(&mut self) -> i64 {
        self.trace.push("period-clock".into());
        1_795_637_700_000
    }

    /// Verify one grouped prepared statement and bind.
    fn select_grouped_rows<'a>(
        &'a mut self,
        sql: &'static str,
        bind: &'a PublicLeaderboardRowsBind,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        assert_eq!(bind.entity_id, "7");
        assert_eq!(bind.kind, PublicLeaderboardKind::Terminal);
        assert_eq!(bind.start_at_millis, Some(1_793_516_400_000));
        assert_eq!(sql, PUBLIC_LEADERBOARD_ROWS_SINCE_SQL);
        self.trace.push("rows-since".into());
        ready(Ok(self.rows.clone()))
    }

    /// Verify the narrow profile projection and source subject order.
    fn select_profiles<'a>(
        &'a mut self,
        sql: &'static str,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        assert_eq!(sql, PUBLIC_LEADERBOARD_PROFILES_SQL);
        assert_eq!(subjects[0], "private");
        self.trace.push("profiles".into());
        ready(Ok(self.profiles.clone()))
    }

    /// Record the helper default-argument clock before its empty guard.
    fn sample_supporter_now_millis(&mut self) -> i64 {
        self.trace.push("supporter-clock".into());
        1_795_637_700_123
    }

    /// Verify the singleton authority query precedes customer work.
    fn select_supporter_authority<'a>(
        &'a mut self,
        sql: &'static str,
        policy_id: &'static str,
    ) -> impl Future<Output = Result<Option<PublicSupporterAuthorityPolicy>, Self::Error>> + 'a
    {
        assert_eq!(sql, PUBLIC_SUPPORTER_AUTHORITY_SQL);
        assert_eq!(policy_id, PUBLIC_SUPPORTER_AUTHORITY_POLICY_ID);
        self.trace.push("authority".into());
        ready(Ok(self.policy.clone()))
    }

    /// Record the switch read only after a policy exists.
    fn supporter_sandbox_runtime_enabled_value(&mut self) -> Option<String> {
        self.trace.push("sandbox-switch".into());
        self.sandbox.clone()
    }

    /// Verify stable unique subject ordering in the private customer bind.
    fn select_supporter_customers<'a>(
        &'a mut self,
        sql: &'static str,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicSupporterCustomer>, Self::Error>> + 'a {
        assert_eq!(sql, PUBLIC_SUPPORTER_CUSTOMERS_SQL);
        self.trace.push(format!("customers:{}", subjects.join(",")));
        ready(Ok(self.customers.clone()))
    }

    /// Verify the exact active entitlement predicate bind.
    fn select_supporter_entitlements<'a>(
        &'a mut self,
        sql: &'static str,
        bind: &'a PublicSupporterEntitlementBind,
    ) -> impl Future<Output = Result<Vec<PublicSupporterEntitlement>, Self::Error>> + 'a {
        assert_eq!(sql, PUBLIC_SUPPORTER_ENTITLEMENTS_SQL);
        assert_eq!(bind.access_state, "active");
        assert_eq!(
            bind.entitlement_identifier,
            PUBLIC_SUPPORTER_ENTITLEMENT_IDENTIFIER
        );
        assert_eq!(bind.now_millis, 1_795_637_700_123);
        self.trace.push("entitlements".into());
        self.entitlement_bind = Some(bind.clone());
        ready(Ok(self.entitlements.clone()))
    }
}

/// Build one policy containing every authority filtering branch.
fn authority_policy() -> PublicSupporterAuthorityPolicy {
    PublicSupporterAuthorityPolicy {
        authority_set: PublicSupporterAuthoritySet::Entries(vec![
            PublicSupporterAuthorityEntry {
                environment: PublicSupporterAuthorityEnvironment::Production,
                provider_project_key: Some("prod".into()),
                runtime_authorized: true,
            },
            PublicSupporterAuthorityEntry {
                environment: PublicSupporterAuthorityEnvironment::Sandbox,
                provider_project_key: Some("sandbox".into()),
                runtime_authorized: true,
            },
            PublicSupporterAuthorityEntry {
                environment: PublicSupporterAuthorityEnvironment::Production,
                provider_project_key: Some("unauthorized".into()),
                runtime_authorized: false,
            },
            PublicSupporterAuthorityEntry {
                environment: PublicSupporterAuthorityEnvironment::Invalid,
                provider_project_key: Some("invalid".into()),
                runtime_authorized: true,
            },
            PublicSupporterAuthorityEntry {
                environment: PublicSupporterAuthorityEnvironment::Production,
                provider_project_key: None,
                runtime_authorized: true,
            },
        ]),
    }
}

/// Prove the SQL adapter preserves public service and private supporter sequencing.
#[test]
fn prepared_sql_service_preserves_source_sequence_and_private_badges() {
    let transport = SqlTransport {
        rows: source_rows(),
        profiles: source_profiles(),
        policy: Some(authority_policy()),
        customers: vec![
            PublicSupporterCustomer {
                id: "00000000-0000-0000-0000-000000000002".into(),
                subject: Some("badge".into()),
            },
            PublicSupporterCustomer {
                id: "00000000-0000-0000-0000-000000000001".into(),
                subject: Some("empty".into()),
            },
        ],
        entitlements: vec![PublicSupporterEntitlement {
            customer_id: "00000000-0000-0000-0000-000000000002".into(),
        }],
        ..SqlTransport::default()
    };
    let mut effects = PublicLeaderboardSqlEffects::new(transport);
    let board = settle(get_public_leaderboard(
        &mut effects,
        PublicLeaderboardReadRequest {
            entity_id: "7".into(),
            kind: PublicLeaderboardKind::Terminal,
            period: LeaderboardPeriod::Month,
        },
    ))
    .unwrap();
    assert_eq!(board.ranks.len(), 10);
    assert!(board.ranks[0].supporter_badge);
    let transport = effects.into_inner();
    assert_eq!(
        transport.trace,
        [
            "period-clock",
            "rows-since",
            "profiles",
            "supporter-clock",
            "authority",
            "sandbox-switch",
            "customers:badge,empty",
            "entitlements",
        ]
    );
    let bind = transport.entitlement_bind.expect("active supporter bind");
    assert_eq!(
        bind.customer_ids,
        [
            "00000000-0000-0000-0000-000000000002",
            "00000000-0000-0000-0000-000000000001",
        ]
    );
    assert_eq!(bind.scopes.len(), 1);
    assert_eq!(bind.scopes[0].provider_project_key, "prod");
}

/// Prove empty rows skip profiles but still invoke the supporter helper and its clock guard.
#[test]
fn empty_board_invokes_actual_supporter_empty_guard() {
    let mut effects = PublicLeaderboardSqlEffects::new(SqlTransport::default());
    let board = settle(get_public_leaderboard(
        &mut effects,
        PublicLeaderboardReadRequest {
            entity_id: "7".into(),
            kind: PublicLeaderboardKind::Terminal,
            period: LeaderboardPeriod::Month,
        },
    ))
    .unwrap();
    assert!(board.ranks.is_empty());
    assert_eq!(
        effects.into_inner().trace,
        ["period-clock", "rows-since", "supporter-clock"]
    );
}

/// Prove missing authority still permits the source customer query before stopping.
#[test]
fn missing_authority_reads_customers_but_not_entitlements() {
    let mut transport = SqlTransport::default();
    let active = settle(load_active_supporter_subjects(
        &mut transport,
        &["b".into(), "b".into(), "a".into()],
    ))
    .unwrap();
    assert!(active.is_empty());
    assert_eq!(
        transport.trace,
        ["supporter-clock", "authority", "customers:b,a",]
    );
}

/// Prove JavaScript whitespace enables sandbox and preserves authority entry order.
#[test]
fn supporter_authority_switch_matches_source_trim_and_order() {
    let mut transport = SqlTransport {
        policy: Some(authority_policy()),
        sandbox: Some("\u{FEFF} TrUe \u{00A0}".into()),
        customers: vec![PublicSupporterCustomer {
            id: "00000000-0000-0000-0000-000000000001".into(),
            subject: Some("badge".into()),
        }],
        ..SqlTransport::default()
    };
    settle(load_active_supporter_subjects(
        &mut transport,
        &["badge".into()],
    ))
    .unwrap();
    let bind = transport.entitlement_bind.expect("entitlement bind");
    assert_eq!(bind.scopes.len(), 2);
    assert_eq!(bind.scopes[0].provider_project_key, "prod");
    assert_eq!(bind.scopes[1].provider_project_key, "sandbox");
}

/// Stop before every database effect when the reviewed Pacific clock cannot be proven.
#[test]
fn period_gap_stops_before_database_reads() {
    struct Outside {
        calls: usize,
    }
    impl PublicLeaderboardReadEffects for Outside {
        type Error = &'static str;

        /// Return one unreviewed clock.
        fn sample_period_now_millis(&mut self) -> i64 {
            self.calls += 1;
            pacific_projection::REVIEWED_END_MILLIS
        }

        /// Reject any impossible grouped read.
        fn read_grouped_rows<'a>(
            &'a mut self,
            _read: &'a PublicLeaderboardRowsRead,
        ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
            self.calls += 1;
            ready(Ok(Vec::new()))
        }

        /// Reject any impossible profile read.
        fn read_profiles<'a>(
            &'a mut self,
            _subjects: &'a [String],
        ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
            self.calls += 1;
            ready(Ok(Vec::new()))
        }

        /// Reject any impossible supporter read.
        fn read_active_supporter_subjects<'a>(
            &'a mut self,
            _subjects: &'a [String],
        ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
            self.calls += 1;
            ready(Ok(BTreeSet::new()))
        }
    }
    let mut effects = Outside { calls: 0 };
    assert_eq!(
        settle(get_public_leaderboard(
            &mut effects,
            PublicLeaderboardReadRequest {
                entity_id: "7".into(),
                kind: PublicLeaderboardKind::Terminal,
                period: LeaderboardPeriod::Month,
            },
        )),
        Err(PublicLeaderboardServiceError::Period(
            PublicLeaderboardPeriodError::OutsideReviewedPacificRange
        ))
    );
    assert_eq!(effects.calls, 1);
}

/// Keep the candidate statements narrow, prepared, and free of private output fields.
#[test]
fn prepared_sql_is_narrow_and_parameterized() {
    // inspect every held statement for bind and privacy invariants
    for sql in [
        PUBLIC_LEADERBOARD_ROWS_ALL_SQL,
        PUBLIC_LEADERBOARD_ROWS_SINCE_SQL,
        PUBLIC_LEADERBOARD_PROFILES_SQL,
        PUBLIC_SUPPORTER_AUTHORITY_SQL,
        PUBLIC_SUPPORTER_CUSTOMERS_SQL,
        PUBLIC_SUPPORTER_ENTITLEMENTS_SQL,
    ] {
        assert!(sql.contains('$'));
        assert!(!sql.contains("notificationsEnabled"));
        assert!(!sql.contains("automaticCheckinsEnabled"));
        assert!(!sql.contains("adsEnabled"));
    }
    assert!(PUBLIC_LEADERBOARD_ROWS_ALL_SQL.contains("COUNT(\"id\")"));
    assert!(PUBLIC_LEADERBOARD_ROWS_ALL_SQL.contains("ORDER BY \"score\" DESC, \"subject\" ASC"));
    assert!(PUBLIC_SUPPORTER_ENTITLEMENTS_SQL.contains("\"activeUntil\" IS NULL"));
    println!(
        "PUBLIC_LEADERBOARD_CANDIDATE_SQL\trows-all\t{}",
        PUBLIC_LEADERBOARD_ROWS_ALL_SQL
    );
    println!(
        "PUBLIC_LEADERBOARD_CANDIDATE_SQL\trows-since\t{}",
        PUBLIC_LEADERBOARD_ROWS_SINCE_SQL
    );
    println!(
        "PUBLIC_LEADERBOARD_CANDIDATE_SQL\tprofiles\t{}",
        PUBLIC_LEADERBOARD_PROFILES_SQL
    );
    println!(
        "PUBLIC_LEADERBOARD_CANDIDATE_SQL\tauthority\t{}",
        PUBLIC_SUPPORTER_AUTHORITY_SQL
    );
    println!(
        "PUBLIC_LEADERBOARD_CANDIDATE_SQL\tcustomers\t{}",
        PUBLIC_SUPPORTER_CUSTOMERS_SQL
    );
    println!(
        "PUBLIC_LEADERBOARD_CANDIDATE_SQL\tentitlements\t{}",
        PUBLIC_SUPPORTER_ENTITLEMENTS_SQL
    );
}
