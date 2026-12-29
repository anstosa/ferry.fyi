//! Direct owner support lookup tests with inert identity and SQL ports.

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/application_owner.rs"]
pub mod application_owner;
#[path = "../contract/generated_alert_subscriptions.rs"]
pub mod generated_alert_subscriptions;

pub mod http {
    pub use crate::application_auth;
    pub use crate::application_owner;
}

pub mod contract {
    pub use crate::generated_alert_subscriptions;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

#[path = "../jobs/alert_metadata_normalization.rs"]
pub mod alert_metadata_normalization;
#[path = "../jobs/alert_subscription_rules.rs"]
pub mod alert_subscription_rules;

pub mod jobs {
    pub use crate::alert_metadata_normalization;
    pub use crate::alert_subscription_rules;
}

#[path = "../persistence/admin_user_support_sql.rs"]
pub mod admin_user_support_sql;

pub mod persistence {
    pub use crate::admin_user_support_sql;
}

pub mod admin_user_support;

use admin_user_support::{
    AdminUserSupportApiEnvelope, AdminUserSupportErrorBody, AdminUserSupportIdentity,
    AdminUserSupportIdentityEffects, AdminUserSupportProfile, AdminUserSupportPublicFailure,
    AdminUserSupportQuery, AdminUserSupportQueryValue, AdminUserSupportResponseBody,
    handle_get_admin_user_support, handle_get_admin_user_support_with_status,
};
use admin_user_support_sql::{
    ADMIN_USER_SUPPORT_PRESENCE_SQL, ADMIN_USER_SUPPORT_PROFILE_SQL,
    ADMIN_USER_SUPPORT_SETTINGS_SQL, ADMIN_USER_SUPPORT_TERMINAL_SQL, ADMIN_USER_SUPPORT_TOTAL_SQL,
    ADMIN_USER_SUPPORT_VESSEL_SQL, AdminUserSupportProfileRow, AdminUserSupportSettingsRow,
    AdminUserSupportSettled, AdminUserSupportSqlError, AdminUserSupportSqlTaskOwner,
    AdminUserSupportSqlTransport, AdminUserSupportSubjectBind, StartedAdminUserSupportRead,
};
use alert_metadata_normalization::{AlertMetadataJsonObject, AlertMetadataJsonValue};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::WsfStatus;
use std::{
    collections::VecDeque,
    future::{Future, poll_fn, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

/// Poll one verified-auth fixture that deliberately completes immediately.
fn settle_ready<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture future"),
    }
}

struct AuthFixture {
    subject: String,
}

impl AuthEffects for AuthFixture {
    type Error = &'static str;

    /// Produce one validated user proof through the real auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(input.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(123.0),
            subject: Some(self.subject.clone()),
        }))
    }

    /// Keep the fixture JWT non-revoked.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

/// Mint one unforgeable verified user proof.
fn verified_user(subject: &str) -> AuthorizedUser<'static> {
    let mut effects = AuthFixture {
        subject: subject.to_owned(),
    };
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "GET",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/admin/users/lookup",
    };
    match settle_ready(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("fixture authorization did not produce a user"),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Failure {
    Error(&'static str),
    NonError,
}

impl AdminUserSupportPublicFailure for Failure {
    /// Expose only fixture values modeled as JavaScript Error instances.
    fn javascript_error_message(&self) -> Option<&str> {
        match self {
            Self::Error(message) => Some(message),
            Self::NonError => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LookupPlan {
    Found,
    Missing,
    Error,
    NonError,
}

struct IdentityFixture {
    owner: bool,
    lookup: LookupPlan,
    trace: Mutex<Vec<String>>,
}

impl IdentityFixture {
    /// Construct one owner identity fixture with a selected lookup result.
    fn owner(lookup: LookupPlan) -> Self {
        Self {
            owner: true,
            lookup,
            trace: Mutex::new(Vec::new()),
        }
    }

    /// Return the exact identity operation trace.
    fn trace(&self) -> Vec<String> {
        self.trace.lock().expect("identity trace").clone()
    }
}

impl OwnerIdentityEffects for IdentityFixture {
    type Error = Failure;

    /// Keep all owner checks inside one positive-cache interval.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the real owner or a deterministic nonowner fixture.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "validated-token");
        self.trace
            .lock()
            .expect("identity trace")
            .push("owner".into());
        // select the owner middleware identity fixture
        let email = if self.owner {
            "ANSTOSA@GMAIL.COM"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Keep the owner middleware compatibility branch unavailable in fixtures.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(Failure::Error("unexpected owner fallback")))
    }
}

impl AdminUserSupportIdentityEffects for IdentityFixture {
    type LookupError = Failure;

    /// Resolve only the email-selected authority.
    fn find_by_exact_email<'effect>(
        &'effect self,
        email: &'effect str,
    ) -> impl Future<Output = Result<Option<AdminUserSupportIdentity>, Self::LookupError>> + Send + 'effect
    {
        self.trace
            .lock()
            .expect("identity trace")
            .push(format!("email:{email}"));
        ready(match self.lookup {
            LookupPlan::Found => Ok(Some(AdminUserSupportIdentity {
                email: Some("matched@example.com".into()),
                subject: "auth0|selected".into(),
            })),
            LookupPlan::Missing => Ok(None),
            LookupPlan::Error => Err(Failure::Error("identity failed")),
            LookupPlan::NonError => Err(Failure::NonError),
        })
    }

    /// Resolve only the subject-selected authority.
    fn email_for_subject<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::LookupError>> + Send + 'effect {
        self.trace
            .lock()
            .expect("identity trace")
            .push(format!("subject:{subject}"));
        ready(match self.lookup {
            LookupPlan::Found => Ok(Some("subject@example.com".into())),
            LookupPlan::Missing => Ok(None),
            LookupPlan::Error => Err(Failure::Error("identity failed")),
            LookupPlan::NonError => Err(Failure::NonError),
        })
    }
}

/// One operation output published independently of its observer lifetime.
struct Completion<T> {
    value: Option<AdminUserSupportSettled<T, AdminUserSupportSqlError<Failure>>>,
    waker: Option<Waker>,
}

/// One noncanceling observer of an owner-retained operation.
struct Receipt<T>(Arc<Mutex<Completion<T>>>);

impl<T: Send + 'static> StartedAdminUserSupportRead for Receipt<T> {
    type Output = T;
    type Error = AdminUserSupportSqlError<Failure>;

    /// Observe only the independently retained operation completion.
    fn settle(
        self,
    ) -> impl Future<Output = AdminUserSupportSettled<Self::Output, Self::Error>> + Send {
        poll_fn(move |context| {
            let mut state = self.0.lock().expect("receipt completion");
            // publish a completed task exactly once
            if let Some(value) = state.value.take() {
                Poll::Ready(value)
            } else {
                state.waker = Some(context.waker().clone());
                Poll::Pending
            }
        })
    }
}

/// Delay one transport result after its query has been recorded.
struct YieldOnce<T> {
    output: Option<T>,
    yielded: bool,
}

impl<T> YieldOnce<T> {
    /// Retain one output behind one pending poll.
    const fn new(output: T) -> Self {
        Self {
            output: Some(output),
            yielded: false,
        }
    }
}

impl<T: Unpin> Future for YieldOnce<T> {
    type Output = T;

    /// Start on the first poll and return the retained output on the second.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let state = self.get_mut();
        // force every issued SQL branch to remain owned after its start poll
        if !state.yielded {
            state.yielded = true;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(state.output.take().expect("yield-once output"))
    }
}

type Task = Box<dyn FnOnce() + Send>;

#[derive(Clone, Debug, PartialEq)]
enum SqlCall {
    Transport,
    Issue,
    Settings(&'static str, AdminUserSupportSubjectBind),
    Profile(&'static str, AdminUserSupportSubjectBind),
    Count(&'static str, AdminUserSupportSubjectBind),
}

struct SqlState {
    calls: Vec<SqlCall>,
    tasks: VecDeque<Task>,
    completed: usize,
    fail_sql: Vec<&'static str>,
    next_completion_sequence: u64,
}

#[derive(Clone)]
struct SqlOwner {
    state: Arc<Mutex<SqlState>>,
}

impl SqlOwner {
    /// Construct one retained six-read fixture.
    fn new(fail_sql: Option<&'static str>) -> Self {
        Self::failing(fail_sql.into_iter().collect())
    }

    /// Construct one retained fixture with multiple independently failing reads.
    fn failing(fail_sql: Vec<&'static str>) -> Self {
        Self {
            state: Arc::new(Mutex::new(SqlState {
                calls: Vec::new(),
                tasks: VecDeque::new(),
                completed: 0,
                fail_sql,
                next_completion_sequence: 0,
            })),
        }
    }

    /// Drive one retained task after its observer reports pending.
    fn drive_one(&self) {
        let task = self
            .state
            .lock()
            .expect("sql state")
            .tasks
            .pop_front()
            .expect("retained SQL task");
        task();
        self.state.lock().expect("sql state").completed += 1;
    }

    /// Drive one retained task by its source branch position.
    fn drive_at(&self, index: usize) {
        let task = self
            .state
            .lock()
            .expect("sql state")
            .tasks
            .remove(index)
            .expect("retained indexed SQL task");
        task();
        self.state.lock().expect("sql state").completed += 1;
    }

    /// Settle one route while retaining any unobserved sibling tasks.
    fn settle<T>(&self, future: impl Future<Output = T>) -> T {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        // drive only as many retained operations as the observer needs
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(value) => return value,
                Poll::Pending => self.drive_one(),
            }
        }
    }

    /// Drain retained siblings after the route observer has returned.
    fn drain(&self) {
        // independently retained tasks survive the first rejected observer
        while !self.state.lock().expect("sql state").tasks.is_empty() {
            self.drive_one();
        }
    }
}

#[derive(Clone)]
struct SqlTransport {
    state: Arc<Mutex<SqlState>>,
}

impl SqlTransport {
    /// Build the statement-specific fixture result.
    fn result<T>(&self, sql: &'static str, value: T) -> Result<T, Failure> {
        // fail only the explicitly selected installed statement
        if self
            .state
            .lock()
            .expect("sql state")
            .fail_sql
            .contains(&sql)
        {
            let message = match sql {
                ADMIN_USER_SUPPORT_SETTINGS_SQL => "settings failed",
                ADMIN_USER_SUPPORT_PROFILE_SQL => "profile failed",
                _ => "database failed",
            };
            Err(Failure::Error(message))
        } else {
            Ok(value)
        }
    }
}

impl AdminUserSupportSqlTransport for SqlTransport {
    type Error = Failure;

    /// Record and return the privacy-minimized settings row.
    fn read_settings(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportSettingsRow>, Self::Error>> + Send {
        self.state
            .lock()
            .expect("sql state")
            .calls
            .push(SqlCall::Settings(sql, bind));
        let metadata = AlertMetadataJsonObject::new(vec![
            (
                "alertRules".into(),
                AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::Object(
                    AlertMetadataJsonObject::new(vec![
                        ("id".into(), AlertMetadataJsonValue::String("rule-1".into())),
                        (
                            "unknown".into(),
                            AlertMetadataJsonValue::Object(AlertMetadataJsonObject::new(vec![
                                ("z".into(), AlertMetadataJsonValue::Bool(true)),
                                ("a".into(), AlertMetadataJsonValue::Number(2.0)),
                            ])),
                        ),
                    ]),
                )]),
            ),
            (
                "alertSubscriptions".into(),
                AlertMetadataJsonValue::Object(AlertMetadataJsonObject::new(vec![(
                    "7:3".into(),
                    AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String(
                        "delays".into(),
                    )]),
                )])),
            ),
            (
                "fcmToken".into(),
                AlertMetadataJsonValue::String("private-token".into()),
            ),
            (
                "subscribedTerminals".into(),
                AlertMetadataJsonValue::Array(vec![AlertMetadataJsonValue::String("7".into())]),
            ),
            (
                "tickets".into(),
                AlertMetadataJsonValue::Array(vec![
                    AlertMetadataJsonValue::String("private-ticket-1".into()),
                    AlertMetadataJsonValue::String("private-ticket-2".into()),
                ]),
            ),
            (
                "auth0Metadata".into(),
                AlertMetadataJsonValue::String("must-not-project".into()),
            ),
        ]);
        YieldOnce::new(self.result(
            sql,
            Some(AdminUserSupportSettingsRow {
                app_metadata: metadata,
                favorite_route_ids: vec!["7-3".into()],
                has_ready_notification_device: true,
            }),
        ))
    }

    /// Record and return the six-field profile projection.
    fn read_profile(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportProfileRow>, Self::Error>> + Send {
        self.state
            .lock()
            .expect("sql state")
            .calls
            .push(SqlCall::Profile(sql, bind));
        YieldOnce::new(self.result(
            sql,
            Some(AdminUserSupportProfileRow {
                automatic_checkins_enabled: true,
                display_name: "Fixture Rider".into(),
                notifications_enabled: false,
                opted_out: true,
                use_full_name: true,
                verbose_notifications_enabled: false,
            }),
        ))
    }

    /// Record and return the statement-specific aggregate count.
    fn read_count(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send {
        self.state
            .lock()
            .expect("sql state")
            .calls
            .push(SqlCall::Count(sql, bind));
        let value = match sql {
            ADMIN_USER_SUPPORT_TOTAL_SQL => 20.0,
            ADMIN_USER_SUPPORT_TERMINAL_SQL => 11.0,
            ADMIN_USER_SUPPORT_VESSEL_SQL => 9.0,
            ADMIN_USER_SUPPORT_PRESENCE_SQL => 3.0,
            _ => panic!("unexpected count statement"),
        };
        YieldOnce::new(self.result(sql, value))
    }
}

impl AdminUserSupportSqlTaskOwner for SqlOwner {
    type Transport = SqlTransport;
    type Read<T: Send + 'static> = Receipt<T>;

    /// Return one separate capability for each independent source branch.
    fn transport(&mut self) -> Self::Transport {
        self.state
            .lock()
            .expect("sql state")
            .calls
            .push(SqlCall::Transport);
        SqlTransport {
            state: Arc::clone(&self.state),
        }
    }

    /// Start one SQL future and retain its continuation separately from the receipt.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = Result<T, AdminUserSupportSqlError<Failure>>> + Send + 'static,
    ) -> Self::Read<T> {
        self.state
            .lock()
            .expect("sql state")
            .calls
            .push(SqlCall::Issue);
        let mut operation = Box::pin(operation);
        let mut context = Context::from_waker(Waker::noop());
        // every fixture query must start but remain pending before its siblings start
        assert!(operation.as_mut().poll(&mut context).is_pending());
        let completion = Arc::new(Mutex::new(Completion {
            value: None,
            waker: None,
        }));
        let publisher = Arc::clone(&completion);
        let owner_state = Arc::clone(&self.state);
        self.state
            .lock()
            .expect("sql state")
            .tasks
            .push_back(Box::new(move || {
                let value = settle_ready(operation);
                let completion_sequence = {
                    let mut state = owner_state.lock().expect("sql state");
                    let sequence = state.next_completion_sequence;
                    state.next_completion_sequence = sequence
                        .checked_add(1)
                        .expect("completion sequence exhausted");
                    sequence
                };
                let waker = {
                    let mut state = publisher.lock().expect("receipt completion");
                    state.value = Some(AdminUserSupportSettled {
                        completion_sequence,
                        output: value,
                    });
                    state.waker.take()
                };
                // wake outside the completion lock
                if let Some(waker) = waker {
                    waker.wake();
                }
            }));
        Receipt(completion)
    }
}

/// Build the ordinary ready WSF envelope fixture.
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Build one absent query pair.
fn empty_query() -> AdminUserSupportQuery {
    AdminUserSupportQuery {
        email: AdminUserSupportQueryValue::Missing,
        subject: AdminUserSupportQueryValue::Missing,
    }
}

/// Extract one route error for focused guard tests.
fn route_error(
    response: admin_user_support::AdminUserSupportResponse,
) -> AdminUserSupportErrorBody {
    match response.envelope {
        AdminUserSupportApiEnvelope::Route {
            body: AdminUserSupportResponseBody::Error(error),
            ..
        } => error,
        _ => panic!("expected route error"),
    }
}

/// Extract one successful support profile.
fn route_profile(
    response: admin_user_support::AdminUserSupportResponse,
) -> AdminUserSupportProfile {
    match response.envelope {
        AdminUserSupportApiEnvelope::Route {
            body: AdminUserSupportResponseBody::Profile(profile),
            ..
        } => *profile,
        _ => panic!("expected support profile"),
    }
}

#[test]
fn authorizes_before_query_validation_and_rejects_both_or_neither() {
    let user = verified_user("auth0|owner");
    // neither selected still crosses the existing owner boundary first
    for query in [
        empty_query(),
        AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::String("one@example.com".into()),
            subject: AdminUserSupportQueryValue::String("auth0|one".into()),
        },
        AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::Strings(vec!["one".into(), "two".into()]),
            subject: AdminUserSupportQueryValue::Other,
        },
    ] {
        let identity = IdentityFixture::owner(LookupPlan::Found);
        let mut sql = SqlOwner::new(None);
        let sql_driver = sql.clone();
        let authorizer = OwnerAuthorizer::new();
        let response = sql_driver.settle(handle_get_admin_user_support(
            &authorizer,
            &user,
            &query,
            wsf_status(),
            &identity,
            &mut sql,
        ));
        assert_eq!(
            route_error(response),
            AdminUserSupportErrorBody::InvalidLookup
        );
        assert_eq!(identity.trace(), ["owner"]);
        assert!(sql.state.lock().expect("sql state").calls.is_empty());
        assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
    }
}

#[test]
fn nonowner_cannot_validate_or_read_a_lookup() {
    let user = verified_user("auth0|owner");
    let identity = IdentityFixture {
        owner: false,
        lookup: LookupPlan::Found,
        trace: Mutex::new(Vec::new()),
    };
    let mut sql = SqlOwner::new(None);
    let sql_driver = sql.clone();
    let response = sql_driver.settle(handle_get_admin_user_support(
        &OwnerAuthorizer::new(),
        &user,
        &AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::String("one@example.com".into()),
            subject: AdminUserSupportQueryValue::Missing,
        },
        wsf_status(),
        &identity,
        &mut sql,
    ));
    assert_eq!(
        route_error(response),
        AdminUserSupportErrorBody::AdministratorAccessRequired
    );
    assert_eq!(identity.trace(), ["owner"]);
    assert!(sql.state.lock().expect("sql state").calls.is_empty());
}

#[test]
fn selects_exactly_one_identity_authority_and_preserves_original_string() {
    let user = verified_user("auth0|owner");
    let email_identity = IdentityFixture::owner(LookupPlan::Missing);
    let mut email_sql = SqlOwner::new(None);
    let email_driver = email_sql.clone();
    let email_response = email_driver.settle(handle_get_admin_user_support(
        &OwnerAuthorizer::new(),
        &user,
        &AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::String("\u{feff}one@example.com ".into()),
            subject: AdminUserSupportQueryValue::Missing,
        },
        wsf_status(),
        &email_identity,
        &mut email_sql,
    ));
    assert_eq!(
        route_error(email_response),
        AdminUserSupportErrorBody::UserNotFound
    );
    assert_eq!(
        email_identity.trace(),
        ["owner", "email:\u{feff}one@example.com "]
    );

    let subject_identity = IdentityFixture::owner(LookupPlan::Found);
    let mut subject_sql = SqlOwner::new(None);
    let subject_driver = subject_sql.clone();
    let subject_response = subject_driver.settle(handle_get_admin_user_support(
        &OwnerAuthorizer::new(),
        &user,
        &AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::Missing,
            subject: AdminUserSupportQueryValue::String(" auth0|subject ".into()),
        },
        wsf_status(),
        &subject_identity,
        &mut subject_sql,
    ));
    let profile = route_profile(subject_response);
    assert_eq!(profile.subject, " auth0|subject ");
    assert_eq!(profile.email.as_deref(), Some("subject@example.com"));
    assert_eq!(
        subject_identity.trace(),
        ["owner", "subject: auth0|subject "]
    );
}

#[test]
fn starts_six_exact_bound_reads_before_settlement() {
    let user = verified_user("auth0|owner");
    let identity = IdentityFixture::owner(LookupPlan::Found);
    let mut sql = SqlOwner::new(None);
    let sql_driver = sql.clone();
    let profile = route_profile(sql_driver.settle(handle_get_admin_user_support_with_status(
        &OwnerAuthorizer::new(),
        &user,
        &AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::String("selected@example.com".into()),
            subject: AdminUserSupportQueryValue::Missing,
        },
        || {
            // status is sampled only after all six support reads settle
            assert_eq!(sql_driver.state.lock().expect("sql state").completed, 6);
            wsf_status()
        },
        &identity,
        &mut sql,
    )));
    let bind = AdminUserSupportSubjectBind {
        subject: "auth0|selected".into(),
    };
    assert_eq!(
        sql.state.lock().expect("sql state").calls,
        [
            SqlCall::Transport,
            SqlCall::Issue,
            SqlCall::Settings(ADMIN_USER_SUPPORT_SETTINGS_SQL, bind.clone()),
            SqlCall::Transport,
            SqlCall::Issue,
            SqlCall::Profile(ADMIN_USER_SUPPORT_PROFILE_SQL, bind.clone()),
            SqlCall::Transport,
            SqlCall::Issue,
            SqlCall::Count(ADMIN_USER_SUPPORT_TOTAL_SQL, bind.clone()),
            SqlCall::Transport,
            SqlCall::Issue,
            SqlCall::Count(ADMIN_USER_SUPPORT_TERMINAL_SQL, bind.clone()),
            SqlCall::Transport,
            SqlCall::Issue,
            SqlCall::Count(ADMIN_USER_SUPPORT_VESSEL_SQL, bind.clone()),
            SqlCall::Transport,
            SqlCall::Issue,
            SqlCall::Count(ADMIN_USER_SUPPORT_PRESENCE_SQL, bind),
        ]
    );
    assert_eq!(profile.leaderboard.checkins.total, 20.0);
    assert_eq!(profile.leaderboard.checkins.terminal, 11.0);
    assert_eq!(profile.leaderboard.checkins.vessel, 9.0);
    assert_eq!(profile.leaderboard.terminal_presence_count, 3.0);
    assert_eq!(sql.state.lock().expect("sql state").completed, 6);
}

#[test]
fn projects_only_support_fields_and_preserves_raw_rule_order() {
    let user = verified_user("auth0|owner");
    let identity = IdentityFixture::owner(LookupPlan::Found);
    let mut sql = SqlOwner::new(None);
    let sql_driver = sql.clone();
    let profile = route_profile(sql_driver.settle(handle_get_admin_user_support(
        &OwnerAuthorizer::new(),
        &user,
        &AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::String("selected@example.com".into()),
            subject: AdminUserSupportQueryValue::Missing,
        },
        wsf_status(),
        &identity,
        &mut sql,
    )));
    assert_eq!(profile.subject, "auth0|selected");
    assert_eq!(profile.email.as_deref(), Some("matched@example.com"));
    assert_eq!(profile.leaderboard.opted_out, Some(true));
    assert!(profile.leaderboard.profile_exists);
    let settings = profile.settings.expect("settings projection");
    assert!(settings.has_push_token);
    assert_eq!(settings.ticket_count, 2.0);
    assert_eq!(settings.favorite_route_ids, ["7-3"]);
    let AlertMetadataJsonValue::Array(ref rules) = settings.alert_rules else {
        panic!("raw rules array");
    };
    let AlertMetadataJsonValue::Object(rule) = &rules[0] else {
        panic!("raw rule object");
    };
    assert_eq!(
        rule.entries()
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        ["id", "unknown"]
    );
    let AlertMetadataJsonValue::Object(extra) = rule.get("unknown").expect("unknown field") else {
        panic!("unknown object");
    };
    assert_eq!(
        extra
            .entries()
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        ["z", "a"]
    );
    assert!(!format!("{settings:?}").contains("private-token"));
    assert!(!format!("{settings:?}").contains("private-ticket"));
    assert!(!format!("{settings:?}").contains("auth0Metadata"));
}

#[test]
fn retains_five_sibling_reads_after_first_rejection() {
    let user = verified_user("auth0|owner");
    let identity = IdentityFixture::owner(LookupPlan::Found);
    let mut sql = SqlOwner::new(Some(ADMIN_USER_SUPPORT_SETTINGS_SQL));
    let sql_driver = sql.clone();
    let response = sql_driver.settle(handle_get_admin_user_support(
        &OwnerAuthorizer::new(),
        &user,
        &AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::String("selected@example.com".into()),
            subject: AdminUserSupportQueryValue::Missing,
        },
        wsf_status(),
        &identity,
        &mut sql,
    ));
    assert_eq!(
        route_error(response),
        AdminUserSupportErrorBody::Thrown("settings failed".into())
    );
    assert_eq!(sql.state.lock().expect("sql state").completed, 1);
    assert_eq!(sql.state.lock().expect("sql state").tasks.len(), 5);
    sql.drain();
    assert_eq!(sql.state.lock().expect("sql state").completed, 6);
}

#[test]
fn earlier_actual_profile_rejection_wins_over_earlier_listed_settings() {
    let user = verified_user("auth0|owner");
    let identity = IdentityFixture::owner(LookupPlan::Found);
    let mut sql = SqlOwner::failing(vec![
        ADMIN_USER_SUPPORT_SETTINGS_SQL,
        ADMIN_USER_SUPPORT_PROFILE_SQL,
    ]);
    let sql_driver = sql.clone();
    let authorizer = OwnerAuthorizer::new();
    let query = AdminUserSupportQuery {
        email: AdminUserSupportQueryValue::String("selected@example.com".into()),
        subject: AdminUserSupportQueryValue::Missing,
    };
    let mut request = pin!(handle_get_admin_user_support(
        &authorizer,
        &user,
        &query,
        wsf_status(),
        &identity,
        &mut sql,
    ));
    let mut context = Context::from_waker(Waker::noop());
    assert!(request.as_mut().poll(&mut context).is_pending());
    assert_eq!(sql_driver.state.lock().expect("sql state").tasks.len(), 6);
    // complete the later-listed profile rejection before settings
    sql_driver.drive_at(1);
    sql_driver.drive_at(0);
    let response = match request.as_mut().poll(&mut context) {
        Poll::Ready(response) => response,
        Poll::Pending => panic!("two ready rejections must settle the observer"),
    };
    assert_eq!(
        route_error(response),
        AdminUserSupportErrorBody::Thrown("profile failed".into())
    );
    assert_eq!(sql_driver.state.lock().expect("sql state").completed, 2);
    assert_eq!(sql_driver.state.lock().expect("sql state").tasks.len(), 4);
    sql_driver.drain();
    assert_eq!(sql_driver.state.lock().expect("sql state").completed, 6);
}

#[test]
fn preserves_error_message_and_non_error_fallback() {
    let user = verified_user("auth0|owner");
    // preserve both controller catch branches without starting SQL
    for (plan, expected) in [
        (
            LookupPlan::Error,
            AdminUserSupportErrorBody::Thrown("identity failed".into()),
        ),
        (
            LookupPlan::NonError,
            AdminUserSupportErrorBody::InternalError,
        ),
    ] {
        let identity = IdentityFixture::owner(plan);
        let mut sql = SqlOwner::new(None);
        let sql_driver = sql.clone();
        let response = sql_driver.settle(handle_get_admin_user_support(
            &OwnerAuthorizer::new(),
            &user,
            &AdminUserSupportQuery {
                email: AdminUserSupportQueryValue::String("selected@example.com".into()),
                subject: AdminUserSupportQueryValue::Missing,
            },
            wsf_status(),
            &identity,
            &mut sql,
        ));
        assert_eq!(route_error(response), expected);
        assert!(sql.state.lock().expect("sql state").calls.is_empty());
    }
}

#[test]
fn emits_exact_installed_sql_and_bind_evidence() {
    // compare these complete records with the installed Sequelize oracle
    for (label, sql) in [
        ("settings", ADMIN_USER_SUPPORT_SETTINGS_SQL),
        ("profile", ADMIN_USER_SUPPORT_PROFILE_SQL),
        ("total", ADMIN_USER_SUPPORT_TOTAL_SQL),
        ("terminal", ADMIN_USER_SUPPORT_TERMINAL_SQL),
        ("vessel", ADMIN_USER_SUPPORT_VESSEL_SQL),
        ("presence", ADMIN_USER_SUPPORT_PRESENCE_SQL),
    ] {
        println!("ADMIN_USER_SUPPORT_SQL\t{label}\t{sql}\t[\"auth0|selected\"]");
    }
}
