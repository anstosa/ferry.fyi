use super::*;

// parse only fixed trusted-ingress fixture addresses
fn partition(text: &str) -> IpPartition {
    IpPartition::from_trusted_text(text).expect("trusted fixture address")
}

// the route class retains the exact source minute policy and both fixed daily policies
#[test]
fn policies_match_controller_configuration() {
    let minute = ordinary_limit(ApiClass::PaidProvider).unwrap();
    assert_eq!(minute.identifier, "paid-provider");
    assert_eq!(minute.environment_variable, "API_PAID_PROVIDER_LIMIT");
    assert_eq!(minute.default_limit, 15);
    assert_eq!(minute.window_ms, 60_000);
    assert_eq!(SAILING_RECOMMENDATION_DAILY_POLICY.default_limit, 200);
    assert_eq!(SAILING_RECOMMENDATION_DAILY_POLICY.window_ms, DAY_MS);
    assert_eq!(ADDRESS_SUGGESTION_DAILY_POLICY.default_limit, 200);
    assert_eq!(ADDRESS_SUGGESTION_DAILY_POLICY.window_ms, DAY_MS);
}

// one ordinary limiter accounts both paths and retains their distinct quota response ownership
#[test]
fn minute_budget_is_shared_with_typed_denials() {
    let mut limits = PaidRateLimits::new(Some("1"), || 0.0);
    let key = partition("192.0.2.10");
    let first = limits.admit_minute(PaidProviderPost::SailingRecommendation, key, 1_000);
    let second = limits.admit_minute(PaidProviderPost::AddressSuggestion, key, 1_001);
    assert_eq!(first.admission, PaidMinuteAdmission::Admitted);
    assert_eq!(first.metadata.hit.remaining(), 0);
    assert_eq!(
        second.admission,
        PaidMinuteAdmission::AddressSuggestionLimited
    );
    assert_eq!(second.metadata.hit.used, 2);
    let other = limits.admit_minute(
        PaidProviderPost::AddressSuggestion,
        partition("192.0.2.11"),
        1_002,
    );
    assert_eq!(other.admission, PaidMinuteAdmission::Admitted);
    let mut reversed = PaidRateLimits::new(Some("1"), || 0.0);
    assert_eq!(
        reversed
            .admit_minute(PaidProviderPost::AddressSuggestion, key, 2_000)
            .admission,
        PaidMinuteAdmission::Admitted
    );
    assert_eq!(
        reversed
            .admit_minute(PaidProviderPost::SailingRecommendation, key, 2_001)
            .admission,
        PaidMinuteAdmission::SailingRecommendationLimited
    );
}

// both recommendation aliases use one daily instance while address accounting stays separate
#[test]
fn daily_budgets_share_only_recommendation_aliases() {
    let mut limits = PaidRateLimits::new(None, || 0.0);
    let key = partition("2001:db8:aabb:cc01::1");
    // fill the shared v1 and v2 recommendation budget with ordinary admitted calls
    for index in 0..200 {
        let result = limits.admit_sailing_daily(key, index);
        assert!(matches!(
            result.admission,
            SailingDailyLimitAdmission::Admitted
        ));
    }
    let limited = limits.admit_sailing_daily(key, 200);
    assert!(matches!(
        limited.admission,
        SailingDailyLimitAdmission::Limited
    ));
    let address = limits.admit_address_daily(key, 201);
    assert_eq!(address.admission, AddressSuggestionDailyAdmission::Admitted);
    assert_eq!(address.metadata.hit.used, 1);
}

// each provider route retains its own thirty-token process bucket and exact refill cadence
#[test]
fn process_budgets_are_independent_and_refill_at_half_a_token_per_second() {
    let mut initialization_clocks = [10.0, 20.0].into_iter();
    let mut limits = PaidRateLimits::new(None, || {
        initialization_clocks.next().expect("one clock per bucket")
    });
    assert_eq!(initialization_clocks.next(), None);
    // exhaust only the recommendation process budget
    for _ in 0..30 {
        assert!(limits.admit_sailing_provider_call(10.0));
    }
    assert!(!limits.admit_sailing_provider_call(10.0));
    assert!(limits.admit_address_provider_call(20.0));
    assert!(!limits.admit_sailing_provider_call(11.999));
    assert!(limits.admit_sailing_provider_call(12.0));
}

// every admission returns the canonical draft-8 metadata and only blocked hits retry
#[test]
fn metadata_formats_draft8_headers_without_changing_quota_semantics() {
    let mut limits = PaidRateLimits::new(Some("1"), || 0.0);
    let key = partition("192.0.2.42");
    let allowed = limits.admit_minute(PaidProviderPost::SailingRecommendation, key, 1_000);
    let blocked = limits.admit_minute(PaidProviderPost::SailingRecommendation, key, 1_001);
    let allowed_headers = allowed
        .metadata
        .draft8_headers([0x2a, 0x1f, 0x28, 0xf2, 0x03, 0xf6]);
    let blocked_headers = blocked
        .metadata
        .draft8_headers([0x2a, 0x1f, 0x28, 0xf2, 0x03, 0xf6]);
    assert_eq!(allowed_headers.rate_limit, "\"paid-provider\"; r=0; t=60");
    assert_eq!(
        allowed_headers.policy,
        "\"paid-provider\"; q=1; w=60; pk=:MmExZjI4ZjIwM2Y2:"
    );
    assert_eq!(allowed_headers.retry_after, None);
    assert_eq!(blocked_headers.retry_after, Some(60));
}

// maintenance rotates all window stores while retaining active client deadlines
#[test]
fn maintenance_covers_all_fixed_windows() {
    let mut limits = PaidRateLimits::new(Some("1"), || 0.0);
    let key = partition("192.0.2.20");
    assert_eq!(
        limits
            .admit_minute(PaidProviderPost::SailingRecommendation, key, 0)
            .metadata
            .hit
            .used,
        1
    );
    assert_eq!(limits.admit_address_daily(key, 0).metadata.hit.used, 1);
    limits.rotate_minute();
    assert_eq!(
        limits
            .admit_minute(PaidProviderPost::SailingRecommendation, key, 1)
            .metadata
            .hit
            .used,
        2
    );
    assert_eq!(limits.admit_address_daily(key, 1).metadata.hit.used, 2);
    limits.rotate_daily();
    assert_eq!(limits.admit_address_daily(key, 2).metadata.hit.used, 3);
}

// cloned request handles account against one process-wide owner and fail closed if poisoned
#[test]
fn shared_handle_retains_one_budget_and_typed_poison_failure() {
    let shared = SharedPaidRateLimits::new(Some("1"), || 0.0);
    let request = shared.clone();
    let key = partition("192.0.2.30");
    let first = shared
        .admit_minute(PaidProviderPost::SailingRecommendation, key, 1_000)
        .unwrap();
    let second = request
        .admit_minute(PaidProviderPost::AddressSuggestion, key, 1_001)
        .unwrap();
    assert_eq!(first.admission, PaidMinuteAdmission::Admitted);
    assert_eq!(
        second.admission,
        PaidMinuteAdmission::AddressSuggestionLimited
    );
    let poisoned = shared.clone();
    let _ = std::panic::catch_unwind(move || {
        let _guard = poisoned.0.lock().unwrap();
        panic!("poison the isolated limiter fixture");
    });
    assert_eq!(
        shared.admit_address_daily(key, 2_000),
        Err(PaidRateLimitError::Poisoned)
    );
    assert_eq!(
        request.admit_sailing_provider_call(2.0),
        Err(PaidRateLimitError::Poisoned)
    );
    assert_eq!(shared.rotate_minute(), Err(PaidRateLimitError::Poisoned));
}
