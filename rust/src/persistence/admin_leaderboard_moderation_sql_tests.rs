use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::api::{
    admin_leaderboard_moderation::{AdminLeaderboardEntityKind, AdminLeaderboardSubjectRequest},
    admin_leaderboard_moderation_service::{
        AdminLeaderboardCheckinAttribute, AdminLeaderboardCheckinOrderField,
        AdminLeaderboardCheckinsQuery, AdminLeaderboardModerationServiceEffects,
        AdminLeaderboardOrderDirection, AdminLeaderboardPresenceAttribute,
        AdminLeaderboardPresenceOrderField, AdminLeaderboardPresencesQuery,
        delete_leaderboard_checkin, get_leaderboard_metrics, get_leaderboard_subject_state,
        rebuild_leaderboard_aggregates, reset_leaderboard_profile, set_leaderboard_profile_hidden,
    },
};

type BoxRead<T> = Pin<Box<dyn Future<Output = Result<T, &'static str>> + Send>>;

/// Own one issued operation until its observer settles.
struct Receipt<T>(BoxRead<T>);

impl<T: Send + 'static> StartedAdminLeaderboardSqlRead for Receipt<T> {
    type Output = T;
    type Error = &'static str;

    /// Observe the task-owned operation once.
    async fn settle(self) -> Result<T, Self::Error> {
        self.0.await
    }
}

/// Poll only fixture futures that deliberately settle without a runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Build the complete loaded-profile projection.
fn profile(subject: &str, opted_out: bool) -> AdminLeaderboardStoredProfile {
    AdminLeaderboardStoredProfile {
        display_name: String::from("Fixture Rider"),
        notifications_enabled: true,
        opted_out,
        subject: subject.into(),
        use_full_name: false,
        verbose_notifications_enabled: true,
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Transport(AdminLeaderboardSqlTransportKind),
    Issue,
    ProfileRead(&'static str, String),
    CountRead(&'static str, Option<AdminLeaderboardSqlBind>),
    CheckinsRead(&'static str, AdminLeaderboardCheckinsBind),
    PresencesRead(&'static str, String),
    Begin,
    Savepoint(&'static str),
    ProfileMutationRead(&'static str, String),
    ProfileInsert(&'static str, AdminLeaderboardProfileInsertBind),
    Clock,
    ProfileUpdate(&'static str, AdminLeaderboardProfileUpdateBind),
    Delete(&'static str, AdminLeaderboardSqlBind),
    Commit,
    Rollback,
}

struct State {
    calls: Vec<Call>,
    mutation_profiles: VecDeque<Option<AdminLeaderboardStoredProfile>>,
    inserted_profile: Option<AdminLeaderboardStoredProfile>,
    subject_profile: Option<AdminLeaderboardStoredProfile>,
    timestamp_millis: i64,
    delete_results: VecDeque<Result<f64, &'static str>>,
    commit_result: Result<(), &'static str>,
}

impl Default for State {
    /// Create a successful inert persistence fixture.
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            mutation_profiles: VecDeque::new(),
            inserted_profile: None,
            subject_profile: Some(profile("auth0|subject", false)),
            timestamp_millis: 1_800_000_000_123,
            delete_results: VecDeque::new(),
            commit_result: Ok(()),
        }
    }
}

#[derive(Clone)]
struct Transport {
    state: Arc<Mutex<State>>,
}

impl Transport {
    /// Record one transport-side effect under the shared fixture lock.
    fn record(&self, call: Call) {
        self.state.lock().expect("fixture state").calls.push(call);
    }
}

impl AdminLeaderboardSqlTransport for Transport {
    type Error = &'static str;
    type Transaction = u8;

    /// Record the exact prepared profile read.
    fn select_profile_by_pk(
        &mut self,
        sql: &'static str,
        subject: String,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send
    {
        self.record(Call::ProfileRead(sql, subject));
        ready(Ok(self
            .state
            .lock()
            .expect("fixture state")
            .subject_profile
            .clone()))
    }

    /// Record exact SQL and return statement-specific fixture counts.
    fn select_count(
        &mut self,
        sql: &'static str,
        bind: Option<AdminLeaderboardSqlBind>,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send {
        self.record(Call::CountRead(sql, bind.clone()));
        let count = match (sql, bind.as_ref()) {
            (
                ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL,
                Some(AdminLeaderboardSqlBind::Text(kind)),
            ) if kind == "terminal" => 11.0,
            (ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL, _) => 12.0,
            (ADMIN_LEADERBOARD_PARTICIPANT_COUNT_SQL, _) => 7.0,
            (ADMIN_LEADERBOARD_OPTED_OUT_COUNT_SQL, _) => 3.0,
            (ADMIN_LEADERBOARD_NONEMPTY_COUNT_SQL, _) => 20.0,
            (ADMIN_LEADERBOARD_CHECKIN_COUNT_SUBJECT_SQL, _) => 2.0,
            _ => return ready(Err("unexpected count SQL")),
        };
        ready(Ok(count))
    }

    /// Record the canonical page plan and return one projected row.
    fn select_checkins(
        &mut self,
        sql: &'static str,
        bind: AdminLeaderboardCheckinsBind,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredCheckin>, Self::Error>> + Send {
        self.record(Call::CheckinsRead(sql, bind));
        ready(Ok(vec![AdminLeaderboardStoredCheckin {
            entity_id: String::from("7"),
            id: 42,
            kind: AdminLeaderboardEntityKind::Terminal,
            occurred_at_iso: String::from("2026-11-25T12:34:56.000Z"),
            sailing_id: None,
        }]))
    }

    /// Record the canonical presence plan and return one projected row.
    fn select_presences(
        &mut self,
        sql: &'static str,
        subject: String,
    ) -> impl Future<Output = Result<Vec<AdminLeaderboardStoredPresence>, Self::Error>> + Send {
        self.record(Call::PresencesRead(sql, subject));
        ready(Ok(vec![AdminLeaderboardStoredPresence {
            exited_at_iso: None,
            last_credited_at_iso: Some(String::from("2026-11-25T12:30:00.000Z")),
            terminal_id: String::from("7"),
        }]))
    }

    /// Start one inert outer transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.record(Call::Begin);
        ready(Ok(9))
    }

    /// Record the nested find-or-create savepoint on the retained transaction.
    fn begin_find_or_create_savepoint<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        sql: &'static str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        self.record(Call::Savepoint(sql));
        ready(Ok(()))
    }

    /// Return mutation fixture profiles in exact requested order.
    fn select_profile_for_mutation<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'a
    {
        self.record(Call::ProfileMutationRead(sql, subject.into()));
        let result = self
            .state
            .lock()
            .expect("fixture state")
            .mutation_profiles
            .pop_front()
            .unwrap_or_else(|| Some(profile(subject, false)));
        ready(Ok(result))
    }

    /// Record exact defaults and return the configured create result.
    fn insert_profile<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminLeaderboardProfileInsertBind,
    ) -> impl Future<Output = Result<Option<AdminLeaderboardStoredProfile>, Self::Error>> + Send + 'a
    {
        self.record(Call::ProfileInsert(sql, bind));
        ready(Ok(self
            .state
            .lock()
            .expect("fixture state")
            .inserted_profile
            .clone()))
    }

    /// Count each timestamp acquisition and return one deterministic value.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        self.record(Call::Clock);
        self.state.lock().expect("fixture state").timestamp_millis
    }

    /// Record a dirty update and return the actual projected row.
    fn update_profile<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminLeaderboardProfileUpdateBind,
        projected: AdminLeaderboardStoredProfile,
    ) -> impl Future<Output = Result<AdminLeaderboardStoredProfile, Self::Error>> + Send + 'a {
        self.record(Call::ProfileUpdate(sql, bind));
        ready(Ok(projected))
    }

    /// Record one scoped destroy and return its configured affected-row count.
    fn delete_rows<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdminLeaderboardSqlBind,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send + 'a {
        self.record(Call::Delete(sql, bind));
        ready(
            self.state
                .lock()
                .expect("fixture state")
                .delete_results
                .pop_front()
                .unwrap_or(Ok(0.0)),
        )
    }

    /// Record a commit and return its configured result.
    fn commit(
        &mut self,
        _transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record(Call::Commit);
        ready(self.state.lock().expect("fixture state").commit_result)
    }

    /// Record rollback without surfacing a secondary failure.
    fn rollback(&mut self, _transaction: Self::Transaction) -> impl Future<Output = ()> + Send {
        self.record(Call::Rollback);
        ready(())
    }
}

#[derive(Clone)]
struct Owner {
    state: Arc<Mutex<State>>,
}

impl AdminLeaderboardSqlTaskOwner for Owner {
    type Error = &'static str;
    type Transport = Transport;
    type Read<T: Send + 'static> = Receipt<T>;

    /// Allocate and label one independent transport capability.
    fn transport(&self, kind: AdminLeaderboardSqlTransportKind) -> Self::Transport {
        self.state
            .lock()
            .expect("fixture state")
            .calls
            .push(Call::Transport(kind));
        Transport {
            state: Arc::clone(&self.state),
        }
    }

    /// Transfer the operation future into an owned receipt immediately.
    fn issue<T: Send + 'static>(
        &self,
        operation: impl Future<Output = Result<T, Self::Error>> + Send + 'static,
    ) -> Self::Read<T> {
        self.state
            .lock()
            .expect("fixture state")
            .calls
            .push(Call::Issue);
        Receipt(Box::pin(operation))
    }
}

/// Construct one adapter and expose its shared inert state.
fn fixture() -> (AdminLeaderboardSqlEffects<Owner>, Arc<Mutex<State>>) {
    let state = Arc::new(Mutex::new(State::default()));
    let owner = Owner {
        state: Arc::clone(&state),
    };
    (AdminLeaderboardSqlEffects::new(owner), state)
}

/// Prove four subject reads transfer custody before any observer settles.
#[test]
fn subject_state_issues_all_reads_before_settlement_with_exact_plans() {
    let (effects, state) = fixture();
    let output = settle(get_leaderboard_subject_state(
        AdminLeaderboardSubjectRequest {
            limit: Some(500.9),
            offset: Some(-3.0),
            subject: "auth0|subject",
        },
        &effects,
    ))
    .expect("subject state");

    assert_eq!(output.checkins_total, 2.0);
    assert_eq!(output.checkins[0].id, "42");
    assert_eq!(output.terminal_presence[0].terminal_id, "7");
    assert_eq!(
        output.profile.expect("profile").display_name,
        "Fixture Rider"
    );
    assert_eq!(
        state.lock().expect("fixture state").calls,
        vec![
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::ProfileByPk,
            )),
            Call::Issue,
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::SubjectCount,
            )),
            Call::Issue,
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::Checkins,
            )),
            Call::Issue,
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::Presences,
            )),
            Call::Issue,
            Call::ProfileRead(
                ADMIN_LEADERBOARD_PROFILE_BY_PK_SQL,
                String::from("auth0|subject"),
            ),
            Call::CountRead(
                ADMIN_LEADERBOARD_CHECKIN_COUNT_SUBJECT_SQL,
                Some(AdminLeaderboardSqlBind::Text(
                    String::from("auth0|subject",)
                )),
            ),
            Call::CheckinsRead(
                ADMIN_LEADERBOARD_CHECKINS_SQL,
                AdminLeaderboardCheckinsBind {
                    limit: 100.0,
                    offset: 0.0,
                    subject: String::from("auth0|subject"),
                },
            ),
            Call::PresencesRead(
                ADMIN_LEADERBOARD_PRESENCES_SQL,
                String::from("auth0|subject"),
            ),
        ]
    );
}

/// Prove metric reads preserve source admission order and exact binds.
#[test]
fn metrics_issue_in_source_order_with_exact_binds() {
    let (effects, state) = fixture();
    let output = settle(get_leaderboard_metrics(&effects)).expect("metrics");

    assert_eq!(output.terminal_checkins, 11.0);
    assert_eq!(output.vessel_checkins, 12.0);
    assert_eq!(output.participants, 7.0);
    assert_eq!(output.opted_out_profiles, 3.0);
    let calls = &state.lock().expect("fixture state").calls;
    assert_eq!(
        &calls[..8],
        &[
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::TerminalCount,
            )),
            Call::Issue,
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::VesselCount,
            )),
            Call::Issue,
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::ParticipantCount,
            )),
            Call::Issue,
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::OptedOutCount,
            )),
            Call::Issue,
        ]
    );
    assert_eq!(
        &calls[8..],
        &[
            Call::CountRead(
                ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL,
                Some(AdminLeaderboardSqlBind::Text(String::from("terminal"))),
            ),
            Call::CountRead(
                ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL,
                Some(AdminLeaderboardSqlBind::Text(String::from("vessel"))),
            ),
            Call::CountRead(ADMIN_LEADERBOARD_PARTICIPANT_COUNT_SQL, None),
            Call::CountRead(
                ADMIN_LEADERBOARD_OPTED_OUT_COUNT_SQL,
                Some(AdminLeaderboardSqlBind::Boolean(true)),
            ),
        ]
    );
}

/// Prove a dirty loaded profile uses one scoped update and commit.
#[test]
fn hidden_existing_dirty_profile_updates_and_commits() {
    let (mut effects, state) = fixture();
    let output = settle(set_leaderboard_profile_hidden(
        "auth0|subject",
        true,
        &mut effects,
    ))
    .expect("hide profile");

    assert!(output.hidden);
    assert_eq!(
        state.lock().expect("fixture state").calls,
        vec![
            Call::Transport(AdminLeaderboardSqlTransportKind::Mutation),
            Call::Begin,
            Call::Savepoint(ADMIN_LEADERBOARD_PROFILE_SAVEPOINT_SQL),
            Call::ProfileMutationRead(
                ADMIN_LEADERBOARD_PROFILE_SELECT_SQL,
                String::from("auth0|subject"),
            ),
            Call::Clock,
            Call::ProfileUpdate(
                ADMIN_LEADERBOARD_PROFILE_UPDATE_SQL,
                AdminLeaderboardProfileUpdateBind {
                    opted_out: true,
                    subject: String::from("auth0|subject"),
                    updated_at_millis: 1_800_000_000_123,
                },
            ),
            Call::Commit,
        ]
    );
}

/// Prove an already-hidden profile skips both clock and update work.
#[test]
fn hidden_existing_noop_skips_clock_and_update() {
    let (mut effects, state) = fixture();
    state
        .lock()
        .expect("fixture state")
        .mutation_profiles
        .push_back(Some(profile("auth0|subject", true)));

    let output = settle(set_leaderboard_profile_hidden(
        "auth0|subject",
        true,
        &mut effects,
    ))
    .expect("already hidden");

    assert!(output.hidden);
    assert_eq!(
        state.lock().expect("fixture state").calls,
        vec![
            Call::Transport(AdminLeaderboardSqlTransportKind::Mutation),
            Call::Begin,
            Call::Savepoint(ADMIN_LEADERBOARD_PROFILE_SAVEPOINT_SQL),
            Call::ProfileMutationRead(
                ADMIN_LEADERBOARD_PROFILE_SELECT_SQL,
                String::from("auth0|subject"),
            ),
            Call::Commit,
        ]
    );
}

/// Prove exact installed defaults precede a dirty update in one transaction.
#[test]
fn missing_profile_inserts_exact_defaults_and_updates_in_one_transaction() {
    let (mut effects, state) = fixture();
    {
        let mut locked = state.lock().expect("fixture state");
        locked.mutation_profiles.push_back(None);
        locked.inserted_profile = Some(profile("auth0|new", false));
    }

    let output = settle(set_leaderboard_profile_hidden(
        "auth0|new",
        true,
        &mut effects,
    ))
    .expect("created hidden profile");

    assert!(output.hidden);
    assert_eq!(
        state.lock().expect("fixture state").calls,
        vec![
            Call::Transport(AdminLeaderboardSqlTransportKind::Mutation),
            Call::Begin,
            Call::Savepoint(ADMIN_LEADERBOARD_PROFILE_SAVEPOINT_SQL),
            Call::ProfileMutationRead(
                ADMIN_LEADERBOARD_PROFILE_SELECT_SQL,
                String::from("auth0|new"),
            ),
            Call::Clock,
            Call::ProfileInsert(
                ADMIN_LEADERBOARD_PROFILE_INSERT_SQL,
                AdminLeaderboardProfileInsertBind {
                    subject: String::from("auth0|new"),
                    created_updated_at_millis: 1_800_000_000_123,
                },
            ),
            Call::Clock,
            Call::ProfileUpdate(
                ADMIN_LEADERBOARD_PROFILE_UPDATE_SQL,
                AdminLeaderboardProfileUpdateBind {
                    opted_out: true,
                    subject: String::from("auth0|new"),
                    updated_at_millis: 1_800_000_000_123,
                },
            ),
            Call::Commit,
        ]
    );
}

/// Prove an insert conflict rereads inside the retained outer transaction.
#[test]
fn create_conflict_rereads_inside_outer_transaction() {
    let (mut effects, state) = fixture();
    {
        let mut locked = state.lock().expect("fixture state");
        locked.mutation_profiles.push_back(None);
        locked
            .mutation_profiles
            .push_back(Some(profile("auth0|race", true)));
    }

    let output = settle(set_leaderboard_profile_hidden(
        "auth0|race",
        true,
        &mut effects,
    ))
    .expect("conflict reread");

    assert!(output.hidden);
    assert_eq!(
        state.lock().expect("fixture state").calls,
        vec![
            Call::Transport(AdminLeaderboardSqlTransportKind::Mutation),
            Call::Begin,
            Call::Savepoint(ADMIN_LEADERBOARD_PROFILE_SAVEPOINT_SQL),
            Call::ProfileMutationRead(
                ADMIN_LEADERBOARD_PROFILE_SELECT_SQL,
                String::from("auth0|race"),
            ),
            Call::Clock,
            Call::ProfileInsert(
                ADMIN_LEADERBOARD_PROFILE_INSERT_SQL,
                AdminLeaderboardProfileInsertBind {
                    subject: String::from("auth0|race"),
                    created_updated_at_millis: 1_800_000_000_123,
                },
            ),
            Call::ProfileMutationRead(
                ADMIN_LEADERBOARD_PROFILE_SELECT_SQL,
                String::from("auth0|race"),
            ),
            Call::Commit,
        ]
    );
}

/// Prove reset deletion order and rollback on the second mutation failure.
#[test]
fn reset_preserves_delete_order_and_rolls_back_second_failure() {
    let (mut effects, state) = fixture();
    {
        let mut locked = state.lock().expect("fixture state");
        locked.delete_results.push_back(Ok(4.0));
        locked
            .delete_results
            .push_back(Err("presence delete failed"));
    }

    let error = settle(reset_leaderboard_profile("auth0|subject", &mut effects))
        .expect_err("presence delete must fail");

    assert_eq!(
        error,
        AdminLeaderboardSqlError::Mutation {
            kind: AdminLeaderboardSqlMutationKind::DeleteSubjectPresences,
            source: "presence delete failed",
        }
    );
    assert_eq!(
        state.lock().expect("fixture state").calls,
        vec![
            Call::Transport(AdminLeaderboardSqlTransportKind::Mutation),
            Call::Begin,
            Call::Delete(
                ADMIN_LEADERBOARD_CHECKINS_DELETE_SUBJECT_SQL,
                AdminLeaderboardSqlBind::Text(String::from("auth0|subject")),
            ),
            Call::Delete(
                ADMIN_LEADERBOARD_PRESENCES_DELETE_SUBJECT_SQL,
                AdminLeaderboardSqlBind::Text(String::from("auth0|subject")),
            ),
            Call::Rollback,
        ]
    );
}

/// Prove repeat-safe ID deletion and the nonempty rebuild bind.
#[test]
fn delete_is_repeat_safe_and_rebuild_binds_nonempty_subject() {
    let (mut effects, state) = fixture();
    let deleted = settle(delete_leaderboard_checkin("17", &mut effects)).expect("delete");
    assert!(!deleted.deleted);
    settle(rebuild_leaderboard_aggregates(&effects)).expect("rebuild verification");

    assert_eq!(
        state.lock().expect("fixture state").calls,
        vec![
            Call::Transport(AdminLeaderboardSqlTransportKind::Mutation),
            Call::Begin,
            Call::Delete(
                ADMIN_LEADERBOARD_CHECKIN_DELETE_ID_SQL,
                AdminLeaderboardSqlBind::Text(String::from("17")),
            ),
            Call::Commit,
            Call::Transport(AdminLeaderboardSqlTransportKind::Read(
                AdminLeaderboardSqlReadKind::RebuildCount,
            )),
            Call::Issue,
            Call::CountRead(
                ADMIN_LEADERBOARD_NONEMPTY_COUNT_SQL,
                Some(AdminLeaderboardSqlBind::Text(String::new())),
            ),
        ]
    );
}

/// Prove invalid projections cannot allocate a transport or issue a task.
#[test]
fn noncanonical_projections_are_rejected_before_transport_allocation() {
    let (effects, state) = fixture();
    let checkin_error = settle(effects.find_checkins(AdminLeaderboardCheckinsQuery {
        attributes: [
            AdminLeaderboardCheckinAttribute::EntityId,
            AdminLeaderboardCheckinAttribute::Id,
            AdminLeaderboardCheckinAttribute::Kind,
            AdminLeaderboardCheckinAttribute::OccurredAt,
            AdminLeaderboardCheckinAttribute::SailingId,
        ],
        limit: 50.0,
        offset: 0.0,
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
        subject: "auth0|subject",
    }))
    .expect_err("noncanonical checkins");
    let presence_error = settle(
        effects.find_terminal_presences(AdminLeaderboardPresencesQuery {
            attributes: [
                AdminLeaderboardPresenceAttribute::TerminalId,
                AdminLeaderboardPresenceAttribute::LastCreditedAt,
                AdminLeaderboardPresenceAttribute::ExitedAt,
            ],
            order: [(
                AdminLeaderboardPresenceOrderField::TerminalId,
                AdminLeaderboardOrderDirection::Descending,
            )],
            subject: "auth0|subject",
        }),
    )
    .expect_err("noncanonical presences");

    assert_eq!(checkin_error, AdminLeaderboardSqlError::NoncanonicalRequest);
    assert_eq!(
        presence_error,
        AdminLeaderboardSqlError::NoncanonicalRequest
    );
    assert!(state.lock().expect("fixture state").calls.is_empty());
}

/// Emit complete prepared statements and logical binds for the external oracle.
#[test]
fn candidate_protocol_prints_complete_statements_for_oracle_comparison() {
    let statements = [
        ("profile_by_pk", ADMIN_LEADERBOARD_PROFILE_BY_PK_SQL),
        ("subject_count", ADMIN_LEADERBOARD_CHECKIN_COUNT_SUBJECT_SQL),
        ("checkins", ADMIN_LEADERBOARD_CHECKINS_SQL),
        ("presences", ADMIN_LEADERBOARD_PRESENCES_SQL),
        ("kind_count", ADMIN_LEADERBOARD_CHECKIN_COUNT_KIND_SQL),
        ("participant_count", ADMIN_LEADERBOARD_PARTICIPANT_COUNT_SQL),
        ("opted_out_count", ADMIN_LEADERBOARD_OPTED_OUT_COUNT_SQL),
        ("nonempty_count", ADMIN_LEADERBOARD_NONEMPTY_COUNT_SQL),
        ("profile_savepoint", ADMIN_LEADERBOARD_PROFILE_SAVEPOINT_SQL),
        ("profile_select", ADMIN_LEADERBOARD_PROFILE_SELECT_SQL),
        ("profile_insert", ADMIN_LEADERBOARD_PROFILE_INSERT_SQL),
        ("profile_update", ADMIN_LEADERBOARD_PROFILE_UPDATE_SQL),
        (
            "checkins_delete_subject",
            ADMIN_LEADERBOARD_CHECKINS_DELETE_SUBJECT_SQL,
        ),
        (
            "presences_delete_subject",
            ADMIN_LEADERBOARD_PRESENCES_DELETE_SUBJECT_SQL,
        ),
        ("checkin_delete_id", ADMIN_LEADERBOARD_CHECKIN_DELETE_ID_SQL),
    ];
    // emit the exact candidate protocol for the isolated checker
    for (label, sql) in statements {
        println!("CANDIDATE_SQL\t{label}\t{sql}");
    }
    let binds = [
        ("profile_by_pk", r#"["auth0|subject"]"#),
        ("subject_count", r#"["auth0|subject"]"#),
        ("checkins", r#"["auth0|subject",100,0]"#),
        ("presences", r#"["auth0|subject"]"#),
        ("kind_count_terminal", r#"["terminal"]"#),
        ("kind_count_vessel", r#"["vessel"]"#),
        ("participant_count", "[]"),
        ("opted_out_count", "[true]"),
        ("nonempty_count", r#"[""]"#),
        ("profile_savepoint", "[]"),
        ("profile_select", r#"["auth0|subject"]"#),
        (
            "profile_insert",
            r#"["auth0|subject","MODEL_TIMESTAMP_MILLIS"]"#,
        ),
        (
            "profile_update",
            r#"[true,"MODEL_TIMESTAMP_MILLIS","auth0|subject"]"#,
        ),
        ("checkins_delete_subject", r#"["auth0|subject"]"#),
        ("presences_delete_subject", r#"["auth0|subject"]"#),
        ("checkin_delete_id", r#"["17"]"#),
    ];
    // emit the exact logical bind order for literal-to-prepared normalization
    for (label, values) in binds {
        println!("CANDIDATE_BIND\t{label}\t{values}");
    }
}
