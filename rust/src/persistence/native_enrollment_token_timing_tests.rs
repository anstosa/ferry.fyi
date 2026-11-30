use super::*;

/// use only valid javascript dates in test fixtures
fn date(value: i64) -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(value).unwrap()
}

/// verify canonical production durations and inclusive rotation boundary
#[test]
fn production_window_is_inclusive_and_never_accepts_revoked_or_expired_rows() {
    let policy = EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides::default()).unwrap();
    let now = date(1_700_000_000_000);
    let issued = policy.issue_timing(now).unwrap();
    assert_eq!(policy.dependency_retention_ms(), 7 * ONE_DAY_MS);
    assert_eq!(issued.expires_at.get() - now.get(), 30 * ONE_DAY_MS);
    assert_eq!(issued.rotate_after.get() - now.get(), 23 * ONE_DAY_MS);
    assert!(!policy.should_rotate(
        false,
        issued.expires_at,
        date(issued.rotate_after.get() - 1)
    ));
    assert!(policy.should_rotate(false, issued.expires_at, issued.rotate_after));
    assert!(!policy.should_rotate(true, issued.expires_at, issued.rotate_after));
    assert!(!policy.should_rotate(false, issued.expires_at, issued.expires_at));
}

/// reject invalid numeric and cross-field policy values before creating timestamps
#[test]
fn invalid_policy_values_are_not_normalized() {
    let default = EnrollmentTokenPolicyOverrides::default();
    // reject all unsafe numeric classes
    for invalid in [-1.0, 1.5, f64::NAN, f64::INFINITY, MAX_SAFE_INTEGER + 1.0] {
        assert_eq!(
            EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides {
                token_ttl_ms: Some(invalid),
                ..default
            }),
            Err(EnrollmentTokenTimingError::InvalidPolicy)
        );
    }
    // retain all cross-field bounds from the canonical service
    for overrides in [
        EnrollmentTokenPolicyOverrides {
            token_ttl_ms: Some(0.0),
            ..default
        },
        EnrollmentTokenPolicyOverrides {
            rotate_before_ms: Some(AUTOMATIC_ENROLLMENT_TOKEN_TTL_MS as f64),
            ..default
        },
        EnrollmentTokenPolicyOverrides {
            predecessor_overlap_ms: Some(0.0),
            ..default
        },
        EnrollmentTokenPolicyOverrides {
            predecessor_overlap_ms: Some(AUTOMATIC_ENROLLMENT_TOKEN_TTL_MS as f64 + 1.0),
            ..default
        },
        EnrollmentTokenPolicyOverrides {
            dependency_retention_ms: Some(
                AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS as f64 - 1.0,
            ),
            ..default
        },
    ] {
        assert_eq!(
            EnrollmentTokenPolicy::resolve(overrides),
            Err(EnrollmentTokenTimingError::InvalidPolicy)
        );
    }
    assert!(
        EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides {
            rotate_before_ms: Some(0.0),
            predecessor_overlap_ms: Some(AUTOMATIC_ENROLLMENT_TOKEN_TTL_MS as f64),
            dependency_retention_ms: Some(
                AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS as f64
            ),
            ..default
        })
        .is_ok()
    );
}

/// cap predecessor validity at the earlier expiry and overlap limit
#[test]
fn predecessor_overlap_respects_earliest_timestamp() {
    let policy = EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides::default()).unwrap();
    let now = date(1_700_000_000_000);
    let next = policy.issue_timing(now).unwrap();
    assert_eq!(
        policy
            .predecessor_valid_until(date(now.get() + ONE_DAY_MS - 1), next)
            .unwrap(),
        date(now.get() + ONE_DAY_MS - 1)
    );
    assert_eq!(
        policy
            .predecessor_valid_until(date(now.get() + 2 * ONE_DAY_MS), next)
            .unwrap(),
        date(now.get() + ONE_DAY_MS)
    );
    // a short issuance window also caps overlap at its expiry
    let short = EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides {
        token_ttl_ms: Some(1000.0),
        rotate_before_ms: Some(10.0),
        predecessor_overlap_ms: Some(1000.0),
        ..EnrollmentTokenPolicyOverrides::default()
    })
    .unwrap();
    let short_next = short.issue_timing(now).unwrap();
    assert_eq!(
        short
            .predecessor_valid_until(date(now.get() + 2000), short_next)
            .unwrap(),
        short_next.expires_at
    );
}

/// preserve the valid date boundary without emitting invalid wire timestamps
#[test]
fn issuance_outside_timeclip_returns_a_typed_error() {
    let policy = EnrollmentTokenPolicy::resolve(EnrollmentTokenPolicyOverrides::default()).unwrap();
    let last =
        super::super::automatic_enrollment_cleanup::AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS;
    assert_eq!(
        policy
            .issue_timing(date(last - AUTOMATIC_ENROLLMENT_TOKEN_TTL_MS))
            .unwrap()
            .expires_at,
        date(last)
    );
    assert_eq!(
        policy.issue_timing(date(last - AUTOMATIC_ENROLLMENT_TOKEN_TTL_MS + 1)),
        Err(EnrollmentTokenTimingError::DateOutOfRange)
    );
}
