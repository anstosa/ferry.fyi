//! Installed paid-provider minute, daily, and process-local limit ownership.

use std::sync::{Arc, Mutex};

use crate::api::{
    address_suggestions::AddressSuggestionDailyAdmission,
    sailing_recommendation_service::RecommendationCallLimiter,
};

use super::{
    api_policy::ApiClass,
    rate_limit::{
        Draft8Headers, IpPartition, LimitHit, LimitPolicy, MemoryLimiter, draft8_headers,
        ordinary_limit,
    },
};

const DAY_MS: u64 = 24 * 60 * 60 * 1_000;

/// The fixed controller-owned daily budget shared by recommendation protocol aliases.
pub const SAILING_RECOMMENDATION_DAILY_POLICY: LimitPolicy = LimitPolicy {
    identifier: "sailing-recommendations-daily",
    environment_variable: "",
    default_limit: 200,
    window_ms: DAY_MS,
};

/// The independent fixed controller-owned daily budget for address suggestions.
pub const ADDRESS_SUGGESTION_DAILY_POLICY: LimitPolicy = LimitPolicy {
    identifier: "address-suggestions-daily",
    environment_variable: "",
    default_limit: 200,
    window_ms: DAY_MS,
};

/// Paid POST surface selected before the shared ordinary limiter runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidProviderPost {
    SailingRecommendation,
    AddressSuggestion,
}

/// Route-specific result of the one ordinary paid-provider minute budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidMinuteAdmission {
    Admitted,
    SailingRecommendationLimited,
    AddressSuggestionLimited,
}

/// Daily recommendation accounting before the route parses a quota response mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SailingDailyLimitAdmission {
    Admitted,
    Limited,
}

/// Exact limiter state needed to finalize draft-8 headers for one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidLimitMetadata {
    pub policy: LimitPolicy,
    pub hit: LimitHit,
    pub observed_at_ms: u64,
}

impl PaidLimitMetadata {
    /// Format the canonical draft-8 fields after the trusted partition digest is available.
    pub fn draft8_headers(self, sha256_first_six_bytes: [u8; 6]) -> Draft8Headers {
        draft8_headers(
            self.policy,
            self.hit,
            self.observed_at_ms,
            sha256_first_six_bytes,
        )
    }
}

/// One typed admission result and the headers emitted for both allowed and denied requests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimitAdmission<A> {
    pub admission: A,
    pub metadata: PaidLimitMetadata,
}

/// Unsynchronized limiter state reachable only through the shared process handle.
struct PaidRateLimits {
    minute: MemoryLimiter<IpPartition>,
    sailing_daily: MemoryLimiter<IpPartition>,
    address_daily: MemoryLimiter<IpPartition>,
    sailing_process: RecommendationCallLimiter,
    address_process: RecommendationCallLimiter,
}

/// Closed synchronization failure for the one shared process-local limiter owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidRateLimitError {
    /// Refuse all later accounting after an unsupported internal panic; never reset budgets.
    Poisoned,
}

/// Cloneable handle that lends the process-wide limiter only for synchronous accounting.
#[derive(Clone)]
pub struct SharedPaidRateLimits(Arc<Mutex<PaidRateLimits>>);

impl SharedPaidRateLimits {
    /// Install one limiter owner behind a process-wide short critical section.
    pub fn new(
        paid_minute_override: Option<&str>,
        process_clock_seconds: impl FnMut() -> f64,
    ) -> Self {
        Self(Arc::new(Mutex::new(PaidRateLimits::new(
            paid_minute_override,
            process_clock_seconds,
        ))))
    }

    /// Count one paid POST in the minute budget shared across request tasks.
    pub fn admit_minute(
        &self,
        route: PaidProviderPost,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> Result<LimitAdmission<PaidMinuteAdmission>, PaidRateLimitError> {
        self.with_limits(|limits| limits.admit_minute(route, trusted_partition, now_ms))
    }

    /// Count either recommendation alias in the shared daily budget.
    pub fn admit_sailing_daily(
        &self,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> Result<LimitAdmission<SailingDailyLimitAdmission>, PaidRateLimitError> {
        self.with_limits(|limits| limits.admit_sailing_daily(trusted_partition, now_ms))
    }

    /// Count address suggestions in their independent daily budget.
    pub fn admit_address_daily(
        &self,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> Result<LimitAdmission<AddressSuggestionDailyAdmission>, PaidRateLimitError> {
        self.with_limits(|limits| limits.admit_address_daily(trusted_partition, now_ms))
    }

    /// Admit one recommendation provider call without holding the lock across its future.
    pub fn admit_sailing_provider_call(
        &self,
        now_seconds: f64,
    ) -> Result<bool, PaidRateLimitError> {
        self.with_limits(|limits| limits.admit_sailing_provider_call(now_seconds))
    }

    /// Admit one address provider call without holding the lock across its future.
    pub fn admit_address_provider_call(
        &self,
        now_seconds: f64,
    ) -> Result<bool, PaidRateLimitError> {
        self.with_limits(|limits| limits.admit_address_provider_call(now_seconds))
    }

    /// Apply the existing minute maintenance cadence under the same owner lock.
    pub fn rotate_minute(&self) -> Result<(), PaidRateLimitError> {
        self.with_limits(PaidRateLimits::rotate_minute)
    }

    /// Apply the existing daily maintenance cadence under the same owner lock.
    pub fn rotate_daily(&self) -> Result<(), PaidRateLimitError> {
        self.with_limits(PaidRateLimits::rotate_daily)
    }

    /// Run one synchronous accounting operation and fail closed after mutex poisoning.
    fn with_limits<T>(
        &self,
        operation: impl FnOnce(&mut PaidRateLimits) -> T,
    ) -> Result<T, PaidRateLimitError> {
        let mut limits = self.0.lock().map_err(|_| PaidRateLimitError::Poisoned)?;
        Ok(operation(&mut limits))
    }
}

impl PaidRateLimits {
    /// Construct each source limiter once while retaining the ordinary environment override.
    fn new(
        paid_minute_override: Option<&str>,
        mut process_clock_seconds: impl FnMut() -> f64,
    ) -> Self {
        let sailing_process = RecommendationCallLimiter::new(process_clock_seconds());
        let address_process = RecommendationCallLimiter::new(process_clock_seconds());
        Self {
            minute: MemoryLimiter::new(
                ordinary_limit(ApiClass::PaidProvider)
                    .expect("paid provider has an ordinary limit"),
                paid_minute_override,
            ),
            sailing_daily: MemoryLimiter::new(SAILING_RECOMMENDATION_DAILY_POLICY, None),
            address_daily: MemoryLimiter::new(ADDRESS_SUGGESTION_DAILY_POLICY, None),
            sailing_process,
            address_process,
        }
    }

    /// Count one paid POST in the minute budget shared across both paid paths.
    fn admit_minute(
        &mut self,
        route: PaidProviderPost,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> LimitAdmission<PaidMinuteAdmission> {
        let policy =
            ordinary_limit(ApiClass::PaidProvider).expect("paid provider has an ordinary limit");
        let hit = self.minute.hit(trusted_partition, now_ms);
        // the outer handler deliberately owns different public bodies for the two paid paths
        let admission = if hit.is_blocked() {
            match route {
                PaidProviderPost::SailingRecommendation => {
                    PaidMinuteAdmission::SailingRecommendationLimited
                }
                PaidProviderPost::AddressSuggestion => {
                    PaidMinuteAdmission::AddressSuggestionLimited
                }
            }
        } else {
            PaidMinuteAdmission::Admitted
        };
        LimitAdmission {
            admission,
            metadata: PaidLimitMetadata {
                policy,
                hit,
                observed_at_ms: now_ms,
            },
        }
    }

    /// Count either recommendation alias in one shared daily budget before body projection.
    fn admit_sailing_daily(
        &mut self,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> LimitAdmission<SailingDailyLimitAdmission> {
        let hit = self.sailing_daily.hit(trusted_partition, now_ms);
        // leave mode projection and the later response clock sample to the route handler
        let admission = if hit.is_blocked() {
            SailingDailyLimitAdmission::Limited
        } else {
            SailingDailyLimitAdmission::Admitted
        };
        LimitAdmission {
            admission,
            metadata: PaidLimitMetadata {
                policy: SAILING_RECOMMENDATION_DAILY_POLICY,
                hit,
                observed_at_ms: now_ms,
            },
        }
    }

    /// Count address suggestions in their independent daily budget before body projection.
    fn admit_address_daily(
        &mut self,
        trusted_partition: IpPartition,
        now_ms: u64,
    ) -> LimitAdmission<AddressSuggestionDailyAdmission> {
        let hit = self.address_daily.hit(trusted_partition, now_ms);
        // preserve the controller's neutral daily quota decision
        let admission = if hit.is_blocked() {
            AddressSuggestionDailyAdmission::Limited
        } else {
            AddressSuggestionDailyAdmission::Admitted
        };
        LimitAdmission {
            admission,
            metadata: PaidLimitMetadata {
                policy: ADDRESS_SUGGESTION_DAILY_POLICY,
                hit,
                observed_at_ms: now_ms,
            },
        }
    }

    /// Admit recommendation provider work through its original route-local token bucket.
    fn admit_sailing_provider_call(&mut self, now_seconds: f64) -> bool {
        self.sailing_process.admit(now_seconds)
    }

    /// Admit address provider work through its distinct original route-local token bucket.
    fn admit_address_provider_call(&mut self, now_seconds: f64) -> bool {
        self.address_process.admit(now_seconds)
    }

    /// Apply the existing minute maintenance cadence without touching daily state.
    fn rotate_minute(&mut self) {
        self.minute.rotate();
    }

    /// Apply the existing daily maintenance cadence to both independent daily stores.
    fn rotate_daily(&mut self) {
        self.sailing_daily.rotate();
        self.address_daily.rotate();
    }
}

#[cfg(test)]
#[path = "paid_rate_limits_tests.rs"]
mod tests;
