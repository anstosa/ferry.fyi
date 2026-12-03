//! direct owner content route tests with inert typed service ports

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

pub mod admin_content_policy;

use admin_content_policy::{
    AdminAnnouncement, AdminContent, AdminContentMutationFailure, AdminContentObject,
    AdminContentPolicyApiEnvelope, AdminContentPolicyEffects, AdminContentPolicyErrorBody,
    AdminContentPolicyResponseBody, CrawlerAccess, CrawlerPolicy, LeaderboardDiscovery,
    MaintenanceBanner, SiteSettings, handle_get_admin_content, handle_post_admin_announcement,
    handle_put_admin_announcement, handle_put_admin_crawler_policy,
    handle_put_admin_leaderboard_discovery, handle_put_admin_maintenance,
    handle_put_admin_site_settings,
};
use admin_typed_confirmation::{
    AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::WsfStatus;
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

struct ProofEffects {
    subject: String,
}

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint a subject only through the real required-auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        ready(Ok(ValidatedJwt {
            subject: Some(self.subject.clone()),
            issued_at_seconds: Some(100.0),
            access_token: Some("owner-token"),
        }))
    }

    /// retain the fixture token as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable verified-user proof
fn verified_user(subject: &str) -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "PUT",
            request_url: "https://fixture.invalid/api/admin/content/settings",
        },
        &mut ProofEffects {
            subject: subject.into(),
        },
    ))
    .expect("verified fixture");
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// build stable ferry status for envelope assertions
const fn wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// build the current site settings fixture
fn settings() -> SiteSettings {
    SiteSettings {
        crawler_policy: CrawlerPolicy {
            ai_crawlers: CrawlerAccess::Allow,
            disallow_paths: Vec::new(),
        },
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: false,
        maintenance: MaintenanceBanner {
            enabled: true,
            message: "Brief notice".into(),
        },
    }
}

/// build one owner announcement fixture
fn announcement() -> AdminAnnouncement {
    AdminAnnouncement {
        body: "Body".into(),
        id: "00000000-0000-4000-8000-000000000001".into(),
        published: false,
        title: "Notice".into(),
    }
}

/// build the complete owner content fixture
fn content() -> AdminContent {
    let settings = settings();
    AdminContent {
        announcements: vec![announcement()],
        crawler_policy: settings.crawler_policy,
        leaderboard_indexing_enabled: settings.leaderboard_indexing_enabled,
        leaderboard_sharing_enabled: settings.leaderboard_sharing_enabled,
        maintenance: settings.maintenance,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CallKind {
    CreateAnnouncement,
    SaveAnnouncement,
    Maintenance,
    SiteSettings,
    CrawlerPolicy,
    LeaderboardDiscovery,
}

#[derive(Debug, Eq, PartialEq)]
struct RecordedCall {
    id: Option<String>,
    keys: Vec<String>,
    kind: CallKind,
}

/// retain only observable field scope instead of any confirmation values
fn recorded(kind: CallKind, id: Option<String>, body: AdminContentObject) -> RecordedCall {
    RecordedCall {
        id,
        keys: body.into_iter().map(|(key, _)| key).collect(),
        kind,
    }
}

struct FixtureEffects {
    identity: &'static str,
    read_failure: bool,
    mutation_failure: Mutex<Option<AdminContentMutationFailure>>,
    calls: Mutex<Vec<RecordedCall>>,
    trace: Mutex<Vec<&'static str>>,
}

impl FixtureEffects {
    /// build one isolated owner and content fixture
    fn owner() -> Self {
        Self {
            identity: "owner",
            read_failure: false,
            mutation_failure: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
            trace: Mutex::new(Vec::new()),
        }
    }

    /// return the selected bounded mutation failure
    fn mutation_failure(&self) -> Option<AdminContentMutationFailure> {
        self.mutation_failure
            .lock()
            .expect("content failure poisoned")
            .clone()
    }

    /// record one body field-scope observation
    fn record(&self, call: RecordedCall) {
        self.trace
            .lock()
            .expect("content trace poisoned")
            .push("mutation");
        self.calls
            .lock()
            .expect("content calls poisoned")
            .push(call);
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// use one stable positive-cache clock
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the selected token-bound owner identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace
            .lock()
            .expect("content trace poisoned")
            .push("user-info");
        ready(match self.identity {
            "owner" => Ok(OwnerIdentity {
                email: Some("ANSTOSA@gmail.com".into()),
                subject: "auth0|owner".into(),
            }),
            "other" => Ok(OwnerIdentity {
                email: Some("other@example.com".into()),
                subject: "auth0|other".into(),
            }),
            value => panic!("unknown identity fixture {value}"),
        })
    }

    /// keep fallback unreachable after an authoritative fixture identity
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err("unreachable compatibility lookup"))
    }
}

impl AdminConfirmationComparison for FixtureEffects {
    /// compare every equal-length byte without an early content return
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        assert_eq!(provided.len(), expected.len());
        self.trace
            .lock()
            .expect("content trace poisoned")
            .push("timing-safe-equal");
        let mut difference = 0_u8;
        // retain a fixed amount of byte work for the accepted fixture
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminContentPolicyEffects for FixtureEffects {
    type ReadError = &'static str;

    /// return the bounded content fixture without live storage
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send {
        self.trace
            .lock()
            .expect("content trace poisoned")
            .push("read");
        ready(if self.read_failure {
            Err("private read failure")
        } else {
            Ok(content())
        })
    }

    /// record create field scope without generating or storing an ID
    fn create_announcement(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send {
        self.record(recorded(CallKind::CreateAnnouncement, None, body));
        ready(
            self.mutation_failure()
                .map_or_else(|| Ok(announcement()), Err),
        )
    }

    /// record route ID and update field scope without storage
    fn save_announcement<'effect>(
        &'effect self,
        id: &'effect str,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect
    {
        self.record(recorded(CallKind::SaveAnnouncement, Some(id.into()), body));
        ready(
            self.mutation_failure()
                .map_or_else(|| Ok(announcement()), Err),
        )
    }

    /// record maintenance field scope without persistence
    fn set_maintenance(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send {
        self.record(recorded(CallKind::Maintenance, None, body));
        ready(
            self.mutation_failure()
                .map_or_else(|| Ok(settings().maintenance), Err),
        )
    }

    /// record site settings field scope without persistence
    fn save_site_settings(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send {
        self.record(recorded(CallKind::SiteSettings, None, body));
        ready(self.mutation_failure().map_or_else(|| Ok(settings()), Err))
    }

    /// record crawler field scope without persistence
    fn set_crawler_policy(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send {
        self.record(recorded(CallKind::CrawlerPolicy, None, body));
        ready(
            self.mutation_failure()
                .map_or_else(|| Ok(settings().crawler_policy), Err),
        )
    }

    /// record leaderboard discovery field scope without persistence
    fn set_leaderboard_discovery(
        &self,
        body: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send
    {
        self.record(recorded(CallKind::LeaderboardDiscovery, None, body));
        ready(self.mutation_failure().map_or_else(
            || {
                Ok(LeaderboardDiscovery {
                    indexing_enabled: false,
                    sharing_enabled: true,
                })
            },
            Err,
        ))
    }
}

/// build an ordered confirmation body plus route-specific fields
fn confirmed_body(
    action: &str,
    target: &str,
    fields: Vec<(String, AdminConfirmationJsonValue)>,
) -> AdminTypedConfirmationBody {
    let mut body = vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM {action} {target}")),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
    ];
    body.extend(fields);
    AdminTypedConfirmationBody::Object(body)
}

/// build minimal announcement fields observed by the service validator
fn announcement_fields() -> Vec<(String, AdminConfirmationJsonValue)> {
    vec![
        (
            "title".into(),
            AdminConfirmationJsonValue::String("Notice".into()),
        ),
        (
            "body".into(),
            AdminConfirmationJsonValue::String("Body".into()),
        ),
        ("published".into(), AdminConfirmationJsonValue::Bool(false)),
    ]
}

/// extract one public error from either response envelope
fn error_body(
    response: admin_content_policy::AdminContentPolicyHttpResponse,
) -> AdminContentPolicyErrorBody {
    match response.envelope {
        AdminContentPolicyApiEnvelope::Route {
            body: AdminContentPolicyResponseBody::Error(error),
            ..
        }
        | AdminContentPolicyApiEnvelope::ErrorHandler {
            body: AdminContentPolicyResponseBody::Error(error),
            ..
        } => error,
        _ => panic!("expected content error response"),
    }
}

#[test]
fn get_authorizes_before_returning_complete_content() {
    let effects = FixtureEffects::owner();
    let authorizer = OwnerAuthorizer::new();
    let response = settle(handle_get_admin_content(
        &authorizer,
        &verified_user("auth0|owner"),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert_eq!(
        *effects.trace.lock().expect("content trace poisoned"),
        ["user-info", "read"]
    );
    assert_eq!(authorizer.pending_waiter_count("auth0|owner"), 0);
}

#[test]
fn get_blocks_nonowners_and_hides_private_read_failures() {
    let mut nonowner = FixtureEffects::owner();
    nonowner.identity = "other";
    let response = settle(handle_get_admin_content(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|other"),
        wsf_status(),
        &nonowner,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(
        *nonowner.trace.lock().expect("content trace poisoned"),
        ["user-info"]
    );

    let mut failed = FixtureEffects::owner();
    failed.read_failure = true;
    let response = settle(handle_get_admin_content(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        wsf_status(),
        &failed,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        error_body(response),
        AdminContentPolicyErrorBody::InternalError
    );
}

#[test]
fn create_returns_201_and_strips_all_confirmation_metadata() {
    let effects = FixtureEffects::owner();
    let response = settle(handle_post_admin_announcement(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "publish-announcement",
            "announcement:new",
            announcement_fields(),
        ),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 201);
    assert_eq!(
        *effects.calls.lock().expect("content calls poisoned"),
        [RecordedCall {
            id: None,
            keys: vec!["title".into(), "body".into(), "published".into()],
            kind: CallKind::CreateAnnouncement,
        }]
    );
    assert_eq!(
        *effects.trace.lock().expect("content trace poisoned"),
        ["user-info", "timing-safe-equal", "mutation"]
    );
}

#[test]
fn update_requires_exact_uuid_and_preserves_action_and_target() {
    let id = "00000000-0000-4ABC-8DEF-000000000001";
    let target = format!("announcement:{id}");
    let effects = FixtureEffects::owner();
    let response = settle(handle_put_admin_announcement(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        id,
        confirmed_body("publish-announcement", &target, announcement_fields()),
        wsf_status(),
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        *effects.calls.lock().expect("content calls poisoned"),
        [RecordedCall {
            id: Some(id.into()),
            keys: vec![
                "action".into(),
                "target".into(),
                "title".into(),
                "body".into(),
                "published".into(),
            ],
            kind: CallKind::SaveAnnouncement,
        }]
    );

    let invalid = FixtureEffects::owner();
    let bad_id = "00000000-0000-0000-7000-000000000001";
    let response = settle(handle_put_admin_announcement(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        bad_id,
        confirmed_body(
            "publish-announcement",
            &format!("announcement:{bad_id}"),
            announcement_fields(),
        ),
        wsf_status(),
        &invalid,
    ));
    assert_eq!(response.metadata.status, 400);
    assert!(
        invalid
            .calls
            .lock()
            .expect("content calls poisoned")
            .is_empty()
    );
    assert_eq!(
        *invalid.trace.lock().expect("content trace poisoned"),
        ["user-info"]
    );
}

#[test]
fn maintenance_preserves_metadata_while_settings_strip_it() {
    let maintenance = FixtureEffects::owner();
    let response = settle(handle_put_admin_maintenance(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "set-maintenance-banner",
            "site:maintenance",
            vec![
                ("enabled".into(), AdminConfirmationJsonValue::Bool(true)),
                (
                    "message".into(),
                    AdminConfirmationJsonValue::String("Brief".into()),
                ),
            ],
        ),
        wsf_status(),
        &maintenance,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        maintenance.calls.lock().expect("content calls poisoned")[0].keys,
        ["action", "target", "enabled", "message"]
    );

    let site = FixtureEffects::owner();
    let response = settle(handle_put_admin_site_settings(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "save-site-settings",
            "site:settings",
            vec![(
                "leaderboardIndexingEnabled".into(),
                AdminConfirmationJsonValue::Bool(true),
            )],
        ),
        wsf_status(),
        &site,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        site.calls.lock().expect("content calls poisoned")[0].keys,
        ["leaderboardIndexingEnabled"]
    );
}

#[test]
fn crawler_and_leaderboard_use_distinct_targets_and_preserve_metadata() {
    let crawler = FixtureEffects::owner();
    let response = settle(handle_put_admin_crawler_policy(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "update-crawler-policy",
            "site:crawler-policy",
            vec![(
                "aiCrawlers".into(),
                AdminConfirmationJsonValue::String("disallow".into()),
            )],
        ),
        wsf_status(),
        &crawler,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        crawler.calls.lock().expect("content calls poisoned")[0].keys,
        ["action", "target", "aiCrawlers"]
    );

    let leaderboard = FixtureEffects::owner();
    let response = settle(handle_put_admin_leaderboard_discovery(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "update-crawler-policy",
            "site:leaderboard-discovery",
            vec![(
                "indexingEnabled".into(),
                AdminConfirmationJsonValue::Bool(false),
            )],
        ),
        wsf_status(),
        &leaderboard,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        leaderboard.calls.lock().expect("content calls poisoned")[0].keys,
        ["action", "target", "indexingEnabled"]
    );
}

#[test]
fn mutation_failures_preserve_error_messages_and_route_fallbacks() {
    let validation = FixtureEffects::owner();
    *validation
        .mutation_failure
        .lock()
        .expect("content failure poisoned") = Some(AdminContentMutationFailure::Validation(
        "Specific invalid announcement".into(),
    ));
    let response = settle(handle_post_admin_announcement(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "publish-announcement",
            "announcement:new",
            announcement_fields(),
        ),
        wsf_status(),
        &validation,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response).value(),
        "Specific invalid announcement"
    );

    let non_error = FixtureEffects::owner();
    *non_error
        .mutation_failure
        .lock()
        .expect("content failure poisoned") = Some(AdminContentMutationFailure::NonError);
    let response = settle(handle_put_admin_leaderboard_discovery(
        &OwnerAuthorizer::new(),
        &verified_user("auth0|owner"),
        confirmed_body(
            "update-crawler-policy",
            "site:leaderboard-discovery",
            Vec::new(),
        ),
        wsf_status(),
        &non_error,
    ));
    assert_eq!(response.metadata.status, 400);
    assert_eq!(
        error_body(response).value(),
        "Invalid leaderboard discovery policy"
    );
}
