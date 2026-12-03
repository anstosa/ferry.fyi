//! direct authenticated current-user tests with inert account effects

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../contract/generated_alert_subscriptions.rs"]
pub mod generated_alert_subscriptions;
#[path = "../contract/generated_seo.rs"]
pub mod generated_seo;
#[path = "../contract/generated_supporter.rs"]
pub mod generated_supporter;

pub mod http {
    pub use crate::application_auth;
}

pub mod contract {
    pub use crate::{generated_alert_subscriptions, generated_seo, generated_supporter};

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

// prove the route response reuses canonical generated identities without adapters
#[test]
fn response_contracts_are_canonical_types() {
    let channel: generated_alert_subscriptions::AlertSubscriptionChannel =
        user_read::AlertSubscriptionChannel::Delays;
    let state: generated_supporter::SupporterLifecycleState =
        user_read::SupporterLifecycleState::Active;
    let value: generated_seo::JsonValue = user_read::JsonValue::Null;
    assert_eq!(channel.as_str(), "delays");
    assert_eq!(state.as_str(), "active");
    assert_eq!(value, generated_seo::JsonValue::Null);
}

pub mod user_read;

use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use contract::{HttpMethod, WsfStatus};
use std::cmp::Ordering;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use user_read::{
    AlertRule, AlertSubscriptionChannel, AppMetadata, CurrentUser, JsonValue,
    SupporterLifecycleState, SupporterSummary, USER_READ_SCHEMA_SHA256, USER_READ_SOURCE_SHA256,
    UserReadApiEnvelope, UserReadEffects, UserReadErrorBody, UserReadJson,
    UserReadNormalizedMetadata, UserSettingsProjection, UserSettingsReadRequest,
    handle_get_current_user,
};

type ProviderResult<T> = Result<T, &'static str>;

/// pair one known fixture with an empty ordered raw object.
fn normalized(metadata: AppMetadata) -> UserReadNormalizedMetadata {
    UserReadNormalizedMetadata::from_parts(metadata, UserReadJson::Object(Vec::new()))
}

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

    // return one validated account fixture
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
        assert_eq!(request.request_url, "https://fixture.invalid/api/user");
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(123.0),
            subject: Some("auth0|123".into()),
        }))
    }

    // retain the fixture as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|123");
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

// obtain the unforgeable user proof through the real auth boundary
fn verified_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "GET",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/user",
    };
    let mut effects = ProofEffects;
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => {
            assert_eq!(user.issued_at_seconds(), 123.0);
            assert_eq!(user.access_token(), Some("validated-token"));
            user
        }
        _ => panic!("fixture authorization did not return a verified user"),
    }
}

// build the one legacy route alert after current normalization
fn legacy_metadata() -> AppMetadata {
    AppMetadata {
        alert_rules: Some(vec![AlertRule {
            channels: vec![AlertSubscriptionChannel::Delays],
            date: None,
            days_of_week: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
            enabled: None,
            end_time: "24:00".into(),
            id: "route-alert:14:5".into(),
            nickname: None,
            route_key: "14:5".into(),
            start_time: "00:00".into(),
            terminal_ids: vec!["5".into(), "14".into()],
        }]),
        tickets: Some(vec!["abc".into()]),
        ..AppMetadata::default()
    }
}

// build one normalized settings projection
fn settings_projection(mode: &str, changed: bool) -> ProviderResult<UserSettingsProjection> {
    match mode {
        "existing" => Ok(UserSettingsProjection {
            app_metadata_changed: changed,
            favorite_route_ids: vec!["9".into(), "3".into(), "9".into()],
            normalized_app_metadata: normalized(AppMetadata {
                tickets: Some(vec!["abc".into()]),
                ..AppMetadata::default()
            }),
            subject: "auth0|123".into(),
        }),
        "empty" => Ok(UserSettingsProjection {
            app_metadata_changed: changed,
            favorite_route_ids: vec![],
            normalized_app_metadata: normalized(AppMetadata::default()),
            subject: "auth0|123".into(),
        }),
        "legacy" => Ok(UserSettingsProjection {
            app_metadata_changed: changed,
            favorite_route_ids: vec![],
            normalized_app_metadata: normalized(legacy_metadata()),
            subject: "auth0|123".into(),
        }),
        "error" => Err("settings"),
        _ => panic!("unknown settings fixture"),
    }
}

// build one canonical compact supporter response
fn supporter_result(mode: &str) -> Option<ProviderResult<SupporterSummary>> {
    match mode {
        "inactive" => Some(Ok(SupporterSummary {
            active: false,
            active_until: None,
            ads_enabled: false,
            lifecycle_state: SupporterLifecycleState::None,
            resolved: true,
            revision: "v1:0:1".into(),
        })),
        "active" => Some(Ok(SupporterSummary {
            active: true,
            active_until: Some("2026-12-31T00:00:00.000Z".into()),
            ads_enabled: true,
            lifecycle_state: SupporterLifecycleState::Active,
            resolved: true,
            revision: "v1:2:1".into(),
        })),
        "error" => Some(Err("supporter")),
        "unused" => None,
        _ => panic!("unknown supporter fixture"),
    }
}

struct FixtureEffects {
    settings: Mutex<Option<ProviderResult<UserSettingsProjection>>>,
    supporter: Mutex<Option<ProviderResult<SupporterSummary>>>,
    trace: Mutex<Vec<&'static str>>,
    update: &'static str,
}

impl FixtureEffects {
    /// return the exact effect order
    fn trace(&self) -> String {
        self.trace.lock().expect("user trace poisoned").join(",")
    }
}

impl UserReadEffects for FixtureEffects {
    type Error = &'static str;

    // consume one subject-scoped settings projection
    fn read_settings<'effect>(
        &'effect self,
        request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = ProviderResult<UserSettingsProjection>> + Send + 'effect {
        assert_eq!(request.subject, "auth0|123");
        assert_eq!(request.defaults.app_metadata, AppMetadata::default());
        assert!(request.defaults.favorite_route_ids.is_empty());
        self.trace
            .lock()
            .expect("user trace poisoned")
            .push("settings");
        ready(
            self.settings
                .lock()
                .expect("settings fixture poisoned")
                .take()
                .expect("unexpected settings read"),
        )
    }

    /// reproduce the held Node locale ordering, including canonical-equivalent equality.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        fixture_favorite_compare(left, right)
    }

    // preserve migration-before-supporter effect order
    fn update_app_metadata<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserReadNormalizedMetadata,
    ) -> impl Future<Output = ProviderResult<()>> + Send + 'effect {
        assert_eq!(subject, "auth0|123");
        assert_eq!(app_metadata.known(), &legacy_metadata());
        assert_eq!(app_metadata.raw(), &UserReadJson::Object(Vec::new()));
        self.trace
            .lock()
            .expect("user trace poisoned")
            .push("update");
        ready(if self.update == "error" {
            Err("update")
        } else {
            Ok(())
        })
    }

    // consume one supporter response for the same subject
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = ProviderResult<SupporterSummary>> + Send + 'effect {
        assert_eq!(subject, "auth0|123");
        self.trace
            .lock()
            .expect("user trace poisoned")
            .push("supporter");
        ready(
            self.supporter
                .lock()
                .expect("supporter fixture poisoned")
                .take()
                .expect("unexpected supporter read"),
        )
    }
}

/// reproduce the actual Node fixture's localeCompare results without adding a collator.
fn fixture_favorite_compare(left: &str, right: &str) -> Ordering {
    let rank = |value| match value {
        "a" => 0,
        "A" => 1,
        "ä" => 2,
        "é" | "e\u{301}" => 3,
        "Z" => 4,
        _ => 5,
    };
    let ranked = rank(left).cmp(&rank(right));
    // preserve ordinary fixture ordering outside the held locale cases
    if ranked == Ordering::Equal && rank(left) == 5 {
        left.cmp(right)
    } else {
        ranked
    }
}

// return the exact typed user expected for one successful fixture
fn expected_user(mode: &str) -> CurrentUser {
    match mode {
        "existing" => CurrentUser {
            app_metadata: Some(AppMetadata {
                tickets: Some(vec!["abc".into()]),
                ..AppMetadata::default()
            }),
            favorite_route_ids: Some(vec!["3".into(), "9".into()]),
            supporter: supporter_result("inactive").unwrap().ok(),
            user_id: Some("auth0|123".into()),
            user_metadata: None,
        },
        "empty" => CurrentUser {
            app_metadata: Some(AppMetadata::default()),
            favorite_route_ids: Some(vec![]),
            supporter: supporter_result("active").unwrap().ok(),
            user_id: Some("auth0|123".into()),
            user_metadata: None,
        },
        "legacy" => CurrentUser {
            app_metadata: Some(legacy_metadata()),
            favorite_route_ids: Some(vec![]),
            supporter: supporter_result("inactive").unwrap().ok(),
            user_id: Some("auth0|123".into()),
            user_metadata: None,
        },
        _ => panic!("unknown expected user fixture"),
    }
}

/// match every held current-user read case and effect order.
#[test]
fn matches_current_user_read_cases() {
    let user = verified_user();
    let wsf_status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise success, migration, failure, and head cases
    for row in include_str!("user_read_cases.tsv").lines().skip(1) {
        let [
            label,
            method,
            settings,
            metadata_changed,
            update,
            supporter,
            status,
            x_robots_tag,
            trace,
            expected,
        ]: [&str; 10] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("user read fixture column count");
        let effects = FixtureEffects {
            settings: Mutex::new(Some(settings_projection(
                settings,
                metadata_changed == "yes",
            ))),
            supporter: Mutex::new(supporter_result(supporter)),
            trace: Mutex::new(Vec::new()),
            update,
        };
        let method = match method {
            "GET" => HttpMethod::Get,
            "HEAD" => HttpMethod::Head,
            _ => panic!("unknown user fixture method"),
        };
        let response = settle(handle_get_current_user(&user, wsf_status, &effects));
        assert_eq!(response.metadata.status.to_string(), status, "{label}");
        assert_eq!(
            response.app_metadata_raw.is_some(),
            status == "200",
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
        assert_eq!(response.emits_body(method), method != HttpMethod::Head);
        match response.envelope {
            UserReadApiEnvelope::Route { body, .. } => {
                assert_eq!(*body, expected_user(expected), "{label}");
                assert_eq!(status, "200", "{label}");
            }
            UserReadApiEnvelope::ErrorHandler { body, .. } => {
                assert_eq!(body, UserReadErrorBody::InternalError, "{label}");
                assert_eq!(body.value(), "internal_error", "{label}");
                assert_eq!(expected, "error", "{label}");
            }
        }
        assert_eq!(effects.trace(), trace, "{label}");
    }
    assert_eq!(USER_READ_SCHEMA_SHA256.len(), 64);
    assert_eq!(USER_READ_SOURCE_SHA256.len(), 64);
    assert_eq!(
        AlertSubscriptionChannel::Cancellations.as_str(),
        "cancellations"
    );
    assert_eq!(
        SupporterLifecycleState::UnknownInactive.as_str(),
        "unknown-inactive"
    );
    assert_eq!(JsonValue::Null, JsonValue::Null);
}

/// reject any settings projection crossing the verified subject.
#[test]
fn rejects_cross_subject_settings_rows() {
    let user = verified_user();
    let effects = FixtureEffects {
        settings: Mutex::new(Some(Ok(UserSettingsProjection {
            app_metadata_changed: false,
            favorite_route_ids: vec![],
            normalized_app_metadata: normalized(AppMetadata::default()),
            subject: "auth0|other".into(),
        }))),
        supporter: Mutex::new(None),
        trace: Mutex::new(Vec::new()),
        update: "unused",
    };
    let response = settle(handle_get_current_user(
        &user,
        WsfStatus {
            core_ready: None,
            offline: false,
            warming: None,
        },
        &effects,
    ));
    assert_eq!(response.metadata.status, 500);
    assert_eq!(effects.trace(), "settings");
}

/// deduplicate exact IDs before stable locale collation on account reads.
#[test]
fn favorites_match_locale_compare_and_set_order() {
    let effects = FixtureEffects {
        settings: Mutex::new(Some(Ok(UserSettingsProjection {
            app_metadata_changed: false,
            favorite_route_ids: vec![
                "é".into(),
                "e\u{301}".into(),
                "é".into(),
                "Z".into(),
                "a".into(),
                "A".into(),
                "ä".into(),
            ],
            normalized_app_metadata: normalized(AppMetadata::default()),
            subject: "auth0|123".into(),
        }))),
        supporter: Mutex::new(supporter_result("inactive")),
        trace: Mutex::new(Vec::new()),
        update: "unused",
    };
    let response = settle(handle_get_current_user(
        &verified_user(),
        WsfStatus {
            core_ready: None,
            offline: false,
            warming: None,
        },
        &effects,
    ));
    let UserReadApiEnvelope::Route { body, .. } = response.envelope else {
        panic!("expected successful read response");
    };
    assert_eq!(
        body.favorite_route_ids,
        Some(vec![
            "a".into(),
            "A".into(),
            "ä".into(),
            "é".into(),
            "e\u{301}".into(),
            "Z".into(),
        ])
    );
}

/// keep the verified account proof scoped to this handler.
#[test]
fn authenticated_proof_remains_account_scoped() {
    assert_eq!(verified_user().into_subject(), "auth0|123");
}
