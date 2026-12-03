use super::*;
use crate::{
    api::{
        user_delete::{
            AccountDeletionResult, AccountDeletionStatus, UserDeleteAcknowledgement,
            UserDeleteConfirmation, UserDeleteEffectOutcome,
        },
        user_read::{
            AppMetadata as ReadAppMetadata, UserReadNormalizedMetadata, UserSettingsProjection,
            UserSettingsReadRequest,
        },
        user_update::{
            AppMetadata as UpdateAppMetadata, UserUpdateNormalizedMetadata,
            UserUpdateSettingsRequest, UserUpdateSettingsState,
        },
    },
    contract::generated_supporter::SupporterLifecycleState,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        buffered_response::ContentLengthPlan,
    },
};
use core::{cmp::Ordering, future::Future};
use std::{
    future::ready,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "auth0|user";
const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("user route fixture remained pending"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one verified current-user identity.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: request.authorization,
        }))
    }

    /// keep the fixture identity above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        ready(Ok(false))
    }
}

/// authorize through the same verified identity constructor as production routes.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://fixture.invalid/api/user",
    };
    match settle(authorize(AuthMode::Required, input, &mut AuthFixture)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture was not authorized")
        }
    }
}

/// retain the exact compact supporter constructor values used by TypeScript.
fn supporter() -> SupporterSummary {
    SupporterSummary {
        active: true,
        active_until: None,
        ads_enabled: false,
        lifecycle_state: SupporterLifecycleState::Grace,
        resolved: true,
        revision: "v1:2:3".into(),
    }
}

/// preserve source-normalized metadata property order for read fixtures.
fn read_metadata() -> UserReadNormalizedMetadata {
    UserReadNormalizedMetadata::from_parts(
        ReadAppMetadata {
            alert_rules: Some(Vec::new()),
            tickets: Some(vec!["qr:abc".into()]),
            fcm_token: Some(None),
            ..ReadAppMetadata::default()
        },
        UserReadJson::Object(vec![
            ("alertRules".into(), UserReadJson::Array(Vec::new())),
            (
                "tickets".into(),
                UserReadJson::Array(vec![UserReadJson::String("qr:abc".into())]),
            ),
            ("fcmToken".into(), UserReadJson::Null),
        ]),
    )
}

/// preserve source-normalized metadata property order for update fixtures.
fn update_metadata() -> UserUpdateNormalizedMetadata {
    UserUpdateNormalizedMetadata::from_parts(
        UpdateAppMetadata {
            alert_rules: Some(Vec::new()),
            tickets: Some(vec!["qr:abc".into()]),
            fcm_token: Some(None),
            ..UpdateAppMetadata::default()
        },
        UserUpdateJson::Object(vec![
            ("alertRules".into(), UserUpdateJson::Array(Vec::new())),
            (
                "tickets".into(),
                UserUpdateJson::Array(vec![UserUpdateJson::String("qr:abc".into())]),
            ),
            ("fcmToken".into(), UserUpdateJson::Null),
        ]),
    )
}

/// append one observed effect without weakening ordering assertions.
fn record(trace: &Arc<Mutex<Vec<&'static str>>>, event: &'static str) {
    trace.lock().unwrap().push(event);
}

struct ReadEffectsFixture {
    fail_read: bool,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserReadEffects for ReadEffectsFixture {
    type Error = ();

    /// return one subject-scoped normalized settings projection.
    fn read_settings<'effect>(
        &'effect self,
        request: UserSettingsReadRequest<'effect>,
    ) -> impl Future<Output = Result<UserSettingsProjection, Self::Error>> + Send + 'effect {
        assert_eq!(request.subject, SUBJECT);
        record(&self.trace, "read");
        // select the private lookup failure fixture
        ready(if self.fail_read {
            Err(())
        } else {
            Ok(UserSettingsProjection {
                app_metadata_changed: false,
                favorite_route_ids: vec!["sea-bi".into(), "ana-sj".into(), "sea-bi".into()],
                normalized_app_metadata: read_metadata(),
                subject: SUBJECT.into(),
            })
        })
    }

    /// reproduce the fixture's source locale ordering.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// reject an unexpected metadata migration in the stable fixture.
    async fn update_app_metadata<'effect>(
        &'effect self,
        _subject: &'effect str,
        _app_metadata: &'effect UserReadNormalizedMetadata,
    ) -> Result<(), Self::Error> {
        panic!("unchanged fixture metadata was persisted")
    }

    /// resolve the supporter projection after settings lookup.
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        record(&self.trace, "supporter");
        ready(Ok(supporter()))
    }
}

struct UpdateEffectsFixture {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserUpdateEffects for UpdateEffectsFixture {
    type Error = ();

    /// return one subject-scoped stored settings state.
    fn find_or_create_settings<'effect>(
        &'effect self,
        request: UserUpdateSettingsRequest<'effect>,
    ) -> impl Future<Output = Result<UserUpdateSettingsState, Self::Error>> + Send + 'effect {
        assert_eq!(request.subject, SUBJECT);
        record(&self.trace, "read");
        ready(Ok(UserUpdateSettingsState {
            app_metadata: update_metadata(),
            favorite_route_ids: vec!["sea-bi".into(), "ana-sj".into(), "sea-bi".into()],
            subject: SUBJECT.into(),
        }))
    }

    /// reproduce the fixture's source locale ordering.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// reject normalization because the submitted fixture has no metadata update.
    fn normalize_app_metadata(
        &self,
        _input: &UserUpdateJson,
    ) -> Option<UserUpdateNormalizedMetadata> {
        panic!("null update unexpectedly requested metadata normalization")
    }

    /// reject ticket lookup because the submitted fixture has no ticket update.
    fn saved_ticket_lookup_id(&self, _saved_ticket: &str) -> String {
        panic!("null update unexpectedly requested ticket lookup")
    }

    /// persist normalized settings before resolving the supporter projection.
    fn update_settings<'effect>(
        &'effect self,
        subject: &'effect str,
        app_metadata: &'effect UserUpdateNormalizedMetadata,
        favorite_route_ids: Option<&'effect [String]>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(app_metadata, &update_metadata());
        assert_eq!(favorite_route_ids, None);
        record(&self.trace, "update");
        ready(Ok(()))
    }

    /// reject ticket cleanup because the submitted fixture has no ticket update.
    async fn delete_unsaved_user_tickets<'effect>(
        &'effect self,
        _subject: &'effect str,
        _saved_ticket_lookup_ids: &'effect [String],
    ) -> Result<(), Self::Error> {
        panic!("null update unexpectedly requested ticket cleanup")
    }

    /// resolve the supporter projection after settings persistence.
    fn supporter_summary<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<SupporterSummary, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        record(&self.trace, "supporter");
        ready(Ok(supporter()))
    }
}

#[derive(Clone, Copy)]
enum DeleteMode {
    Complete,
    Acknowledgement,
    Failed,
}

struct DeleteEffectsFixture {
    mode: DeleteMode,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserDeleteEffects for DeleteEffectsFixture {
    /// return the selected inert account-service outcome.
    fn delete_account<'effect>(
        &'effect self,
        subject: &'effect str,
        continuing_billing_acknowledged: bool,
    ) -> impl Future<Output = UserDeleteEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert!(!continuing_billing_acknowledged);
        record(&self.trace, "delete");
        ready(match self.mode {
            DeleteMode::Complete => UserDeleteEffectOutcome::Complete(AccountDeletionResult {
                status: AccountDeletionStatus::Complete,
            }),
            DeleteMode::Acknowledgement => {
                UserDeleteEffectOutcome::ContinuingBillingAcknowledgementRequired
            }
            DeleteMode::Failed => UserDeleteEffectOutcome::Failed,
        })
    }
}

struct StatusFixture {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl UserRouteStatusPort for StatusFixture {
    /// record the final status sample after the selected route effects.
    fn wsf_status(&mut self) -> WsfStatus {
        record(&self.trace, "status");
        READY
    }
}

/// hex-encode exact response bytes without an external fixture dependency.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // preserve every response byte in transmission order.
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// project one buffered response into the differential protocol.
fn row(name: &str, response: &UserWireResponse, method: &str) -> String {
    let plan = match method {
        "GET" => response.plan_read(UserReadMethod::Get, Freshness::default()),
        "HEAD" => response.plan_read(UserReadMethod::Head, Freshness::default()),
        "POST" => response.plan_post(Freshness::default()),
        "DELETE" => response.plan_delete(Freshness::default()),
        _ => panic!("unsupported fixture method"),
    };
    let content_length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => "-".into(),
    };
    [
        name.into(),
        plan.status.to_string(),
        response.metadata.cache_control.into(),
        response.metadata.cdn_cache_control.into(),
        response.metadata.surrogate_control.into(),
        response.metadata.content_type.into(),
        response.metadata.x_robots_tag.unwrap_or("-").into(),
        content_length,
        plan.etag.as_deref().unwrap_or("-").into(),
        plan.body.map_or_else(String::new, hex),
    ]
    .join("\t")
}

/// execute one successful read or implicit-head fixture.
fn read_success(method: UserReadMethod) -> UserWireResponse {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = ReadEffectsFixture {
        fail_read: false,
        trace: Arc::clone(&trace),
    };
    let mut status = StatusFixture {
        trace: Arc::clone(&trace),
    };
    let response = settle(get_current_user_wire(
        &authorized_user(),
        &effects,
        &mut status,
    ))
    .unwrap();
    assert_eq!(*trace.lock().unwrap(), ["read", "supporter", "status"]);
    let plan = response.plan_read(method, Freshness::default());
    assert_eq!(
        plan.content_length,
        ContentLengthPlan::Set(response.representation().len())
    );
    response
}

/// execute one private settings failure through the shared error envelope.
fn read_failure() -> UserWireResponse {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = ReadEffectsFixture {
        fail_read: true,
        trace: Arc::clone(&trace),
    };
    let mut status = StatusFixture {
        trace: Arc::clone(&trace),
    };
    let response = settle(get_current_user_wire(
        &authorized_user(),
        &effects,
        &mut status,
    ))
    .unwrap();
    assert_eq!(*trace.lock().unwrap(), ["read", "status"]);
    response
}

/// execute one settings mutation fixture with unchanged submitted fields.
fn post_success() -> UserWireResponse {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = UpdateEffectsFixture {
        trace: Arc::clone(&trace),
    };
    let mut status = StatusFixture {
        trace: Arc::clone(&trace),
    };
    let response = settle(post_current_user_wire(
        &authorized_user(),
        &UserUpdateJson::Null,
        &effects,
        &mut status,
    ))
    .unwrap();
    assert_eq!(
        *trace.lock().unwrap(),
        ["read", "update", "supporter", "status"]
    );
    response
}

/// execute one deletion fixture with exact confirmation admission.
fn delete_response(mode: DeleteMode) -> UserWireResponse {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = DeleteEffectsFixture {
        mode,
        trace: Arc::clone(&trace),
    };
    let mut status = StatusFixture {
        trace: Arc::clone(&trace),
    };
    let response = settle(delete_current_user_wire(
        &authorized_user(),
        UserDeleteInput {
            confirmation: UserDeleteConfirmation::String("DELETE"),
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Missing,
        },
        &effects,
        &mut status,
    ))
    .unwrap();
    assert_eq!(*trace.lock().unwrap(), ["delete", "status"]);
    response
}

#[test]
fn actual_controller_rows_preserve_bytes_order_and_metadata() {
    let get = read_success(UserReadMethod::Get);
    let head = read_success(UserReadMethod::Head);
    let get_error = read_failure();
    let post = post_success();
    let confirmation_trace = Arc::new(Mutex::new(Vec::new()));
    let confirmation_effects = DeleteEffectsFixture {
        mode: DeleteMode::Failed,
        trace: Arc::clone(&confirmation_trace),
    };
    let mut confirmation_status = StatusFixture {
        trace: Arc::clone(&confirmation_trace),
    };
    let confirmation = settle(delete_current_user_wire(
        &authorized_user(),
        UserDeleteInput {
            confirmation: UserDeleteConfirmation::Missing,
            continuing_billing_acknowledged: UserDeleteAcknowledgement::Missing,
        },
        &confirmation_effects,
        &mut confirmation_status,
    ))
    .unwrap();
    assert_eq!(*confirmation_trace.lock().unwrap(), ["status"]);
    let fixtures = [
        ("get", &get, "GET"),
        ("head", &head, "HEAD"),
        ("get-error", &get_error, "GET"),
        ("post", &post, "POST"),
        ("delete-confirmation", &confirmation, "DELETE"),
    ];
    let acknowledgement = delete_response(DeleteMode::Acknowledgement);
    let complete = delete_response(DeleteMode::Complete);
    let failed = delete_response(DeleteMode::Failed);
    println!("user route oracle begin");
    // emit each ordinary controller state in stable source order.
    for (name, response, method) in fixtures {
        println!("{}", row(name, response, method));
    }
    println!("{}", row("delete-ack", &acknowledgement, "DELETE"));
    println!("{}", row("delete-complete", &complete, "DELETE"));
    println!("{}", row("delete-error", &failed, "DELETE"));
    println!("user route oracle end");
}

#[test]
fn read_failure_samples_status_after_the_failed_effect() {
    let response = read_failure();
    assert_eq!(response.metadata.status, 500);
    assert_eq!(
        response.representation(),
        br#"{"body":{"error":"internal_error"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#
    );
}

#[test]
fn head_suppresses_only_transmission_bytes() {
    let response = read_success(UserReadMethod::Head);
    let get = response.plan_read(UserReadMethod::Get, Freshness::default());
    let head = response.plan_read(UserReadMethod::Head, Freshness::default());
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);
}

#[test]
fn ordered_json_scalar_writer_preserves_boolean_number_and_nested_order() {
    let response = UserReadResponse {
        app_metadata_raw: Some(UserReadJson::Object(vec![
            ("flag".into(), UserReadJson::Boolean(true)),
            ("count".into(), UserReadJson::Number(2.5)),
            (
                "nested".into(),
                UserReadJson::Object(vec![("value".into(), UserReadJson::Boolean(false))]),
            ),
        ])),
        envelope: UserReadApiEnvelope::Route {
            wsf_status: READY,
            body: Box::new(super::super::user_read::CurrentUser {
                app_metadata: Some(ReadAppMetadata::default()),
                favorite_route_ids: None,
                supporter: None,
                user_id: None,
                user_metadata: None,
            }),
        },
        metadata: super::super::user_read::UserReadResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status: 200,
            surrogate_control: "no-store",
            x_robots_tag: None,
        },
    };
    let wire = encode_user_read_response(&response).unwrap();
    assert_eq!(
        wire.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"app_metadata":{"flag":true,"count":2.5,"nested":{"value":false}}}}"#
    );
}
