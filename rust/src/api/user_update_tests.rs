//! direct authenticated current-user update tests with inert effects

#![forbid(unsafe_code)]

#[path = "../jobs/alert_metadata_normalization.rs"]
pub mod alert_metadata_normalization;
#[path = "../jobs/alert_subscription_rules.rs"]
pub mod alert_subscription_rules;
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
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

// prove update responses and policies use the same canonical generated identities
#[test]
fn update_contracts_are_canonical_types() {
    let channel: generated_alert_subscriptions::AlertSubscriptionChannel =
        user_update::AlertSubscriptionChannel::WaitTimes;
    let state: generated_supporter::SupporterLifecycleState =
        user_update::SupporterLifecycleState::Grace;
    let value: generated_seo::JsonValue = user_update::JsonValue::Null;
    assert_eq!(channel.as_str(), "wait-times");
    assert_eq!(state.as_str(), "grace");
    assert_eq!(value, generated_seo::JsonValue::Null);
}

pub mod user_update;

use alert_metadata_normalization::{
    AlertMetadataJsonObject, AlertMetadataJsonValue, normalize_app_metadata,
};
use alert_subscription_rules::{
    AlertRule as PolicyAlertRule, AlertSubscriptionChannel as PolicyChannel,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use contract::WsfStatus;
use std::cmp::Ordering;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};
use user_update::{
    AlertRule, AlertSubscriptionChannel, AppMetadata, CurrentUser, SupporterLifecycleState,
    SupporterSummary, USER_UPDATE_SCHEMA_SHA256, USER_UPDATE_SOURCE_SHA256, UserUpdateApiEnvelope,
    UserUpdateEffects, UserUpdateErrorBody, UserUpdateJson, UserUpdateNormalizedMetadata,
    UserUpdateResponse, UserUpdateSettingsRequest, UserUpdateSettingsState,
    handle_post_current_user, sanitize_user_update,
};

type EffectResult<T> = Result<T, &'static str>;
type CapturedUpdate = (UserUpdateNormalizedMetadata, Option<Vec<String>>);

/// poll only intentionally ready fixture effects.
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

    /// return one validated account-update fixture.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = EffectResult<ValidatedJwt<'request>>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        assert_eq!(request.dpop_proof, None);
        assert_eq!(request.query_access_token, None);
        assert_eq!(request.body_access_token, None);
        assert!(!request.form_encoded);
        assert_eq!(request.method, "POST");
        assert_eq!(request.request_url, "https://fixture.invalid/api/user");
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(123.0),
            subject: Some("auth0|123".into()),
        }))
    }

    /// retain the fixture as non-revoked.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = EffectResult<bool>> + Send {
        assert_eq!(subject, "auth0|123");
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

/// obtain the unforgeable user proof through the real auth boundary.
fn verified_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "POST",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/user",
    };
    let mut effects = ProofEffects;
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("fixture authorization did not return a verified user"),
    }
}

/// build one ordered raw JSON object.
fn object(fields: Vec<(&str, UserUpdateJson)>) -> UserUpdateJson {
    UserUpdateJson::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.into(), value))
            .collect(),
    )
}

/// build one raw string array.
fn strings(values: &[&str]) -> UserUpdateJson {
    UserUpdateJson::Array(
        values
            .iter()
            .map(|value| UserUpdateJson::String((*value).into()))
            .collect(),
    )
}

/// build one raw number array.
fn numbers(values: &[f64]) -> UserUpdateJson {
    UserUpdateJson::Array(
        values
            .iter()
            .map(|value| UserUpdateJson::Number(*value))
            .collect(),
    )
}

/// build the complete allow-list fixture from the current controller test.
fn complex_input() -> UserUpdateJson {
    object(vec![
        (
            "app_metadata",
            object(vec![
                (
                    "alertRules",
                    UserUpdateJson::Array(vec![
                        object(vec![
                            ("channels", strings(&["delays", "bad-channel"])),
                            ("date", UserUpdateJson::String("2026-07-06".into())),
                            ("daysOfWeek", numbers(&[5.0, 1.0])),
                            ("endTime", UserUpdateJson::String("07:30".into())),
                            ("id", UserUpdateJson::String("morning".into())),
                            ("routeKey", UserUpdateJson::String("14:5".into())),
                            ("startTime", UserUpdateJson::String("06:00".into())),
                            ("terminalIds", strings(&["14", "bad"])),
                        ]),
                        object(vec![("bad", UserUpdateJson::Boolean(true))]),
                    ]),
                ),
                (
                    "alertSubscriptions",
                    object(vec![
                        ("5:14", strings(&["delays", "cancellations", "bad-channel"])),
                        ("bad", UserUpdateJson::String("not-array".into())),
                    ]),
                ),
                ("blocked", UserUpdateJson::Boolean(true)),
                ("favoriteRouteIds", strings(&["ignored"])),
                ("fcmToken", UserUpdateJson::String("token".into())),
                ("tickets", strings(&["abc"])),
            ]),
        ),
        ("blocked", UserUpdateJson::Boolean(true)),
        (
            "email",
            UserUpdateJson::String("attacker@example.com".into()),
        ),
        ("favoriteRouteIds", strings(&["9", "3", "9"])),
        (
            "user_metadata",
            object(vec![("isAuthenticated", UserUpdateJson::Boolean(false))]),
        ),
    ])
}

/// map one fixture input name to ordered raw JSON.
fn request_input(name: &str) -> UserUpdateJson {
    match name {
        "array" => UserUpdateJson::Array(Vec::new()),
        "empty" => object(Vec::new()),
        "empty-tickets" => object(vec![(
            "app_metadata",
            object(vec![("tickets", UserUpdateJson::Array(Vec::new()))]),
        )]),
        "empty-favorites" => object(vec![(
            "favoriteRouteIds",
            UserUpdateJson::Array(Vec::new()),
        )]),
        "complex" => complex_input(),
        _ => panic!("unknown user update input fixture"),
    }
}

/// build one canonical compact supporter response.
fn supporter_summary() -> SupporterSummary {
    SupporterSummary {
        active: false,
        active_until: None,
        ads_enabled: false,
        lifecycle_state: SupporterLifecycleState::None,
        resolved: true,
        revision: "v1:0:1".into(),
    }
}

/// convert ordered request JSON to the accepted policy JSON owner.
fn policy_value(value: &UserUpdateJson) -> AlertMetadataJsonValue {
    match value {
        UserUpdateJson::Null => AlertMetadataJsonValue::Null,
        UserUpdateJson::Boolean(value) => AlertMetadataJsonValue::Bool(*value),
        UserUpdateJson::Number(value) => AlertMetadataJsonValue::Number(*value),
        UserUpdateJson::String(value) => AlertMetadataJsonValue::String(value.clone()),
        UserUpdateJson::Array(values) => {
            AlertMetadataJsonValue::Array(values.iter().map(policy_value).collect())
        }
        UserUpdateJson::Object(fields) => {
            AlertMetadataJsonValue::Object(AlertMetadataJsonObject::new(
                fields
                    .iter()
                    .map(|(name, value)| (name.clone(), policy_value(value)))
                    .collect(),
            ))
        }
    }
}

/// convert accepted policy JSON back to ordered request JSON.
fn request_value(value: &AlertMetadataJsonValue) -> UserUpdateJson {
    match value {
        AlertMetadataJsonValue::Null => UserUpdateJson::Null,
        AlertMetadataJsonValue::Bool(value) => UserUpdateJson::Boolean(*value),
        AlertMetadataJsonValue::Number(value) => UserUpdateJson::Number(*value),
        AlertMetadataJsonValue::String(value) => UserUpdateJson::String(value.clone()),
        AlertMetadataJsonValue::Array(values) => {
            UserUpdateJson::Array(values.iter().map(request_value).collect())
        }
        AlertMetadataJsonValue::Object(object) => UserUpdateJson::Object(
            object
                .entries()
                .iter()
                .map(|(name, value)| (name.clone(), request_value(value)))
                .collect(),
        ),
    }
}

/// convert one accepted policy channel to the generated API contract.
const fn generated_channel(channel: PolicyChannel) -> AlertSubscriptionChannel {
    match channel {
        PolicyChannel::Cancellations => AlertSubscriptionChannel::Cancellations,
        PolicyChannel::Delays => AlertSubscriptionChannel::Delays,
        PolicyChannel::SailingUpdates => AlertSubscriptionChannel::SailingUpdates,
        PolicyChannel::ServiceAlerts => AlertSubscriptionChannel::ServiceAlerts,
        PolicyChannel::WaitTimes => AlertSubscriptionChannel::WaitTimes,
    }
}

/// convert one accepted policy rule to the generated API contract.
fn generated_rule(rule: &PolicyAlertRule) -> AlertRule {
    AlertRule {
        channels: rule
            .channels
            .iter()
            .copied()
            .map(generated_channel)
            .collect(),
        date: rule.date.clone(),
        days_of_week: rule.days_of_week.clone(),
        enabled: rule.enabled,
        end_time: rule.end_time.clone(),
        id: rule.id.clone(),
        nickname: rule.nickname.clone(),
        route_key: rule.route_key.clone(),
        start_time: rule.start_time.clone(),
        terminal_ids: rule.terminal_ids.clone(),
    }
}

/// normalize through the actual ordered source-policy owner used by persistence.
fn normalize_fixture(input: &UserUpdateJson) -> Option<UserUpdateNormalizedMetadata> {
    let UserUpdateJson::Object(fields) = input else {
        return None;
    };
    let mut source = AlertMetadataJsonObject::new(
        fields
            .iter()
            .map(|(name, value)| (name.clone(), policy_value(value)))
            .collect(),
    );
    // submitted ticket lists are rejected when any member is not a string
    if matches!(
        source.get("tickets"),
        Some(AlertMetadataJsonValue::Array(values))
            if values
                .iter()
                .any(|value| !matches!(value, AlertMetadataJsonValue::String(_)))
    ) {
        source.delete("tickets");
    }
    let normalized = normalize_app_metadata(&source, &[vec!["5".into(), "14".into()]])
        .expect("finite fixture metadata");
    let known = AppMetadata {
        alert_rules: normalized
            .typed_alert_rules()
            .map(|rules| rules.iter().map(generated_rule).collect()),
        alert_subscriptions: None,
        tickets: match normalized.raw().get("tickets") {
            Some(AlertMetadataJsonValue::Array(values)) => Some(
                values
                    .iter()
                    .filter_map(|value| match value {
                        AlertMetadataJsonValue::String(value) => Some(value.clone()),
                        _ => None,
                    })
                    .collect(),
            ),
            _ => None,
        },
        email_imported_tickets: None,
        subscribed_terminals: None,
        fcm_token: match normalized.raw().get("fcmToken") {
            Some(AlertMetadataJsonValue::Null) => Some(None),
            Some(AlertMetadataJsonValue::String(value)) => Some(Some(value.clone())),
            _ => None,
        },
    };
    Some(UserUpdateNormalizedMetadata::from_parts(
        known,
        request_value(&AlertMetadataJsonValue::Object(normalized.raw().clone())),
    ))
}

/// build one normalized settings row before the controller update.
fn settings_state(mode: &str) -> UserUpdateSettingsState {
    let raw = match mode {
        "legacy" => object(vec![
            ("subscribedTerminals", strings(&["14"])),
            ("tickets", strings(&["old"])),
        ]),
        "normal" => object(vec![
            ("tickets", strings(&["old"])),
            ("fcmToken", UserUpdateJson::String("old-token".into())),
        ]),
        _ => panic!("unknown settings fixture"),
    };
    UserUpdateSettingsState {
        app_metadata: normalize_fixture(&raw).expect("normalized settings fixture"),
        favorite_route_ids: vec!["8".into(), "8".into(), "2".into()],
        subject: "auth0|123".into(),
    }
}

/// build one normalized custom alert rule.
fn morning_rule() -> AlertRule {
    AlertRule {
        channels: vec![AlertSubscriptionChannel::Delays],
        date: Some("2026-07-06".into()),
        days_of_week: vec![1.0, 5.0],
        enabled: None,
        end_time: "07:30".into(),
        id: "morning".into(),
        nickname: None,
        route_key: "14:5".into(),
        start_time: "06:00".into(),
        terminal_ids: vec!["14".into()],
    }
}

/// build one converted route subscription rule.
fn route_rule() -> AlertRule {
    AlertRule {
        channels: vec![
            AlertSubscriptionChannel::Delays,
            AlertSubscriptionChannel::Cancellations,
        ],
        date: None,
        days_of_week: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0],
        enabled: None,
        end_time: "24:00".into(),
        id: "route-alert:14:5".into(),
        nickname: None,
        route_key: "14:5".into(),
        start_time: "00:00".into(),
        terminal_ids: vec!["5".into(), "14".into()],
    }
}

/// return the exact typed success response for one fixture.
fn expected_user(mode: &str) -> CurrentUser {
    let mut app_metadata = AppMetadata {
        fcm_token: Some(Some("old-token".into())),
        tickets: Some(vec!["old".into()]),
        ..AppMetadata::default()
    };
    let mut favorites = vec!["2".into(), "8".into()];
    match mode {
        "base" => {}
        "complex" => {
            app_metadata = AppMetadata {
                alert_rules: Some(vec![morning_rule(), route_rule()]),
                fcm_token: Some(Some("old-token".into())),
                tickets: Some(vec!["abc".into()]),
                ..AppMetadata::default()
            };
            favorites = vec!["3".into(), "9".into()];
        }
        "empty-tickets" => app_metadata.tickets = Some(Vec::new()),
        "empty-favorites" => favorites = Vec::new(),
        _ => panic!("unknown expected user fixture"),
    }
    CurrentUser {
        app_metadata: Some(app_metadata),
        favorite_route_ids: Some(favorites),
        supporter: Some(supporter_summary()),
        user_id: Some("auth0|123".into()),
        user_metadata: None,
    }
}

struct FixtureEffects {
    failure: &'static str,
    settings: UserUpdateSettingsState,
    trace: Mutex<Vec<String>>,
    update: Mutex<Option<CapturedUpdate>>,
}

impl FixtureEffects {
    /// return the exact effect order.
    fn trace(&self) -> String {
        self.trace
            .lock()
            .expect("user update trace poisoned")
            .join(",")
    }
}

impl UserUpdateEffects for FixtureEffects {
    type Error = &'static str;

    /// consume one subject-scoped settings fixture.
    fn find_or_create_settings<'effect>(
        &'effect self,
        request: UserUpdateSettingsRequest<'effect>,
    ) -> impl Future<Output = EffectResult<UserUpdateSettingsState>> + Send + 'effect {
        assert_eq!(request.subject, "auth0|123");
        assert_eq!(request.defaults.app_metadata, AppMetadata::default());
        assert!(request.defaults.favorite_route_ids.is_empty());
        self.trace
            .lock()
            .expect("user update trace poisoned")
            .push("find".into());
        ready(match self.failure {
            "find" => Err("find"),
            _ => Ok(self.settings.clone()),
        })
    }

    /// preserve current source locale collation for route identifiers.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        fixture_favorite_compare(left, right)
    }

    /// delegate all metadata policy and ordering to the accepted normalization owner.
    fn normalize_app_metadata(
        &self,
        input: &UserUpdateJson,
    ) -> Option<UserUpdateNormalizedMetadata> {
        normalize_fixture(input)
    }

    /// preserve simple ticket IDs without provider access.
    fn saved_ticket_lookup_id(&self, saved_ticket: &str) -> String {
        saved_ticket.into()
    }

    /// capture the coherent normalized update before later effects.
    fn update_settings<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&'effect [String]>,
    ) -> impl Future<Output = EffectResult<()>> + Send + 'effect {
        assert_eq!(subject, "auth0|123");
        self.trace
            .lock()
            .expect("user update trace poisoned")
            .push("update".into());
        *self.update.lock().expect("user update capture poisoned") = Some((
            app_metadata.clone(),
            favorite_route_ids.map(<[String]>::to_vec),
        ));
        ready(match self.failure {
            "update" => Err("update"),
            "wallet-conflict" => Err("wallet-conflict"),
            _ => Ok(()),
        })
    }

    /// propagate only a known wallet conflict to the private API response
    fn is_ticket_wallet_conflict(&self, error: &Self::Error) -> bool {
        *error == "wallet-conflict"
    }

    /// capture ticket cleanup after settings persistence.
    fn delete_unsaved_user_tickets<'effect>(
        &'effect self,
        subject: &'effect str,
        saved_ticket_lookup_ids: &'effect [String],
    ) -> impl Future<Output = EffectResult<()>> + Send + 'effect {
        assert_eq!(subject, "auth0|123");
        self.trace
            .lock()
            .expect("user update trace poisoned")
            .push(format!("cleanup:{}", saved_ticket_lookup_ids.join("|")));
        ready(match self.failure {
            "cleanup" => Err("cleanup"),
            _ => Ok(()),
        })
    }

    /// read supporter state only after all requested settings effects.
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = EffectResult<SupporterSummary>> + Send + 'effect {
        assert_eq!(subject, "auth0|123");
        self.trace
            .lock()
            .expect("user update trace poisoned")
            .push("supporter".into());
        ready(match self.failure {
            "supporter" => Err("supporter"),
            _ => Ok(supporter_summary()),
        })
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

/// compare one route response with its fixture classification.
fn assert_response(response: UserUpdateResponse, expected: &str, label: &str) {
    assert_eq!(
        response.app_metadata_raw.is_some(),
        expected != "internal_error",
        "{label}"
    );
    assert_eq!(response.metadata.cache_control, "no-store", "{label}");
    assert_eq!(response.metadata.cdn_cache_control, "no-store", "{label}");
    assert_eq!(response.metadata.surrogate_control, "no-store", "{label}");
    assert_eq!(
        response.metadata.content_type, "application/json; charset=utf-8",
        "{label}"
    );
    match response.envelope {
        UserUpdateApiEnvelope::Route { body, .. } => {
            assert_eq!(*body, expected_user(expected), "{label}");
            assert_eq!(response.metadata.status, 200, "{label}");
            assert_eq!(response.metadata.x_robots_tag, None, "{label}");
        }
        UserUpdateApiEnvelope::ErrorHandler { body, .. } => {
            assert_eq!(body, UserUpdateErrorBody::InternalError, "{label}");
            assert_eq!(body.value(), expected, "{label}");
            assert_eq!(response.metadata.status, 500, "{label}");
            assert_eq!(
                response.metadata.x_robots_tag,
                Some("noindex, noarchive"),
                "{label}"
            );
        }
    }
}

/// match every held controller case and effect order.
#[test]
fn matches_current_user_update_cases() {
    let user = verified_user();
    let wsf_status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise sanitization, migration, ordering, optional fields, and failures
    for row in include_str!("user_update_cases.tsv").lines().skip(1) {
        let [
            label,
            input,
            settings,
            failure,
            status,
            x_robots_tag,
            trace,
            expected,
        ]: [&str; 8] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("user update fixture column count");
        let effects = FixtureEffects {
            failure,
            settings: settings_state(settings),
            trace: Mutex::new(Vec::new()),
            update: Mutex::new(None),
        };
        let response = settle(handle_post_current_user(
            &user,
            &request_input(input),
            wsf_status,
            &effects,
        ));
        assert_eq!(response.metadata.status.to_string(), status, "{label}");
        assert_eq!(
            response.metadata.x_robots_tag,
            (x_robots_tag != "-").then_some(x_robots_tag),
            "{label}"
        );
        assert_response(response, expected, label);
        assert_eq!(effects.trace(), trace, "{label}");
    }
    assert_eq!(USER_UPDATE_SCHEMA_SHA256.len(), 64);
    assert_eq!(USER_UPDATE_SOURCE_SHA256.len(), 64);
}

/// keep absent, null, invalid list, and empty list states distinct.
#[test]
fn nested_optional_fields_remain_distinct() {
    let effects = FixtureEffects {
        failure: "none",
        settings: settings_state("normal"),
        trace: Mutex::new(Vec::new()),
        update: Mutex::new(None),
    };
    let input = object(vec![
        (
            "app_metadata",
            object(vec![
                ("alertRules", UserUpdateJson::Array(Vec::new())),
                ("fcmToken", UserUpdateJson::Null),
                (
                    "tickets",
                    UserUpdateJson::Array(vec![
                        UserUpdateJson::String("abc".into()),
                        UserUpdateJson::Number(2.0),
                    ]),
                ),
            ]),
        ),
        (
            "favoriteRouteIds",
            UserUpdateJson::Array(vec![
                UserUpdateJson::String("9".into()),
                UserUpdateJson::Boolean(true),
            ]),
        ),
    ]);
    let sanitized = sanitize_user_update(&input, &effects);
    assert_eq!(sanitized.favorite_route_ids, None);
    assert_eq!(
        sanitized.app_metadata,
        Some(AppMetadata {
            alert_rules: Some(Vec::new()),
            fcm_token: Some(None),
            ..AppMetadata::default()
        })
    );
}

/// deduplicate exact IDs before stable locale collation on account updates.
#[test]
fn favorites_match_locale_compare_and_set_order() {
    let effects = FixtureEffects {
        failure: "none",
        settings: settings_state("normal"),
        trace: Mutex::new(Vec::new()),
        update: Mutex::new(None),
    };
    let sanitized = sanitize_user_update(
        &object(vec![(
            "favoriteRouteIds",
            strings(&["é", "e\u{301}", "é", "Z", "a", "A", "ä"]),
        )]),
        &effects,
    );
    assert_eq!(
        sanitized.favorite_route_ids,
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

/// build one valid raw rule with source-owned fields around canonical fields.
fn ordered_unknown_rule(id: &str, nickname: &str) -> UserUpdateJson {
    object(vec![
        ("unknownFirst", UserUpdateJson::String("first".into())),
        ("channels", strings(&["delays"])),
        ("unknownBetween", UserUpdateJson::String("between".into())),
        ("daysOfWeek", numbers(&[1.0])),
        ("endTime", UserUpdateJson::String("07:30".into())),
        ("id", UserUpdateJson::String(id.into())),
        ("nickname", UserUpdateJson::String(nickname.into())),
        ("routeKey", UserUpdateJson::String("14:5".into())),
        ("startTime", UserUpdateJson::String("06:00".into())),
        ("terminalIds", strings(&["14"])),
        (
            "nestedExtra",
            object(vec![
                ("z", UserUpdateJson::Number(1.0)),
                ("10", UserUpdateJson::String("ten".into())),
                ("2", UserUpdateJson::String("two".into())),
                ("a", UserUpdateJson::Number(2.0)),
            ]),
        ),
    ])
}

/// return object field names from one ordered raw carrier.
fn field_names(value: &UserUpdateJson) -> Vec<&str> {
    let UserUpdateJson::Object(fields) = value else {
        panic!("expected ordered object");
    };
    fields.iter().map(|(name, _)| name.as_str()).collect()
}

/// return the first normalized rule from one ordered metadata carrier.
fn first_rule(value: &UserUpdateJson) -> &UserUpdateJson {
    let UserUpdateJson::Object(fields) = value else {
        panic!("expected metadata object");
    };
    let UserUpdateJson::Array(rules) = fields
        .iter()
        .find_map(|(name, value)| (name == "alertRules").then_some(value))
        .expect("alert rules")
    else {
        panic!("expected alert rule array");
    };
    &rules[0]
}

/// retain exact own-field ordering through replacement and partial merge.
#[test]
fn ordered_unknown_fields_survive_replacement_and_partial_merge() {
    let submitted_rule = ordered_unknown_rule("replacement", "  Harbor  ");
    let effects = FixtureEffects {
        failure: "none",
        settings: settings_state("normal"),
        trace: Mutex::new(Vec::new()),
        update: Mutex::new(None),
    };
    let response = settle(handle_post_current_user(
        &verified_user(),
        &object(vec![(
            "app_metadata",
            object(vec![(
                "alertRules",
                UserUpdateJson::Array(vec![submitted_rule]),
            )]),
        )]),
        WsfStatus {
            core_ready: None,
            offline: false,
            warming: None,
        },
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    let raw = response.app_metadata_raw.expect("ordered response carrier");
    let rule = first_rule(&raw);
    assert_eq!(
        field_names(rule),
        [
            "unknownFirst",
            "channels",
            "unknownBetween",
            "daysOfWeek",
            "endTime",
            "id",
            "routeKey",
            "startTime",
            "terminalIds",
            "nestedExtra",
            "nickname",
        ]
    );
    let UserUpdateJson::Object(rule_fields) = rule else {
        unreachable!("checked rule object");
    };
    let nested = rule_fields
        .iter()
        .find_map(|(name, value)| (name == "nestedExtra").then_some(value))
        .expect("nested source field");
    assert_eq!(field_names(nested), ["2", "10", "z", "a"]);
    let captured = effects
        .update
        .lock()
        .expect("user update capture poisoned")
        .clone()
        .expect("captured replacement");
    assert_eq!(captured.0.raw(), &raw);

    let mut stored = settings_state("normal");
    stored.app_metadata = captured.0;
    let partial_effects = FixtureEffects {
        failure: "none",
        settings: stored,
        trace: Mutex::new(Vec::new()),
        update: Mutex::new(None),
    };
    let response = settle(handle_post_current_user(
        &verified_user(),
        &object(vec![(
            "app_metadata",
            object(vec![("tickets", strings(&["new-ticket"]))]),
        )]),
        WsfStatus {
            core_ready: None,
            offline: false,
            warming: None,
        },
        &partial_effects,
    ));
    assert_eq!(response.metadata.status, 200);
    let partial_raw = response.app_metadata_raw.expect("partial response carrier");
    assert_eq!(field_names(first_rule(&partial_raw)), field_names(rule));
    let partial = partial_effects
        .update
        .lock()
        .expect("user update capture poisoned")
        .clone()
        .expect("captured partial merge");
    assert_eq!(partial.0.raw(), &partial_raw);
    assert_eq!(partial.0.known().tickets, Some(vec!["new-ticket".into()]));
}

/// keep the verified account proof scoped to this handler.
#[test]
fn authenticated_proof_remains_update_scoped() {
    assert_eq!(verified_user().into_subject(), "auth0|123");
}

/// server-owned import provenance cannot be supplied on a legacy write
#[test]
fn ignores_submitted_email_import_provenance() {
    let effects = FixtureEffects {
        failure: "none",
        settings: settings_state("normal"),
        trace: Mutex::new(Vec::new()),
        update: Mutex::new(None),
    };
    let input = object(vec![(
        "app_metadata",
        object(vec![("emailImportedTickets", strings(&["private"]))]),
    )]);
    assert_eq!(sanitize_user_update(&input, &effects).app_metadata, None);
}

/// a stale legacy wallet edit cannot reach cleanup or leak settings
#[test]
fn protected_wallet_conflict_is_typed_and_no_store() {
    let effects = FixtureEffects {
        failure: "wallet-conflict",
        settings: settings_state("normal"),
        trace: Mutex::new(Vec::new()),
        update: Mutex::new(None),
    };
    let user = verified_user();
    let input = object(vec![(
        "app_metadata",
        object(vec![("tickets", strings(&["stale"]))]),
    )]);
    let response = settle(handle_post_current_user(
        &user,
        &input,
        WsfStatus {
            core_ready: None,
            offline: false,
            warming: None,
        },
        &effects,
    ));
    assert_eq!(response.metadata.status, 409);
    assert_eq!(response.metadata.cache_control, "no-store");
    assert!(response.app_metadata_raw.is_none());
    assert!(matches!(
        response.envelope,
        UserUpdateApiEnvelope::ErrorHandler {
            body: UserUpdateErrorBody::TicketWalletChanged,
            ..
        }
    ));
    assert_eq!(effects.trace(), "find,update");
}
