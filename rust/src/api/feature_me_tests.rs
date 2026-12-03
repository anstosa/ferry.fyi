//! direct authenticated feature tests with compiler-generated response types.

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/buffered_response.rs"]
pub mod buffered_response;
#[path = "../http/freshness.rs"]
pub mod freshness;
#[path = "../http/http_entity_digest.rs"]
pub mod http_entity_digest;

pub mod http {
    pub use crate::{application_auth, buffered_response, freshness, http_entity_digest};
}

pub mod contract {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum HttpMethod {
        Delete,
        Get,
        Head,
        Post,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod public_features {
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub enum FeatureFlagName {
        AutomaticLeaderboardCheckins,
        Leaderboards,
    }

    impl FeatureFlagName {
        /// return the exact persisted key.
        pub const fn as_str(self) -> &'static str {
            match self {
                Self::AutomaticLeaderboardCheckins => "automaticLeaderboardCheckins",
                Self::Leaderboards => "leaderboards",
            }
        }
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct FeatureFlagReadRequest {
        pub default_enabled: bool,
        pub default_kill_switch: bool,
        pub default_server_policy_generation: u64,
        pub name: FeatureFlagName,
    }

    pub const PUBLIC_FEATURE_READS: [FeatureFlagReadRequest; 2] = [
        FeatureFlagReadRequest {
            default_enabled: false,
            default_kill_switch: false,
            default_server_policy_generation: 0,
            name: FeatureFlagName::Leaderboards,
        },
        FeatureFlagReadRequest {
            default_enabled: false,
            default_kill_switch: false,
            default_server_policy_generation: 0,
            name: FeatureFlagName::AutomaticLeaderboardCheckins,
        },
    ];

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct FeatureFlagRow {
        pub enabled: bool,
        pub kill_switch: bool,
    }
}

pub mod feature_me;

use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use buffered_response::ContentLengthPlan;
use contract::{HttpMethod, WsfStatus};
use feature_me::{
    FEATURE_ME_SCHEMA_SHA256, FEATURE_ME_SOURCE_SHA256, FeatureMeApiEnvelope, FeatureMeEffects,
    FeatureMeErrorBody, handle_get_feature_me_with_status,
};
use freshness::Freshness;
use public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow};
use std::collections::VecDeque;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

type ProviderResult<T> = Result<T, &'static str>;

// poll only intentionally ready fixture effects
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

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    // return one cryptographically validated fixture claim
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        assert_eq!(request.dpop_proof, None);
        assert_eq!(request.query_access_token, None);
        assert_eq!(request.body_access_token, None);
        assert!(!request.form_encoded);
        assert_eq!(request.method, "GET");
        assert_eq!(
            request.request_url,
            "https://fixture.invalid/api/features/me"
        );
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(123.0),
            subject: Some("auth0|tester".into()),
        }))
    }

    // retain the fixture as an authorized non-revoked user
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|tester");
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

// obtain an unforgeable authenticated user from the shared auth boundary
fn verified_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "GET",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/features/me",
    };
    let mut effects = ProofEffects;
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => {
            assert_eq!(user.subject(), "auth0|tester");
            assert_eq!(user.issued_at_seconds(), 123.0);
            assert_eq!(user.access_token(), Some("validated-token"));
            user
        }
        _ => panic!("fixture authorization did not return a verified user"),
    }
}

struct FixtureEffects {
    allowlists: Mutex<VecDeque<(FeatureFlagName, ProviderResult<bool>)>>,
    flags: Mutex<VecDeque<(FeatureFlagName, ProviderResult<FeatureFlagRow>)>>,
    trace: Mutex<Vec<String>>,
}

impl FixtureEffects {
    /// build one deterministic pair of feature and allowlist queues.
    fn new(
        flags: Vec<(FeatureFlagName, ProviderResult<FeatureFlagRow>)>,
        allowlists: Vec<(FeatureFlagName, ProviderResult<bool>)>,
    ) -> Self {
        Self {
            allowlists: Mutex::new(allowlists.into()),
            flags: Mutex::new(flags.into()),
            trace: Mutex::new(Vec::new()),
        }
    }

    /// return the provider call order.
    fn trace(&self) -> String {
        self.trace.lock().expect("feature trace poisoned").join(",")
    }
}

impl FeatureMeEffects for FixtureEffects {
    type Error = &'static str;

    // consume one canonical find-or-create result
    fn read_flag(
        &self,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = ProviderResult<FeatureFlagRow>> + Send {
        assert!(!request.default_enabled);
        assert!(!request.default_kill_switch);
        assert_eq!(request.default_server_policy_generation, 0);
        self.trace
            .lock()
            .expect("feature trace poisoned")
            .push(format!("flag:{}", request.name.as_str()));
        let (name, result) = self
            .flags
            .lock()
            .expect("feature queue poisoned")
            .pop_front()
            .expect("unexpected feature read");
        assert_eq!(name, request.name);
        ready(result)
    }

    // consume one subject allowlist result for the evaluated flag
    fn subject_allowlisted<'effect>(
        &'effect self,
        name: FeatureFlagName,
        subject: &'effect str,
    ) -> impl Future<Output = ProviderResult<bool>> + Send + 'effect {
        assert_eq!(subject, "auth0|tester");
        self.trace
            .lock()
            .expect("feature trace poisoned")
            .push(format!("allow:{}", name.as_str()));
        let (expected_name, result) = self
            .allowlists
            .lock()
            .expect("allowlist queue poisoned")
            .pop_front()
            .expect("unexpected allowlist read");
        assert_eq!(expected_name, name);
        ready(result)
    }
}

// map one persisted row fixture through the canonical defaults
fn flag_result(value: &str) -> ProviderResult<FeatureFlagRow> {
    match value {
        "on" => Ok(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        }),
        "off" | "missing" => Ok(FeatureFlagRow {
            enabled: false,
            kill_switch: false,
        }),
        "kill" => Ok(FeatureFlagRow {
            enabled: true,
            kill_switch: true,
        }),
        "error" => Err("flag"),
        _ => panic!("unknown flag fixture"),
    }
}

// map one allowlist fixture while excluding unused reads
fn allowlist_result(value: &str) -> Option<ProviderResult<bool>> {
    match value {
        "yes" => Some(Ok(true)),
        "no" => Some(Ok(false)),
        "error" => Some(Err("allowlist")),
        "unused" => None,
        _ => panic!("unknown allowlist fixture"),
    }
}

#[test]
fn matches_authenticated_feature_cases() {
    let status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    let user = verified_user();
    // compare every current source-oracle fixture
    for row in include_str!("feature_me_cases.tsv").lines().skip(1) {
        let [
            label,
            method,
            parent,
            parent_allow,
            automatic,
            automatic_allow,
            expected_status,
            expected_length,
            x_robots_tag,
            expected_body,
            expected_trace,
        ]: [&str; 11] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("feature fixture column count");
        let effects = FixtureEffects::new(
            vec![
                (FeatureFlagName::Leaderboards, flag_result(parent)),
                (
                    FeatureFlagName::AutomaticLeaderboardCheckins,
                    flag_result(automatic),
                ),
            ],
            [
                allowlist_result(parent_allow)
                    .map(|result| (FeatureFlagName::Leaderboards, result)),
                allowlist_result(automatic_allow)
                    .map(|result| (FeatureFlagName::AutomaticLeaderboardCheckins, result)),
            ]
            .into_iter()
            .flatten()
            .collect(),
        );
        let method = match method {
            "GET" => HttpMethod::Get,
            "HEAD" => HttpMethod::Head,
            _ => panic!("unknown feature fixture method"),
        };
        let response = settle(handle_get_feature_me_with_status(
            &user,
            || {
                // compare the completed effect sequence at the actual status boundary
                assert_eq!(effects.trace(), expected_trace, "{label}");
                status
            },
            &effects,
        ));
        assert_eq!(
            response.metadata.status.to_string(),
            expected_status,
            "{label}"
        );
        assert_eq!(
            response.content_length().to_string(),
            expected_length,
            "{label}"
        );
        assert_eq!(response.metadata.cache_control, "no-store", "{label}");
        assert_eq!(response.metadata.cdn_cache_control, "no-store", "{label}");
        assert_eq!(response.metadata.surrogate_control, "no-store", "{label}");
        assert_eq!(
            response.metadata.content_type, "application/json; charset=utf-8",
            "{label}"
        );
        assert_eq!(
            response.metadata.x_robots_tag,
            (x_robots_tag != "-").then_some(x_robots_tag),
            "{label}"
        );
        assert!(!response.body().is_empty(), "{label}");
        let actual_body = core::str::from_utf8(response.body_for_method(method)).unwrap();
        assert_eq!(
            actual_body,
            if expected_body == "@empty" {
                ""
            } else {
                expected_body
            },
            "{label}"
        );
        assert_eq!(response.body().as_str().len(), response.content_length());
        assert_eq!(effects.trace(), expected_trace, "{label}");
        let plan = response.plan_read(method, Freshness::default());
        assert_eq!(plan.status, response.metadata.status);
        assert_eq!(
            plan.content_length,
            ContentLengthPlan::Set(response.content_length())
        );
        assert_eq!(
            plan.body.unwrap_or_default(),
            response.body_for_method(method)
        );
        assert!(plan.etag.is_some());
        // preserve route versus shared-error envelope ordering
        match response.envelope {
            FeatureMeApiEnvelope::Route { .. } => assert_eq!(expected_status, "200", "{label}"),
            FeatureMeApiEnvelope::ErrorHandler { body, .. } => {
                assert_eq!(body, FeatureMeErrorBody::InternalError, "{label}");
                assert_eq!(expected_status, "500", "{label}");
            }
        }
    }
    assert_eq!(FEATURE_ME_SCHEMA_SHA256.len(), 64);
    assert_eq!(FEATURE_ME_SOURCE_SHA256.len(), 64);
}

#[test]
fn authenticated_proof_remains_subject_scoped() {
    assert_eq!(verified_user().into_subject(), "auth0|tester");
}

/// Model independent feature reads with one branch suspended after both have been issued.
struct SplitReads {
    automatic_ready: std::sync::atomic::AtomicBool,
    allowed: std::sync::atomic::AtomicBool,
}

impl FeatureMeEffects for SplitReads {
    type Error = &'static str;

    /// Return the allowed parent's row before the automatic row settles.
    fn read_flag(
        &self,
        request: FeatureFlagReadRequest,
    ) -> impl Future<Output = Result<FeatureFlagRow, Self::Error>> + Send {
        std::future::poll_fn(move |_| {
            use std::sync::atomic::Ordering::SeqCst;
            // the automatic branch remains suspended until the fixture releases it
            if request.name == FeatureFlagName::AutomaticLeaderboardCheckins
                && !self.automatic_ready.load(SeqCst)
            {
                return Poll::Pending;
            }
            Poll::Ready(Ok(FeatureFlagRow {
                enabled: request.name == FeatureFlagName::AutomaticLeaderboardCheckins,
                kill_switch: false,
            }))
        })
    }

    /// Record the parent allowlist read even while the other branch remains pending.
    fn subject_allowlisted<'effect>(
        &'effect self,
        name: FeatureFlagName,
        subject: &'effect str,
    ) -> impl Future<Output = ProviderResult<bool>> + Send + 'effect {
        assert_eq!(name, FeatureFlagName::Leaderboards);
        assert_eq!(subject, "auth0|tester");
        self.allowed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        ready(Ok(true))
    }
}

/// The fast branch must progress independently without an artificial both-rows barrier.
#[test]
fn subject_flags_overlap_and_status_waits_for_both() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    let effects = SplitReads {
        automatic_ready: AtomicBool::new(false),
        allowed: AtomicBool::new(false),
    };
    let samples = AtomicUsize::new(0);
    let user = verified_user();
    let mut future = pin!(handle_get_feature_me_with_status(
        &user,
        || {
            samples.fetch_add(1, SeqCst);
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }
        },
        &effects,
    ));
    let mut context = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut context).is_pending());
    assert!(effects.allowed.load(SeqCst));
    assert_eq!(samples.load(SeqCst), 0);
    effects.automatic_ready.store(true, SeqCst);
    let Poll::Ready(response) = future.as_mut().poll(&mut context) else {
        panic!("both fixture branches are ready");
    };
    assert_eq!(response.metadata.status, 200);
    assert_eq!(samples.load(SeqCst), 1);
}
