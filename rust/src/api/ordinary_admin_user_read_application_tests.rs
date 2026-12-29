use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        admin_user_support::{
            AdminUserSupportIdentity, AdminUserSupportIdentityEffects,
            AdminUserSupportPublicFailure, AdminUserSupportQuery, AdminUserSupportQueryValue,
        },
        admin_users_list::{
            AdminUserList, AdminUserListItem, AdminUsersListEffects, AdminUsersListQuery,
            AdminUsersListRequest, AdminUsersQueryValue,
        },
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
        },
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, BoundOrdinaryDecoded, OrdinaryBodyPreparation,
            OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
    jobs::alert_metadata_normalization::{AlertMetadataJsonObject, AlertMetadataJsonValue},
    persistence::admin_user_support_sql::{
        ADMIN_USER_SUPPORT_PRESENCE_SQL, ADMIN_USER_SUPPORT_PROFILE_SQL,
        ADMIN_USER_SUPPORT_SETTINGS_SQL, ADMIN_USER_SUPPORT_TERMINAL_SQL,
        ADMIN_USER_SUPPORT_TOTAL_SQL, ADMIN_USER_SUPPORT_VESSEL_SQL, AdminUserSupportProfileRow,
        AdminUserSupportSettingsRow, AdminUserSupportSettled, AdminUserSupportSqlError,
        AdminUserSupportSqlTaskOwner, AdminUserSupportSqlTransport, AdminUserSupportSubjectBind,
        StartedAdminUserSupportRead,
    },
};

use super::*;

const BODY: &[u8] = br#"{"must":"remain outside read application"}"#;
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin user codec")
    }

    /// Reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin user codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Observe framed mutation bytes without exposing them to the read application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// Complete outer admission shared by read and rejected mutation requests.
fn finish_admission(
    decoded: BoundOrdinaryDecoded<'static, ()>,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.65").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 5, 6, 5, 6, 5],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("owner-admin user request did not reach the application")
    };
    request
}

/// Complete actual ordinary ingress and admission for one bodyless user read.
fn admitted_read(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("admin user read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("admin user read decoding failed"));
    finish_admission(decoded)
}

/// Complete actual framed-body admission for one rejected user mutation.
fn admitted_mutation(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("admin user mutation body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("admin user mutation framing failed"));
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("admin user mutation parsing failed"));
    finish_admission(decoded)
}

/// Poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("owner-admin user fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// Keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/users",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

#[derive(Clone, Debug)]
struct Failure(&'static str);

impl AdminUserSupportPublicFailure for Failure {
    /// Expose only the fixture's bounded JavaScript error message.
    fn javascript_error_message(&self) -> Option<&str> {
        Some(self.0)
    }
}

struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// Build one isolated owner or nonowner read fixture.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = Failure;

    /// Freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the selected token-bound identity before private reads.
    fn user_info<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner".into());
        // select only the fixture identity returned through the existing owner boundary
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Keep compatibility lookup unreachable after an authoritative identity response.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(Failure("unexpected owner fallback")))
    }
}

impl AdminUsersListEffects for Effects {
    type ListError = Failure;

    /// Return one bounded directory after observing exact decoded query values.
    fn list_ferry_users<'effect>(
        &'effect self,
        request: AdminUsersListRequest<'effect>,
    ) -> impl Future<Output = Result<AdminUserList, Self::ListError>> + Send + 'effect {
        self.trace.lock().unwrap().push(format!(
            "directory:{}:{}",
            request.page,
            request.query.unwrap_or("missing")
        ));
        ready(Ok(AdminUserList {
            items: vec![
                AdminUserListItem {
                    email: Some("person@example.invalid".into()),
                    subject: "auth0|person".into(),
                },
                AdminUserListItem {
                    email: None,
                    subject: "auth0|private".into(),
                },
            ],
            page: request.page,
            page_size: 25.0,
            total: 2.0,
        }))
    }
}

impl AdminUserSupportIdentityEffects for Effects {
    type LookupError = Failure;

    /// Resolve one exact email through the bounded identity port.
    fn find_by_exact_email<'effect>(
        &'effect self,
        email: &'effect str,
    ) -> impl Future<Output = Result<Option<AdminUserSupportIdentity>, Self::LookupError>> + Send + 'effect
    {
        self.trace.lock().unwrap().push(format!("email:{email}"));
        ready(Ok(Some(AdminUserSupportIdentity {
            email: Some(email.into()),
            subject: "auth0|selected".into(),
        })))
    }

    /// Resolve only the optional email for one selected subject.
    fn email_for_subject<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::LookupError>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("subject:{subject}"));
        ready(Ok(Some("subject@example.invalid".into())))
    }
}

#[derive(Clone, Copy)]
struct SqlTransport;

impl AdminUserSupportSqlTransport for SqlTransport {
    type Error = Failure;

    /// Return one privacy-sensitive row through the typed in-memory transport.
    fn read_settings(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportSettingsRow>, Self::Error>> + Send {
        assert_eq!(sql, ADMIN_USER_SUPPORT_SETTINGS_SQL);
        assert_eq!(bind.subject, "auth0|selected");
        let metadata = AlertMetadataJsonObject::new(vec![
            (
                "fcmToken".into(),
                AlertMetadataJsonValue::String("private-push-token".into()),
            ),
            (
                "tickets".into(),
                AlertMetadataJsonValue::Array(vec![
                    AlertMetadataJsonValue::String("private-ticket-1".into()),
                    AlertMetadataJsonValue::String("private-ticket-2".into()),
                ]),
            ),
            (
                "providerMetadata".into(),
                AlertMetadataJsonValue::String("must-not-project".into()),
            ),
        ]);
        ready(Ok(Some(AdminUserSupportSettingsRow {
            app_metadata: metadata,
            favorite_route_ids: vec!["7-3".into()],
            has_ready_notification_device: false,
        })))
    }

    /// Return only the six support-visible profile fields.
    fn read_profile(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<Option<AdminUserSupportProfileRow>, Self::Error>> + Send {
        assert_eq!(sql, ADMIN_USER_SUPPORT_PROFILE_SQL);
        assert_eq!(bind.subject, "auth0|selected");
        ready(Ok(Some(AdminUserSupportProfileRow {
            automatic_checkins_enabled: true,
            display_name: "Fixture Rider".into(),
            notifications_enabled: false,
            opted_out: true,
            use_full_name: true,
            verbose_notifications_enabled: false,
        })))
    }

    /// Return the aggregate selected by the installed count statement.
    fn read_count(
        &mut self,
        sql: &'static str,
        bind: AdminUserSupportSubjectBind,
    ) -> impl Future<Output = Result<f64, Self::Error>> + Send {
        assert_eq!(bind.subject, "auth0|selected");
        let value = match sql {
            ADMIN_USER_SUPPORT_TOTAL_SQL => 20.0,
            ADMIN_USER_SUPPORT_TERMINAL_SQL => 11.0,
            ADMIN_USER_SUPPORT_VESSEL_SQL => 9.0,
            ADMIN_USER_SUPPORT_PRESENCE_SQL => 3.0,
            _ => panic!("unexpected support count statement"),
        };
        ready(Ok(value))
    }
}

struct Receipt<T> {
    settled: AdminUserSupportSettled<T, AdminUserSupportSqlError<Failure>>,
}

impl<T: Send + 'static> StartedAdminUserSupportRead for Receipt<T> {
    type Error = AdminUserSupportSqlError<Failure>;
    type Output = T;

    /// Return one owner-sequenced in-memory completion.
    fn settle(
        self,
    ) -> impl Future<Output = AdminUserSupportSettled<Self::Output, Self::Error>> + Send {
        ready(self.settled)
    }
}

#[derive(Default)]
struct SqlOwner {
    next_sequence: u64,
}

impl AdminUserSupportSqlTaskOwner for SqlOwner {
    type Transport = SqlTransport;
    type Read<T: Send + 'static> = Receipt<T>;

    /// Return one independent inert transport capability.
    fn transport(&mut self) -> Self::Transport {
        SqlTransport
    }

    /// Retain one immediately settled operation under a unique owner sequence.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = Result<T, AdminUserSupportSqlError<Failure>>> + Send + 'static,
    ) -> Self::Read<T> {
        self.next_sequence += 1;
        Receipt {
            settled: AdminUserSupportSettled {
                completion_sequence: self.next_sequence,
                output: settle(operation),
            },
        }
    }
}

/// Execute one admitted user read through the actual dispatcher and typed route owner.
fn execute(
    method: &'static str,
    target: &'static str,
    input: OwnerAdminDispatchInput,
    effects: &Effects,
) -> OrdinaryAdminUserReadResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sql_owner = SqlOwner::default();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_user_read(
        admitted_read(method, target),
        OrdinaryRuntimeEnvironment::Production,
        input,
        OrdinaryAdminUserReadPorts {
            authorizer: &authorizer,
            user: &user,
            directory_effects: effects,
            support_identity_effects: effects,
            support_sql_owner: &mut sql_owner,
            status: &mut status,
        },
    ))
    .expect("ordinary admin user read wire");
    let OrdinaryAdminUserReadApplication::Response(response) = result else {
        panic!("admin user read was not selected")
    };
    response
}

/// Directory GET preserves raw query decoding and bounded directory projection.
#[test]
fn directory_get_executes_existing_owner() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/users",
        OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
            page: AdminUsersQueryValue::String("2".into()),
            query: AdminUsersQueryValue::String("person".into()),
        }),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminUserReadKind::Directory);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(response.rate.is_none());
    assert!(response.strict_transport_security.is_some());
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_some());
    let representation = String::from_utf8_lossy(response.representation());
    assert!(representation.contains("person@example.invalid"));
    assert!(representation.contains("auth0|private"));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "directory:2:person"]
    );
}

/// Directory HEAD preserves its representation while suppressing transmission.
#[test]
fn directory_head_preserves_selected_method() {
    let effects = Effects::new(true);
    let response = execute(
        "HEAD",
        "/api/admin/users",
        OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
            page: AdminUsersQueryValue::Missing,
            query: AdminUsersQueryValue::Missing,
        }),
        &effects,
    );
    assert!(response.plan(Freshness::default()).buffered.body.is_none());
    assert!(!response.representation().is_empty());
}

/// Support GET projects counts and token presence without raw tokens or tickets.
#[test]
fn support_get_preserves_privacy_projection() {
    let effects = Effects::new(true);
    let response = execute(
        "GET",
        "/api/admin/users/lookup",
        OwnerAdminDispatchInput::UserSupport(AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::String("matched@example.invalid".into()),
            subject: AdminUserSupportQueryValue::Missing,
        }),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminUserReadKind::Support);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
    let representation = String::from_utf8_lossy(response.representation());
    assert!(representation.contains("hasPushToken\":false"));
    assert!(representation.contains("ticketCount\":2"));
    assert!(!representation.contains("private-push-token"));
    assert!(!representation.contains("private-ticket"));
    assert!(!representation.contains("must-not-project"));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "email:matched@example.invalid"]
    );
}

/// Support HEAD retains subject lookup semantics and suppresses transmission.
#[test]
fn support_head_preserves_selected_method() {
    let effects = Effects::new(true);
    let response = execute(
        "HEAD",
        "/api/admin/users/lookup",
        OwnerAdminDispatchInput::UserSupport(AdminUserSupportQuery {
            email: AdminUserSupportQueryValue::Missing,
            subject: AdminUserSupportQueryValue::String("auth0|selected".into()),
        }),
        &effects,
    );
    assert!(response.plan(Freshness::default()).buffered.body.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "subject:auth0|selected"]
    );
}

/// A nonowner is rejected before directory access.
#[test]
fn owner_denial_remains_inside_existing_route() {
    let effects = Effects::new(false);
    let response = execute(
        "GET",
        "/api/admin/users",
        OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
            page: AdminUsersQueryValue::Missing,
            query: AdminUsersQueryValue::Missing,
        }),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
}

/// User deletion returns without authorization, confirmation, or data effects.
#[test]
fn user_deletion_never_executes() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sql_owner = SqlOwner::default();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_user_read(
        admitted_mutation("DELETE", "/api/admin/users/auth0%7Cselected"),
        OrdinaryRuntimeEnvironment::Production,
        OwnerAdminDispatchInput::AdminConfirmation(AdminTypedConfirmationBody::Other),
        OrdinaryAdminUserReadPorts {
            authorizer: &authorizer,
            user: &user,
            directory_effects: &effects,
            support_identity_effects: &effects,
            support_sql_owner: &mut sql_owner,
            status: &mut status,
        },
    ))
    .expect("user deletion handoff");
    assert!(matches!(result, OrdinaryAdminUserReadApplication::Other(_)));
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// Force sign-out returns without authorization, provider access, or data effects.
#[test]
fn force_sign_out_never_executes() {
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let mut sql_owner = SqlOwner::default();
    let mut status = || STATUS;
    let result = settle(execute_ordinary_admin_user_read(
        admitted_mutation("POST", "/api/admin/users/auth0%7Cselected/force-sign-out"),
        OrdinaryRuntimeEnvironment::Production,
        OwnerAdminDispatchInput::AdminConfirmation(AdminTypedConfirmationBody::Other),
        OrdinaryAdminUserReadPorts {
            authorizer: &authorizer,
            user: &user,
            directory_effects: &effects,
            support_identity_effects: &effects,
            support_sql_owner: &mut sql_owner,
            status: &mut status,
        },
    ))
    .expect("force sign-out handoff");
    assert!(matches!(result, OrdinaryAdminUserReadApplication::Other(_)));
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// connect the admitted directory HEAD to the existing owner and bodyless output.
#[test]
fn admitted_admin_directory_terminal_writes_head() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let effects = Effects::new(true);
    let mut sql_owner = SqlOwner::default();
    let mut status = || STATUS;
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_user_read_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_read("HEAD", "/api/admin/users")),
        OrdinaryRuntimeEnvironment::Production,
        OwnerAdminDispatchInput::UserDirectory(AdminUsersListQuery {
            page: AdminUsersQueryValue::String("2".into()),
            query: AdminUsersQueryValue::String("person".into()),
        }),
        OrdinaryAdminUserReadPorts {
            authorizer: &authorizer,
            user: &user,
            directory_effects: &effects,
            support_identity_effects: &effects,
            support_sql_owner: &mut sql_owner,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "directory:2:person"]
    );
}
