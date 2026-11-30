//! direct leaderboard moderation service tests with inert typed storage

#![forbid(unsafe_code)]

#[path = "../http/admin_typed_confirmation.rs"]
pub mod admin_typed_confirmation;
#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/application_owner.rs"]
pub mod application_owner;

pub mod http {
    pub use crate::admin_typed_confirmation;
    pub use crate::application_auth;
    pub use crate::application_owner;
}

#[path = "../contract/generated_admin.rs"]
pub mod generated_admin;

pub mod contract {
    pub use crate::generated_admin;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod admin_leaderboard_moderation;
pub mod admin_leaderboard_moderation_service;
pub mod admin_operations_route;

use admin_leaderboard_moderation::{AdminLeaderboardEntityKind, AdminLeaderboardSubjectRequest};
use admin_leaderboard_moderation_service::{
    AdminLeaderboardCheckinAttribute, AdminLeaderboardCheckinCountQuery,
    AdminLeaderboardCheckinDestroy, AdminLeaderboardCheckinOrderField,
    AdminLeaderboardCheckinsQuery, AdminLeaderboardModerationServiceEffects,
    AdminLeaderboardOrderDirection, AdminLeaderboardPresenceAttribute,
    AdminLeaderboardPresenceDestroy, AdminLeaderboardPresenceOrderField,
    AdminLeaderboardPresencesQuery, AdminLeaderboardProfileByPkQuery,
    AdminLeaderboardProfileCountQuery, AdminLeaderboardProfileFindOrCreate,
    AdminLeaderboardProfileUpdate, AdminLeaderboardStoredCheckin, AdminLeaderboardStoredPresence,
    AdminLeaderboardStoredProfile, delete_leaderboard_checkin, get_leaderboard_metrics,
    get_leaderboard_subject_state, rebuild_leaderboard_aggregates, reset_leaderboard_profile,
    set_leaderboard_profile_hidden,
};
use application_owner::OwnerAuthorizer;
use std::collections::VecDeque;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

/// build one complete stored profile fixture
fn stored_profile(subject: &str) -> AdminLeaderboardStoredProfile {
    AdminLeaderboardStoredProfile {
        display_name: "Fixture Rider".into(),
        notifications_enabled: true,
        opted_out: false,
        subject: subject.into(),
        use_full_name: false,
        verbose_notifications_enabled: true,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum CountCall {
    Kind(AdminLeaderboardEntityKind),
    Subject(String),
    DistinctSubject,
    NonEmptySubject,
}

#[derive(Clone, Debug, PartialEq)]
enum Call {
    ProfileByPk(String),
    CountCheckins(CountCall),
    Checkins {
        attributes: [AdminLeaderboardCheckinAttribute; 5],
        limit: f64,
        offset: f64,
        order: [(
            AdminLeaderboardCheckinOrderField,
            AdminLeaderboardOrderDirection,
        ); 2],
        subject: String,
    },
    Presences {
        attributes: [AdminLeaderboardPresenceAttribute; 3],
        order: [(
            AdminLeaderboardPresenceOrderField,
            AdminLeaderboardOrderDirection,
        ); 1],
        subject: String,
    },
    CountProfiles(bool),
    Begin(u8),
    FindOrCreateProfile {
        transaction: u8,
        defaults_subject: String,
        where_subject: String,
    },
    UpdateProfile {
        transaction: u8,
        subject: String,
        opted_out: bool,
    },
    DestroyCheckins {
        transaction: u8,
        selector: DestroyCall,
    },
    DestroyPresences {
        transaction: u8,
        subject: String,
    },
    Commit(u8),
    Rollback(u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum DestroyCall {
    Id(String),
    Subject(String),
}

struct FixtureEffects {
    profile: Result<Option<AdminLeaderboardStoredProfile>, &'static str>,
    checkins: Result<Vec<AdminLeaderboardStoredCheckin>, &'static str>,
    presences: Result<Vec<AdminLeaderboardStoredPresence>, &'static str>,
    subject_count: Result<f64, &'static str>,
    terminal_count: Result<f64, &'static str>,
    vessel_count: Result<f64, &'static str>,
    participant_count: Result<f64, &'static str>,
    opted_out_count: Result<f64, &'static str>,
    rebuild_count: Result<f64, &'static str>,
    begin: Result<u8, &'static str>,
    ensured_profile: Result<AdminLeaderboardStoredProfile, &'static str>,
    profile_update: Result<(), &'static str>,
    destroy_id_counts: VecDeque<Result<f64, &'static str>>,
    destroy_subject_count: Result<f64, &'static str>,
    destroy_presence_count: Result<f64, &'static str>,
    commit: Result<(), &'static str>,
    calls: Mutex<Vec<Call>>,
}

impl FixtureEffects {
    /// build one successful inert database fixture
    fn new() -> Self {
        Self {
            profile: Ok(Some(stored_profile("auth0|person"))),
            checkins: Ok(vec![AdminLeaderboardStoredCheckin {
                entity_id: "7".into(),
                id: 42,
                kind: AdminLeaderboardEntityKind::Terminal,
                occurred_at_iso: "2026-11-23T20:00:00.000Z".into(),
                sailing_id: Some("sailing-1".into()),
            }]),
            presences: Ok(vec![AdminLeaderboardStoredPresence {
                exited_at_iso: None,
                last_credited_at_iso: Some("2026-11-23T20:00:00.000Z".into()),
                terminal_id: "7".into(),
            }]),
            subject_count: Ok(1.0),
            terminal_count: Ok(3.0),
            vessel_count: Ok(4.0),
            participant_count: Ok(2.0),
            opted_out_count: Ok(1.0),
            rebuild_count: Ok(9.0),
            begin: Ok(41),
            ensured_profile: Ok(stored_profile("auth0|person")),
            profile_update: Ok(()),
            destroy_id_counts: VecDeque::new(),
            destroy_subject_count: Ok(2.0),
            destroy_presence_count: Ok(1.0),
            commit: Ok(()),
            calls: Mutex::new(Vec::new()),
        }
    }

    /// record one typed storage call
    fn record(&self, call: Call) {
        self.calls
            .lock()
            .expect("moderation service calls poisoned")
            .push(call);
    }
}

impl AdminLeaderboardModerationServiceEffects for FixtureEffects {
    type Error = &'static str;
    type Transaction = u8;

    /// return the selected profile fixture
    fn find_profile_by_pk<'effect>(
        &'effect self,
        query: AdminLeaderboardProfileByPkQuery<'effect>,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'effect
    {
        self.record(Call::ProfileByPk(query.subject.into()));
        ready(self.profile.clone())
    }

    /// return one count selected by the exact query variant
    fn count_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinCountQuery<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect {
        let (call, result) = match query {
            AdminLeaderboardCheckinCountQuery::Kind(AdminLeaderboardEntityKind::Terminal) => (
                CountCall::Kind(AdminLeaderboardEntityKind::Terminal),
                self.terminal_count,
            ),
            AdminLeaderboardCheckinCountQuery::Kind(AdminLeaderboardEntityKind::Vessel) => (
                CountCall::Kind(AdminLeaderboardEntityKind::Vessel),
                self.vessel_count,
            ),
            AdminLeaderboardCheckinCountQuery::Subject(subject) => {
                (CountCall::Subject(subject.into()), self.subject_count)
            }
            AdminLeaderboardCheckinCountQuery::DistinctSubject => {
                (CountCall::DistinctSubject, self.participant_count)
            }
            AdminLeaderboardCheckinCountQuery::NonEmptySubject => {
                (CountCall::NonEmptySubject, self.rebuild_count)
            }
        };
        self.record(Call::CountCheckins(call));
        ready(result)
    }

    /// return the selected ordered check-in rows
    fn find_checkins<'effect>(
        &'effect self,
        query: AdminLeaderboardCheckinsQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredCheckin>, Self::Error>> + Send + 'effect
    {
        self.record(Call::Checkins {
            attributes: query.attributes,
            limit: query.limit,
            offset: query.offset,
            order: query.order,
            subject: query.subject.into(),
        });
        ready(self.checkins.clone())
    }

    /// return the selected ordered presence rows
    fn find_terminal_presences<'effect>(
        &'effect self,
        query: AdminLeaderboardPresencesQuery<'effect>,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredPresence>, Self::Error>> + Send + 'effect
    {
        self.record(Call::Presences {
            attributes: query.attributes,
            order: query.order,
            subject: query.subject.into(),
        });
        ready(self.presences.clone())
    }

    /// return the opted-out profile count
    fn count_profiles(
        &self,
        query: AdminLeaderboardProfileCountQuery,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send {
        self.record(Call::CountProfiles(query.opted_out));
        ready(self.opted_out_count)
    }

    /// begin one inert transaction
    fn begin_leaderboard_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let result = self.begin;
        // record only a transaction that actually began
        if let Ok(transaction) = result {
            self.record(Call::Begin(transaction));
        }
        ready(result)
    }

    /// return the loaded find-or-created profile
    fn find_or_create_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        query: AdminLeaderboardProfileFindOrCreate<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardStoredProfile, Self::Error>> + Send + 'effect
    {
        self.record(Call::FindOrCreateProfile {
            transaction: *transaction,
            defaults_subject: query.defaults_subject.into(),
            where_subject: query.where_subject.into(),
        });
        ready(self.ensured_profile.clone())
    }

    /// mutate the loaded instance exactly when the update succeeds
    fn update_profile<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        profile: &'effect mut AdminLeaderboardStoredProfile,
        update: AdminLeaderboardProfileUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.record(Call::UpdateProfile {
            transaction: *transaction,
            subject: profile.subject.clone(),
            opted_out: update.opted_out,
        });
        // reflect Sequelize instance mutation only on fulfillment
        if self.profile_update.is_ok() {
            profile.opted_out = update.opted_out;
        }
        ready(self.profile_update)
    }

    /// return one selected destroy count
    fn destroy_checkins<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardCheckinDestroy<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect {
        let (selector, result) = match selector {
            AdminLeaderboardCheckinDestroy::Id(id) => (
                DestroyCall::Id(id.into()),
                self.destroy_id_counts.pop_front().unwrap_or(Ok(0.0)),
            ),
            AdminLeaderboardCheckinDestroy::Subject(subject) => (
                DestroyCall::Subject(subject.into()),
                self.destroy_subject_count,
            ),
        };
        self.record(Call::DestroyCheckins {
            transaction: *transaction,
            selector,
        });
        ready(result)
    }

    /// return the subject presence destroy count
    fn destroy_terminal_presences<'effect>(
        &'effect mut self,
        transaction: &'effect mut Self::Transaction,
        selector: AdminLeaderboardPresenceDestroy<'effect>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'effect {
        self.record(Call::DestroyPresences {
            transaction: *transaction,
            subject: selector.subject.into(),
        });
        ready(self.destroy_presence_count)
    }

    /// record one commit attempt
    fn commit_leaderboard_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record(Call::Commit(transaction));
        ready(self.commit)
    }

    /// record rollback without replacing the original failure
    fn rollback_leaderboard_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = ()> + Send {
        self.record(Call::Rollback(transaction));
        ready(())
    }
}

/// return the exact subject read call sequence
fn subject_read_calls(limit: f64, offset: f64) -> Vec<Call> {
    vec![
        Call::ProfileByPk("auth0|person".into()),
        Call::CountCheckins(CountCall::Subject("auth0|person".into())),
        Call::Checkins {
            attributes: [
                AdminLeaderboardCheckinAttribute::Id,
                AdminLeaderboardCheckinAttribute::EntityId,
                AdminLeaderboardCheckinAttribute::Kind,
                AdminLeaderboardCheckinAttribute::OccurredAt,
                AdminLeaderboardCheckinAttribute::SailingId,
            ],
            limit,
            offset,
            order: [
                (
                    AdminLeaderboardCheckinOrderField::OccurredAt,
                    AdminLeaderboardOrderDirection::Descending,
                ),
                (
                    AdminLeaderboardCheckinOrderField::Id,
                    AdminLeaderboardOrderDirection::Descending,
                ),
            ],
            subject: "auth0|person".into(),
        },
        Call::Presences {
            attributes: [
                AdminLeaderboardPresenceAttribute::TerminalId,
                AdminLeaderboardPresenceAttribute::LastCreditedAt,
                AdminLeaderboardPresenceAttribute::ExitedAt,
            ],
            order: [(
                AdminLeaderboardPresenceOrderField::TerminalId,
                AdminLeaderboardOrderDirection::Ascending,
            )],
            subject: "auth0|person".into(),
        },
    ]
}

#[test]
/// proves direct compatibility with the existing owner HTTP type module
fn service_uses_the_existing_http_types_without_duplication() {
    let authorizer = OwnerAuthorizer::new();
    assert_eq!(authorizer.pending_waiter_count("auth0|person"), 0);
    assert_eq!(AdminLeaderboardEntityKind::Terminal.as_str(), "terminal");
}

#[test]
/// projects exact selected stored subject state
fn subject_state_uses_exact_queries_defaults_and_projection() {
    let effects = FixtureEffects::new();
    let state = settle(get_leaderboard_subject_state(
        AdminLeaderboardSubjectRequest {
            limit: None,
            offset: None,
            subject: "auth0|person",
        },
        &effects,
    ))
    .unwrap();

    assert_eq!(state.checkins[0].id, "42");
    assert_eq!(state.checkins[0].entity_id, "7");
    assert_eq!(state.checkins[0].occurred_at, "2026-11-23T20:00:00.000Z");
    assert_eq!(state.checkins_total, 1.0);
    assert_eq!(
        state.profile.expect("profile").display_name,
        "Fixture Rider"
    );
    assert_eq!(state.terminal_presence[0].terminal_id, "7");
    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        subject_read_calls(50.0, 0.0)
    );
}

#[test]
/// preserves JavaScript floor and clamp values before queries
fn subject_state_clamps_direct_service_pagination_like_javascript() {
    let effects = FixtureEffects::new();
    settle(get_leaderboard_subject_state(
        AdminLeaderboardSubjectRequest {
            limit: Some(101.9),
            offset: Some(-2.1),
            subject: "auth0|person",
        },
        &effects,
    ))
    .unwrap();

    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        subject_read_calls(100.0, 0.0)
    );
}

#[test]
/// floors positive fractions before issuing the page query
fn subject_state_floors_fractional_pagination_like_javascript() {
    let effects = FixtureEffects::new();
    settle(get_leaderboard_subject_state(
        AdminLeaderboardSubjectRequest {
            limit: Some(9.9),
            offset: Some(2.9),
            subject: "auth0|person",
        },
        &effects,
    ))
    .unwrap();

    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        subject_read_calls(9.0, 2.0)
    );
}

#[test]
/// propagates javascript nan through pagination arithmetic
fn subject_state_preserves_nan_pagination() {
    let effects = FixtureEffects::new();
    settle(get_leaderboard_subject_state(
        AdminLeaderboardSubjectRequest {
            limit: Some(f64::NAN),
            offset: Some(f64::NAN),
            subject: "auth0|person",
        },
        &effects,
    ))
    .unwrap();

    let calls = effects
        .calls
        .lock()
        .expect("moderation service calls poisoned");
    let Call::Checkins { limit, offset, .. } = &calls[2] else {
        panic!("expected check-in page query");
    };
    assert!(limit.is_nan());
    assert!(offset.is_nan());
}

#[test]
/// initiates every subject read before returning one failure
fn subject_state_preserves_promise_all_admission_on_failure() {
    let mut effects = FixtureEffects::new();
    effects.profile = Err("profile unavailable");
    let result = settle(get_leaderboard_subject_state(
        AdminLeaderboardSubjectRequest {
            limit: None,
            offset: None,
            subject: "auth0|person",
        },
        &effects,
    ));

    assert_eq!(result, Err("profile unavailable"));
    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        subject_read_calls(50.0, 0.0)
    );
}

#[test]
/// returns metrics from the four exact count selectors
fn metrics_preserve_query_order_and_field_projection() {
    let effects = FixtureEffects::new();
    let metrics = settle(get_leaderboard_metrics(&effects)).unwrap();

    assert_eq!(metrics.terminal_checkins, 3.0);
    assert_eq!(metrics.vessel_checkins, 4.0);
    assert_eq!(metrics.participants, 2.0);
    assert_eq!(metrics.opted_out_profiles, 1.0);
    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        [
            Call::CountCheckins(CountCall::Kind(AdminLeaderboardEntityKind::Terminal)),
            Call::CountCheckins(CountCall::Kind(AdminLeaderboardEntityKind::Vessel)),
            Call::CountCheckins(CountCall::DistinctSubject),
            Call::CountProfiles(true),
        ]
    );
}

#[test]
/// finds and updates the loaded profile inside one transaction
fn hidden_profile_uses_exact_find_update_and_commit_order() {
    let mut effects = FixtureEffects::new();
    let result = settle(set_leaderboard_profile_hidden(
        "auth0|person",
        true,
        &mut effects,
    ))
    .unwrap();

    assert!(result.hidden);
    assert_eq!(result.subject, "auth0|person");
    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        [
            Call::Begin(41),
            Call::FindOrCreateProfile {
                transaction: 41,
                defaults_subject: "auth0|person".into(),
                where_subject: "auth0|person".into(),
            },
            Call::UpdateProfile {
                transaction: 41,
                subject: "auth0|person".into(),
                opted_out: true,
            },
            Call::Commit(41),
        ]
    );
}

#[test]
/// deletes check-ins before live presence and returns only the first count
fn reset_preserves_destroy_order_and_deleted_checkin_count() {
    let mut effects = FixtureEffects::new();
    let result = settle(reset_leaderboard_profile("auth0|person", &mut effects)).unwrap();

    assert_eq!(result.deleted_checkins, 2.0);
    assert_eq!(result.subject, "auth0|person");
    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        [
            Call::Begin(41),
            Call::DestroyCheckins {
                transaction: 41,
                selector: DestroyCall::Subject("auth0|person".into()),
            },
            Call::DestroyPresences {
                transaction: 41,
                subject: "auth0|person".into(),
            },
            Call::Commit(41),
        ]
    );
}

#[test]
/// rolls back when the second reset destroy fails
fn reset_rolls_back_and_preserves_the_presence_failure() {
    let mut effects = FixtureEffects::new();
    effects.destroy_presence_count = Err("presence destroy failed");
    let result = settle(reset_leaderboard_profile("auth0|person", &mut effects));

    assert_eq!(result, Err("presence destroy failed"));
    assert_eq!(
        effects
            .calls
            .lock()
            .expect("moderation service calls poisoned")
            .last(),
        Some(&Call::Rollback(41))
    );
}

#[test]
/// converts zero and positive destroy counts repeat-safely
fn checkin_delete_returns_false_then_true_for_repeated_ids() {
    let mut effects = FixtureEffects::new();
    effects.destroy_id_counts.push_back(Ok(0.0));
    effects.destroy_id_counts.push_back(Ok(1.0));

    let absent = settle(delete_leaderboard_checkin("abc", &mut effects)).unwrap();
    let present = settle(delete_leaderboard_checkin("abc", &mut effects)).unwrap();

    assert!(!absent.deleted);
    assert!(present.deleted);
    assert_eq!(absent.id, "abc");
    assert_eq!(present.id, "abc");
}

#[test]
/// uses only the nonempty-subject count as rebuild verification
fn rebuild_executes_the_exact_canonical_aggregate_query() {
    let effects = FixtureEffects::new();
    assert_eq!(settle(rebuild_leaderboard_aggregates(&effects)), Ok(()));
    assert_eq!(
        *effects
            .calls
            .lock()
            .expect("moderation service calls poisoned"),
        [Call::CountCheckins(CountCall::NonEmptySubject)]
    );
}

#[test]
/// returns a commit failure without reporting an uncommitted success
fn commit_failure_propagates_after_a_complete_callback() {
    let mut effects = FixtureEffects::new();
    effects.commit = Err("commit failed");

    let result = settle(set_leaderboard_profile_hidden(
        "auth0|person",
        true,
        &mut effects,
    ));

    assert_eq!(result, Err("commit failed"));
    assert_eq!(
        effects
            .calls
            .lock()
            .expect("moderation service calls poisoned")
            .last(),
        Some(&Call::Commit(41))
    );
}
