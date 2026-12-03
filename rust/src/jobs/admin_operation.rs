//! Pure model of the existing single-row admin-operation lease.

use super::ownership::OwnerEpoch;

pub const ADMIN_OPERATION_LEASE_MS: i64 = 15 * 60 * 1_000;
pub const ADMIN_OPERATION_LEASE_RENEWAL_MS: i64 = ADMIN_OPERATION_LEASE_MS / 2;

/// Match the current `AdminOperationStatus.status` values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperationStatus {
    Idle,
    Running,
    Succeeded,
    Failed,
}

/// Carry an opaque lease token without choosing a UUID package or wire encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaseToken(pub [u8; 16]);

/// Bind one database token to the process-local owner epoch that started it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaseGuard {
    owner_epoch: OwnerEpoch,
    token: LeaseToken,
}

impl LeaseGuard {
    /// Expose the scheduler epoch for admission revalidation.
    pub const fn owner_epoch(self) -> OwnerEpoch {
        self.owner_epoch
    }

    /// Expose the opaque token for a persistence adapter.
    pub const fn token(self) -> LeaseToken {
        self.token
    }
}

/// Report a live lease without granting permission to run its operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BusyLease {
    pub expires_at_ms: i64,
    pub started_at_ms: Option<i64>,
}

/// Distinguish a durable lease grant from an unexpired incumbent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquireDecision {
    Started(LeaseGuard),
    Busy(BusyLease),
}

/// Restrict terminal states to the outcomes written by the current Node runner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaseOutcome {
    Succeeded,
    Failed,
}

/// Fail closed when arithmetic or token fencing cannot prove ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FinishError {
    LeaseDeadlineOverflow,
    FenceLost,
}

/// Model the existing overwritten status row without inventing operation history.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminOperationLease {
    pub ended_at_ms: Option<i64>,
    pub expires_at_ms: Option<i64>,
    pub started_at_ms: Option<i64>,
    pub status: OperationStatus,
    token: Option<LeaseToken>,
}

impl AdminOperationLease {
    /// Construct the database model's default idle row.
    pub const fn idle() -> Self {
        Self {
            ended_at_ms: None,
            expires_at_ms: None,
            started_at_ms: None,
            status: OperationStatus::Idle,
            token: None,
        }
    }

    /// Expose the current token only for persistence and fence diagnostics.
    pub const fn token(&self) -> Option<LeaseToken> {
        self.token
    }

    /// Acquire an expired or idle row, or return the unexpired running owner.
    pub fn acquire(
        &mut self,
        now_ms: i64,
        token: LeaseToken,
        owner_epoch: OwnerEpoch,
    ) -> Result<AcquireDecision, FinishError> {
        // exactly mirror the current busy predicate, including nullable expiry
        if self.status == OperationStatus::Running
            && let Some(expires_at_ms) = self.expires_at_ms
            && expires_at_ms > now_ms
        {
            return Ok(AcquireDecision::Busy(BusyLease {
                expires_at_ms,
                started_at_ms: self.started_at_ms,
            }));
        }
        let expires_at_ms = now_ms
            .checked_add(ADMIN_OPERATION_LEASE_MS)
            .ok_or(FinishError::LeaseDeadlineOverflow)?;
        self.ended_at_ms = None;
        self.expires_at_ms = Some(expires_at_ms);
        self.started_at_ms = Some(now_ms);
        self.status = OperationStatus::Running;
        self.token = Some(token);
        Ok(AcquireDecision::Started(LeaseGuard { owner_epoch, token }))
    }

    /// Renew only the still-running row owned by the exact token.
    pub fn renew(&mut self, guard: LeaseGuard, now_ms: i64) -> Result<i64, FinishError> {
        self.require_fence(guard)?;
        let expires_at_ms = now_ms
            .checked_add(ADMIN_OPERATION_LEASE_MS)
            .ok_or(FinishError::LeaseDeadlineOverflow)?;
        self.expires_at_ms = Some(expires_at_ms);
        Ok(expires_at_ms)
    }

    /// Write a terminal state only while this guard still owns the running row.
    pub fn finish(
        &mut self,
        guard: LeaseGuard,
        outcome: LeaseOutcome,
        now_ms: i64,
    ) -> Result<(), FinishError> {
        self.require_fence(guard)?;
        self.ended_at_ms = Some(now_ms);
        self.expires_at_ms = None;
        self.status = match outcome {
            LeaseOutcome::Succeeded => OperationStatus::Succeeded,
            LeaseOutcome::Failed => OperationStatus::Failed,
        };
        self.token = None;
        Ok(())
    }

    /// Replace an expired row with the newer owner before testing the stale guard.
    #[cfg(test)]
    fn replace_for_test(
        &mut self,
        now_ms: i64,
        token: LeaseToken,
        owner_epoch: OwnerEpoch,
    ) -> LeaseGuard {
        match self.acquire(now_ms, token, owner_epoch).unwrap() {
            AcquireDecision::Started(guard) => guard,
            AcquireDecision::Busy(_) => panic!("test replacement must acquire an expired row"),
        }
    }

    /// Check the same token and running predicates used by renew and finish SQL.
    fn require_fence(&self, guard: LeaseGuard) -> Result<(), FinishError> {
        // both status and token are required so completed rows cannot be reopened
        if self.status != OperationStatus::Running || self.token != Some(guard.token) {
            return Err(FinishError::FenceLost);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST_TOKEN: LeaseToken = LeaseToken([1; 16]);
    const SECOND_TOKEN: LeaseToken = LeaseToken([2; 16]);

    // prove the default row acquires the canonical fifteen-minute lease
    #[test]
    fn idle_row_acquires_and_finishes() {
        let mut row = AdminOperationLease::idle();
        let decision = row.acquire(1_000, FIRST_TOKEN, OwnerEpoch::new(4)).unwrap();
        let AcquireDecision::Started(guard) = decision else {
            panic!("idle row must start");
        };
        assert_eq!(guard.owner_epoch(), OwnerEpoch::new(4));
        assert_eq!(row.expires_at_ms, Some(901_000));
        row.finish(guard, LeaseOutcome::Succeeded, 2_000).unwrap();
        assert_eq!(row.status, OperationStatus::Succeeded);
        assert_eq!(row.token(), None);
        assert_eq!(row.expires_at_ms, None);
    }

    // prove an unexpired running row returns busy without mutation
    #[test]
    fn unexpired_row_is_busy_and_untouched() {
        let mut row = AdminOperationLease::idle();
        let first = row;
        let guard = match row.acquire(1_000, FIRST_TOKEN, OwnerEpoch::new(1)).unwrap() {
            AcquireDecision::Started(guard) => guard,
            AcquireDecision::Busy(_) => panic!("first acquisition must start"),
        };
        let acquired = row;
        assert_ne!(first, acquired);
        assert_eq!(
            row.acquire(2_000, SECOND_TOKEN, OwnerEpoch::new(2))
                .unwrap(),
            AcquireDecision::Busy(BusyLease {
                expires_at_ms: 901_000,
                started_at_ms: Some(1_000),
            })
        );
        assert_eq!(row, acquired);
        assert_eq!(row.token(), Some(guard.token()));
    }

    // prove expiry permits takeover and the old token loses its terminal fence
    #[test]
    fn expired_owner_cannot_finish_over_replacement() {
        let mut row = AdminOperationLease::idle();
        let old_guard = match row.acquire(0, FIRST_TOKEN, OwnerEpoch::new(7)).unwrap() {
            AcquireDecision::Started(guard) => guard,
            AcquireDecision::Busy(_) => panic!("first acquisition must start"),
        };
        let new_guard =
            row.replace_for_test(ADMIN_OPERATION_LEASE_MS, SECOND_TOKEN, OwnerEpoch::new(8));
        assert_eq!(
            row.finish(old_guard, LeaseOutcome::Failed, 901_000),
            Err(FinishError::FenceLost)
        );
        assert_eq!(row.token(), Some(new_guard.token()));
        assert_eq!(row.status, OperationStatus::Running);
    }

    // prove heartbeat preserves the token and advances only the deadline
    #[test]
    fn renewal_is_token_conditional() {
        let mut row = AdminOperationLease::idle();
        let guard = match row.acquire(0, FIRST_TOKEN, OwnerEpoch::new(2)).unwrap() {
            AcquireDecision::Started(guard) => guard,
            AcquireDecision::Busy(_) => panic!("first acquisition must start"),
        };
        assert_eq!(row.renew(guard, 450_000).unwrap(), 1_350_000);
        assert_eq!(row.token(), Some(FIRST_TOKEN));
        assert_eq!(row.expires_at_ms, Some(1_350_000));
    }
}
