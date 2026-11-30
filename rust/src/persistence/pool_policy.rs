//! Source-projected Ferry PostgreSQL pool admission and retirement policy.
//!
//! This module intentionally owns no PostgreSQL connection, TLS, URL, or
//! credential behavior. The future driver boundary must supply connection
//! creation, destruction, validation flags, pending-acquire deadlines, and the
//! eviction scheduler while preserving these installed Sequelize 6.37.8 and
//! sequelize-pool 7.1.0 transitions.

use std::collections::VecDeque;

/// Exact current pool parameters after `server/lib/db.ts` and Sequelize defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PoolParameters {
    pub max_connections: usize,
    pub min_connections: usize,
    pub idle_timeout_ms: u64,
    pub acquire_timeout_ms: u64,
    pub eviction_interval_ms: u64,
    pub max_uses: Option<u64>,
}

/// The only pool configuration admitted by the current Ferry server source.
pub const CANONICAL_POOL_PARAMETERS: PoolParameters = PoolParameters {
    max_connections: 15,
    min_connections: 0,
    idle_timeout_ms: 10_000,
    acquire_timeout_ms: 60_000,
    eviction_interval_ms: 1_000,
    max_uses: None,
};

/// Opaque adapter-owned identity for one physical PostgreSQL connection.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ConnectionId(pub u64);

/// Strictly increasing adapter-owned identity for one acquire request.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AcquireRequestId(pub u64);

/// Exact PostgreSQL connection flags read by Sequelize before reuse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostgresConnectionFlags {
    pub invalid: bool,
    pub ending: bool,
}

impl PostgresConnectionFlags {
    /// Mirrors Sequelize PostgreSQL validation without probing a socket.
    pub const fn reusable(self) -> bool {
        !self.invalid && !self.ending
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AvailableConnection {
    id: ConnectionId,
    idle_deadline_ms: u64,
}

/// One immediate checkout result after LIFO validation and capacity admission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckoutDecision {
    pub admission: CheckoutAdmission,
    pub retired_invalid: Vec<ConnectionId>,
}

/// Source-backed checkout outcomes before any driver I/O.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckoutAdmission {
    Reused(ConnectionId),
    CreateReserved,
    WaitAtCapacity,
    RejectedDraining,
}

/// Destination selected when one asynchronous create operation completes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreatedConnectionDestination {
    InUseForOldestWaiter,
    AvailableNoWaiter,
}

/// Sanitized failures at the external create/clock boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PoolPolicyError {
    ClockOverflow,
    DuplicateConnection,
    NonMonotonicAcquireRequest,
    NoCreateInFlight,
}

/// Explicit scheduler effects matching Deferred timer ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquireTimerEffect {
    ScheduleAfter {
        request: AcquireRequestId,
        delay_ms: u64,
    },
    Cancel {
        request: AcquireRequestId,
    },
}

/// Result of admitting one new acquire call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AcquireStart {
    RejectedDraining,
    Admitted {
        schedule: AcquireTimerEffect,
        dispatch: PendingDispatch,
    },
}

/// FIFO dispatch result for one already-admitted waiter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingDispatch {
    pub outcome: PendingDispatchOutcome,
    pub retired_invalid: Vec<ConnectionId>,
    pub timer_effect: Option<AcquireTimerEffect>,
}

/// Source-backed results from attempting to dispense the oldest live waiter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingDispatchOutcome {
    Granted {
        request: AcquireRequestId,
        connection: ConnectionId,
    },
    CreateReserved,
    WaitAtCapacity,
    NoWaiter,
}

/// Timeout callback result for one exact Deferred identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquireExpiry {
    Expired(AcquireRequestId),
    AlreadySettled,
}

/// Explicit adapter cancellation result for a still-pending acquire.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquireCancellation {
    Cancelled(AcquireTimerEffect),
    AlreadySettled,
}

/// Create failure consumes the oldest live waiter before next-turn redispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CreateFailureOutcome {
    pub rejected: Option<AcquireRequestId>,
    pub timer_effect: Option<AcquireTimerEffect>,
    pub redispatch_next_turn: bool,
}

/// Release outcome plus synchronous dispatch of one admitted waiter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReleaseDispatch {
    pub release: ReleaseDecision,
    pub dispatch: PendingDispatch,
}

/// Exact no-throw release classifications exposed by sequelize-pool.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseDecision {
    Released,
    DuplicateReleaseIgnored,
    UnknownConnectionIgnored,
}

/// Bounded physical state plus the source-unbounded FIFO of admitted waiters.
#[derive(Debug)]
pub struct PoolState {
    parameters: PoolParameters,
    available: Vec<AvailableConnection>,
    in_use: Vec<ConnectionId>,
    creating: usize,
    draining: bool,
    pending: VecDeque<AcquireRequestId>,
    acquire_watermark: Option<AcquireRequestId>,
}

impl PoolState {
    /// Creates the sole source-authorized Ferry pool policy.
    pub fn canonical() -> Self {
        Self {
            parameters: CANONICAL_POOL_PARAMETERS,
            available: Vec::with_capacity(CANONICAL_POOL_PARAMETERS.max_connections),
            in_use: Vec::with_capacity(CANONICAL_POOL_PARAMETERS.max_connections),
            creating: 0,
            draining: false,
            pending: VecDeque::new(),
            acquire_watermark: None,
        }
    }

    /// Returns the frozen parameters required by a future async adapter.
    pub const fn parameters(&self) -> PoolParameters {
        self.parameters
    }

    /// Counts registered and in-flight physical connections like Pool.size.
    pub fn size(&self) -> usize {
        self.available.len() + self.in_use.len() + self.creating
    }

    /// Counts currently reusable idle connections.
    pub fn available(&self) -> usize {
        self.available.len()
    }

    /// Counts checked-out physical connections.
    pub fn using(&self) -> usize {
        self.in_use.len()
    }

    /// Counts reserved asynchronous create operations.
    pub const fn creating(&self) -> usize {
        self.creating
    }

    /// Returns whether drain has stopped new checkout admission.
    pub const fn is_draining(&self) -> bool {
        self.draining
    }

    /// Counts admitted acquires whose timeout callbacks remain live.
    pub fn waiting(&self) -> usize {
        self.pending.len()
    }

    /// Returns the one-value boundary enforcing never-reused acquire identities.
    pub const fn acquire_watermark(&self) -> Option<AcquireRequestId> {
        self.acquire_watermark
    }

    /// Enqueues one acquire FIFO, schedules 60 seconds, and dispenses immediately.
    pub fn request_acquire<F>(
        &mut self,
        request: AcquireRequestId,
        validate: F,
    ) -> Result<AcquireStart, PoolPolicyError>
    where
        F: FnMut(ConnectionId) -> PostgresConnectionFlags,
    {
        // draining rejects before Deferred allocation or timer registration
        if self.draining {
            return Ok(AcquireStart::RejectedDraining);
        }
        // Deferred surrogates must increase before any queue or timer mutation
        if self
            .acquire_watermark
            .is_some_and(|watermark| request.0 <= watermark.0)
        {
            return Err(PoolPolicyError::NonMonotonicAcquireRequest);
        }
        self.pending.push_back(request);
        self.acquire_watermark = Some(request);
        let schedule = AcquireTimerEffect::ScheduleAfter {
            request,
            delay_ms: self.parameters.acquire_timeout_ms,
        };
        let dispatch = self.dispatch_pending(validate);
        Ok(AcquireStart::Admitted { schedule, dispatch })
    }

    /// Dispenses the oldest waiter still present after cancellation or expiry.
    pub fn dispatch_pending<F>(&mut self, validate: F) -> PendingDispatch
    where
        F: FnMut(ConnectionId) -> PostgresConnectionFlags,
    {
        // no waiter means release and drain checks have nothing to dispense
        let Some(request) = self.pending.pop_front() else {
            return PendingDispatch {
                outcome: PendingDispatchOutcome::NoWaiter,
                retired_invalid: Vec::new(),
                timer_effect: None,
            };
        };
        let checkout = self.dispense_admitted_waiter(validate);
        // a reused resource resolves and removes exactly the FIFO head
        match checkout.admission {
            CheckoutAdmission::Reused(connection) => PendingDispatch {
                outcome: PendingDispatchOutcome::Granted {
                    request,
                    connection,
                },
                retired_invalid: checkout.retired_invalid,
                timer_effect: Some(AcquireTimerEffect::Cancel { request }),
            },
            CheckoutAdmission::CreateReserved => {
                self.pending.push_front(request);
                PendingDispatch {
                    outcome: PendingDispatchOutcome::CreateReserved,
                    retired_invalid: checkout.retired_invalid,
                    timer_effect: None,
                }
            }
            CheckoutAdmission::WaitAtCapacity => {
                self.pending.push_front(request);
                PendingDispatch {
                    outcome: PendingDispatchOutcome::WaitAtCapacity,
                    retired_invalid: checkout.retired_invalid,
                    timer_effect: None,
                }
            }
            CheckoutAdmission::RejectedDraining => {
                // fail safe: preserve FIFO ownership if internal drain semantics change
                self.pending.push_front(request);
                PendingDispatch {
                    outcome: PendingDispatchOutcome::WaitAtCapacity,
                    retired_invalid: checkout.retired_invalid,
                    timer_effect: None,
                }
            }
        }
    }

    /// Applies the exact timeout callback by filtering one Deferred identity.
    pub fn expire_acquire(&mut self, request: AcquireRequestId) -> AcquireExpiry {
        // callbacks after resolve or cancellation have no remaining ownership
        let Some(index) = self
            .pending
            .iter()
            .position(|candidate| *candidate == request)
        else {
            return AcquireExpiry::AlreadySettled;
        };
        self.pending.remove(index);
        AcquireExpiry::Expired(request)
    }

    /// Cancels one pending adapter request and its still-live timer.
    pub fn cancel_acquire(&mut self, request: AcquireRequestId) -> AcquireCancellation {
        // settled or expired requests no longer own a pending timer
        let Some(index) = self
            .pending
            .iter()
            .position(|candidate| *candidate == request)
        else {
            return AcquireCancellation::AlreadySettled;
        };
        self.pending.remove(index);
        AcquireCancellation::Cancelled(AcquireTimerEffect::Cancel { request })
    }

    /// Applies installed LIFO validation and reserves creation below max size.
    pub fn checkout<F>(&mut self, mut validate: F) -> CheckoutDecision
    where
        F: FnMut(ConnectionId) -> PostgresConnectionFlags,
    {
        // draining pools reject new work before touching available resources
        if self.draining {
            return CheckoutDecision {
                admission: CheckoutAdmission::RejectedDraining,
                retired_invalid: Vec::new(),
            };
        }
        self.dispense_admitted_waiter(&mut validate)
    }

    /// Dispenses work admitted before drain began, matching Pool._dispense.
    pub fn dispense_admitted_waiter<F>(&mut self, mut validate: F) -> CheckoutDecision
    where
        F: FnMut(ConnectionId) -> PostgresConnectionFlags,
    {
        let mut retired_invalid = Vec::new();
        // sequelize-pool pops the newest available connection until one validates
        while let Some(connection) = self.available.pop() {
            // invalid or ending PostgreSQL connections retire before another attempt
            if !validate(connection.id).reusable() {
                retired_invalid.push(connection.id);
                continue;
            }
            self.in_use.push(connection.id);
            return CheckoutDecision {
                admission: CheckoutAdmission::Reused(connection.id),
                retired_invalid,
            };
        }
        // one asynchronous create is reserved synchronously below max capacity
        if self.size() < self.parameters.max_connections {
            self.creating += 1;
            return CheckoutDecision {
                admission: CheckoutAdmission::CreateReserved,
                retired_invalid,
            };
        }
        CheckoutDecision {
            admission: CheckoutAdmission::WaitAtCapacity,
            retired_invalid,
        }
    }

    /// Registers one successfully created connection at the current queue outcome.
    pub fn complete_create(
        &mut self,
        id: ConnectionId,
        destination: CreatedConnectionDestination,
        now_ms: u64,
    ) -> Result<(), PoolPolicyError> {
        // a completion without a reserved create cannot mutate pool capacity
        if self.creating == 0 {
            return Err(PoolPolicyError::NoCreateInFlight);
        }
        // adapter identities remain unique even if a faulty factory repeats one
        if self.contains(id) {
            return Err(PoolPolicyError::DuplicateConnection);
        }
        // the oldest pending acquire receives a new connection before idle storage
        match destination {
            CreatedConnectionDestination::InUseForOldestWaiter => {
                self.creating -= 1;
                self.in_use.push(id);
            }
            CreatedConnectionDestination::AvailableNoWaiter => {
                // compute fallible idle state before consuming the reservation
                let idle_deadline_ms = self.idle_deadline(now_ms)?;
                self.creating -= 1;
                self.push_available(id, idle_deadline_ms);
            }
        }
        Ok(())
    }

    /// Completes one create against the oldest live waiter or idle storage.
    pub fn complete_create_for_pending(
        &mut self,
        id: ConnectionId,
        now_ms: u64,
    ) -> Result<PendingDispatch, PoolPolicyError> {
        // a completion without a reserved factory call cannot consume a waiter
        if self.creating == 0 {
            return Err(PoolPolicyError::NoCreateInFlight);
        }
        // duplicate physical identities leave reservation and FIFO ownership intact
        if self.contains(id) {
            return Err(PoolPolicyError::DuplicateConnection);
        }
        // a live FIFO waiter receives new resources without reuse validation
        if let Some(request) = self.pending.pop_front() {
            self.creating -= 1;
            self.in_use.push(id);
            return Ok(PendingDispatch {
                outcome: PendingDispatchOutcome::Granted {
                    request,
                    connection: id,
                },
                retired_invalid: Vec::new(),
                timer_effect: Some(AcquireTimerEffect::Cancel { request }),
            });
        }
        // timed-out creates become idle only after their deadline is representable
        let idle_deadline_ms = self.idle_deadline(now_ms)?;
        self.creating -= 1;
        self.push_available(id, idle_deadline_ms);
        Ok(PendingDispatch {
            outcome: PendingDispatchOutcome::NoWaiter,
            retired_invalid: Vec::new(),
            timer_effect: None,
        })
    }

    /// Releases one failed asynchronous create reservation.
    pub fn fail_create(&mut self) -> Result<(), PoolPolicyError> {
        // creation failures decrement size before another waiter can be dispensed
        if self.creating == 0 {
            return Err(PoolPolicyError::NoCreateInFlight);
        }
        self.creating -= 1;
        Ok(())
    }

    /// Rejects the oldest live waiter when one asynchronous create fails.
    pub fn fail_create_for_pending(&mut self) -> Result<CreateFailureOutcome, PoolPolicyError> {
        // factory failure without a reservation cannot consume queue ownership
        if self.creating == 0 {
            return Err(PoolPolicyError::NoCreateInFlight);
        }
        self.creating -= 1;
        let rejected = self.pending.pop_front();
        let timer_effect = rejected.map(|request| AcquireTimerEffect::Cancel { request });
        Ok(CreateFailureOutcome {
            rejected,
            timer_effect,
            // sequelize-pool schedules _dispense even when the queue became empty
            redispatch_next_turn: true,
        })
    }

    /// Returns one checked-out resource to the newest end of the idle stack.
    pub fn release(
        &mut self,
        id: ConnectionId,
        now_ms: u64,
    ) -> Result<ReleaseDecision, PoolPolicyError> {
        // sequelize-pool logs and ignores a duplicate release already available
        if self.available.iter().any(|connection| connection.id == id) {
            return Ok(ReleaseDecision::DuplicateReleaseIgnored);
        }
        // unknown resources are logged and ignored rather than inserted
        let Some(index) = self.in_use.iter().position(|candidate| *candidate == id) else {
            return Ok(ReleaseDecision::UnknownConnectionIgnored);
        };
        // preserve checked-out ownership when the adapter clock cannot form a deadline
        let idle_deadline_ms = self.idle_deadline(now_ms)?;
        self.in_use.remove(index);
        self.push_available(id, idle_deadline_ms);
        Ok(ReleaseDecision::Released)
    }

    /// Releases one resource and synchronously dispatches the oldest waiter.
    pub fn release_and_dispatch<F>(
        &mut self,
        id: ConnectionId,
        now_ms: u64,
        validate: F,
    ) -> Result<ReleaseDispatch, PoolPolicyError>
    where
        F: FnMut(ConnectionId) -> PostgresConnectionFlags,
    {
        let release = self.release(id, now_ms)?;
        // invalid and duplicate release calls return before Pool._dispense
        if release != ReleaseDecision::Released {
            return Ok(ReleaseDispatch {
                release,
                dispatch: PendingDispatch {
                    outcome: PendingDispatchOutcome::NoWaiter,
                    retired_invalid: Vec::new(),
                    timer_effect: None,
                },
            });
        }
        Ok(ReleaseDispatch {
            release,
            dispatch: self.dispatch_pending(validate),
        })
    }

    /// Retires every expired available connection without crossing the min size.
    pub fn reap_idle(&mut self, now_ms: u64) -> Vec<ConnectionId> {
        let max_removable = self.size().saturating_sub(self.parameters.min_connections);
        let mut retired = Vec::new();
        let mut retained = Vec::with_capacity(self.parameters.max_connections);
        // sequelize-pool scans available resources in original insertion order
        for connection in self.available.drain(..) {
            // only expired resources inside the removable budget retire this pass
            if retired.len() < max_removable && now_ms >= connection.idle_deadline_ms {
                retired.push(connection.id);
            } else {
                retained.push(connection);
            }
        }
        self.available = retained;
        retired
    }

    /// Removes one known available or in-use resource like explicit Pool.destroy.
    pub fn destroy(&mut self, id: ConnectionId) -> bool {
        let available_before = self.available.len();
        let using_before = self.in_use.len();
        self.available.retain(|connection| connection.id != id);
        self.in_use.retain(|connection| *connection != id);
        available_before != self.available.len() || using_before != self.in_use.len()
    }

    /// Stops future checkout admission while allowing releases to finish.
    pub const fn begin_drain(&mut self) {
        self.draining = true;
    }

    /// Begins drain and attempts progress for already-admitted FIFO work.
    pub fn begin_drain_and_dispatch<F>(&mut self, validate: F) -> PendingDispatch
    where
        F: FnMut(ConnectionId) -> PostgresConnectionFlags,
    {
        self.draining = true;
        self.dispatch_pending(validate)
    }

    /// Mirrors drain completion after no pending, creating, or in-use work remains.
    pub fn is_drained(&self) -> bool {
        self.pending.is_empty() && self.available.len() == self.size()
    }

    /// Removes every currently available resource for destroy-all handoff.
    pub fn take_all_available(&mut self) -> Vec<ConnectionId> {
        self.available
            .drain(..)
            .map(|connection| connection.id)
            .collect()
    }

    /// Computes Sequelize's idle deadline before any owning state transition.
    fn idle_deadline(&self, now_ms: u64) -> Result<u64, PoolPolicyError> {
        now_ms
            .checked_add(self.parameters.idle_timeout_ms)
            .ok_or(PoolPolicyError::ClockOverflow)
    }

    /// Pushes one connection after its idle deadline has already been checked.
    fn push_available(&mut self, id: ConnectionId, idle_deadline_ms: u64) {
        self.available.push(AvailableConnection {
            id,
            idle_deadline_ms,
        });
    }

    /// Tests adapter identity uniqueness across registered resources.
    fn contains(&self, id: ConnectionId) -> bool {
        self.available.iter().any(|connection| connection.id == id) || self.in_use.contains(&id)
    }
}
