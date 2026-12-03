//! Account for the three installed development camera diagnostic limiter instances.
//!
//! In the owner camera mount, requests traverse the AI router before the debugger.
//! Keep this accounting after the development and owner/public-method middleware.

use std::sync::Mutex;

use super::rate_limit::{Draft8Headers, IpPartition, LimitPolicy, MemoryLimiter, draft8_headers};

/// The existing debugger policy, independently instantiated by each debugger router.
const DEBUGGER_POLICY: LimitPolicy = LimitPolicy {
    identifier: "camera-detection-debugger",
    environment_variable: "",
    default_limit: 60,
    window_ms: 60_000,
};

/// The first owner-mounted AI router uses the same identifier and a larger limit.
const AI_POLICY: LimitPolicy = LimitPolicy {
    default_limit: 120,
    ..DEBUGGER_POLICY
};

/// Select the actual installed router traversal, never a caller-supplied budget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticRatePath {
    PublicDebugger,
    OwnerAi,
    OwnerDebugger,
}

/// Retain the source header append order and whether handler execution may continue.
#[derive(Debug, PartialEq, Eq)]
pub struct CameraDiagnosticRateAdmission {
    pub headers: Vec<Draft8Headers>,
    pub admitted: bool,
}

impl CameraDiagnosticRateAdmission {
    /// The limiter sends this exact raw response instead of invoking a handler.
    pub fn refusal(&self) -> Option<&'static [u8]> {
        (!self.admitted).then_some(b"{\"error\":\"Rate limit exceeded\"}\n".as_slice())
    }
}

/// All instances are process-owned; lock only their synchronous count updates.
pub struct CameraDiagnosticRateLimits {
    state: Mutex<RateState>,
}

struct RateState {
    public: MemoryLimiter<IpPartition>,
    owner_ai: MemoryLimiter<IpPartition>,
    owner_debugger: MemoryLimiter<IpPartition>,
}

impl Default for CameraDiagnosticRateLimits {
    /// Construct the three exact fixed-budget instances without an environment override.
    fn default() -> Self {
        Self {
            state: Mutex::new(RateState {
                public: MemoryLimiter::new(DEBUGGER_POLICY, None),
                owner_ai: MemoryLimiter::new(AI_POLICY, None),
                owner_debugger: MemoryLimiter::new(DEBUGGER_POLICY, None),
            }),
        }
    }
}

impl CameraDiagnosticRateLimits {
    /// Account for the selected traversal using the trusted ingress partition.
    pub fn admit(
        &self,
        path: CameraDiagnosticRatePath,
        partition: IpPartition,
        now_ms: u64,
        partition_digest: [u8; 6],
    ) -> CameraDiagnosticRateAdmission {
        let (first_policy, first, second) = {
            let mut state = self
                .state
                .lock()
                .expect("camera diagnostic limiter poisoned");
            match path {
                CameraDiagnosticRatePath::PublicDebugger => {
                    (DEBUGGER_POLICY, state.public.hit(partition, now_ms), None)
                }
                CameraDiagnosticRatePath::OwnerAi | CameraDiagnosticRatePath::OwnerDebugger => {
                    let first = state.owner_ai.hit(partition, now_ms);
                    // a refused first router never reaches the second limiter
                    let second =
                        if !first.is_blocked() && path == CameraDiagnosticRatePath::OwnerDebugger {
                            Some(state.owner_debugger.hit(partition, now_ms))
                        } else {
                            None
                        };
                    (AI_POLICY, first, second)
                }
            }
        };
        // format and allocate header values outside the short accounting lock
        let mut headers = Vec::with_capacity(1 + usize::from(second.is_some()));
        headers.push(draft8_headers(
            first_policy,
            first,
            now_ms,
            partition_digest,
        ));
        let admitted = if let Some(second) = second {
            headers.push(draft8_headers(
                DEBUGGER_POLICY,
                second,
                now_ms,
                partition_digest,
            ));
            !second.is_blocked()
        } else {
            !first.is_blocked()
        };
        CameraDiagnosticRateAdmission { headers, admitted }
    }

    /// Advance each instance on the existing maintenance tick without changing intervals.
    pub fn rotate(&self) {
        let mut state = self
            .state
            .lock()
            .expect("camera diagnostic limiter poisoned");
        state.public.rotate();
        state.owner_ai.rotate();
        state.owner_debugger.rotate();
    }
}

#[cfg(test)]
#[path = "camera_diagnostic_rate_tests.rs"]
mod tests;
