//! Direct policy/SQL tests against controlled inputs; no provider or database.

pub mod application_auth;
mod application_revocation;
mod js_safe_integer;
#[path = "../persistence/admin_session_revocation_sql.rs"]
mod sql;

use application_auth::{AuthDecision, AuthEffects, AuthFailure, AuthInput, AuthMode, ValidatedJwt};
use application_revocation::{
    RevocationIdentityEffects, RevocationReadEffects, RevocationScope, RevocationWatermark,
    RevocationWriteEffects, RevocationWriteError, RevocationWriteScope, revoke_tokens,
    subject_authorization_lock_keys, token_is_revoked,
};
use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

// poll only intentionally ready fixture effects
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

struct AuthFixture<'a> {
    mode: AuthMode,
    subject: Option<&'a str>,
    issued_at_seconds: Option<f64>,
    outcome: &'a str,
    location: &'a str,
    trace: Vec<String>,
}

impl AuthEffects for AuthFixture<'_> {
    type Error = &'static str;

    // assert the transport data reaches the validator without an early rewrite
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        self.trace.push("validate".into());
        assert_eq!(mode, self.mode);
        assert_eq!(
            request.query_access_token,
            (self.location == "query").then_some("query-token")
        );
        assert_eq!(
            request.body_access_token,
            (self.location == "body").then_some("body-token")
        );
        assert_eq!(
            request.dpop_proof,
            (self.location == "dpop").then_some("proof")
        );
        assert_eq!(request.form_encoded, self.location == "body");
        assert_eq!(request.method, "POST");
        assert_eq!(request.request_url, "https://fixture.invalid/api/user");
        // simulate an error actually delivered by the middleware validator
        let result = if self.outcome == "jwt" {
            Err("jwt")
        } else {
            Ok(ValidatedJwt {
                subject: self.subject.map(str::to_owned),
                issued_at_seconds: self.issued_at_seconds,
                access_token: Some("validated-fixture-token"),
            })
        };
        ready(result)
    }

    // return only the fake watermark result for the validated subject and clock
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(Some(subject), self.subject);
        self.trace.push(format!("revoke:{issued_at_seconds}"));
        ready(match self.outcome {
            "revoke-error" => Err("revocation"),
            "revoked" => Ok(true),
            _ => Ok(false),
        })
    }
}

// compare application identity publication and effects with the real Node closures
#[test]
fn matches_application_auth_observations() {
    // exercise each optional/required, subject, and watermark result
    for row in include_str!("application_auth_cases.tsv").lines() {
        let [
            label,
            mode,
            header,
            location,
            subject,
            iat,
            outcome,
            expected,
            trace,
        ]: [&str; 9] = row.split('\t').collect::<Vec<_>>().try_into().unwrap();
        let mode = match mode {
            "optional" => AuthMode::Optional,
            "required" => AuthMode::Required,
            _ => panic!("unknown fixture mode"),
        };
        let subject = match subject {
            "present" => Some("auth0|fixture"),
            "empty" => Some(""),
            "absent" => None,
            _ => panic!("unknown subject fixture"),
        };
        let authorization = match header {
            "absent" => None,
            "empty" => Some(""),
            "header" => Some("Bearer fake"),
            _ => panic!("unknown fixture header"),
        };
        let mut effects = AuthFixture {
            mode,
            subject,
            issued_at_seconds: iat.parse().ok(),
            outcome,
            location,
            trace: vec![],
        };
        let input = AuthInput {
            authorization,
            dpop_proof: (location == "dpop").then_some("proof"),
            query_access_token: (location == "query").then_some("query-token"),
            body_access_token: (location == "body").then_some("body-token"),
            form_encoded: location == "body",
            method: "POST",
            request_url: "https://fixture.invalid/api/user",
        };
        let actual = match settle(application_auth::authorize(mode, input, &mut effects)) {
            Ok(AuthDecision::Anonymous) => "anonymous".into(),
            Ok(AuthDecision::Unauthorized) => "unauthorized".into(),
            Ok(AuthDecision::User(user)) => {
                assert_eq!(Some(user.subject()), subject);
                assert_eq!(user.access_token(), Some("validated-fixture-token"));
                format!("user:{}", user.issued_at_seconds())
            }
            Err(AuthFailure::Validation(error) | AuthFailure::Revocation(error)) => {
                format!("error:{error}")
            }
        };
        assert_eq!(actual, expected, "{label}");
        let observed = effects.trace.join(",");
        assert_eq!(observed, if trace == "-" { "" } else { trace }, "{label}");
    }
}

struct RevocationFixture {
    configured: bool,
    outcome: Option<&'static str>,
    watermark: Option<RevocationWatermark>,
    scope: RevocationScope,
    trace: Vec<&'static str>,
}

impl RevocationIdentityEffects for RevocationFixture {
    type Error = &'static str;

    // distinguish missing configuration from an unexpected derivation error
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        assert_eq!(subject, "auth0|fixture");
        self.trace.push("digest");
        Ok(self.configured.then_some([0x7a; 32]))
    }
}

impl RevocationReadEffects for RevocationFixture {
    // require one fixed clock for the cleanup predicate
    fn cleanup_expired(
        &mut self,
        now_ms: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(now_ms, 10_000);
        self.trace.push("cleanup");
        ready(if self.outcome == Some("cleanup") {
            Err("cleanup")
        } else {
            Ok(())
        })
    }

    // preserve the exact caller-owned transaction lock request
    fn read(
        &mut self,
        digest: [u8; 32],
        scope: RevocationScope,
    ) -> impl Future<Output = Result<Option<RevocationWatermark>, Self::Error>> + Send {
        assert_eq!(digest, [0x7a; 32]);
        assert_eq!(scope, self.scope);
        self.trace.push(match scope {
            RevocationScope::Standalone | RevocationScope::CallerTransaction { lock: false } => {
                "read"
            }
            RevocationScope::CallerTransaction { lock: true } => "lock-read",
        });
        ready(if self.outcome == Some("read") {
            Err("read")
        } else {
            Ok(self.watermark)
        })
    }
}

// prove expiry, inclusive watermark, missing config and no unrelated transactional cleanup
#[test]
fn observes_revocation_scope_and_order() {
    let plain = RevocationScope::Standalone;
    let inside = RevocationScope::CallerTransaction { lock: false };
    let locked = RevocationScope::CallerTransaction { lock: true };
    let cases: [(_, _, _, _, _, _, &[&str]); 8] = [
        (
            true,
            None,
            10_001,
            plain,
            5.0,
            Ok(true),
            &["digest", "cleanup", "read"],
        ),
        (
            true,
            None,
            10_001,
            plain,
            5.001,
            Ok(false),
            &["digest", "cleanup", "read"],
        ),
        (
            true,
            None,
            10_000,
            locked,
            0.0,
            Ok(false),
            &["digest", "lock-read"],
        ),
        (
            true,
            None,
            10_001,
            locked,
            0.0,
            Ok(true),
            &["digest", "lock-read"],
        ),
        (
            true,
            None,
            10_001,
            inside,
            1.0,
            Ok(true),
            &["digest", "read"],
        ),
        (false, None, 10_001, plain, 0.0, Ok(false), &["digest"]),
        (
            true,
            Some("cleanup"),
            10_001,
            plain,
            2.0,
            Err("cleanup"),
            &["digest", "cleanup"],
        ),
        (
            true,
            Some("read"),
            10_001,
            inside,
            2.0,
            Err("read"),
            &["digest", "read"],
        ),
    ];
    // cover identically typed scopes without connecting a database
    for (configured, outcome, expires_at_ms, scope, iat, expected, trace) in cases {
        let mut effects = RevocationFixture {
            configured,
            outcome,
            scope,
            watermark: Some(RevocationWatermark {
                expires_at_ms,
                revoked_after_ms: 5_000,
            }),
            trace: vec![],
        };
        assert_eq!(
            settle(token_is_revoked(
                &mut effects,
                "auth0|fixture",
                iat,
                10_000,
                scope
            )),
            expected
        );
        assert_eq!(effects.trace, trace);
    }
}

// bind SQL reads to the checked-in original schema and binary HMAC representation
#[test]
fn binds_existing_revocation_schema_and_signed_lock_keys() {
    let migration = include_str!(
        "../../../server/migrations/20260724000500-create-admin-session-revocations.js"
    );
    let source = include_str!("../../../server/lib/admin/sessionRevocation.ts");
    assert!(migration.contains("addIndex(\"AdminSessionRevocations\", [\"expiresAt\"])"));
    assert!(migration.contains("subjectHash: { allowNull: false, primaryKey: true"));
    assert!(source.contains("pg_advisory_xact_lock(:firstKey, :secondKey)"));
    assert!(source.contains("transaction.LOCK.UPDATE"));
    assert!(sql::CLEANUP_EXPIRED.contains("\"expiresAt\" <= $1"));
    assert!(sql::READ_BY_SUBJECT_HASH.contains("\"subjectHash\" = $1"));
    assert!(!sql::READ_BY_SUBJECT_HASH.contains("FOR UPDATE"));
    assert!(sql::READ_BY_SUBJECT_HASH_FOR_UPDATE.contains("FOR UPDATE"));
    assert!(sql::ACQUIRE_SUBJECT_AUTHORIZATION_LOCK.contains("$1::integer, $2::integer"));
    assert!(sql::UPSERT_WATERMARK.contains("ON CONFLICT (\"subjectHash\") DO UPDATE"));
    assert!(!sql::UPSERT_WATERMARK.contains("\"createdAt\" = EXCLUDED"));
    let mut digest = [0x29; 32];
    digest[..8].copy_from_slice(&[0xff, 0x00, 0x01, 0x02, 0x80, 0x11, 0x22, 0x33]);
    assert_eq!(
        subject_authorization_lock_keys(&digest),
        (-16_776_958, -2_146_360_781)
    );
    let encoded = sql::subject_hash_key(&digest);
    assert_eq!(&encoded[..16], b"ff00010280112233");
}

impl RevocationWriteEffects for RevocationFixture {
    // capture only the digest, typed clock values and transaction requirement
    fn upsert(
        &mut self,
        digest: [u8; 32],
        watermark: RevocationWatermark,
        scope: RevocationWriteScope,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(digest, [0x7a; 32]);
        assert_eq!(Some(watermark), self.watermark);
        self.trace.push(match scope {
            RevocationWriteScope::Standalone => "upsert",
            RevocationWriteScope::CallerTransaction => "tx-upsert",
        });
        ready(if self.outcome == Some("write") {
            Err("write")
        } else {
            Ok(())
        })
    }
}

// preserve configuration defaults and explicit failure on an incomplete sign-out
#[test]
fn revocation_mutation_never_reports_success_before_upsert() {
    let plain = RevocationWriteScope::Standalone;
    let caller = RevocationWriteScope::CallerTransaction;
    let cases: [(_, _, _, _, _, &[&str]); 6] = [
        (
            true,
            None,
            Some(86_410_000),
            plain,
            Ok(()),
            &["digest", "upsert"],
        ),
        (
            true,
            Some("0x10"),
            Some(26_000),
            caller,
            Ok(()),
            &["digest", "tx-upsert"],
        ),
        (
            true,
            Some("1.5"),
            Some(86_410_000),
            caller,
            Ok(()),
            &["digest", "tx-upsert"],
        ),
        (
            false,
            Some("25"),
            None,
            plain,
            Err(RevocationWriteError::Unconfigured),
            &["digest"],
        ),
        (
            true,
            Some("9007199254740991"),
            None,
            plain,
            Err(RevocationWriteError::InvalidTime),
            &["digest"],
        ),
        (
            true,
            Some("5"),
            Some(15_000),
            plain,
            Err(RevocationWriteError::Write("write")),
            &["digest", "upsert"],
        ),
    ];
    // log completion only when the fake persistence reports a successful write
    for (configured, lifetime, expires, scope, expected, trace) in cases {
        let watermark = expires.map(|expires_at_ms| RevocationWatermark {
            expires_at_ms,
            revoked_after_ms: 10_000,
        });
        let mut effects = RevocationFixture {
            configured,
            outcome: (lifetime == Some("5")).then_some("write"),
            scope: RevocationScope::Standalone,
            watermark,
            trace: vec![],
        };
        let result = settle(revoke_tokens(
            &mut effects,
            "auth0|fixture",
            10_000,
            lifetime,
            scope,
        ));
        assert_eq!(result.as_ref().map(|_| ()), expected.as_ref().map(|_| ()));
        // validate the exact returned projection on success only
        if let Ok(result) = result {
            assert_eq!(Some(result), watermark);
        }
        assert_eq!(effects.trace, trace);
    }
}
