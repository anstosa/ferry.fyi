use std::{
    cell::Cell,
    collections::BTreeMap,
    future::{Future, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        authenticated_enrollment_lifecycle_route::{
            EnrollmentLifecycleCommonPorts, EnrollmentLifecycleIssueConfiguration,
        },
        leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchBody,
    },
    contract::{WsfStatus, generated_seo::JsonValue},
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{
            BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink,
            tests::{Event, Sink},
        },
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, BoundOrdinaryRepresentation, OrdinaryBodyPreparation,
            OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
    persistence::{
        automatic_enrollment_cleanup::{
            EnrollmentCleanupCandidateOrder, EnrollmentCleanupDateMilliseconds,
        },
        native_enrollment_create::{
            IssuedNativeEnrollmentCredential, NativeEnrollmentCreateReadiness,
            NativeEnrollmentCreateRecord, NativeEnrollmentCredentialIssueError,
        },
        native_enrollment_create_service::{
            NativeEnrollmentCreateServiceDatabase, NativeEnrollmentCreateServiceIssuer,
            NativeEnrollmentCreateServiceRow, tests as create_service_fixture,
        },
        native_enrollment_expiry::EnrollmentExpiryUpdate,
        native_enrollment_health_ack::{
            NativeEnrollmentHealthChanges, NativeEnrollmentRotationAcknowledgement,
        },
        native_enrollment_health_ack_service::{
            NativeEnrollmentHealthAckRow, NativeEnrollmentHealthAckServiceDatabase,
            tests as health_service_fixture,
        },
        native_enrollment_revocation::{
            LockedNativePolicyGeneration, NativeEnrollmentRevocationChanges, NativePolicyGeneration,
        },
        native_enrollment_rotate::{
            NativeEnrollmentRotationChanges, NativeEnrollmentRotationReadiness,
        },
        native_enrollment_rotate_service::{
            NativeEnrollmentRotationCredentialIssueError, NativeEnrollmentRotationCredentialIssuer,
            NativeEnrollmentRotationIssuedCredential, NativeEnrollmentRotationRow,
            NativeEnrollmentRotationServiceDatabase, tests as rotate_service_fixture,
        },
        native_subject_policy_transaction::{
            NativeManagedPolicyDatabase, NativePolicyFlagFacts, NativePolicyProfileFacts,
            NativeSubjectPolicyDatabase,
        },
    },
};

const SUBJECT: &str = "auth0|enrollment-lifecycle-terminal";
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];
const INSTALLATION_NONCE: &str = "AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM";
static INVALID_BODY: JsonValue = JsonValue::Null;

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies are identity encoded.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec")
    }

    /// reject codec completion because identity bodies bypass a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected identity codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// return one stable decoded root after bounded framing owns complete bytes.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        Ok(())
    }
}

/// complete ordinary framing and policy for one real registered request or preflight.
fn parsed(
    method: &'static str,
    target: &'static str,
    requested_method: Option<&'static str>,
) -> OrdinaryParsedDispatch<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let body = (method != "OPTIONS").then_some(b"{}".as_slice());
    let meta = BodyMeta {
        has_body: body.is_some(),
        application_json: body.is_some(),
        charset: None,
        declared: body.map_or(DeclaredLength::Absent, |bytes| {
            DeclaredLength::Decimal(bytes.len() as u64)
        }),
        coding: ContentCoding::Identity,
    };
    let preparation =
        prepare_ordinary_request_body(ingress, meta, |_| -> Result<NoCodec, DecodeFailure> {
            panic!("unexpected codec construction")
        });
    let representation: BoundOrdinaryRepresentation<'static> = match (preparation, body) {
        (OrdinaryBodyPreparation::Complete(representation), None) => representation,
        (OrdinaryBodyPreparation::Read(mut reader), Some(bytes)) => {
            reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
            reader
                .end()
                .unwrap_or_else(|_| panic!("lifecycle body framing failed"))
        }
        _ => panic!("lifecycle body was not admitted"),
    };
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("lifecycle body decoding failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.40").unwrap(),
                now_ms: 1_000,
                partition_digest: [4; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary lifecycle admission must not sample status"),
        )
        .unwrap()
}

/// return only the admitted application request for direct application tests.
fn admitted(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed(method, target, None) else {
        panic!("ordinary lifecycle fixture did not reach the application")
    };
    request
}

/// poll one deliberately ready lifecycle graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every inert lifecycle request settles during its first poll.
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert lifecycle fixture unexpectedly pending"),
    }
}

struct AuthFixture {
    subject: &'static str,
}

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one validated fixture identity through the actual auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(self.subject.into()),
            issued_at_seconds: Some(1_777_777_778.0),
            access_token: request.authorization,
        }))
    }

    /// keep the controlled fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 1_777_777_778.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable user from the shared required-auth boundary.
fn authorized_user(subject: &'static str) -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://fixture.invalid/api/leaderboards/automatic/enrollments",
        },
        &mut AuthFixture { subject },
    ))
    .expect("fixture authorization must succeed");
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture authorization did not admit a user")
        }
    }
}

/// return the exact typed lifecycle body supplied by the common decoder.
fn lifecycle_input() -> LeaderboardOrdinaryDispatchInput<'static> {
    LeaderboardOrdinaryDispatchInput {
        body: LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(&INVALID_BODY),
    }
}

struct Admission {
    calls: usize,
    subject: &'static str,
}

impl Admission {
    /// build one feature admission bound to an exact authenticated subject.
    const fn new(subject: &'static str) -> Self {
        Self { calls: 0, subject }
    }
}

impl AuthenticatedEnrollmentAdmission for Admission {
    type Error = ();

    /// admit the parent feature for the authenticated subject.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, self.subject);
        self.calls += 1;
        ready(Ok(true))
    }

    /// admit the child feature for the same authenticated subject.
    fn automatic_checkins_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, self.subject);
        self.calls += 1;
        ready(Ok(true))
    }
}

struct Status {
    calls: usize,
}

impl AuthenticatedEnrollmentRevokeStatusPort for Status {
    /// return one stable final ordinary status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

struct Never;

impl EnrollmentLifecycleNonceHasher for Never {
    type Error = ();

    /// reject hashing because invalid typed bodies settle first.
    fn installation_nonce_hash(
        &mut self,
        _: crate::api::native_enrollment_lifecycle_input::AutomaticEnrollmentInstallationNonce<'_>,
    ) -> Result<String, Self::Error> {
        panic!("invalid lifecycle body reached hashing")
    }
}

impl EnrollmentLifecycleIssueConfigurationPort for Never {
    type Error = ();

    /// reject configuration because invalid typed bodies settle first.
    fn resolve_validated_issue_configuration(
        &mut self,
    ) -> Result<
        crate::api::authenticated_enrollment_lifecycle_route::EnrollmentLifecycleIssueConfiguration,
        Self::Error,
    > {
        panic!("invalid lifecycle body reached configuration")
    }
}

impl NativeEnrollmentCreateReadiness for Never {
    type Error = ();

    /// reject readiness because invalid typed bodies settle first.
    fn ensure_config_ready(
        &mut self,
        _: EnrollmentCleanupDateMilliseconds,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body reached create readiness")
    }
}

impl NativeEnrollmentRotationReadiness for Never {
    type Error = ();

    /// reject readiness because invalid typed bodies settle first.
    fn ensure_rotation_ready(
        &mut self,
        _: EnrollmentCleanupDateMilliseconds,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body reached rotation readiness")
    }
}

impl NativeEnrollmentCreateServiceIssuer for Never {
    type Error = ();

    /// reject issuance because invalid typed bodies settle first.
    fn issue_create_credential(
        &mut self,
    ) -> Result<IssuedNativeEnrollmentCredential, NativeEnrollmentCredentialIssueError<Self::Error>>
    {
        panic!("invalid lifecycle body reached create issuance")
    }
}

impl NativeEnrollmentRotationCredentialIssuer for Never {
    type Error = ();

    /// reject issuance because invalid typed bodies settle first.
    fn issue_rotation_credential(
        &mut self,
    ) -> Result<
        NativeEnrollmentRotationIssuedCredential,
        NativeEnrollmentRotationCredentialIssueError<Self::Error>,
    > {
        panic!("invalid lifecycle body reached rotation issuance")
    }
}

struct SuccessHasher {
    expected_nonce: &'static str,
    hash: &'static str,
}

impl EnrollmentLifecycleNonceHasher for SuccessHasher {
    type Error = ();

    /// return one reviewed digest for the exact decoded installation nonce.
    fn installation_nonce_hash(
        &mut self,
        nonce: crate::api::native_enrollment_lifecycle_input::AutomaticEnrollmentInstallationNonce<
            '_,
        >,
    ) -> Result<String, Self::Error> {
        assert_eq!(nonce.as_str(), self.expected_nonce);
        Ok(self.hash.into())
    }
}

struct CreateConfiguration;

impl EnrollmentLifecycleIssueConfigurationPort for CreateConfiguration {
    type Error = ();

    /// return the same inert configuration used by the managed creation service fixture.
    fn resolve_validated_issue_configuration(
        &mut self,
    ) -> Result<EnrollmentLifecycleIssueConfiguration, Self::Error> {
        Ok(EnrollmentLifecycleIssueConfiguration {
            token_policy: create_service_fixture::token_policy(),
            urls: create_service_fixture::urls(),
        })
    }
}

struct RotateConfiguration;

impl EnrollmentLifecycleIssueConfigurationPort for RotateConfiguration {
    type Error = ();

    /// return the same inert configuration used by the managed rotation service fixture.
    fn resolve_validated_issue_configuration(
        &mut self,
    ) -> Result<EnrollmentLifecycleIssueConfiguration, Self::Error> {
        Ok(EnrollmentLifecycleIssueConfiguration {
            token_policy: rotate_service_fixture::policy(),
            urls: rotate_service_fixture::urls(),
        })
    }
}

struct CommitSink {
    committed: Rc<Cell<bool>>,
    inner: Sink,
}

impl CommitSink {
    /// bind one in-memory sink to its managed service commit witness.
    fn new(committed: Rc<Cell<bool>>) -> Self {
        Self {
            committed,
            inner: Sink::default(),
        }
    }
}

impl BufferedResponseSink for CommitSink {
    type Error = ();

    /// reject any response status observed before the managed commit settles.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        assert!(self.committed.get());
        self.inner.status(status)
    }

    /// retain the existing typed response fields after commit.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.inner.set(name, value)
    }

    /// retain the existing appended response fields after commit.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.inner.append(name, value)
    }

    /// retain the existing Vary append after commit.
    fn vary(&mut self, tokens: &str) -> Result<(), Self::Error> {
        self.inner.vary(tokens)
    }

    /// retain the existing response field removal after commit.
    fn remove(&mut self, name: BufferedHeaderName) -> Result<(), Self::Error> {
        self.inner.remove(name)
    }

    /// reject any body observed before commit and retain it exactly once.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        assert!(self.committed.get());
        self.inner.end(body)
    }
}

/// construct one exact decoded JSON object for lifecycle input.
fn object(fields: impl IntoIterator<Item = (&'static str, JsonValue)>) -> JsonValue {
    JsonValue::Object(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// lend one exact decoded lifecycle body to the ordinary dispatcher.
fn decoded_lifecycle_input(body: &JsonValue) -> LeaderboardOrdinaryDispatchInput<'_> {
    LeaderboardOrdinaryDispatchInput {
        body: LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(body),
    }
}

/// retain one committed response body and prove the writer ended exactly once.
fn committed_body(sink: &CommitSink, status: u16) -> &str {
    assert_eq!(sink.inner.events.first(), Some(&Event::Status(status)));
    assert_eq!(
        sink.inner
            .events
            .iter()
            .filter(|event| matches!(event, Event::End(_)))
            .count(),
        1
    );
    let body = sink
        .inner
        .events
        .iter()
        .find_map(|event| match event {
            Event::End(Some(body)) => Some(body.as_slice()),
            _ => None,
        })
        .expect("committed lifecycle response must contain one body");
    std::str::from_utf8(body).unwrap()
}

macro_rules! impl_never_managed_database {
    ($database:ty) => {
        impl NativeManagedPolicyDatabase for $database {
            type Error = ();

            /// reject begin because invalid typed bodies settle first.
            fn begin(&mut self) -> Result<(), Self::Error> {
                panic!("invalid lifecycle body opened a transaction")
            }

            /// reject cleanup because invalid typed bodies settle first.
            fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
                panic!("invalid lifecycle body cleaned a failed begin")
            }

            /// reject commit because invalid typed bodies settle first.
            fn commit(&mut self) -> Result<(), Self::Error> {
                panic!("invalid lifecycle body committed a transaction")
            }

            /// reject cleanup because invalid typed bodies settle first.
            fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
                panic!("invalid lifecycle body cleaned a failed commit")
            }

            /// reject rollback because invalid typed bodies settle first.
            fn rollback(&mut self) -> Result<(), Self::Error> {
                panic!("invalid lifecycle body rolled back a transaction")
            }

            /// reject classification because no driver error exists.
            fn is_retryable_rollback(_: &Self::Error) -> bool {
                panic!("invalid lifecycle body classified a driver error")
            }
        }
    };
}

struct CreateDatabase;
impl_never_managed_database!(CreateDatabase);

impl NativeEnrollmentCreateServiceDatabase for CreateDatabase {
    /// reject policy locks because invalid typed bodies settle first.
    fn lock_create_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error> {
        panic!("invalid lifecycle body locked create parent")
    }

    /// reject policy locks because invalid typed bodies settle first.
    fn lock_create_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error> {
        panic!("invalid lifecycle body locked create automatic")
    }

    /// reject allowlist reads because invalid typed bodies settle first.
    fn read_create_parent_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
        panic!("invalid lifecycle body read create parent allowlist")
    }

    /// reject allowlist reads because invalid typed bodies settle first.
    fn read_create_automatic_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
        panic!("invalid lifecycle body read create automatic allowlist")
    }

    /// reject profile locks because invalid typed bodies settle first.
    fn lock_or_create_profile(
        &mut self,
        _: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error> {
        panic!("invalid lifecycle body locked create profile")
    }

    /// reject enrollment locks because invalid typed bodies settle first.
    fn lock_create_enrollments(
        &mut self,
        _: &str,
        _: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<NativeEnrollmentCreateServiceRow>, Self::Error> {
        panic!("invalid lifecycle body locked create enrollments")
    }

    /// reject revocation because invalid typed bodies settle first.
    fn revoke_create_enrollment(
        &mut self,
        _: &str,
        _: &str,
        _: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body revoked create enrollment")
    }

    /// reject insertion because invalid typed bodies settle first.
    fn insert_create_enrollment(
        &mut self,
        _: NativeEnrollmentCreateRecord<'_>,
    ) -> Result<String, Self::Error> {
        panic!("invalid lifecycle body inserted enrollment")
    }

    /// reject generation changes because invalid typed bodies settle first.
    fn advance_create_generation(&mut self, _: NativePolicyGeneration) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body advanced create generation")
    }
}

macro_rules! impl_never_subject_database {
    ($database:ty, $row:ty) => {
        impl NativeSubjectPolicyDatabase for $database {
            type Enrollment = $row;

            /// reject policy locks because invalid typed bodies settle first.
            fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error> {
                panic!("invalid lifecycle body locked parent")
            }

            /// reject policy locks because invalid typed bodies settle first.
            fn lock_automatic_flag(
                &mut self,
            ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error> {
                panic!("invalid lifecycle body locked automatic")
            }

            /// reject allowlist reads because invalid typed bodies settle first.
            fn read_parent_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
                panic!("invalid lifecycle body read parent allowlist")
            }

            /// reject allowlist reads because invalid typed bodies settle first.
            fn read_automatic_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
                panic!("invalid lifecycle body read automatic allowlist")
            }

            /// reject profile locks because invalid typed bodies settle first.
            fn lock_profile(
                &mut self,
                _: &str,
            ) -> Result<Option<NativePolicyProfileFacts>, Self::Error> {
                panic!("invalid lifecycle body locked profile")
            }

            /// reject enrollment locks because invalid typed bodies settle first.
            fn lock_enrollment(
                &mut self,
                _: &str,
                _: &str,
                _: EnrollmentCleanupCandidateOrder,
            ) -> Result<Option<Self::Enrollment>, Self::Error> {
                panic!("invalid lifecycle body locked enrollment")
            }

            /// reject expiry changes because invalid typed bodies settle first.
            fn mark_expiry(
                &mut self,
                _: &str,
                _: &str,
                _: EnrollmentExpiryUpdate,
            ) -> Result<(), Self::Error> {
                panic!("invalid lifecycle body marked expiry")
            }

            /// reject generation changes because invalid typed bodies settle first.
            fn advance_generation(&mut self, _: NativePolicyGeneration) -> Result<(), Self::Error> {
                panic!("invalid lifecycle body advanced generation")
            }
        }
    };
}

struct HealthDatabase;
impl_never_managed_database!(HealthDatabase);
impl_never_subject_database!(HealthDatabase, NativeEnrollmentHealthAckRow);

impl NativeEnrollmentHealthAckServiceDatabase for HealthDatabase {
    /// reject revocation because invalid typed bodies settle first.
    fn revoke_health_ack_enrollment(
        &mut self,
        _: &str,
        _: &str,
        _: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body revoked health enrollment")
    }

    /// reject health persistence because invalid typed bodies settle first.
    fn update_health_ack_enrollment(
        &mut self,
        _: &str,
        _: &str,
        _: NativeEnrollmentHealthChanges,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body updated health enrollment")
    }

    /// reject acknowledgement because invalid typed bodies settle first.
    fn acknowledge_health_ack_rotation(
        &mut self,
        _: &str,
        _: &str,
        _: NativeEnrollmentRotationAcknowledgement,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body acknowledged rotation")
    }
}

struct RotateDatabase;
impl_never_managed_database!(RotateDatabase);
impl_never_subject_database!(RotateDatabase, NativeEnrollmentRotationRow);

impl NativeEnrollmentRotationServiceDatabase for RotateDatabase {
    /// reject revocation because invalid typed bodies settle first.
    fn revoke_rotation_enrollment(
        &mut self,
        _: &str,
        _: &str,
        _: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body revoked rotation enrollment")
    }

    /// reject rotation persistence because invalid typed bodies settle first.
    fn update_rotation_enrollment(
        &mut self,
        _: &str,
        _: &str,
        _: NativeEnrollmentRotationChanges<'_>,
    ) -> Result<(), Self::Error> {
        panic!("invalid lifecycle body updated rotation enrollment")
    }
}

/// construct one fixed valid instant for inert lifecycle ownership.
fn now() -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(1_777_777_778_000).unwrap()
}

/// assert one lifecycle terminal produced one error body and one status sample.
fn assert_terminal(sink: &Sink, admission: &Admission, status: &Status) {
    assert_eq!(admission.calls, 2);
    assert_eq!(status.calls, 1);
    assert_eq!(sink.events.first(), Some(&Event::Status(400)));
    assert_eq!(
        sink.events
            .iter()
            .filter(|event| matches!(event, Event::End(_)))
            .count(),
        1
    );
    let body = sink
        .events
        .iter()
        .find_map(|event| match event {
            Event::End(Some(body)) => Some(body.as_slice()),
            _ => None,
        })
        .expect("lifecycle terminal must retain one body");
    let body = std::str::from_utf8(body).unwrap();
    assert!(body.contains("\"error\":\"invalid_enrollment_request\""));
    assert!(body.contains("\"wsfStatus\""));
    assert!(!body.contains(SUBJECT));
    // the route-owned entity digest proves the retained body reached the writer.
    assert!(sink.events.iter().any(|event| matches!(
        event,
        Event::Set(
            crate::http::buffered_response_writer::BufferedHeaderName::Etag,
            _
        )
    )));
}

/// all four admitted registrations terminate through their typed owners and shared writer once.
#[test]
fn lifecycle_terminals_write_all_four_route_owned_failures_once() {
    let user = authorized_user(SUBJECT);

    let mut create_admission = Admission::new(SUBJECT);
    let mut create_hash = Never;
    let mut create_status = Status { calls: 0 };
    let mut create_configuration = Never;
    let mut create_readiness = Never;
    let mut create_database = CreateDatabase;
    let mut create_issuer = Never;
    let mut create_sink = Sink::default();
    let create_remaining = settle(execute_ordinary_leaderboard_enrollment_create_terminal(
        parsed("POST", "/api/leaderboards/automatic/enrollments", None),
        OrdinaryRuntimeEnvironment::Production,
        lifecycle_input(),
        OrdinaryLeaderboardEnrollmentCreateTerminalPorts {
            user: &user,
            now: now(),
            route: EnrollmentLifecycleCreatePorts {
                common: EnrollmentLifecycleCommonPorts {
                    admission: &mut create_admission,
                    nonce_hasher: &mut create_hash,
                    status: &mut create_status,
                },
                configuration: &mut create_configuration,
                readiness: &mut create_readiness,
                database: &mut create_database,
                issuer: &mut create_issuer,
            },
        },
        Freshness::default(),
        &mut create_sink,
    ))
    .unwrap();
    assert!(create_remaining.is_none());
    assert_terminal(&create_sink, &create_admission, &create_status);

    let mut health_admission = Admission::new(SUBJECT);
    let mut health_hash = Never;
    let mut health_status = Status { calls: 0 };
    let mut health_database = HealthDatabase;
    let mut health_sink = Sink::default();
    let health_remaining = settle(
        execute_ordinary_leaderboard_enrollment_health_update_terminal(
            parsed(
                "PUT",
                "/api/leaderboards/automatic/enrollments/00000000-0000-4000-8000-000000000001/health",
                None,
            ),
            OrdinaryRuntimeEnvironment::Production,
            lifecycle_input(),
            OrdinaryLeaderboardEnrollmentHealthTerminalPorts {
                user: &user,
                now: now(),
                route: EnrollmentLifecycleHealthAckPorts {
                    common: EnrollmentLifecycleCommonPorts {
                        admission: &mut health_admission,
                        nonce_hasher: &mut health_hash,
                        status: &mut health_status,
                    },
                    database: &mut health_database,
                },
            },
            Freshness::default(),
            &mut health_sink,
        ),
    )
    .unwrap();
    assert!(health_remaining.is_none());
    assert_terminal(&health_sink, &health_admission, &health_status);

    let mut rotate_admission = Admission::new(SUBJECT);
    let mut rotate_hash = Never;
    let mut rotate_status = Status { calls: 0 };
    let mut rotate_configuration = Never;
    let mut rotate_readiness = Never;
    let mut rotate_database = RotateDatabase;
    let mut rotate_issuer = Never;
    let mut rotate_sink = Sink::default();
    let rotate_remaining = settle(execute_ordinary_leaderboard_enrollment_rotate_terminal(
        parsed(
            "POST",
            "/api/leaderboards/automatic/enrollments/00000000-0000-4000-8000-000000000001/rotate",
            None,
        ),
        OrdinaryRuntimeEnvironment::Production,
        lifecycle_input(),
        OrdinaryLeaderboardEnrollmentRotateTerminalPorts {
            user: &user,
            now: now(),
            route: EnrollmentLifecycleRotatePorts {
                common: EnrollmentLifecycleCommonPorts {
                    admission: &mut rotate_admission,
                    nonce_hasher: &mut rotate_hash,
                    status: &mut rotate_status,
                },
                configuration: &mut rotate_configuration,
                readiness: &mut rotate_readiness,
                database: &mut rotate_database,
                issuer: &mut rotate_issuer,
            },
        },
        Freshness::default(),
        &mut rotate_sink,
    ))
    .unwrap();
    assert!(rotate_remaining.is_none());
    assert_terminal(&rotate_sink, &rotate_admission, &rotate_status);

    let mut acknowledgement_admission = Admission::new(SUBJECT);
    let mut acknowledgement_hash = Never;
    let mut acknowledgement_status = Status { calls: 0 };
    let mut acknowledgement_database = HealthDatabase;
    let mut acknowledgement_sink = Sink::default();
    let acknowledgement_remaining = settle(
        execute_ordinary_leaderboard_enrollment_rotation_acknowledgement_terminal(
            parsed(
                "POST",
                "/api/leaderboards/automatic/enrollments/00000000-0000-4000-8000-000000000001/rotation/acknowledge",
                None,
            ),
            OrdinaryRuntimeEnvironment::Production,
            lifecycle_input(),
            OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts {
                user: &user,
                now: now(),
                route: EnrollmentLifecycleHealthAckPorts {
                    common: EnrollmentLifecycleCommonPorts {
                        admission: &mut acknowledgement_admission,
                        nonce_hasher: &mut acknowledgement_hash,
                        status: &mut acknowledgement_status,
                    },
                    database: &mut acknowledgement_database,
                },
            },
            Freshness::default(),
            &mut acknowledgement_sink,
        ),
    )
    .unwrap();
    assert!(acknowledgement_remaining.is_none());
    assert_terminal(
        &acknowledgement_sink,
        &acknowledgement_admission,
        &acknowledgement_status,
    );
}

/// all four canonical terminals write committed success bodies once and only after commit.
#[test]
fn lifecycle_terminals_write_all_four_committed_successes_once() {
    let create_body = object([
        ("androidSdkInt", JsonValue::Number(29.0)),
        ("capabilityVersion", JsonValue::Number(1.0)),
        (
            "installationNonce",
            JsonValue::String(INSTALLATION_NONCE.into()),
        ),
        ("platform", JsonValue::String("android".into())),
        ("schemaVersion", JsonValue::Number(1.0)),
    ]);
    let create_user = authorized_user(create_service_fixture::SUBJECT);
    let mut create_admission = Admission::new(create_service_fixture::SUBJECT);
    let mut create_hash = SuccessHasher {
        expected_nonce: INSTALLATION_NONCE,
        hash: create_service_fixture::NONCE_HASH,
    };
    let mut create_status = Status { calls: 0 };
    let mut create_configuration = CreateConfiguration;
    let (_, mut create_readiness, mut create_database, mut create_issuer) =
        create_service_fixture::fixtures();
    let create_committed = Rc::new(Cell::new(false));
    create_database.observe_commit(Rc::clone(&create_committed));
    let mut create_sink = CommitSink::new(Rc::clone(&create_committed));
    let create_remaining = settle(execute_ordinary_leaderboard_enrollment_create_terminal(
        parsed("POST", "/api/leaderboards/automatic/enrollments", None),
        OrdinaryRuntimeEnvironment::Production,
        decoded_lifecycle_input(&create_body),
        OrdinaryLeaderboardEnrollmentCreateTerminalPorts {
            user: &create_user,
            now: now(),
            route: EnrollmentLifecycleCreatePorts {
                common: EnrollmentLifecycleCommonPorts {
                    admission: &mut create_admission,
                    nonce_hasher: &mut create_hash,
                    status: &mut create_status,
                },
                configuration: &mut create_configuration,
                readiness: &mut create_readiness,
                database: &mut create_database,
                issuer: &mut create_issuer,
            },
        },
        Freshness::default(),
        &mut create_sink,
    ))
    .unwrap();
    assert!(create_remaining.is_none());
    assert!(create_committed.get());
    assert_eq!(create_admission.calls, 2);
    assert_eq!(create_status.calls, 1);
    let create_response = committed_body(&create_sink, 201);
    assert!(create_response.contains(create_service_fixture::BEARER));
    assert!(create_response.contains(create_service_fixture::ID_THREE));
    assert_eq!(
        create_database.stored_current_token_digest(),
        Some(create_service_fixture::TOKEN_DIGEST)
    );
    assert_ne!(
        create_database.stored_current_token_digest(),
        Some(create_service_fixture::BEARER)
    );

    let health_body = object([
        ("detectorEnabled", JsonValue::Boolean(true)),
        ("health", JsonValue::String("healthy".into())),
        (
            "installationNonce",
            JsonValue::String(INSTALLATION_NONCE.into()),
        ),
        ("schemaVersion", JsonValue::Number(1.0)),
    ]);
    let health_user = authorized_user(health_service_fixture::SUBJECT);
    let mut health_admission = Admission::new(health_service_fixture::SUBJECT);
    let mut health_hash = SuccessHasher {
        expected_nonce: INSTALLATION_NONCE,
        hash: health_service_fixture::NONCE_HASH,
    };
    let mut health_status = Status { calls: 0 };
    let mut health_database = health_service_fixture::Database::new();
    let health_committed = Rc::new(Cell::new(false));
    health_database.observe_commit(Rc::clone(&health_committed));
    let mut health_sink = CommitSink::new(Rc::clone(&health_committed));
    let health_remaining = settle(
        execute_ordinary_leaderboard_enrollment_health_update_terminal(
            parsed(
                "PUT",
                "/api/leaderboards/automatic/enrollments/123e4567-e89b-12d3-a456-426614174000/health",
                None,
            ),
            OrdinaryRuntimeEnvironment::Production,
            decoded_lifecycle_input(&health_body),
            OrdinaryLeaderboardEnrollmentHealthTerminalPorts {
                user: &health_user,
                now: EnrollmentCleanupDateMilliseconds::new(1_000).unwrap(),
                route: EnrollmentLifecycleHealthAckPorts {
                    common: EnrollmentLifecycleCommonPorts {
                        admission: &mut health_admission,
                        nonce_hasher: &mut health_hash,
                        status: &mut health_status,
                    },
                    database: &mut health_database,
                },
            },
            Freshness::default(),
            &mut health_sink,
        ),
    )
    .unwrap();
    assert!(health_remaining.is_none());
    assert!(health_committed.get());
    assert_eq!(health_admission.calls, 2);
    assert_eq!(health_status.calls, 1);
    let health_response = committed_body(&health_sink, 200);
    assert!(health_response.contains(health_service_fixture::ENROLLMENT_ID));
    assert!(health_response.contains("\"health\":\"healthy\""));

    let rotation_body = object([
        (
            "installationNonce",
            JsonValue::String(INSTALLATION_NONCE.into()),
        ),
        ("schemaVersion", JsonValue::Number(1.0)),
    ]);
    let rotate_user = authorized_user(rotate_service_fixture::SUBJECT);
    let mut rotate_admission = Admission::new(rotate_service_fixture::SUBJECT);
    let mut rotate_hash = SuccessHasher {
        expected_nonce: INSTALLATION_NONCE,
        hash: rotate_service_fixture::NONCE_HASH,
    };
    let mut rotate_status = Status { calls: 0 };
    let mut rotate_configuration = RotateConfiguration;
    let (_, mut rotate_readiness, mut rotate_database, mut rotate_issuer) =
        rotate_service_fixture::fixtures();
    let rotate_committed = Rc::new(Cell::new(false));
    rotate_database.observe_commit(Rc::clone(&rotate_committed));
    let mut rotate_sink = CommitSink::new(Rc::clone(&rotate_committed));
    let rotate_remaining = settle(execute_ordinary_leaderboard_enrollment_rotate_terminal(
        parsed(
            "POST",
            "/api/leaderboards/automatic/enrollments/00000000-0000-4000-8000-000000000001/rotate",
            None,
        ),
        OrdinaryRuntimeEnvironment::Production,
        decoded_lifecycle_input(&rotation_body),
        OrdinaryLeaderboardEnrollmentRotateTerminalPorts {
            user: &rotate_user,
            now: EnrollmentCleanupDateMilliseconds::new(1_000).unwrap(),
            route: EnrollmentLifecycleRotatePorts {
                common: EnrollmentLifecycleCommonPorts {
                    admission: &mut rotate_admission,
                    nonce_hasher: &mut rotate_hash,
                    status: &mut rotate_status,
                },
                configuration: &mut rotate_configuration,
                readiness: &mut rotate_readiness,
                database: &mut rotate_database,
                issuer: &mut rotate_issuer,
            },
        },
        Freshness::default(),
        &mut rotate_sink,
    ))
    .unwrap();
    assert!(rotate_remaining.is_none());
    assert!(rotate_committed.get());
    assert_eq!(rotate_admission.calls, 2);
    assert_eq!(rotate_status.calls, 1);
    let rotate_response = committed_body(&rotate_sink, 200);
    assert!(rotate_response.contains(rotate_service_fixture::FIRST_BEARER));
    assert!(rotate_response.contains(rotate_service_fixture::ENROLLMENT_ID));
    assert_eq!(
        rotate_database.current_token_digest(),
        Some(rotate_service_fixture::FIRST_DIGEST)
    );
    assert_ne!(
        rotate_database.current_token_digest(),
        Some(rotate_service_fixture::FIRST_BEARER)
    );

    let acknowledgement_user = authorized_user(health_service_fixture::SUBJECT);
    let mut acknowledgement_admission = Admission::new(health_service_fixture::SUBJECT);
    let mut acknowledgement_hash = SuccessHasher {
        expected_nonce: INSTALLATION_NONCE,
        hash: health_service_fixture::NONCE_HASH,
    };
    let mut acknowledgement_status = Status { calls: 0 };
    let mut acknowledgement_database = health_service_fixture::Database::new();
    let acknowledgement_committed = Rc::new(Cell::new(false));
    acknowledgement_database.observe_commit(Rc::clone(&acknowledgement_committed));
    let mut acknowledgement_sink = CommitSink::new(Rc::clone(&acknowledgement_committed));
    let acknowledgement_remaining = settle(
        execute_ordinary_leaderboard_enrollment_rotation_acknowledgement_terminal(
            parsed(
                "POST",
                "/api/leaderboards/automatic/enrollments/123e4567-e89b-12d3-a456-426614174000/rotation/acknowledge",
                None,
            ),
            OrdinaryRuntimeEnvironment::Production,
            decoded_lifecycle_input(&rotation_body),
            OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts {
                user: &acknowledgement_user,
                now: EnrollmentCleanupDateMilliseconds::new(1_000).unwrap(),
                route: EnrollmentLifecycleHealthAckPorts {
                    common: EnrollmentLifecycleCommonPorts {
                        admission: &mut acknowledgement_admission,
                        nonce_hasher: &mut acknowledgement_hash,
                        status: &mut acknowledgement_status,
                    },
                    database: &mut acknowledgement_database,
                },
            },
            Freshness::default(),
            &mut acknowledgement_sink,
        ),
    )
    .unwrap();
    assert!(acknowledgement_remaining.is_none());
    assert!(acknowledgement_committed.get());
    assert_eq!(acknowledgement_admission.calls, 2);
    assert_eq!(acknowledgement_status.calls, 1);
    let acknowledgement_response = committed_body(&acknowledgement_sink, 200);
    assert!(acknowledgement_response.contains("\"automaticEnabled\":false"));
    assert!(acknowledgement_response.contains("\"rotateRecommended\""));
}

/// direct application preserves outer CORS, rate, cache, HSTS and route error metadata.
#[test]
fn lifecycle_application_retains_private_and_admitted_metadata() {
    let user = authorized_user(SUBJECT);
    let mut admission = Admission::new(SUBJECT);
    let mut hash = Never;
    let mut status = Status { calls: 0 };
    let mut configuration = Never;
    let mut readiness = Never;
    let mut database = CreateDatabase;
    let mut issuer = Never;
    let result = settle(execute_ordinary_leaderboard_enrollment_create(
        admitted("POST", "/api/leaderboards/automatic/enrollments"),
        OrdinaryRuntimeEnvironment::Production,
        lifecycle_input(),
        &user,
        now(),
        EnrollmentLifecycleCreatePorts {
            common: EnrollmentLifecycleCommonPorts {
                admission: &mut admission,
                nonce_hasher: &mut hash,
                status: &mut status,
            },
            configuration: &mut configuration,
            readiness: &mut readiness,
            database: &mut database,
            issuer: &mut issuer,
        },
    ))
    .unwrap();
    let OrdinaryLeaderboardEnrollmentLifecycle::Response(response) = result else {
        panic!("exact create registration was not consumed")
    };
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind(),
        OrdinaryLeaderboardEnrollmentLifecycleKind::Create
    );
    assert_eq!(response.allow_origin, Some("*"));
    assert_eq!(response.vary_append, None);
    assert!(response.rate.is_some());
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(plan.buffered.status, 400);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert_eq!(admission.calls, 2);
    assert_eq!(status.calls, 1);
}

/// unrelated admitted and parser-held requests retain their original owners without effects.
#[test]
fn lifecycle_terminal_preserves_unrelated_and_non_admitted_dispatches() {
    let user = authorized_user(SUBJECT);
    let mut admission = Admission::new(SUBJECT);
    let mut hash = Never;
    let mut status = Status { calls: 0 };
    let mut configuration = Never;
    let mut readiness = Never;
    let mut database = CreateDatabase;
    let mut issuer = Never;
    let mut unrelated_sink = Sink::default();
    let unrelated = settle(execute_ordinary_leaderboard_enrollment_create_terminal(
        parsed("PUT", "/api/leaderboards/preferences", None),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        OrdinaryLeaderboardEnrollmentCreateTerminalPorts {
            user: &user,
            now: now(),
            route: EnrollmentLifecycleCreatePorts {
                common: EnrollmentLifecycleCommonPorts {
                    admission: &mut admission,
                    nonce_hasher: &mut hash,
                    status: &mut status,
                },
                configuration: &mut configuration,
                readiness: &mut readiness,
                database: &mut database,
                issuer: &mut issuer,
            },
        },
        Freshness::default(),
        &mut unrelated_sink,
    ))
    .unwrap()
    .expect("unrelated request disappeared");
    assert!(matches!(
        unrelated.input.body,
        LeaderboardOrdinaryDispatchBody::None
    ));
    let OrdinaryParsedDispatch::Admitted(unrelated) = unrelated.dispatch else {
        panic!("unrelated request changed dispatch ownership")
    };
    assert_eq!(
        unrelated.ingress().request().target,
        "/api/leaderboards/preferences"
    );

    let mut preflight_sink = Sink::default();
    let preflight = settle(execute_ordinary_leaderboard_enrollment_create_terminal(
        parsed(
            "OPTIONS",
            "/api/leaderboards/automatic/enrollments",
            Some("POST"),
        ),
        OrdinaryRuntimeEnvironment::Production,
        lifecycle_input(),
        OrdinaryLeaderboardEnrollmentCreateTerminalPorts {
            user: &user,
            now: now(),
            route: EnrollmentLifecycleCreatePorts {
                common: EnrollmentLifecycleCommonPorts {
                    admission: &mut admission,
                    nonce_hasher: &mut hash,
                    status: &mut status,
                },
                configuration: &mut configuration,
                readiness: &mut readiness,
                database: &mut database,
                issuer: &mut issuer,
            },
        },
        Freshness::default(),
        &mut preflight_sink,
    ))
    .unwrap();
    assert!(matches!(
        preflight,
        Some(OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff {
            dispatch: OrdinaryParsedDispatch::PreflightHeld { .. },
            input: LeaderboardOrdinaryDispatchInput {
                body: LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(_),
            },
        })
    ));
    assert_eq!(admission.calls, 0);
    assert_eq!(status.calls, 0);
    assert!(unrelated_sink.events.is_empty());
    assert!(preflight_sink.events.is_empty());
}

/// preserve an exact create request when the lifecycle decoder profile is absent.
#[test]
fn lifecycle_terminal_preserves_exact_route_body_mismatch() {
    let user = authorized_user(SUBJECT);
    let mut admission = Admission::new(SUBJECT);
    let mut hash = Never;
    let mut status = Status { calls: 0 };
    let mut configuration = Never;
    let mut readiness = Never;
    let mut database = CreateDatabase;
    let mut issuer = Never;
    let mut sink = Sink::default();
    let handoff = settle(execute_ordinary_leaderboard_enrollment_create_terminal(
        parsed("POST", "/api/leaderboards/automatic/enrollments", None),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        OrdinaryLeaderboardEnrollmentCreateTerminalPorts {
            user: &user,
            now: now(),
            route: EnrollmentLifecycleCreatePorts {
                common: EnrollmentLifecycleCommonPorts {
                    admission: &mut admission,
                    nonce_hasher: &mut hash,
                    status: &mut status,
                },
                configuration: &mut configuration,
                readiness: &mut readiness,
                database: &mut database,
                issuer: &mut issuer,
            },
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("body mismatch lost its exact lifecycle input");
    let OrdinaryParsedDispatch::Admitted(request) = handoff.dispatch else {
        panic!("body mismatch changed parser ownership")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/automatic/enrollments"
    );
    assert!(matches!(
        handoff.input.body,
        LeaderboardOrdinaryDispatchBody::None
    ));
    assert_eq!(admission.calls, 0);
    assert_eq!(status.calls, 0);
    assert!(sink.events.is_empty());
}
