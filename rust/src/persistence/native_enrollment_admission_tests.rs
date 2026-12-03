use super::*;

const ENROLLMENT_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticEnrollment.ts");
const GENERATED_POLICY: &str = include_str!("../contract/generated_native_checkin_policy.rs");
const POLICY_SOURCE: &str = include_str!("../../../server/lib/leaderboardAutomaticPolicy.ts");
const NODE_ORACLE: &str = include_str!("native_enrollment_admission_node_oracle.cjs");
const ORACLE_BEGIN: &str = "native enrollment admission oracle begin";
const ORACLE_END: &str = "native enrollment admission oracle end";
const CURRENT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PREDECESSOR: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OTHER: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
const LIMITER: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
const MAXIMUM_GENERATION: u64 = 9_007_199_254_740_991;
const ALL_SCOPES: &[AutomaticCheckinNativeScope] = &[
    AutomaticCheckinNativeScope::ConfigRead,
    AutomaticCheckinNativeScope::StatusRead,
    AutomaticCheckinNativeScope::CandidatesWrite,
    AutomaticCheckinNativeScope::EnrollmentRevoke,
];
const STATUS_SCOPE: &[AutomaticCheckinNativeScope] = &[AutomaticCheckinNativeScope::StatusRead];

#[derive(Clone, Copy)]
enum Case {
    Current,
    CurrentBeforeExpiry,
    CurrentMalformedPredecessor,
    CurrentExpiryEquality,
    BothDigestsCurrentExpiry,
    Predecessor,
    PredecessorEquality,
    PredecessorExpired,
    PredecessorAcknowledged,
    PredecessorMissingUntil,
    PredecessorDespiteCurrentExpiry,
    Missing,
    RevokedCurrent,
    RevokedUnmatched,
    Unmatched,
    ScopeDeniedCurrent,
    ScopeDeniedPredecessor,
    InvalidGenerationNegative,
    InvalidGenerationFraction,
    InvalidGenerationUnsafe,
    InvalidGenerationNan,
    InvalidGenerationCurrentExpiry,
    NegativeZeroGeneration,
    MaximumGeneration,
    MaximumGenerationExpiry,
}

struct LimiterDigestPort {
    calls: usize,
    fail: bool,
}

impl NativeEnrollmentLimiterDigestPort for LimiterDigestPort {
    type Error = ();

    /// Record only successful credential paths and return one typed synthetic HMAC result.
    fn derive_enrollment_limiter_digest(
        &mut self,
        enrollment_id: &str,
    ) -> Result<NativeEnrollmentLimiterDigest, Self::Error> {
        self.calls += 1;
        assert_eq!(enrollment_id, "00000000-0000-4000-8000-000000000001");
        // expose a bounded adapter fault without fabricating a digest
        if self.fail {
            return Err(());
        }
        Ok(NativeEnrollmentLimiterDigest::parse(LIMITER.into()).unwrap())
    }
}

/// Parse one reviewed opaque presented-digest fixture.
fn digest(value: &'static str) -> NativeEnrollmentDigest<'static> {
    NativeEnrollmentDigest::parse(value).unwrap()
}

/// Construct one reviewed Date millisecond fixture.
fn time(value: i64) -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(value).unwrap()
}

/// Construct one safe locked policy generation fixture.
fn generation(value: u64) -> LockedNativePolicyGeneration {
    LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(value).unwrap())
}

/// Construct the canonical locked enrollment fixture.
fn enrollment() -> LockedNativeEnrollmentAdmission<'static> {
    LockedNativeEnrollmentAdmission {
        enrollment_id: "00000000-0000-4000-8000-000000000001",
        subject: "auth0|isolated",
        platform: NativeEnrollmentPlatform::Android,
        scopes: ALL_SCOPES,
        current_token_digest: CURRENT,
        predecessor_token_digest: Some(PREDECESSOR),
        predecessor_acknowledged_at: None,
        predecessor_valid_until: Some(time(1_500)),
        token_expires_at: time(2_000),
        revoked_at: None,
    }
}

/// Encode one pure decision without raw token or transaction data.
fn decision_token(
    result: Result<NativeEnrollmentAdmission<'_>, NativeEnrollmentAdmissionError<()>>,
    limiter_calls: usize,
) -> String {
    let decision = match result {
        Err(NativeEnrollmentAdmissionError::InvalidServerPolicyGeneration) => {
            "policy-error:invalid-generation".into()
        }
        Err(NativeEnrollmentAdmissionError::LimiterDigest(())) => {
            "adapter-error:limiter-digest".into()
        }
        Ok(NativeEnrollmentAdmission::Denied(denial)) => format!(
            "denied;outcome={};generation={}",
            denial.outcome.as_str(),
            denial.server_policy_generation.get()
        ),
        Ok(NativeEnrollmentAdmission::Authenticated(context)) => format!(
            "authenticated;enrollment={};limiter={};platform={};scopes={};generation={};subject={}",
            context.enrollment_id,
            context.enrollment_limiter_digest.as_str(),
            context.platform.as_str(),
            context
                .scopes
                .iter()
                .map(|scope| scope.as_str())
                .collect::<Vec<_>>()
                .join(","),
            context.server_policy_generation.get(),
            context.subject,
        ),
        Ok(NativeEnrollmentAdmission::ObserveExpiry(command)) => format!(
            "observe-expiry;enrollment={};expires={};at={}",
            command.enrollment_id,
            command.expected_token_expires_at.get(),
            command.observed_at.get(),
        ),
    };
    format!("{decision};limiter-calls={limiter_calls}")
}

/// Evaluate one exact locked-state differential case.
fn evaluate(case: Case) -> String {
    let mut enrollment = enrollment();
    let mut missing = false;
    let mut presented = digest(CURRENT);
    let mut required_scope = AutomaticCheckinNativeScope::StatusRead;
    let mut locked_generation = generation(5);
    // mutate only the locked fact owned by each independent case
    match case {
        Case::Current => {}
        Case::CurrentBeforeExpiry => enrollment.token_expires_at = time(1_001),
        Case::CurrentMalformedPredecessor => enrollment.predecessor_token_digest = Some("invalid"),
        Case::CurrentExpiryEquality => enrollment.token_expires_at = time(1_000),
        Case::BothDigestsCurrentExpiry => {
            enrollment.token_expires_at = time(1_000);
            enrollment.predecessor_token_digest = Some(CURRENT);
        }
        Case::Predecessor => presented = digest(PREDECESSOR),
        Case::PredecessorEquality => {
            presented = digest(PREDECESSOR);
            enrollment.predecessor_valid_until = Some(time(1_000));
        }
        Case::PredecessorExpired => {
            presented = digest(PREDECESSOR);
            enrollment.predecessor_valid_until = Some(time(999));
        }
        Case::PredecessorAcknowledged => {
            presented = digest(PREDECESSOR);
            enrollment.predecessor_acknowledged_at = Some(time(900));
        }
        Case::PredecessorMissingUntil => {
            presented = digest(PREDECESSOR);
            enrollment.predecessor_valid_until = None;
        }
        Case::PredecessorDespiteCurrentExpiry => {
            presented = digest(PREDECESSOR);
            enrollment.token_expires_at = time(1_000);
        }
        Case::Missing => missing = true,
        Case::RevokedCurrent => enrollment.revoked_at = Some(time(900)),
        Case::RevokedUnmatched => {
            enrollment.revoked_at = Some(time(900));
            presented = digest(OTHER);
        }
        Case::Unmatched => presented = digest(OTHER),
        Case::ScopeDeniedCurrent => {
            enrollment.scopes = STATUS_SCOPE;
            required_scope = AutomaticCheckinNativeScope::CandidatesWrite;
        }
        Case::ScopeDeniedPredecessor => {
            enrollment.scopes = STATUS_SCOPE;
            presented = digest(PREDECESSOR);
            required_scope = AutomaticCheckinNativeScope::CandidatesWrite;
        }
        Case::InvalidGenerationNegative
        | Case::InvalidGenerationFraction
        | Case::InvalidGenerationUnsafe
        | Case::InvalidGenerationNan => locked_generation = LockedNativePolicyGeneration::Invalid,
        Case::InvalidGenerationCurrentExpiry => {
            locked_generation = LockedNativePolicyGeneration::Invalid;
            enrollment.token_expires_at = time(1_000);
        }
        Case::NegativeZeroGeneration => locked_generation = generation(0),
        Case::MaximumGeneration => locked_generation = generation(MAXIMUM_GENERATION),
        Case::MaximumGenerationExpiry => {
            locked_generation = generation(MAXIMUM_GENERATION);
            enrollment.token_expires_at = time(1_000);
        }
    }
    let selected = (!missing).then_some(&enrollment);
    let mut limiter_digest = LimiterDigestPort {
        calls: 0,
        fail: false,
    };
    let result = decide_locked_native_enrollment_admission(
        selected,
        presented,
        required_scope,
        time(1_000),
        locked_generation,
        &mut limiter_digest,
    );
    decision_token(result, limiter_digest.calls)
}

/// Produce every closed TypeScript/Rust observation in stable order.
fn oracle_lines() -> Vec<String> {
    [
        ("valid-current", Case::Current),
        ("valid-current-before-expiry", Case::CurrentBeforeExpiry),
        (
            "valid-current-malformed-predecessor",
            Case::CurrentMalformedPredecessor,
        ),
        ("expired-current-equality", Case::CurrentExpiryEquality),
        (
            "expired-current-before-predecessor",
            Case::BothDigestsCurrentExpiry,
        ),
        ("valid-predecessor", Case::Predecessor),
        ("expired-predecessor-equality", Case::PredecessorEquality),
        ("expired-predecessor-past", Case::PredecessorExpired),
        (
            "expired-predecessor-acknowledged",
            Case::PredecessorAcknowledged,
        ),
        (
            "expired-predecessor-missing-until",
            Case::PredecessorMissingUntil,
        ),
        (
            "valid-predecessor-despite-current-expiry",
            Case::PredecessorDespiteCurrentExpiry,
        ),
        ("denied-missing", Case::Missing),
        ("denied-revoked-current", Case::RevokedCurrent),
        ("denied-revoked-unmatched", Case::RevokedUnmatched),
        ("denied-unmatched", Case::Unmatched),
        ("denied-scope-current", Case::ScopeDeniedCurrent),
        ("denied-scope-predecessor", Case::ScopeDeniedPredecessor),
        (
            "policy-generation-negative",
            Case::InvalidGenerationNegative,
        ),
        (
            "policy-generation-fraction",
            Case::InvalidGenerationFraction,
        ),
        ("policy-generation-unsafe", Case::InvalidGenerationUnsafe),
        ("policy-generation-nan", Case::InvalidGenerationNan),
        (
            "observe-expiry-before-invalid-generation",
            Case::InvalidGenerationCurrentExpiry,
        ),
        (
            "valid-generation-negative-zero",
            Case::NegativeZeroGeneration,
        ),
        ("valid-generation-maximum", Case::MaximumGeneration),
        ("observe-expiry-at-maximum", Case::MaximumGenerationExpiry),
    ]
    .into_iter()
    .map(|(name, case)| format!("{name}={}", evaluate(case)))
    .collect()
}

/// Bind locked decision order and generation rules to current TypeScript sources.
#[test]
fn source_contract_preserves_locked_admission_order() {
    assert!(ENROLLMENT_SOURCE.contains("// recheck the token under policy locks"));
    assert!(ENROLLMENT_SOURCE.contains("if (enrollment.revokedAt !== null)"));
    assert!(
        ENROLLMENT_SOURCE.contains("const currentMatch = enrollment.currentTokenDigest === digest")
    );
    assert!(
        ENROLLMENT_SOURCE.contains("enrollment.tokenExpiresAt.getTime() <= runtime.now.getTime()")
    );
    assert!(ENROLLMENT_SOURCE.contains("enrollment.predecessorAcknowledgedAt === null"));
    assert!(
        ENROLLMENT_SOURCE
            .contains("enrollment.predecessorValidUntil.getTime() > runtime.now.getTime()")
    );
    assert!(ENROLLMENT_SOURCE.contains("!enrollment.scopes.includes(requiredScope)"));
    assert!(
        ENROLLMENT_SOURCE.contains("enrollmentLimiterDigest(\n            enrollment.enrollmentId")
    );
    assert!(POLICY_SOURCE.contains("!Number.isSafeInteger(generation)"));
    assert!(POLICY_SOURCE.contains("current === MAX_SAFE_POLICY_GENERATION"));
    assert!(GENERATED_POLICY.contains("pub enum AutomaticCheckinNativeScope"));
    assert!(NODE_ORACLE.contains("authenticateAutomaticEnrollmentBearer"));
}

/// Keep raw credentials outside the locked decision and validate only presented adapter output.
#[test]
fn digests_are_opaque_and_bounded() {
    assert!(NativeEnrollmentDigest::parse(CURRENT).is_some());
    assert!(NativeEnrollmentDigest::parse("raw-bearer").is_none());
    assert!(NativeEnrollmentDigest::parse(&"A".repeat(64)).is_none());
    assert!(NativeEnrollmentDigest::parse(&"a".repeat(63)).is_none());
    assert!(NativeEnrollmentLimiterDigest::parse(LIMITER.into()).is_some());
    assert!(NativeEnrollmentLimiterDigest::parse("malformed".into()).is_none());
}

/// Prove inclusive expiry, strict predecessor overlap and revocation precedence.
#[test]
fn ordering_edges_remain_fail_closed() {
    assert!(evaluate(Case::CurrentExpiryEquality).contains("observe-expiry;"));
    assert!(evaluate(Case::PredecessorEquality).contains("enrollment_expired"));
    assert!(evaluate(Case::PredecessorDespiteCurrentExpiry).contains("authenticated;"));
    assert!(evaluate(Case::RevokedUnmatched).contains("enrollment_revoked"));
    assert!(evaluate(Case::MaximumGenerationExpiry).contains("observe-expiry;"));
    assert!(evaluate(Case::InvalidGenerationCurrentExpiry).contains("observe-expiry;"));
}

/// Prove no limiter identity is derived on any denial or expiry command.
#[test]
fn limiter_digest_is_derived_only_after_scope_admission() {
    assert!(evaluate(Case::Current).ends_with("limiter-calls=1"));
    assert!(evaluate(Case::ScopeDeniedCurrent).ends_with("limiter-calls=0"));
    assert!(evaluate(Case::RevokedCurrent).ends_with("limiter-calls=0"));
    assert!(evaluate(Case::CurrentExpiryEquality).ends_with("limiter-calls=0"));

    let enrollment = enrollment();
    let mut limiter_digest = LimiterDigestPort {
        calls: 0,
        fail: true,
    };
    let result = decide_locked_native_enrollment_admission(
        Some(&enrollment),
        digest(CURRENT),
        AutomaticCheckinNativeScope::StatusRead,
        time(1_000),
        generation(5),
        &mut limiter_digest,
    );
    assert_eq!(
        result,
        Err(NativeEnrollmentAdmissionError::LimiterDigest(()))
    );
    assert_eq!(limiter_digest.calls, 1);
}

/// Emit vectors only for the isolated no-network differential checker.
#[test]
fn closed_oracle_vectors() {
    let lines = oracle_lines();
    assert_eq!(lines.len(), 25);
    // normal unit runs validate fixture construction without protocol output
    if std::env::var_os("NATIVE_ENROLLMENT_ADMISSION_EMIT_ORACLE").is_none() {
        return;
    }
    println!("\n{ORACLE_BEGIN}");
    // print every exact observation once for byte comparison
    for line in lines {
        println!("{line}");
    }
    println!("{ORACLE_END}");
}
