use super::*;
use crate::persistence::native_enrollment_token_timing::EnrollmentTokenPolicyOverrides;

const SUBJECT: &str = "auth0|enrollment-create";
const ID_ONE: &str = "00000000-0000-4000-8000-000000000001";
const ID_TWO: &str = "00000000-0000-4000-8000-000000000002";
const ID_THREE: &str = "00000000-0000-4000-8000-000000000003";
const BEARER: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
const TOKEN_DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const NONCE_HASH: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const OTHER_HASH: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

/// Build one valid source-compatible clock sample.
fn now() -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(1_700_000_000_000).unwrap()
}

/// Build the canonical production token policy.
fn token_policy() -> EnrollmentTokenPolicy {
    EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides::default()).unwrap()
}

/// Build one validated creation input.
fn input(
    platform: NativeEnrollmentPlatform,
    android_sdk_int: Option<u16>,
    replacement: Option<&str>,
) -> NativeEnrollmentCreateInput {
    NativeEnrollmentCreateInput::new(
        platform,
        android_sdk_int,
        NativeEnrollmentCreateNonceHash::parse(NONCE_HASH.into()).unwrap(),
        replacement.map(str::to_owned),
        token_policy(),
    )
    .unwrap()
}

/// Build one effective feature flag.
fn enabled_flag() -> NativeEnrollmentCreateFlag {
    NativeEnrollmentCreateFlag {
        allowlisted: false,
        enabled: true,
        kill_switch: false,
    }
}

/// Build one validated locked row.
fn row(
    id: &str,
    hash: &str,
    revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
) -> LockedNativeEnrollmentCreateRow {
    LockedNativeEnrollmentCreateRow::new(
        id.into(),
        NativeEnrollmentCreateNonceHash::parse(hash.into()).unwrap(),
        revoked_at,
        SUBJECT.into(),
    )
    .unwrap()
}

/// Build one admitting locked policy snapshot.
fn policy(rows: Vec<LockedNativeEnrollmentCreateRow>) -> LockedNativeEnrollmentCreatePolicy {
    LockedNativeEnrollmentCreatePolicy {
        automatic: enabled_flag(),
        enrollments: rows,
        generation: LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(5).unwrap()),
        parent: enabled_flag(),
        profile: Some(NativeEnrollmentCreateProfile { opted_out: false }),
    }
}

/// Copy persistence facts without retaining request borrows.
#[derive(Debug, Eq, PartialEq)]
struct StoredRecord {
    current_token_digest: String,
    detector_enabled: bool,
    health: AutomaticEnrollmentDeviceV1Health,
    installation_nonce_hash: String,
    platform: NativeEnrollmentPlatform,
    predecessor_present: bool,
    scopes: Vec<AutomaticCheckinNativeScope>,
    subject: String,
    token_expires_at: EnrollmentCleanupDateMilliseconds,
    token_issued_at: EnrollmentCleanupDateMilliseconds,
}

/// Inert effect recorder proving ordering and persistence privacy.
struct Effects {
    advance_error: Option<&'static str>,
    create_id: String,
    issue_configuration_unavailable: bool,
    issue_error: Option<&'static str>,
    policy: Option<LockedNativeEnrollmentCreatePolicy>,
    readiness_error: Option<&'static str>,
    revoked: Vec<String>,
    stored: Option<StoredRecord>,
    trace: Vec<&'static str>,
}

impl Effects {
    /// Build one success-configured inert effect set.
    fn new(policy: LockedNativeEnrollmentCreatePolicy) -> Self {
        Self {
            advance_error: None,
            create_id: ID_THREE.into(),
            issue_configuration_unavailable: false,
            issue_error: None,
            policy: Some(policy),
            readiness_error: None,
            revoked: Vec::new(),
            stored: None,
            trace: Vec::new(),
        }
    }
}

impl NativeEnrollmentCreateReadiness for Effects {
    type Error = &'static str;

    /// Record readiness without exposing its failure detail.
    fn ensure_config_ready(
        &mut self,
        _now: EnrollmentCleanupDateMilliseconds,
    ) -> Result<(), Self::Error> {
        self.trace.push("ready");
        self.readiness_error.map_or(Ok(()), Err)
    }
}

impl LockedNativeEnrollmentCreateTransaction for Effects {
    type Error = &'static str;

    /// Record one exact repeat-safe revocation.
    fn revoke_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.trace.push("revoke");
        assert_eq!(changes.revoked_at, now());
        assert_eq!(changes.health, NativeEnrollmentHealth::Disabled);
        self.revoked.push(enrollment_id.into());
        Ok(())
    }

    /// Return only validated inert credential material.
    fn issue_credential(
        &mut self,
    ) -> Result<IssuedNativeEnrollmentCredential, NativeEnrollmentCredentialIssueError<Self::Error>>
    {
        self.trace.push("issue");
        // normalize invalid entropy or digest output to configuration unavailable
        if self.issue_configuration_unavailable {
            return Err(NativeEnrollmentCredentialIssueError::ConfigurationUnavailable);
        }
        // retain separately classified driver evidence
        if let Some(error) = self.issue_error {
            return Err(NativeEnrollmentCredentialIssueError::Driver(error));
        }
        Ok(IssuedNativeEnrollmentCredential::new(BEARER.into(), TOKEN_DIGEST.into()).unwrap())
    }

    /// Copy the persistence record to prove the bearer never reaches it.
    fn create_enrollment(
        &mut self,
        record: NativeEnrollmentCreateRecord<'_>,
    ) -> Result<String, Self::Error> {
        self.trace.push("create");
        assert_eq!(
            record.capability_version,
            AUTOMATIC_CHECKIN_CAPABILITY_VERSION
        );
        assert!(record.expiry_observed_at.is_none());
        assert!(record.predecessor_acknowledged_at.is_none());
        assert!(record.predecessor_valid_until.is_none());
        assert!(record.revoked_at.is_none());
        assert!(record.token_rotated_at.is_none());
        self.stored = Some(StoredRecord {
            current_token_digest: record.current_token_digest.into(),
            detector_enabled: record.detector_enabled,
            health: record.health,
            installation_nonce_hash: record.installation_nonce_hash.into(),
            platform: record.platform,
            predecessor_present: record.predecessor_token_digest.is_some(),
            scopes: record.scopes.to_vec(),
            subject: record.subject.into(),
            token_expires_at: record.token_expires_at,
            token_issued_at: record.token_issued_at,
        });
        Ok(self.create_id.clone())
    }

    /// Record the one generation write after creation.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.trace.push("advance");
        assert_eq!(next.get(), 6);
        self.advance_error.map_or(Ok(()), Err)
    }
}

/// Simulate the future managed owner while keeping preflight and callback separate.
fn run_create(
    effects: &mut Effects,
    input: NativeEnrollmentCreateInput,
) -> Result<PendingNativeEnrollmentCreate, NativeEnrollmentCreateError<&'static str>> {
    let prepared = prepare_native_enrollment_create(effects, input, now())
        .map_err(NativeEnrollmentCreateError::Rejected)?;
    // transaction opening and policy locks happen only after readiness returns
    effects.trace.push("lock");
    let policy = effects.policy.take().unwrap();
    create_locked_native_enrollment(effects, SUBJECT, &prepared, policy)
}

/// Reject invalid platform combinations before readiness or persistence.
#[test]
fn platform_and_android_floor_precede_every_effect() {
    // verify both invalid platform-specific shapes stop before readiness
    for (request, rejection) in [
        (
            input(NativeEnrollmentPlatform::Android, Some(28), None),
            NativeEnrollmentCreateRejection::UnsupportedOs,
        ),
        (
            input(NativeEnrollmentPlatform::Ios, Some(29), None),
            NativeEnrollmentCreateRejection::InvalidEnrollmentRequest,
        ),
    ] {
        let mut effects = Effects::new(policy(Vec::new()));
        assert_eq!(
            run_create(&mut effects, request),
            Err(NativeEnrollmentCreateError::Rejected(rejection))
        );
        assert!(effects.trace.is_empty());
    }
}

/// Normalize readiness failures before locks, entropy, or persistence.
#[test]
fn readiness_failure_is_fixed_and_terminal_before_transaction() {
    let mut effects = Effects::new(policy(Vec::new()));
    effects.readiness_error = Some("sensitive terminal hash mismatch");
    assert_eq!(
        run_create(
            &mut effects,
            input(NativeEnrollmentPlatform::Ios, None, None),
        ),
        Err(NativeEnrollmentCreateError::Rejected(
            NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable,
        ))
    );
    assert_eq!(effects.trace, ["ready"]);
}

/// Enforce feature kill precedence and profile participation before credential issuance.
#[test]
fn policy_denial_precedes_replacement_and_credential_effects() {
    let mut denied = policy(Vec::new());
    denied.parent.kill_switch = true;
    let mut effects = Effects::new(denied);
    assert_eq!(
        run_create(
            &mut effects,
            input(NativeEnrollmentPlatform::Ios, None, Some(ID_ONE)),
        ),
        Err(NativeEnrollmentCreateError::Rejected(
            NativeEnrollmentCreateRejection::AutomaticPolicyDisabled,
        ))
    );
    assert_eq!(effects.trace, ["ready", "lock"]);
}

/// Require an explicit replacement to exist in the exact subject lock.
#[test]
fn missing_replacement_never_revokes_or_issues() {
    let mut effects = Effects::new(policy(vec![row(ID_TWO, OTHER_HASH, None)]));
    assert_eq!(
        run_create(
            &mut effects,
            input(NativeEnrollmentPlatform::Ios, None, Some(ID_ONE)),
        ),
        Err(NativeEnrollmentCreateError::Rejected(
            NativeEnrollmentCreateRejection::EnrollmentNotFound,
        ))
    );
    assert_eq!(effects.trace, ["ready", "lock"]);
}

/// Revoke nonce replay and explicit replacement once, then persist no bearer material.
#[test]
fn success_preserves_order_privacy_generation_and_fixed_scopes() {
    let rows = vec![
        row(ID_ONE, NONCE_HASH, None),
        row(ID_TWO, OTHER_HASH, None),
        row(ID_THREE, NONCE_HASH, Some(now())),
    ];
    let mut effects = Effects::new(policy(rows));
    let pending = run_create(
        &mut effects,
        input(NativeEnrollmentPlatform::Android, Some(29), Some(ID_TWO)),
    )
    .unwrap();
    assert_eq!(
        effects.trace,
        [
            "ready", "lock", "revoke", "revoke", "issue", "create", "advance"
        ]
    );
    assert_eq!(effects.revoked, [ID_ONE, ID_TWO]);
    let stored = effects.stored.as_ref().unwrap();
    assert_eq!(stored.current_token_digest, TOKEN_DIGEST);
    assert_eq!(stored.installation_nonce_hash, NONCE_HASH);
    assert_eq!(stored.health, AutomaticEnrollmentDeviceV1Health::Pending);
    assert_eq!(stored.scopes, AUTOMATIC_CHECKIN_NATIVE_SCOPES);
    assert!(!format!("{stored:?}").contains(BEARER));
    let pending_diagnostic = format!("{pending:?}");
    assert!(!pending_diagnostic.contains(BEARER));
    assert!(!pending_diagnostic.contains(TOKEN_DIGEST));
    // only the simulated successful commit transfers response custody
    effects.trace.push("commit");
    let result = pending.into_committed();
    assert_eq!(result.bearer_token(), BEARER);
    assert_eq!(result.enrollment_id(), ID_THREE);
    assert_eq!(result.server_policy_generation(), 6);
    assert_eq!(result.scopes(), &AUTOMATIC_CHECKIN_NATIVE_SCOPES);
    assert_eq!(result.expires_at().get() - now().get(), 30 * 86_400_000);
    assert_eq!(result.rotate_after().get() - now().get(), 23 * 86_400_000);
    let diagnostic = format!("{result:?}");
    assert!(!diagnostic.contains(BEARER));
    assert!(!diagnostic.contains(TOKEN_DIGEST));
}

/// Reject incoherent lock output instead of revoking another subject's row.
#[test]
fn mismatched_subject_lock_is_an_internal_failure_without_mutation() {
    let mut other = row(ID_ONE, NONCE_HASH, None);
    other.subject = "auth0|other".into();
    let mut effects = Effects::new(policy(vec![other]));
    assert_eq!(
        run_create(
            &mut effects,
            input(NativeEnrollmentPlatform::Ios, None, None),
        ),
        Err(NativeEnrollmentCreateError::IncoherentSubjectLock)
    );
    assert_eq!(effects.trace, ["ready", "lock"]);
}

/// Keep issuance configuration failures fixed even after pending revocations.
#[test]
fn invalid_credential_issue_requires_rollback_and_exposes_no_detail() {
    let mut effects = Effects::new(policy(vec![row(ID_ONE, NONCE_HASH, None)]));
    effects.issue_configuration_unavailable = true;
    assert_eq!(
        run_create(
            &mut effects,
            input(NativeEnrollmentPlatform::Ios, None, None),
        ),
        Err(NativeEnrollmentCreateError::Rejected(
            NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable,
        ))
    );
    assert_eq!(effects.trace, ["ready", "lock", "revoke", "issue"]);
}

/// Fail closed on invalid generated identity and generation after pending insert.
#[test]
fn post_insert_integrity_failures_never_return_a_publishable_result() {
    let mut invalid_id = Effects::new(policy(Vec::new()));
    invalid_id.create_id = "not-a-uuid".into();
    assert_eq!(
        run_create(
            &mut invalid_id,
            input(NativeEnrollmentPlatform::Ios, None, None),
        ),
        Err(NativeEnrollmentCreateError::InvalidCreatedEnrollmentId)
    );
    assert_eq!(invalid_id.trace, ["ready", "lock", "issue", "create"]);

    let mut invalid_generation_policy = policy(Vec::new());
    invalid_generation_policy.generation = LockedNativePolicyGeneration::Invalid;
    let mut invalid_generation = Effects::new(invalid_generation_policy);
    assert_eq!(
        run_create(
            &mut invalid_generation,
            input(NativeEnrollmentPlatform::Ios, None, None),
        ),
        Err(NativeEnrollmentCreateError::InvalidPolicyGeneration)
    );
    assert_eq!(
        invalid_generation.trace,
        ["ready", "lock", "issue", "create"]
    );
}

/// Pin fixed public codes and statuses without service details.
#[test]
fn rejection_contract_is_closed_and_detail_free() {
    // verify every fixed public rejection without driver or row detail
    for (rejection, code, status) in [
        (
            NativeEnrollmentCreateRejection::InvalidEnrollmentRequest,
            "invalid_enrollment_request",
            400,
        ),
        (
            NativeEnrollmentCreateRejection::AutomaticPolicyDisabled,
            "automatic_policy_disabled",
            403,
        ),
        (
            NativeEnrollmentCreateRejection::EnrollmentNotFound,
            "enrollment_not_found",
            404,
        ),
        (
            NativeEnrollmentCreateRejection::UnsupportedOs,
            "unsupported_os",
            422,
        ),
        (
            NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable,
            "credential_configuration_unavailable",
            503,
        ),
    ] {
        assert_eq!(rejection.code(), code);
        assert_eq!(rejection.status(), status);
    }
}

/// Reject malformed provider credential representations before they can be stored.
#[test]
fn credential_constructor_validates_and_redacts_both_representations() {
    assert!(IssuedNativeEnrollmentCredential::new("short".into(), TOKEN_DIGEST.into()).is_none());
    assert!(IssuedNativeEnrollmentCredential::new(BEARER.into(), "not-a-digest".into()).is_none());
    let issued = IssuedNativeEnrollmentCredential::new(BEARER.into(), TOKEN_DIGEST.into()).unwrap();
    let diagnostic = format!("{issued:?}");
    assert!(!diagnostic.contains(BEARER));
    assert!(!diagnostic.contains(TOKEN_DIGEST));
}
