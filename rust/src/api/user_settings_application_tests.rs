//! Inert request-scoped application bridge and retained write custody tests.

use super::*;
use crate::{
    api::{
        ticket_lookup_ids::TicketLookupUrl,
        user_read::UserSettingsReadDefaults,
        user_update::{UserUpdateJson, UserUpdateSettingsDefaults},
    },
    jobs::alert_metadata_normalization::{
        AlertMetadataJsonObject, AlertMetadataJsonValue, stringify_app_metadata,
    },
    persistence::{
        keyed_find_or_create::KeyedReadScope,
        user_settings_sql::{
            USER_SETTINGS_CREATE_SQL, USER_SETTINGS_SELECT_SQL, UserSettingsCreateBind,
            UserSettingsSqlBind, UserSettingsSqlTimestamp, UserSettingsUpdateStatement,
        },
        user_ticket_cache_sql::{
            USER_TICKET_PRUNE_EMPTY_SQL, USER_TICKET_PRUNE_SQL, UserTicketBind, UserTicketSqlRow,
        },
    },
};
use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::pin,
};

const SUBJECT: &str = "fixture-subject";
const OTHER_SUBJECT: &str = "foreign-subject";
type Task = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// construct one ordered metadata object.
fn metadata(entries: Vec<(&str, AlertMetadataJsonValue)>) -> AlertMetadataJsonObject {
    AlertMetadataJsonObject::new(
        entries
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

/// construct one ordered string-array value.
fn strings(values: &[&str]) -> AlertMetadataJsonValue {
    AlertMetadataJsonValue::Array(
        values
            .iter()
            .map(|value| AlertMetadataJsonValue::String((*value).to_owned()))
            .collect(),
    )
}

/// construct one exact settings row.
fn settings_row(app_metadata: AlertMetadataJsonObject) -> UserSettingsSqlRow {
    UserSettingsSqlRow {
        app_metadata,
        favorite_route_ids: vec!["Z".to_owned(), "a".to_owned(), "Z".to_owned()],
        subject: SUBJECT.to_owned(),
        created_at: UserSettingsSqlTimestamp { unix_micros: 1 },
        updated_at: UserSettingsSqlTimestamp { unix_micros: 1 },
    }
}

#[derive(Default)]
struct FixtureState {
    trace: Vec<String>,
    settings_transports: usize,
    ticket_transports: usize,
    missing: bool,
    row: Option<UserSettingsSqlRow>,
    settings_error: bool,
    supporter_error: bool,
    supporter_missing: bool,
    supporter_transports: usize,
}

#[derive(Clone)]
struct FixtureOwner {
    state: Arc<Mutex<FixtureState>>,
    tasks: Arc<Mutex<VecDeque<Task>>>,
    route_groups: Arc<Vec<Vec<String>>>,
}

impl FixtureOwner {
    /// create one owner around a closed synthetic row.
    fn new(row: UserSettingsSqlRow) -> Self {
        Self {
            state: Arc::new(Mutex::new(FixtureState {
                row: Some(row),
                ..FixtureState::default()
            })),
            tasks: Arc::new(Mutex::new(VecDeque::new())),
            route_groups: Arc::new(vec![vec!["5".to_owned(), "14".to_owned()]]),
        }
    }

    /// poll one retained task outside the scheduler lock.
    fn tick(&self) {
        let mut task = self
            .tasks
            .lock()
            .expect("fixture task queue poisoned")
            .pop_front()
            .expect("retained user settings task");
        // pending work returns to retained runtime custody
        if task
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
        {
            self.tasks
                .lock()
                .expect("fixture task queue poisoned")
                .push_back(task);
        }
    }

    /// drain every admitted task through its terminal.
    fn drain(&self) {
        // the fixture tasks settle in a bounded number of immediate polls
        for _ in 0..32 {
            // stop only after runtime custody is empty
            if self
                .tasks
                .lock()
                .expect("fixture task queue poisoned")
                .is_empty()
            {
                return;
            }
            self.tick();
        }
        panic!("retained user settings tasks did not settle");
    }

    /// settle one response observer while driving retained tasks separately.
    fn settle<T>(&self, future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        // bounded fixture operations issue at most one task per observer poll
        for _ in 0..64 {
            if let Poll::Ready(result) = future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
            {
                return result;
            }
            self.tick();
        }
        panic!("user settings observer did not settle");
    }

    /// return the exact recorded source effect order.
    fn trace(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("fixture state poisoned")
            .trace
            .clone()
    }
}

struct SettingsTransport {
    id: usize,
    state: Arc<Mutex<FixtureState>>,
}

impl UserSettingsSqlTransport for SettingsTransport {
    type Error = &'static str;
    type Transaction = u8;

    /// begin the held find-or-create transaction.
    fn begin_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.state
            .lock()
            .expect("fixture state poisoned")
            .trace
            .push(format!("settings-begin:{}", self.id));
        ready(Ok(7))
    }

    /// return the one scoped row or the scripted initial absence.
    fn select_user_settings<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<UserSettingsSqlRow>, Self::Error>> + Send + 'a {
        assert_eq!(sql, USER_SETTINGS_SELECT_SQL);
        assert_eq!(subject, SUBJECT);
        let mut state = self.state.lock().expect("fixture state poisoned");
        let (label, inside) = match scope {
            KeyedReadScope::Inside(transaction) => {
                assert_eq!(*transaction, 7);
                ("settings-select", true)
            }
            KeyedReadScope::Outside => ("settings-reread", false),
        };
        state.trace.push(format!("{label}:{}", self.id));
        // expose one absence only inside the initial transaction
        let result = if state.missing && inside {
            None
        } else {
            state.row.clone()
        };
        ready(Ok(result))
    }

    /// sample one fixed creation clock only on the missing path.
    fn sample_create_timestamp(&mut self) -> UserSettingsSqlTimestamp {
        UserSettingsSqlTimestamp { unix_micros: 2 }
    }

    /// insert the fixed empty source defaults and return the scripted row.
    fn insert_user_settings<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: UserSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<UserSettingsSqlRow>, Self::Error>> + Send + 'a {
        assert_eq!(*transaction, 7);
        assert_eq!(sql, USER_SETTINGS_CREATE_SQL);
        assert!(bind.app_metadata.entries().is_empty());
        assert!(bind.favorite_route_ids.is_empty());
        assert_eq!(bind.subject, SUBJECT);
        let mut state = self.state.lock().expect("fixture state poisoned");
        state.trace.push(format!("settings-insert:{}", self.id));
        ready(Ok(state.row.clone()))
    }

    /// commit the find-or-create transaction before retaining the driver.
    fn commit_user_settings(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(transaction, 7);
        self.state
            .lock()
            .expect("fixture state poisoned")
            .trace
            .push(format!("settings-commit:{}", self.id));
        ready(Ok(()))
    }

    /// sample one fixed managed update clock.
    fn sample_update_timestamp(&mut self) -> UserSettingsSqlTimestamp {
        UserSettingsSqlTimestamp { unix_micros: 3 }
    }

    /// capture the exact retained-driver update and typed binds.
    fn execute_user_settings_update<'a>(
        &'a mut self,
        statement: &'a UserSettingsUpdateStatement<'a>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        let mut state = self.state.lock().expect("fixture state poisoned");
        let metadata = statement.binds.iter().find_map(|bind| match bind {
            UserSettingsSqlBind::AppMetadata(value) => {
                Some(stringify_app_metadata(value).expect("finite fixture metadata"))
            }
            _ => None,
        });
        state.trace.push(format!(
            "settings-update:{}:{}:{}",
            self.id,
            statement.sql,
            metadata.as_deref().unwrap_or("favorites-only")
        ));
        // inject one transport failure after capturing the issued statement
        ready(if state.settings_error {
            Err("settings-update")
        } else {
            Ok(())
        })
    }
}

struct TicketTransport {
    state: Arc<Mutex<FixtureState>>,
}

impl UserTicketCacheSqlTransport for TicketTransport {
    type Error = &'static str;

    /// ticket pruning never samples a clock.
    fn now_millis(&mut self) -> i64 {
        panic!("ticket prune sampled a clock")
    }

    /// ticket pruning never performs a cache read.
    fn select<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        ready(Err("unexpected ticket read"))
    }

    /// capture the exact subject-scoped prune statement and IDs.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        let label = match (sql, binds) {
            (USER_TICKET_PRUNE_EMPTY_SQL, [UserTicketBind::Text(subject)]) => {
                assert_eq!(*subject, SUBJECT);
                "ticket-prune-empty".to_owned()
            }
            (
                USER_TICKET_PRUNE_SQL,
                [
                    UserTicketBind::Text(subject),
                    UserTicketBind::TextArray(ids),
                ],
            ) => {
                assert_eq!(*subject, SUBJECT);
                format!("ticket-prune:{}", ids.join("|"))
            }
            _ => panic!("unexpected ticket prune"),
        };
        self.state
            .lock()
            .expect("fixture state poisoned")
            .trace
            .push(label);
        ready(Ok(()))
    }
}

impl TicketLookupUrlParser for FixtureOwner {
    /// leave decoded synthetic IDs on the canonical fallback path.
    fn parse_ticket_lookup_url(&self, input: &str) -> Option<TicketLookupUrl> {
        self.state
            .lock()
            .expect("fixture state poisoned")
            .trace
            .push(format!("ticket-parse:{input}"));
        None
    }
}

use crate::contract::generated_supporter::SupporterAccessState;
use crate::persistence::supporter_runtime_read::{
    ALLOWLIST_SQL, AUTHORITY_POLICY_ID, AuthorityJson, AuthorityPolicy, CUSTOMER_SQL, POLICY_SQL,
    RuntimeCustomer, RuntimeEntitlement, RuntimeSubscription, SANDBOX_ALLOWLIST, ScopedRead,
};

struct SupporterTransport {
    state: Arc<Mutex<FixtureState>>,
    policy_reads: i64,
}

impl SupporterRuntimeRead for SupporterTransport {
    type Error = &'static str;

    /// retain the exact authenticated subject and the actual customer SQL.
    fn customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send + 'a {
        assert_eq!(sql, CUSTOMER_SQL);
        assert_eq!(subject, SUBJECT);
        let mut state = self.state.lock().expect("fixture state poisoned");
        state.trace.push("supporter".to_owned());
        // script the driver failure or a genuinely unmapped account
        ready(if state.supporter_error {
            Err("supporter")
        } else {
            Ok((!state.supporter_missing).then(|| RuntimeCustomer {
                id: "fixture-customer".into(),
                ads_enabled: true,
                generation: 2,
            }))
        })
    }

    /// return separately sampled authority generations, retaining scope order.
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        assert_eq!((sql, id), (POLICY_SQL, AUTHORITY_POLICY_ID));
        self.policy_reads += 1;
        self.state
            .lock()
            .unwrap()
            .trace
            .push("supporter-policy".into());
        ready(Ok(Some(AuthorityPolicy {
            generation: self.policy_reads + 2,
            authority_set: AuthorityJson::Array(vec![AuthorityJson::Object(vec![
                (
                    "environment".into(),
                    AuthorityJson::String("production".into()),
                ),
                (
                    "providerProjectKey".into(),
                    AuthorityJson::String("project".into()),
                ),
                ("runtimeAuthorized".into(), AuthorityJson::Boolean(true)),
            ])]),
        })))
    }

    /// sample the source switch without granting sandbox scope.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .trace
            .push("supporter-switch".into());
        None
    }

    /// use the account-specific allowlist query after the source switch.
    fn sandbox_allowlist<'a>(
        &'a mut self,
        sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a {
        assert_eq!(
            (sql, name, subject),
            (ALLOWLIST_SQL, SANDBOX_ALLOWLIST, SUBJECT)
        );
        self.state
            .lock()
            .unwrap()
            .trace
            .push("supporter-allowlist".into());
        ready(Ok(false))
    }

    /// the fixture policy is already a decoded array.
    fn parse_serialized_authority(&mut self, _: &str) -> Option<AuthorityJson> {
        panic!("unexpected serialized policy")
    }

    /// sample the actual projection clock before its fresh authority read.
    fn now_millis(&mut self) -> i64 {
        self.state
            .lock()
            .unwrap()
            .trace
            .push("supporter-clock".into());
        0
    }

    /// assert the actual source prepared scope and entitlement discriminator.
    fn entitlements(
        &mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send {
        assert_eq!(
            query.values,
            [
                "production",
                "project",
                "fixture-customer",
                "ferry_fyi_supporter"
            ]
        );
        assert!(
            query
                .sql
                .contains(r#""SupporterEntitlement"."entitlementIdentifier" = $4"#)
        );
        self.state
            .lock()
            .unwrap()
            .trace
            .push("supporter-entitlements".into());
        ready(Ok(vec![RuntimeEntitlement {
            access_state: SupporterAccessState::Active,
            active_until_millis: Some(1798675200000),
            lifecycle_state: SupporterLifecycleState::Grace,
        }]))
    }

    /// require the separate source subscription read even for the compact summary.
    fn subscriptions(
        &mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send {
        assert_eq!(query.values, ["production", "project", "fixture-customer"]);
        assert!(
            query
                .sql
                .contains(r#""SupporterSubscription"."customerId" = $3"#)
        );
        self.state
            .lock()
            .unwrap()
            .trace
            .push("supporter-subscriptions".into());
        ready(Ok(vec![]))
    }
}

impl UserSettingsApplicationOwner for FixtureOwner {
    type SettingsTransport = SettingsTransport;
    type TicketTransport = TicketTransport;
    type SupporterTransport = SupporterTransport;

    /// create one uniquely identified request settings driver.
    fn settings_transport(&self) -> Self::SettingsTransport {
        let id = {
            let mut state = self.state.lock().expect("fixture state poisoned");
            state.settings_transports += 1;
            state.settings_transports
        };
        SettingsTransport {
            id,
            state: Arc::clone(&self.state),
        }
    }

    /// create one account-scoped ticket prune driver.
    fn ticket_transport(&self) -> Self::TicketTransport {
        self.state
            .lock()
            .expect("fixture state poisoned")
            .ticket_transports += 1;
        TicketTransport {
            state: Arc::clone(&self.state),
        }
    }

    /// borrow the one held canonical route group.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.route_groups
    }

    /// reproduce the held locale order for the fixture route IDs.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        let rank = |value| match value {
            "a" => 0,
            "Z" => 1,
            _ => 2,
        };
        rank(left).cmp(&rank(right)).then_with(|| left.cmp(right))
    }

    /// create a fresh driver for the actual compact source read.
    fn supporter_transport(&self) -> SupporterTransport {
        self.state
            .lock()
            .expect("fixture state poisoned")
            .supporter_transports += 1;
        SupporterTransport {
            state: Arc::clone(&self.state),
            policy_reads: 0,
        }
    }

    /// retain each application task independently of its response observer.
    fn spawn_user_settings_task(&self, task: Task) {
        self.tasks
            .lock()
            .expect("fixture task queue poisoned")
            .push_back(task);
    }
}

/// build one ordered update metadata object.
fn update_object(fields: Vec<(&str, UserUpdateJson)>) -> UserUpdateJson {
    UserUpdateJson::Object(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

#[test]
fn read_reuses_one_driver_for_migration_then_supporter() {
    let owner = FixtureOwner::new(settings_row(metadata(vec![
        ("unknown", AlertMetadataJsonValue::Bool(true)),
        ("tickets", strings(&["saved"])),
    ])));
    let application = UserSettingsApplication::new(owner.clone());
    let projection = owner
        .settle(UserReadEffects::read_settings(
            &application,
            UserSettingsReadRequest {
                defaults: UserSettingsReadDefaults::default(),
                subject: SUBJECT,
            },
        ))
        .expect("read projection");
    assert!(projection.app_metadata_changed);
    assert_eq!(
        projection.normalized_app_metadata.known().tickets,
        Some(vec!["saved".into()])
    );
    owner
        .settle(UserReadEffects::update_app_metadata(
            &application,
            SUBJECT,
            &projection.normalized_app_metadata,
        ))
        .expect("migration write");
    let supporter = owner
        .settle(UserReadEffects::supporter_summary(&application, SUBJECT))
        .expect("supporter summary");
    assert_eq!(
        supporter.lifecycle_state,
        user_read::SupporterLifecycleState::Grace
    );
    let state = owner.state.lock().expect("fixture state poisoned");
    assert_eq!(state.settings_transports, 1);
    assert_eq!(
        state
            .trace
            .iter()
            .filter(|value| value.starts_with("settings-select:"))
            .count(),
        1
    );
    assert!(
        state
            .trace
            .iter()
            .any(|value| value.starts_with("settings-update:1:"))
    );
    assert_eq!(state.supporter_transports, 1);
    assert_eq!(supporter.revision, "v1:2:3");
    assert_eq!(
        supporter.active_until.as_deref(),
        Some("2026-12-31T00:00:00.000Z")
    );
    assert!(supporter.active && supporter.ads_enabled && supporter.resolved);
    assert!(state.trace.ends_with(&[
        "supporter".into(),
        "supporter-policy".into(),
        "supporter-switch".into(),
        "supporter-allowlist".into(),
        "supporter-clock".into(),
        "supporter-policy".into(),
        "supporter-switch".into(),
        "supporter-allowlist".into(),
        "supporter-entitlements".into(),
        "supporter-subscriptions".into(),
    ]));
}

#[test]
fn update_reuses_row_then_prunes_canonical_ticket_ids() {
    let owner = FixtureOwner::new(settings_row(metadata(vec![
        ("tickets", strings(&["old"])),
        (
            "fcmToken",
            AlertMetadataJsonValue::String("old-token".to_owned()),
        ),
    ])));
    let application = UserSettingsApplication::new(owner.clone());
    let loaded = owner
        .settle(UserUpdateEffects::find_or_create_settings(
            &application,
            UserUpdateSettingsRequest {
                defaults: UserUpdateSettingsDefaults::default(),
                subject: SUBJECT,
            },
        ))
        .expect("update settings load");
    assert_eq!(loaded.subject, SUBJECT);
    let normalized = UserUpdateEffects::normalize_app_metadata(
        &application,
        &update_object(vec![(
            "tickets",
            UserUpdateJson::Array(vec![UserUpdateJson::String("qr:ticket%2D1".to_owned())]),
        )]),
    )
    .expect("normalized update");
    owner
        .settle(UserUpdateEffects::update_settings(
            &application,
            SUBJECT,
            &normalized,
            Some(&["Z".to_owned(), "a".to_owned()]),
        ))
        .expect("settings update");
    let lookup_ids = normalized
        .known()
        .tickets
        .as_ref()
        .expect("submitted tickets")
        .iter()
        .map(|ticket| UserUpdateEffects::saved_ticket_lookup_id(&application, ticket))
        .collect::<Vec<_>>();
    assert_eq!(lookup_ids, ["ticket-1"]);
    owner
        .settle(UserUpdateEffects::delete_unsaved_user_tickets(
            &application,
            SUBJECT,
            &lookup_ids,
        ))
        .expect("ticket prune");
    let supporter = owner
        .settle(UserUpdateEffects::supporter_summary(&application, SUBJECT))
        .expect("supporter summary");
    assert_eq!(
        supporter.lifecycle_state,
        user_update::SupporterLifecycleState::Grace
    );
    let trace = owner.trace();
    let update = trace
        .iter()
        .position(|value| value.starts_with("settings-update:1:"))
        .expect("settings update trace");
    let prune = trace
        .iter()
        .position(|value| value == "ticket-prune:ticket-1")
        .expect("ticket prune trace");
    let supporter = trace
        .iter()
        .position(|value| value == "supporter")
        .expect("supporter trace");
    assert!(update < prune && prune < supporter);
    assert_eq!(
        owner
            .state
            .lock()
            .expect("fixture state poisoned")
            .settings_transports,
        1
    );
}

#[test]
fn dropped_observers_do_not_cancel_create_update_or_prune() {
    let owner = FixtureOwner::new(settings_row(AlertMetadataJsonObject::default()));
    owner.state.lock().expect("fixture state poisoned").missing = true;
    let application = UserSettingsApplication::new(owner.clone());
    let create = UserReadEffects::read_settings(
        &application,
        UserSettingsReadRequest {
            defaults: UserSettingsReadDefaults::default(),
            subject: SUBJECT,
        },
    );
    drop(create);
    owner.drain();
    assert!(
        owner
            .trace()
            .iter()
            .any(|value| value == "settings-insert:1")
    );

    let normalized = UserUpdateEffects::normalize_app_metadata(
        &application,
        &update_object(vec![("tickets", UserUpdateJson::Array(Vec::new()))]),
    )
    .expect("normalized empty tickets");
    let update = UserUpdateEffects::update_settings(&application, SUBJECT, &normalized, None);
    drop(update);
    owner.drain();
    assert!(
        owner
            .trace()
            .iter()
            .any(|value| value.starts_with("settings-update:1:"))
    );

    let prune = UserUpdateEffects::delete_unsaved_user_tickets(&application, SUBJECT, &[]);
    drop(prune);
    owner.drain();
    assert!(
        owner
            .trace()
            .iter()
            .any(|value| value == "ticket-prune-empty")
    );
}

#[test]
fn subject_mismatch_fails_without_losing_the_loaded_session() {
    let owner = FixtureOwner::new(settings_row(metadata(vec![(
        "tickets",
        strings(&["saved"]),
    )])));
    let application = UserSettingsApplication::new(owner.clone());
    let loaded = owner
        .settle(UserUpdateEffects::find_or_create_settings(
            &application,
            UserUpdateSettingsRequest {
                defaults: UserUpdateSettingsDefaults::default(),
                subject: SUBJECT,
            },
        ))
        .expect("settings load");
    let mismatch = owner
        .settle(UserUpdateEffects::update_settings(
            &application,
            OTHER_SUBJECT,
            &loaded.app_metadata,
            None,
        ))
        .expect_err("cross-subject save must fail");
    assert!(matches!(
        mismatch,
        UserSettingsApplicationError::Session(UserSettingsSessionError::SubjectMismatch)
    ));
    owner
        .settle(UserUpdateEffects::update_settings(
            &application,
            SUBJECT,
            &loaded.app_metadata,
            Some(&["a".to_owned()]),
        ))
        .expect("same-subject save remains usable");
    assert!(
        owner
            .trace()
            .iter()
            .any(|value| value.contains("favorites-only"))
    );
}

#[test]
fn secondary_effects_reject_another_subject_before_opening_ports() {
    let owner = FixtureOwner::new(settings_row(metadata(vec![(
        "tickets",
        strings(&["saved"]),
    )])));
    let application = UserSettingsApplication::new(owner.clone());
    owner
        .settle(UserUpdateEffects::find_or_create_settings(
            &application,
            UserUpdateSettingsRequest {
                defaults: UserUpdateSettingsDefaults::default(),
                subject: SUBJECT,
            },
        ))
        .expect("settings load");
    let prune = owner
        .settle(UserUpdateEffects::delete_unsaved_user_tickets(
            &application,
            OTHER_SUBJECT,
            &[],
        ))
        .expect_err("cross-subject prune must fail");
    assert!(matches!(
        prune,
        UserSettingsApplicationError::Session(UserSettingsSessionError::SubjectMismatch)
    ));
    let supporter = owner
        .settle(UserUpdateEffects::supporter_summary(
            &application,
            OTHER_SUBJECT,
        ))
        .expect_err("cross-subject supporter read must fail");
    assert!(matches!(
        supporter,
        UserSettingsApplicationError::Session(UserSettingsSessionError::SubjectMismatch)
    ));
    let state = owner.state.lock().expect("fixture state poisoned");
    assert_eq!(state.ticket_transports, 0);
    assert_eq!(state.supporter_transports, 0);
    assert!(!state.trace.iter().any(|value| value == "supporter"));
}

#[test]
fn failed_settings_write_retires_the_session_without_replay() {
    let owner = FixtureOwner::new(settings_row(metadata(vec![(
        "tickets",
        strings(&["saved"]),
    )])));
    let application = UserSettingsApplication::new(owner.clone());
    let loaded = owner
        .settle(UserUpdateEffects::find_or_create_settings(
            &application,
            UserUpdateSettingsRequest {
                defaults: UserUpdateSettingsDefaults::default(),
                subject: SUBJECT,
            },
        ))
        .expect("settings load");
    owner
        .state
        .lock()
        .expect("fixture state poisoned")
        .settings_error = true;
    let first = owner
        .settle(UserUpdateEffects::update_settings(
            &application,
            SUBJECT,
            &loaded.app_metadata,
            Some(&["a".to_owned()]),
        ))
        .expect_err("scripted driver failure");
    assert!(matches!(
        first,
        UserSettingsApplicationError::Settings(UserSettingsSqlError::Update("settings-update"))
    ));
    owner
        .state
        .lock()
        .expect("fixture state poisoned")
        .settings_error = false;
    let second = owner
        .settle(UserUpdateEffects::update_settings(
            &application,
            SUBJECT,
            &loaded.app_metadata,
            Some(&["a".to_owned()]),
        ))
        .expect_err("retired session must not replay");
    assert!(matches!(
        second,
        UserSettingsApplicationError::Session(UserSettingsSessionError::NotLoaded)
    ));
    assert_eq!(
        owner
            .trace()
            .iter()
            .filter(|value| value.starts_with("settings-update:1:"))
            .count(),
        1
    );
}

/// exercise the actual unmapped projection and typed storage failure without an allocation.
#[test]
fn supporter_unmapped_read_and_customer_failure_preserve_source_order() {
    let owner = FixtureOwner::new(settings_row(metadata(vec![])));
    let application = UserSettingsApplication::new(owner.clone());
    owner
        .settle(UserReadEffects::read_settings(
            &application,
            UserSettingsReadRequest {
                defaults: UserSettingsReadDefaults::default(),
                subject: SUBJECT,
            },
        ))
        .expect("read settings");
    {
        let mut state = owner.state.lock().unwrap();
        state.supporter_missing = true;
        state.trace.clear();
    }
    let summary = owner
        .settle(UserReadEffects::supporter_summary(&application, SUBJECT))
        .expect("unmapped summary");
    assert!(!summary.active && !summary.ads_enabled && summary.resolved);
    assert_eq!(
        summary.lifecycle_state,
        user_read::SupporterLifecycleState::None
    );
    assert_eq!(summary.revision, "v1:0:3");
    assert_eq!(summary.active_until, None);
    assert_eq!(
        owner.trace(),
        [
            "supporter",
            "supporter-policy",
            "supporter-switch",
            "supporter-allowlist"
        ]
    );
    {
        let mut state = owner.state.lock().unwrap();
        state.supporter_error = true;
        state.trace.clear();
    }
    let error = owner
        .settle(UserReadEffects::supporter_summary(&application, SUBJECT))
        .expect_err("storage failure");
    assert!(matches!(
        error,
        UserSettingsApplicationError::Supporter(SupporterRuntimeReadError::Customer("supporter"))
    ));
    assert_eq!(owner.trace(), ["supporter"]);
    assert_eq!(owner.state.lock().unwrap().supporter_transports, 2);
}
