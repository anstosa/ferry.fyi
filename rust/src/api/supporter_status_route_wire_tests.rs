use super::*;
use crate::{
    api::supporter_status_route::{
        SupporterCheckoutAvailability, SupporterLifecycleState, SupporterPlanInterval,
        SupporterSource, SupporterStatusEffectOutcome, SupporterStore,
    },
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        buffered_response::ContentLengthPlan,
    },
};
use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Poll only intentionally ready fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending supporter wire fixture"),
    }
}

struct FixtureAuth;

impl AuthEffects for FixtureAuth {
    type Error = ();

    /// Return one fixed already-verified fixture identity.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        _request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|supporter".into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: Some("fixture-token"),
        }))
    }

    /// Keep the fixture token admitted after the watermark check.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        ready(Ok(false))
    }
}

/// Mint one identity through the actual required-auth constructor boundary.
fn authorized_user() -> crate::http::application_auth::AuthorizedUser<'static> {
    let mut effects = FixtureAuth;
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            body_access_token: None,
            dpop_proof: None,
            form_encoded: false,
            method: "GET",
            query_access_token: None,
            request_url: "https://fixture.invalid/api/supporter",
        },
        &mut effects,
    ))
    .expect("fixture authorization must succeed");
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture authorization did not admit a user")
        }
    }
}

/// Build one full source-ordered supporter status with escaping and null coverage.
fn supporter_status() -> SupporterStatus {
    SupporterStatus {
        active: true,
        active_until: Some("2027-01-02T03:04:05.000Z".into()),
        ads_enabled: false,
        lifecycle_state: SupporterLifecycleState::Active,
        resolved: true,
        revision: "v1:1:2".into(),
        app_user_id: "fixture-\"customer\"\n".into(),
        checkout_availability: SupporterCheckoutAvailability {
            android: true,
            ios: false,
            web: true,
        },
        degraded_code: None,
        last_reconciled_at: Some("2026-11-23T00:00:00.000Z".into()),
        last_verified_at: Some("2026-11-23T00:00:01.000Z".into()),
        supporter_badge_visible: true,
        sources: vec![SupporterSource {
            active_until: None,
            lifecycle_state: SupporterLifecycleState::Active,
            plan_interval: SupporterPlanInterval::Month,
            product_identifier: "supporter_monthly".into(),
            store: SupporterStore::RcBilling,
            will_renew: true,
        }],
    }
}

struct FixtureEffects {
    get: &'static str,
    reconcile: &'static str,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl SupporterStatusEffects for FixtureEffects {
    /// Record one token-bound status read before selecting its fixture outcome.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        self.trace
            .lock()
            .expect("supporter wire trace poisoned")
            .push("get");
        ready(outcome(self.get))
    }

    /// Record reconciliation before selecting its provider fixture outcome.
    fn reconcile<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        self.trace
            .lock()
            .expect("supporter wire trace poisoned")
            .push("reconcile");
        ready(outcome(self.reconcile))
    }
}

/// Map one closed fixture state to the existing route effect union.
fn outcome(state: &str) -> SupporterStatusEffectOutcome {
    match state {
        "success" => SupporterStatusEffectOutcome::Status(supporter_status()),
        "unauthorized" => SupporterStatusEffectOutcome::Unauthorized,
        "failed" => SupporterStatusEffectOutcome::Failed,
        value => panic!("unexpected supporter wire effect fixture: {value}"),
    }
}

struct FixtureStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl SupporterStatusRouteStatusPort for FixtureStatus {
    /// Record the final status sample after all supporter effects.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace
            .lock()
            .expect("supporter wire trace poisoned")
            .push("status");
        READY
    }
}

/// Hex-encode exact response bytes without an external fixture package.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // Preserve every response byte in transmission order.
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// Project one wire response into the differential fixture protocol.
fn row(
    name: &str,
    response: &SupporterStatusWireResponse,
    method: &'static str,
    trace: &Arc<Mutex<Vec<&'static str>>>,
) -> String {
    let plan = match method {
        "GET" => response.plan_read(SupporterStatusReadMethod::Get, Freshness::default()),
        "HEAD" => response.plan_read(SupporterStatusReadMethod::Head, Freshness::default()),
        "POST" => response.plan_post(Freshness::default()),
        value => panic!("unexpected supporter wire method: {value}"),
    };
    let content_length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => "-".into(),
    };
    let wire = plan.body.map_or_else(String::new, hex);
    let metadata = &response.metadata;
    [
        name.into(),
        plan.status.to_string(),
        metadata.cache_control.into(),
        metadata.cdn_cache_control.into(),
        metadata.surrogate_control.into(),
        metadata.content_type.into(),
        metadata.x_robots_tag.into(),
        metadata.www_authenticate.as_deref().unwrap_or("-").into(),
        content_length,
        plan.etag.as_deref().unwrap_or("-").into(),
        wire,
        trace
            .lock()
            .expect("supporter wire trace poisoned")
            .join(","),
    ]
    .join("\t")
}

/// Execute one representative route case through its actual adapter.
fn fixture_row(
    name: &str,
    method: &'static str,
    reconcile: &'static str,
    get: &'static str,
) -> String {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = FixtureEffects {
        get,
        reconcile,
        trace: Arc::clone(&trace),
    };
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let response = if method == "POST" {
        settle(reconcile_supporter_status_wire(
            &user,
            &effects,
            &mut status,
        ))
    } else {
        settle(get_supporter_status_wire(&user, &effects, &mut status))
    }
    .expect("supporter fixture serialization must succeed");
    row(name, &response, method, &trace)
}

#[test]
fn actual_controller_rows_preserve_bytes_metadata_and_final_status_timing() {
    let rows = [
        fixture_row("get-status", "GET", "failed", "success"),
        fixture_row("head-status", "HEAD", "failed", "success"),
        fixture_row("get-stale", "GET", "failed", "unauthorized"),
        fixture_row("get-failure", "GET", "failed", "failed"),
        fixture_row("reconcile-complete", "POST", "success", "failed"),
        fixture_row("reconcile-stale", "POST", "unauthorized", "failed"),
        fixture_row("reconcile-pending", "POST", "failed", "success"),
        fixture_row("reconcile-unavailable", "POST", "failed", "failed"),
    ];
    println!("supporter status route oracle begin");
    // Emit one ordered row per actual TypeScript fixture case.
    for row in rows {
        println!("{row}");
    }
    // the existing preference route returns the exact same full status contract
    for (name, state, enabled) in [
        ("preferences-success", "success", Some(true)),
        ("preferences-invalid", "success", None),
        ("preferences-stale", "unauthorized", Some(true)),
        ("preferences-failure", "failed", Some(true)),
    ] {
        println!("{}", preference_row(name, state, enabled));
    }
    println!("supporter status route oracle end");
}

#[test]
fn optional_wsf_fields_are_omitted_while_supporter_nulls_remain_explicit() {
    let user = authorized_user();
    let effects = FixtureEffects {
        get: "success",
        reconcile: "failed",
        trace: Arc::new(Mutex::new(Vec::new())),
    };
    let response = crate::api::supporter_status_route::handle_get_supporter(
        &user,
        WsfStatus {
            core_ready: None,
            offline: true,
            warming: None,
        },
        &effects,
    );
    let response = settle(response);
    let wire = encode_supporter_status_response(&response).unwrap();
    let text = std::str::from_utf8(wire.representation()).unwrap();
    assert!(text.starts_with(r#"{"wsfStatus":{"offline":true},"body":{"active":true"#));
    assert!(text.contains(r#""degradedCode":null"#));
    assert!(text.contains(r#""activeUntil":null,"lifecycleState":"active""#));
}

#[test]
fn common_auth_challenge_metadata_survives_wire_encoding() {
    let response = crate::api::supporter_status_route::supporter_status_pre_router_failure(
        crate::api::supporter_status_route::SupporterStatusPreRouterFailure::Rejected {
            www_authenticate: Some("Bearer realm=\"fixture\"".into()),
        },
        READY,
    );
    let wire = encode_supporter_status_response(&response).unwrap();
    assert_eq!(wire.metadata.status, 401);
    assert_eq!(
        wire.metadata.www_authenticate.as_deref(),
        Some("Bearer realm=\"fixture\"")
    );
    assert_eq!(
        wire.representation(),
        br#"{"body":{"error":"unauthorized"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
}

#[test]
fn head_retains_get_length_and_validator_without_body_bytes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = FixtureEffects {
        get: "success",
        reconcile: "failed",
        trace: Arc::clone(&trace),
    };
    let mut status = FixtureStatus { trace };
    let response = settle(get_supporter_status_wire(
        &authorized_user(),
        &effects,
        &mut status,
    ))
    .unwrap();
    let get = response.plan_read(SupporterStatusReadMethod::Get, Freshness::default());
    let head = response.plan_read(SupporterStatusReadMethod::Head, Freshness::default());
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);
    assert_eq!(get.body, Some(response.representation()));
    assert_eq!(head.body, None);
}

use crate::api::{
    supporter_preferences::{SupporterPreferencesEffectOutcome, SupporterPreferencesEffects},
    supporter_preferences_route_wire::update_supporter_preferences_wire,
};
use js_json_text::{Json, Kind};

/// Capture the one permitted preference effect using the same source status fixture.
impl SupporterPreferencesEffects for FixtureEffects {
    /// Return an ordinary token-bound effect outcome after recording the existing operation.
    fn set_ads_enabled<'a>(
        &'a self,
        subject: &'a str,
        issued_at_seconds: f64,
        ads_enabled: bool,
    ) -> impl Future<Output = SupporterPreferencesEffectOutcome> + Send + 'a {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        assert!(ads_enabled);
        self.trace.lock().unwrap().push("preferences");
        ready(match self.get {
            "success" => {
                let mut status = supporter_status();
                status.ads_enabled = ads_enabled;
                SupporterPreferencesEffectOutcome::Updated(status)
            }
            "unauthorized" => SupporterPreferencesEffectOutcome::Unauthorized,
            "failed" => SupporterPreferencesEffectOutcome::Failed,
            _ => unreachable!(),
        })
    }
}

/// A decoded preference object containing either its boolean field or no field.
struct PreferenceJson(Option<bool>);

impl Json for PreferenceJson {
    type Node = usize;

    /// Lend the actual ordinary object and optional boolean value.
    fn kind(&self, node: usize) -> Kind<'_> {
        // root identity is separate from the sole present field
        if node == 0 {
            Kind::Object
        } else {
            Kind::Bool(self.0.unwrap())
        }
    }

    /// Expose the single actual source field if present.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        (node == 0 && name == "adsEnabled" && self.0.is_some()).then_some(1)
    }

    /// No arrays are needed for these ordinary preference fixtures.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// No array items are reachable in the fixture.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

/// Compare the actual typed preference effect and route serializer against the Node row.
fn preference_row(name: &str, state: &'static str, enabled: Option<bool>) -> String {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = FixtureEffects {
        get: state,
        reconcile: "failed",
        trace: Arc::clone(&trace),
    };
    let mut status = FixtureStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let response = settle(update_supporter_preferences_wire(
        &user,
        &PreferenceJson(enabled),
        Some(0),
        || status.wsf_status(),
        &effects,
    ))
    .unwrap();
    let plan = response.plan_put(Freshness::default());
    let ContentLengthPlan::Set(length) = plan.content_length else {
        panic!("preference response must retain its exact JSON length");
    };
    let metadata = response.metadata;
    [
        name.into(),
        plan.status.to_string(),
        metadata.cache_control.into(),
        metadata.cdn_cache_control.into(),
        metadata.surrogate_control.into(),
        metadata.content_type.into(),
        metadata.x_robots_tag.into(),
        "-".into(),
        length.to_string(),
        plan.etag.as_deref().unwrap_or("-").into(),
        plan.body.map_or_else(String::new, hex),
        trace.lock().unwrap().join(","),
    ]
    .join("\t")
}
