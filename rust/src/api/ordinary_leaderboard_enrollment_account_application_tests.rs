use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        authenticated_enrollment_account_route::AuthenticatedEnrollmentDisableBody,
        leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchBody,
    },
    contract::WsfStatus,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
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
        authenticated_enrollment_account::{
            AuthenticatedEnrollmentAccountDatabase, AuthenticatedEnrollmentExpiryChanges,
            AuthenticatedEnrollmentProfile, LockedAuthenticatedEnrollment,
        },
        automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
        native_enrollment_revocation::{
            LockedNativeEnrollment, LockedNativePolicyGeneration,
            NativeEnrollmentRevocationChanges, NativePolicyGeneration,
        },
        native_subject_policy_transaction::NativeManagedPolicyDatabase,
    },
};

const SUBJECT: &str = "auth0|enrollment-account-terminal";
const NOW: EnrollmentCleanupDateMilliseconds =
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();
const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];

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

/// complete ordinary framing and admission for one registered request or preflight.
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
    let body = (method == "POST").then_some(b"{}".as_slice());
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
                .unwrap_or_else(|_| panic!("account body framing failed"))
        }
        _ => panic!("account body was not admitted"),
    };
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("account body decoding failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method,
                requested_headers: None,
                trusted_origins: TRUSTED_ORIGINS,
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.41").unwrap(),
                now_ms: 1_000,
                partition_digest: [5; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary account admission must not sample status"),
        )
        .unwrap()
}

/// return only the admitted application request for direct application tests.
fn admitted(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let OrdinaryParsedDispatch::Admitted(request) = parsed(method, target, None) else {
        panic!("ordinary account fixture did not reach the application")
    };
    request
}

/// poll one deliberately ready account graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every inert account request settles during its first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert account fixture unexpectedly pending"),
    }
}

struct AuthFixture;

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
            subject: Some(SUBJECT.into()),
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
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 1_777_777_778.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable user from the shared required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/leaderboards/automatic/enrollments",
        },
        &mut AuthFixture,
    ))
    .expect("fixture authorization must succeed");
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture authorization did not admit a user")
        }
    }
}

struct Admission {
    automatic: bool,
    calls: usize,
    parent: bool,
}

impl Admission {
    /// build one configured feature admission fixture.
    const fn new(parent: bool, automatic: bool) -> Self {
        Self {
            automatic,
            calls: 0,
            parent,
        }
    }
}

impl AuthenticatedEnrollmentAdmission for Admission {
    type Error = ();

    /// return the configured parent feature decision.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.calls += 1;
        ready(Ok(self.parent))
    }

    /// return the configured automatic feature decision.
    fn automatic_checkins_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.calls += 1;
        ready(Ok(self.automatic))
    }
}

#[derive(Default)]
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

struct NeverAccountDatabase;

impl NativeManagedPolicyDatabase for NeverAccountDatabase {
    type Error = ();

    /// reject transactions because selected fixture failures settle first.
    fn begin(&mut self) -> Result<(), Self::Error> {
        panic!("fixture opened an account transaction")
    }

    /// reject cleanup because no transaction begins.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        panic!("fixture cleaned a failed account begin")
    }

    /// reject commits because no transaction begins.
    fn commit(&mut self) -> Result<(), Self::Error> {
        panic!("fixture committed an account transaction")
    }

    /// reject cleanup because no commit begins.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        panic!("fixture cleaned a failed account commit")
    }

    /// reject rollback because no transaction begins.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        panic!("fixture rolled back an account transaction")
    }

    /// reject classification because no driver error exists.
    fn is_retryable_rollback(_: &Self::Error) -> bool {
        panic!("fixture classified an account driver error")
    }
}

impl AuthenticatedEnrollmentAccountDatabase for NeverAccountDatabase {
    /// reject parent locks because fixture responses settle first.
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
        panic!("fixture locked the parent flag")
    }

    /// reject automatic locks because fixture responses settle first.
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error> {
        panic!("fixture locked the automatic flag")
    }

    /// reject allowlist reads because fixture responses settle first.
    fn read_parent_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
        panic!("fixture read the parent allowlist")
    }

    /// reject allowlist reads because fixture responses settle first.
    fn read_automatic_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
        panic!("fixture read the automatic allowlist")
    }

    /// reject profile locks because fixture responses settle first.
    fn lock_profile(
        &mut self,
        _: &str,
    ) -> Result<Option<AuthenticatedEnrollmentProfile>, Self::Error> {
        panic!("fixture locked an account profile")
    }

    /// reject enrollment locks because fixture responses settle first.
    fn lock_enrollments(
        &mut self,
        _: &str,
        _: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedAuthenticatedEnrollment>, Self::Error> {
        panic!("fixture locked account enrollments")
    }

    /// reject expiry writes because fixture responses settle first.
    fn observe_expiry(
        &mut self,
        _: &str,
        _: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error> {
        panic!("fixture observed account expiry")
    }

    /// reject profile writes because fixture responses settle first.
    fn disable_profile(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("fixture disabled an account profile")
    }

    /// reject revocation writes because fixture responses settle first.
    fn revoke_enrollment(
        &mut self,
        _: &str,
        _: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        panic!("fixture revoked an account enrollment")
    }

    /// reject generation writes because fixture responses settle first.
    fn advance_generation(&mut self, _: NativePolicyGeneration) -> Result<(), Self::Error> {
        panic!("fixture advanced the account generation")
    }
}

struct NeverRevokeDatabase;

impl NativeEnrollmentRevocationDatabase for NeverRevokeDatabase {
    type Error = ();

    /// reject transactions because invalid identities settle first.
    fn begin_policy_transaction(&mut self) -> Result<(), Self::Error> {
        panic!("invalid identity opened a revocation transaction")
    }

    /// reject parent locks because invalid identities settle first.
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
        panic!("invalid identity locked the parent flag")
    }

    /// reject automatic locks because invalid identities settle first.
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error> {
        panic!("invalid identity locked the automatic flag")
    }

    /// reject allowlist reads because invalid identities settle first.
    fn read_parent_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
        panic!("invalid identity read the parent allowlist")
    }

    /// reject allowlist reads because invalid identities settle first.
    fn read_automatic_allowlist(&mut self, _: &str) -> Result<bool, Self::Error> {
        panic!("invalid identity read the automatic allowlist")
    }

    /// reject profile locks because invalid identities settle first.
    fn lock_profile(&mut self, _: &str) -> Result<bool, Self::Error> {
        panic!("invalid identity locked the profile")
    }

    /// reject enrollment locks because invalid identities settle first.
    fn lock_enrollments(
        &mut self,
        _: &str,
        _: &str,
        _: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedNativeEnrollment>, Self::Error> {
        panic!("invalid identity locked enrollments")
    }

    /// reject enrollment writes because invalid identities settle first.
    fn update_enrollment(
        &mut self,
        _: &str,
        _: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        panic!("invalid identity updated an enrollment")
    }

    /// reject generation writes because invalid identities settle first.
    fn update_policy_generation(&mut self, _: NativePolicyGeneration) -> Result<(), Self::Error> {
        panic!("invalid identity updated the policy generation")
    }

    /// reject commits because invalid identities settle first.
    fn commit(&mut self) -> Result<(), Self::Error> {
        panic!("invalid identity committed revocation")
    }

    /// reject rollbacks because invalid identities settle first.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        panic!("invalid identity rolled back revocation")
    }

    /// keep the inert fixture's nonexistent failures nonretryable.
    fn is_retryable_transaction_error(_: &Self::Error) -> bool {
        false
    }
}

/// return one invalid cleanup body that settles before database ownership.
fn invalid_disable_input() -> LeaderboardOrdinaryDispatchInput<'static> {
    LeaderboardOrdinaryDispatchInput {
        body: LeaderboardOrdinaryDispatchBody::DisableEnrollments(
            AuthenticatedEnrollmentDisableBody {
                field_count: 0,
                expected_subject: None,
            },
        ),
    }
}

#[derive(Default)]
struct RefuseSink {
    status_calls: usize,
}

impl BufferedResponseSink for RefuseSink {
    type Error = &'static str;

    /// fail at the first physical output operation.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        self.status_calls += 1;
        Err("output-refused")
    }

    /// reject unreachable header writes after the status refusal.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("refused sink received a header")
    }

    /// reject unreachable append writes after the status refusal.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("refused sink received an appended header")
    }

    /// reject unreachable vary writes after the status refusal.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("refused sink received vary")
    }

    /// reject unreachable removals after the status refusal.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("refused sink removed a header")
    }

    /// reject unreachable completion after the status refusal.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("refused sink ended a response")
    }
}

/// GET and HEAD keep the exact list method while feature refusal avoids database effects.
#[test]
fn list_get_and_head_keep_method_specific_body_policy() {
    // compare the two source methods against the same detail-free refusal
    for method in ["GET", "HEAD"] {
        let user = authorized_user();
        let mut admission = Admission::new(false, true);
        let mut database = NeverAccountDatabase;
        let mut status = Status::default();
        let result = settle(execute_ordinary_leaderboard_enrollment_list(
            admitted(method, "/api/leaderboards/automatic/enrollments"),
            OrdinaryRuntimeEnvironment::Production,
            &user,
            NOW,
            &mut admission,
            &mut database,
            &mut status,
        ))
        .unwrap();
        let OrdinaryLeaderboardEnrollmentAccount::Response(response) = result else {
            panic!("list route was not selected")
        };
        assert_eq!(
            response.kind,
            OrdinaryLeaderboardEnrollmentAccountKind::List
        );
        let plan = response.plan(Freshness::default());
        assert_eq!(plan.buffered.status, 404);
        assert_eq!(plan.buffered.body.is_some(), method == "GET");
        assert_eq!(admission.calls, 1);
        assert_eq!(status.calls, 1);
    }
}

/// POST keeps the disable owner and its typed cleanup refusal before transactions.
#[test]
fn disable_post_retains_existing_refusal_response() {
    let user = authorized_user();
    let mut database = NeverAccountDatabase;
    let mut status = Status::default();
    let result = execute_ordinary_leaderboard_enrollment_disable(
        admitted("POST", "/api/leaderboards/automatic/disable"),
        OrdinaryRuntimeEnvironment::Production,
        invalid_disable_input(),
        &user,
        NOW,
        &mut database,
        &mut status,
    )
    .unwrap();
    let OrdinaryLeaderboardEnrollmentDisable::Response(response) = result else {
        panic!("disable route was not selected")
    };
    assert_eq!(
        response.kind,
        OrdinaryLeaderboardEnrollmentAccountKind::Disable
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 400);
    assert!(plan.buffered.body.is_some());
    assert_eq!(status.calls, 1);
}

/// selected disable without its body profile returns both linear inputs unchanged.
#[test]
fn disable_preselection_preserves_decoder_input() {
    let user = authorized_user();
    let mut database = NeverAccountDatabase;
    let mut status = Status::default();
    let result = execute_ordinary_leaderboard_enrollment_disable(
        admitted("POST", "/api/leaderboards/automatic/disable"),
        OrdinaryRuntimeEnvironment::Production,
        LeaderboardOrdinaryDispatchInput::without_body(),
        &user,
        NOW,
        &mut database,
        &mut status,
    )
    .unwrap();
    let OrdinaryLeaderboardEnrollmentDisable::Other { request, input } = result else {
        panic!("disable body handoff was consumed")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/leaderboards/automatic/disable"
    );
    assert!(matches!(input.body, LeaderboardOrdinaryDispatchBody::None));
    assert_eq!(status.calls, 0);
}

/// DELETE keeps both feature admissions and the existing invalid-identity refusal.
#[test]
fn revoke_delete_retains_existing_refusal_response() {
    let user = authorized_user();
    let mut admission = Admission::new(true, true);
    let mut database = NeverRevokeDatabase;
    let mut status = Status::default();
    let result = settle(execute_ordinary_leaderboard_enrollment_revoke(
        admitted(
            "DELETE",
            "/api/leaderboards/automatic/enrollments/not-a-uuid",
        ),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    let OrdinaryLeaderboardEnrollmentAccount::Response(response) = result else {
        panic!("revoke route was not selected")
    };
    assert_eq!(
        response.kind,
        OrdinaryLeaderboardEnrollmentAccountKind::Revoke
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 400);
    assert!(plan.buffered.body.is_some());
    assert_eq!(admission.calls, 2);
    assert_eq!(status.calls, 1);
}

/// unrelated admitted routes pass through without feature, database, or status effects.
#[test]
fn unrelated_route_is_returned_unchanged() {
    let user = authorized_user();
    let mut admission = Admission::new(true, true);
    let mut database = NeverAccountDatabase;
    let mut status = Status::default();
    let result = settle(execute_ordinary_leaderboard_enrollment_list(
        admitted("GET", "/api/leaderboards/preferences"),
        OrdinaryRuntimeEnvironment::Production,
        &user,
        NOW,
        &mut admission,
        &mut database,
        &mut status,
    ))
    .unwrap();
    assert!(matches!(
        result,
        OrdinaryLeaderboardEnrollmentAccount::Other(_)
    ));
    assert_eq!(admission.calls, 0);
    assert_eq!(status.calls, 0);
}

/// held preflight remains with the parser owner before route or output effects.
#[test]
fn terminal_preserves_held_preflight() {
    let user = authorized_user();
    let mut admission = Admission::new(true, true);
    let mut database = NeverAccountDatabase;
    let mut status = Status::default();
    let mut output = RefuseSink::default();
    let remaining = settle(execute_ordinary_leaderboard_enrollment_list_terminal(
        parsed(
            "OPTIONS",
            "/api/leaderboards/automatic/enrollments",
            Some("GET"),
        ),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryLeaderboardEnrollmentListTerminalPorts {
            user: &user,
            now: NOW,
            admission: &mut admission,
            database: &mut database,
            status: &mut status,
        },
        Freshness::default(),
        &mut output,
    ))
    .unwrap();
    assert!(matches!(
        remaining,
        Some(OrdinaryParsedDispatch::PreflightHeld { .. })
    ));
    assert_eq!(admission.calls, 0);
    assert_eq!(status.calls, 0);
    assert_eq!(output.status_calls, 0);
}

/// output refusal is typed and never replays cleanup validation or status sampling.
#[test]
fn disable_terminal_reports_output_failure_once() {
    let user = authorized_user();
    let mut database = NeverAccountDatabase;
    let mut status = Status::default();
    let mut output = RefuseSink::default();
    let result = execute_ordinary_leaderboard_enrollment_disable_terminal(
        parsed("POST", "/api/leaderboards/automatic/disable", None),
        OrdinaryRuntimeEnvironment::Production,
        invalid_disable_input(),
        OrdinaryLeaderboardEnrollmentDisableTerminalPorts {
            user: &user,
            now: NOW,
            database: &mut database,
            status: &mut status,
        },
        Freshness::default(),
        &mut output,
    );
    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Output("output-refused"))
    ));
    assert_eq!(status.calls, 1);
    assert_eq!(output.status_calls, 1);
}
