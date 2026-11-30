//! Process-owned nonpaid ordinary API origin and quota admission.
//!
//! The existing common representation parser precedes this stage. Paid provider
//! requests retain their separately composed parser/origin/quota owner. Automatic
//! OPTIONS terminals remain held for the HTTP root's exact response writer.

use std::sync::Mutex;

use super::{
    api_policy::{
        ApiClass, ApiError, ApiOriginRequest, CorsResponse, OriginGuardOutcome, RequestOrigin,
        apply_api_origin_policy,
    },
    ingress_dispatch::{BoundIngress, IngressMount},
    rate_limit::{
        Draft8Headers, IpPartition, LimitPolicy, MemoryLimiter, draft8_headers, ordinary_limit,
    },
};

/// The installed optional environment overrides, read only by the runtime owner.
#[derive(Clone, Copy, Default)]
pub struct OrdinaryApiLimitOverrides<'a> {
    pub ad_measurement: Option<&'a str>,
    pub anonymous_read: Option<&'a str>,
    pub sensitive_lookup: Option<&'a str>,
    pub upstream_refresh: Option<&'a str>,
}

struct LimitBucket {
    policy: LimitPolicy,
    limiter: Mutex<MemoryLimiter<IpPartition>>,
}

impl LimitBucket {
    /// Resolve exactly one installed nonpaid limiter once at process construction.
    fn new(class: ApiClass, override_value: Option<&str>) -> Self {
        let policy = ordinary_limit(class).expect("fixed ordinary limiter class");
        Self {
            policy,
            limiter: Mutex::new(MemoryLimiter::new(policy, override_value)),
        }
    }

    /// Update only one short critical section; format headers after releasing it.
    fn hit(
        &self,
        input: OrdinaryApiRateInput,
    ) -> Result<(bool, Draft8Headers), OrdinaryApiLimitError> {
        let hit = self
            .limiter
            .lock()
            .map_err(|_| OrdinaryApiLimitError::Poisoned)?
            .hit(input.partition, input.now_ms);
        Ok((
            hit.is_blocked(),
            draft8_headers(self.policy, hit, input.now_ms, input.partition_digest),
        ))
    }

    /// Reclaim the idle prior generation on the retained maintenance tick.
    fn rotate(&self) -> Result<(), OrdinaryApiLimitError> {
        self.limiter
            .lock()
            .map_err(|_| OrdinaryApiLimitError::Poisoned)?
            .rotate();
        Ok(())
    }
}

/// Independent process-wide nonpaid quotas, never allocated per request.
pub struct OrdinaryApiRateLimits {
    ad_measurement: LimitBucket,
    anonymous_read: LimitBucket,
    sensitive_lookup: LimitBucket,
    upstream_refresh: LimitBucket,
}

/// Fail closed through the ordinary error owner if accounting cannot continue.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryApiLimitError {
    Poisoned,
}

impl Default for OrdinaryApiRateLimits {
    /// Construct source defaults without reading process environment here.
    fn default() -> Self {
        Self::new(OrdinaryApiLimitOverrides::default())
    }
}

impl OrdinaryApiRateLimits {
    /// Configure the four ordinary nonpaid limiter instances exactly once.
    pub fn new(overrides: OrdinaryApiLimitOverrides<'_>) -> Self {
        Self {
            ad_measurement: LimitBucket::new(ApiClass::AdMeasurement, overrides.ad_measurement),
            anonymous_read: LimitBucket::new(ApiClass::AnonymousRead, overrides.anonymous_read),
            sensitive_lookup: LimitBucket::new(
                ApiClass::SensitiveLookup,
                overrides.sensitive_lookup,
            ),
            upstream_refresh: LimitBucket::new(
                ApiClass::UpstreamRefresh,
                overrides.upstream_refresh,
            ),
        }
    }

    /// Select only the already-classified nonpaid limiter.
    fn bucket(&self, class: ApiClass) -> Option<&LimitBucket> {
        match class {
            ApiClass::AdMeasurement => Some(&self.ad_measurement),
            ApiClass::AnonymousRead => Some(&self.anonymous_read),
            ApiClass::SensitiveLookup => Some(&self.sensitive_lookup),
            ApiClass::UpstreamRefresh => Some(&self.upstream_refresh),
            ApiClass::Ota
            | ApiClass::Authenticated
            | ApiClass::AutomaticNative
            | ApiClass::PaidProvider => None,
        }
    }

    /// Advance all four existing limiter maintenance states without starting a timer.
    pub fn rotate(&self) -> Result<(), OrdinaryApiLimitError> {
        self.ad_measurement.rotate()?;
        self.anonymous_read.rotate()?;
        self.sensitive_lookup.rotate()?;
        self.upstream_refresh.rotate()
    }
}

/// Trusted runtime partition observation. No request-selected quota is accepted.
#[derive(Clone, Copy, Debug)]
pub struct OrdinaryApiRateInput {
    pub partition: IpPartition,
    pub now_ms: u64,
    pub partition_digest: [u8; 6],
}

/// Header observations and normalized configured origins owned by the ingress adapter.
#[derive(Clone, Copy, Debug)]
pub struct OrdinaryApiOriginInput<'request> {
    pub origin_header: Option<&'request str>,
    pub requested_method: Option<&'request str>,
    pub requested_headers: Option<&'request str>,
    pub trusted_origins: &'request [&'request str],
}

/// A nonpaid ordinary request whose outer origin and quota checks admitted it.
pub struct AdmittedOrdinaryIngress<'head, 'request> {
    ingress: &'head BoundIngress<'request>,
    pub class: ApiClass,
    pub cors: CorsResponse<'request>,
    pub rate_headers: Option<Draft8Headers>,
}

impl<'head, 'request> AdmittedOrdinaryIngress<'head, 'request> {
    /// Return the same sealed ingress for ordinary route selection, never a substituted head.
    pub const fn ingress(&self) -> &'head BoundIngress<'request> {
        self.ingress
    }

    /// Resolve the canonical handler only from the same admitted ordinary request head.
    pub fn resolve_application(
        &self,
        environment: crate::api::ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ) -> crate::api::ordinary_api_dispatch::OrdinaryApiResolution<'head, 'request> {
        crate::api::ordinary_api_dispatch::resolve_ordinary_api(self.ingress, environment)
    }
}

/// Preserve exact policy metadata without invoking the held transport/error responders.
pub enum OrdinaryIngressAdmission<'head, 'request> {
    NotOrdinary,
    PaidIngress,
    PreflightHeld {
        cors: CorsResponse<'request>,
        outcome: OriginGuardOutcome,
    },
    OriginDenied {
        cors: CorsResponse<'request>,
        error: ApiError<'static>,
    },
    RateLimited {
        cors: CorsResponse<'request>,
        headers: Draft8Headers,
    },
    AccountingFailed {
        cors: CorsResponse<'request>,
        error: OrdinaryApiLimitError,
    },
    Admitted(AdmittedOrdinaryIngress<'head, 'request>),
}

impl OrdinaryIngressAdmission<'_, '_> {
    /// The source nonpaid limiter's fixed ordinary error response code.
    pub const RATE_LIMIT_STATUS: u16 = 429;
    pub const RATE_LIMIT_CODE: &'static str = "rate_limited";
}

/// Only the composed HTTP root advances a delegated nonpaid preflight.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum OrdinaryOptionsAdmission {
    Hold,
    ContinueNonpaid,
}

/// Admit the nonpaid ordinary request after its existing common body parser has succeeded.
pub fn admit_ordinary_after_parser<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
    origin: OrdinaryApiOriginInput<'request>,
    rate: OrdinaryApiRateInput,
    limits: &OrdinaryApiRateLimits,
) -> OrdinaryIngressAdmission<'head, 'request> {
    admit_ordinary_with_options(
        ingress,
        origin,
        rate,
        limits,
        OrdinaryOptionsAdmission::Hold,
    )
}

/// Preserve terminal options or advance the nonpaid limiter when both guards delegated.
pub(super) fn admit_ordinary_with_options<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
    origin: OrdinaryApiOriginInput<'request>,
    rate: OrdinaryApiRateInput,
    limits: &OrdinaryApiRateLimits,
    options: OrdinaryOptionsAdmission,
) -> OrdinaryIngressAdmission<'head, 'request> {
    let IngressMount::OrdinaryApi(class) = ingress.selection().mount else {
        return OrdinaryIngressAdmission::NotOrdinary;
    };
    let request = ingress.request();
    // the paid service already owns the precise POST parser and all of its quota stages
    if class == ApiClass::PaidProvider && request.method != "OPTIONS" {
        return OrdinaryIngressAdmission::PaidIngress;
    }
    let (cors, outcome) = apply_api_origin_policy(ApiOriginRequest {
        method: request.method,
        original_url: request.target,
        path: request.target,
        requested_method: origin.requested_method,
        requested_headers: origin.requested_headers,
        origin: RequestOrigin {
            origin_header: origin.origin_header,
            trusted_protocol: request.transport.effective_protocol(),
            host_header: request.authority,
            trusted_origins: origin.trusted_origins,
        },
    });
    // only delegated nonpaid options reach the installed ordinary limiter
    if request.method == "OPTIONS"
        && (options == OrdinaryOptionsAdmission::Hold
            || outcome != OriginGuardOutcome::Continue
            || class == ApiClass::PaidProvider)
    {
        return OrdinaryIngressAdmission::PreflightHeld { cors, outcome };
    }
    // guards terminate before any process quota accounting
    match outcome {
        OriginGuardOutcome::Continue => {}
        OriginGuardOutcome::SensitivePreflightDenied(error)
        | OriginGuardOutcome::PaidOriginDenied(error) => {
            return OrdinaryIngressAdmission::OriginDenied { cors, error };
        }
        OriginGuardOutcome::CorsPreflightEnded => {
            return OrdinaryIngressAdmission::PreflightHeld { cors, outcome };
        }
    }
    let mut rate_headers = None;
    // authenticated and OTA classes retain their existing independently owned boundaries
    if let Some(bucket) = limits.bucket(class) {
        match bucket.hit(rate) {
            Ok((true, headers)) => return OrdinaryIngressAdmission::RateLimited { cors, headers },
            Ok((false, headers)) => rate_headers = Some(headers),
            Err(error) => return OrdinaryIngressAdmission::AccountingFailed { cors, error },
        }
    }
    OrdinaryIngressAdmission::Admitted(AdmittedOrdinaryIngress {
        ingress,
        class,
        cors,
        rate_headers,
    })
}

#[cfg(test)]
#[path = "ordinary_ingress_policy_tests.rs"]
mod tests;
