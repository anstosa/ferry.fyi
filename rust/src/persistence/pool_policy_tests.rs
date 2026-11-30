#![allow(dead_code)]

mod pool_policy;

use std::process::Command;

use pool_policy::{
    AcquireCancellation, AcquireExpiry, AcquireRequestId, AcquireStart, AcquireTimerEffect,
    CANONICAL_POOL_PARAMETERS, CheckoutAdmission, ConnectionId, CreatedConnectionDestination,
    PendingDispatchOutcome, PoolPolicyError, PoolState, PostgresConnectionFlags, ReleaseDecision,
};

/// Returns reusable flags for every fake connection except one selected identity.
fn validate_except(
    invalid: Option<ConnectionId>,
) -> impl FnMut(ConnectionId) -> PostgresConnectionFlags {
    move |id| PostgresConnectionFlags {
        invalid: invalid == Some(id),
        ending: false,
    }
}

/// Reserves and completes one fake physical connection directly in use.
fn create_in_use(pool: &mut PoolState, id: u64) {
    let checkout = pool.checkout(validate_except(None));
    assert_eq!(checkout.admission, CheckoutAdmission::CreateReserved);
    pool.complete_create(
        ConnectionId(id),
        CreatedConnectionDestination::InUseForOldestWaiter,
        0,
    )
    .expect("complete fake create");
}

// freeze exact db.ts plus Sequelize-derived parameters
#[test]
fn canonical_parameters_match_current_server_pool() {
    let pool = PoolState::canonical();
    assert_eq!(pool.parameters(), CANONICAL_POOL_PARAMETERS);
    assert_eq!(pool.parameters().max_connections, 15);
    assert_eq!(pool.parameters().min_connections, 0);
    assert_eq!(pool.parameters().idle_timeout_ms, 10_000);
    assert_eq!(pool.parameters().acquire_timeout_ms, 60_000);
    assert_eq!(pool.parameters().eviction_interval_ms, 1_000);
    assert_eq!(pool.parameters().max_uses, None);
}

// mirror PostgreSQL reuse flags without a driver or socket
#[test]
fn postgres_validation_rejects_invalid_or_ending_connections() {
    assert!(
        PostgresConnectionFlags {
            invalid: false,
            ending: false,
        }
        .reusable()
    );
    assert!(
        !PostgresConnectionFlags {
            invalid: true,
            ending: false,
        }
        .reusable()
    );
    assert!(
        !PostgresConnectionFlags {
            invalid: false,
            ending: true,
        }
        .reusable()
    );
}

// exercise LIFO reuse and validation retirement before fallback
#[test]
fn checkout_reuses_newest_valid_connection_and_retires_invalid_ones() {
    let mut pool = PoolState::canonical();
    create_in_use(&mut pool, 1);
    create_in_use(&mut pool, 2);
    assert_eq!(
        pool.release(ConnectionId(1), 100),
        Ok(ReleaseDecision::Released)
    );
    assert_eq!(
        pool.release(ConnectionId(2), 200),
        Ok(ReleaseDecision::Released)
    );
    let checkout = pool.checkout(validate_except(Some(ConnectionId(2))));
    assert_eq!(
        checkout.admission,
        CheckoutAdmission::Reused(ConnectionId(1))
    );
    assert_eq!(checkout.retired_invalid, vec![ConnectionId(2)]);
    assert_eq!(pool.size(), 1);
    assert_eq!(pool.using(), 1);
}

// reserve no more than the exact canonical physical capacity
#[test]
fn checkout_waits_at_fifteen_registered_or_creating_connections() {
    let mut pool = PoolState::canonical();
    // fill all source-authorized physical slots
    for id in 1..=15 {
        create_in_use(&mut pool, id);
    }
    let checkout = pool.checkout(validate_except(None));
    assert_eq!(checkout.admission, CheckoutAdmission::WaitAtCapacity);
    assert_eq!(pool.size(), 15);
    assert_eq!(pool.creating(), 0);
}

// release behavior remains no-throw and refreshes idle retirement deadlines
#[test]
fn release_classifies_duplicates_and_reaps_in_insertion_order() {
    let mut pool = PoolState::canonical();
    create_in_use(&mut pool, 1);
    create_in_use(&mut pool, 2);
    assert_eq!(
        pool.release(ConnectionId(1), 10),
        Ok(ReleaseDecision::Released)
    );
    assert_eq!(
        pool.release(ConnectionId(2), 20),
        Ok(ReleaseDecision::Released)
    );
    assert_eq!(
        pool.release(ConnectionId(2), 30),
        Ok(ReleaseDecision::DuplicateReleaseIgnored)
    );
    assert_eq!(
        pool.release(ConnectionId(99), 30),
        Ok(ReleaseDecision::UnknownConnectionIgnored)
    );
    assert_eq!(pool.reap_idle(10_010), vec![ConnectionId(1)]);
    assert_eq!(pool.available(), 1);
    assert_eq!(pool.reap_idle(10_020), vec![ConnectionId(2)]);
    assert_eq!(pool.size(), 0);
}

// creation failures release capacity and duplicate completions fail closed
#[test]
fn create_completion_preserves_capacity_and_identity_invariants() {
    let mut pool = PoolState::canonical();
    assert_eq!(
        pool.checkout(validate_except(None)).admission,
        CheckoutAdmission::CreateReserved
    );
    pool.fail_create().expect("fail reserved create");
    assert_eq!(pool.size(), 0);
    assert_eq!(pool.fail_create(), Err(PoolPolicyError::NoCreateInFlight));
    create_in_use(&mut pool, 1);
    assert_eq!(
        pool.checkout(validate_except(None)).admission,
        CheckoutAdmission::CreateReserved
    );
    assert_eq!(
        pool.complete_create(
            ConnectionId(1),
            CreatedConnectionDestination::AvailableNoWaiter,
            0,
        ),
        Err(PoolPolicyError::DuplicateConnection)
    );
    assert_eq!(pool.creating(), 1);
    assert_eq!(pool.size(), 2);
    pool.complete_create(
        ConnectionId(2),
        CreatedConnectionDestination::AvailableNoWaiter,
        0,
    )
    .expect("retry duplicate completion with unique identity");
    assert_eq!(pool.creating(), 0);
    assert_eq!(pool.size(), 2);
    assert_eq!(pool.available(), 1);
}

// keep ownership and reservations intact across fallible clock boundaries
#[test]
fn clock_overflow_allows_release_and_create_completion_retry() {
    let mut pool = PoolState::canonical();
    create_in_use(&mut pool, 1);
    assert_eq!(
        pool.release(ConnectionId(1), u64::MAX),
        Err(PoolPolicyError::ClockOverflow)
    );
    assert_eq!(pool.size(), 1);
    assert_eq!(pool.using(), 1);
    assert_eq!(pool.available(), 0);
    assert_eq!(
        pool.release(ConnectionId(1), 10),
        Ok(ReleaseDecision::Released)
    );
    assert_eq!(pool.using(), 0);
    assert_eq!(pool.available(), 1);

    let mut creating = PoolState::canonical();
    assert_eq!(
        creating.checkout(validate_except(None)).admission,
        CheckoutAdmission::CreateReserved
    );
    assert_eq!(
        creating.complete_create(
            ConnectionId(2),
            CreatedConnectionDestination::AvailableNoWaiter,
            u64::MAX,
        ),
        Err(PoolPolicyError::ClockOverflow)
    );
    assert_eq!(creating.size(), 1);
    assert_eq!(creating.creating(), 1);
    assert_eq!(creating.available(), 0);
    creating
        .complete_create(
            ConnectionId(2),
            CreatedConnectionDestination::AvailableNoWaiter,
            10,
        )
        .expect("retry create completion with valid clock");
    assert_eq!(creating.size(), 1);
    assert_eq!(creating.creating(), 0);
    assert_eq!(creating.available(), 1);
}

// drain rejects new work and completes only after all checked-out work returns
#[test]
fn drain_waits_for_in_use_resources_and_exposes_available_destruction() {
    let mut pool = PoolState::canonical();
    create_in_use(&mut pool, 1);
    pool.begin_drain();
    assert!(pool.is_draining());
    assert_eq!(
        pool.checkout(validate_except(None)).admission,
        CheckoutAdmission::RejectedDraining
    );
    assert!(!pool.is_drained());
    pool.release(ConnectionId(1), 0)
        .expect("release while draining");
    let admitted = pool.dispense_admitted_waiter(validate_except(None));
    assert_eq!(
        admitted.admission,
        CheckoutAdmission::Reused(ConnectionId(1))
    );
    assert!(!pool.is_drained());
    pool.release(ConnectionId(1), 1)
        .expect("release admitted waiter while draining");
    assert!(pool.is_drained());
    assert_eq!(pool.take_all_available(), vec![ConnectionId(1)]);
    assert_eq!(pool.size(), 0);
}

// preserve FIFO ownership through immediate dispatch and explicit expiry callbacks
#[test]
fn pending_acquires_dispatch_fifo_and_expire_by_exact_identity() {
    let mut pool = PoolState::canonical();
    // occupy all physical capacity so both requests remain pending
    for id in 1..=15 {
        create_in_use(&mut pool, id);
    }
    let first = pool
        .request_acquire(AcquireRequestId(101), validate_except(None))
        .expect("admit first waiter");
    assert_eq!(
        first,
        AcquireStart::Admitted {
            schedule: AcquireTimerEffect::ScheduleAfter {
                request: AcquireRequestId(101),
                delay_ms: 60_000,
            },
            dispatch: pool_policy::PendingDispatch {
                outcome: PendingDispatchOutcome::WaitAtCapacity,
                retired_invalid: Vec::new(),
                timer_effect: None,
            },
        }
    );
    let second = pool
        .request_acquire(AcquireRequestId(102), validate_except(None))
        .expect("admit second waiter");
    assert!(matches!(
        second,
        AcquireStart::Admitted {
            schedule: AcquireTimerEffect::ScheduleAfter {
                request: AcquireRequestId(102),
                delay_ms: 60_000,
            },
            ..
        }
    ));
    assert_eq!(pool.waiting(), 2);
    let released = pool
        .release_and_dispatch(ConnectionId(1), 0, validate_except(None))
        .expect("release into pending FIFO");
    assert_eq!(released.release, ReleaseDecision::Released);
    assert_eq!(
        released.dispatch.outcome,
        PendingDispatchOutcome::Granted {
            request: AcquireRequestId(101),
            connection: ConnectionId(1),
        }
    );
    assert_eq!(
        released.dispatch.timer_effect,
        Some(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(101),
        })
    );
    assert_eq!(pool.waiting(), 1);
    assert_eq!(
        pool.expire_acquire(AcquireRequestId(102)),
        AcquireExpiry::Expired(AcquireRequestId(102))
    );
    assert_eq!(
        pool.expire_acquire(AcquireRequestId(102)),
        AcquireExpiry::AlreadySettled
    );
    assert_eq!(pool.waiting(), 0);
}

// cancellation owns timer removal and leaves physical resources undispatched
#[test]
fn pending_cancellation_removes_only_the_selected_waiter() {
    let mut pool = PoolState::canonical();
    // keep one request queued at exact physical capacity
    for id in 1..=15 {
        create_in_use(&mut pool, id);
    }
    pool.request_acquire(AcquireRequestId(201), validate_except(None))
        .expect("admit cancellable waiter");
    assert_eq!(
        pool.cancel_acquire(AcquireRequestId(201)),
        AcquireCancellation::Cancelled(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(201),
        })
    );
    assert_eq!(
        pool.cancel_acquire(AcquireRequestId(201)),
        AcquireCancellation::AlreadySettled
    );
    let released = pool
        .release_and_dispatch(ConnectionId(1), 0, validate_except(None))
        .expect("release after cancellation");
    assert_eq!(released.dispatch.outcome, PendingDispatchOutcome::NoWaiter);
    assert_eq!(pool.available(), 1);
}

// retain the installed source's uncapped FIFO independently from physical max
#[test]
fn pending_fifo_exceeds_physical_capacity_without_reordering() {
    let mut pool = PoolState::canonical();
    // fill physical capacity before admitting more than fifteen waiters
    for id in 1..=15 {
        create_in_use(&mut pool, id);
    }
    // enqueue twenty distinct Deferred identities without imposing a Rust cap
    for request in 1_000..1_020 {
        pool.request_acquire(AcquireRequestId(request), validate_except(None))
            .expect("admit uncapped FIFO waiter");
    }
    assert_eq!(pool.waiting(), 20);
    assert_eq!(
        pool.request_acquire(AcquireRequestId(1_000), validate_except(None)),
        Err(PoolPolicyError::NonMonotonicAcquireRequest)
    );
    assert_eq!(pool.waiting(), 20);
    assert_eq!(
        pool.expire_acquire(AcquireRequestId(1_005)),
        AcquireExpiry::Expired(AcquireRequestId(1_005))
    );
    assert_eq!(
        pool.cancel_acquire(AcquireRequestId(1_006)),
        AcquireCancellation::Cancelled(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(1_006),
        })
    );
    let first = pool
        .release_and_dispatch(ConnectionId(1), 0, validate_except(None))
        .expect("dispatch first uncapped waiter");
    assert_eq!(
        first.dispatch.outcome,
        PendingDispatchOutcome::Granted {
            request: AcquireRequestId(1_000),
            connection: ConnectionId(1),
        }
    );
    let second = pool
        .release_and_dispatch(ConnectionId(2), 0, validate_except(None))
        .expect("dispatch second uncapped waiter");
    assert_eq!(
        second.dispatch.outcome,
        PendingDispatchOutcome::Granted {
            request: AcquireRequestId(1_001),
            connection: ConnectionId(2),
        }
    );
    assert_eq!(pool.waiting(), 16);
}

// reject reused or out-of-order acquire identities before queue mutation
#[test]
fn acquire_identity_watermark_is_owned_by_pool_state() {
    let mut pool = PoolState::canonical();
    let first = pool
        .request_acquire(AcquireRequestId(10), validate_except(None))
        .expect("admit monotonic acquire identity");
    assert!(matches!(first, AcquireStart::Admitted { .. }));
    assert_eq!(pool.acquire_watermark(), Some(AcquireRequestId(10)));
    assert_eq!(pool.waiting(), 1);
    assert_eq!(
        pool.request_acquire(AcquireRequestId(9), validate_except(None)),
        Err(PoolPolicyError::NonMonotonicAcquireRequest)
    );
    assert_eq!(
        pool.request_acquire(AcquireRequestId(10), validate_except(None)),
        Err(PoolPolicyError::NonMonotonicAcquireRequest)
    );
    assert_eq!(pool.acquire_watermark(), Some(AcquireRequestId(10)));
    assert_eq!(pool.waiting(), 1);
    let next = pool
        .request_acquire(AcquireRequestId(11), validate_except(None))
        .expect("admit next monotonic identity");
    assert!(matches!(next, AcquireStart::Admitted { .. }));
    assert_eq!(pool.acquire_watermark(), Some(AcquireRequestId(11)));
    assert_eq!(pool.waiting(), 2);
}

// create outcomes consume the oldest waiter still live at callback time
#[test]
fn create_success_and_failure_consume_oldest_live_waiters() {
    let mut success = PoolState::canonical();
    success
        .request_acquire(AcquireRequestId(301), validate_except(None))
        .expect("reserve first create");
    success
        .request_acquire(AcquireRequestId(302), validate_except(None))
        .expect("reserve second create");
    assert_eq!(success.creating(), 2);
    assert_eq!(
        success.expire_acquire(AcquireRequestId(301)),
        AcquireExpiry::Expired(AcquireRequestId(301))
    );
    let completed = success
        .complete_create_for_pending(ConnectionId(30), 0)
        .expect("complete for oldest live waiter");
    assert_eq!(
        completed.outcome,
        PendingDispatchOutcome::Granted {
            request: AcquireRequestId(302),
            connection: ConnectionId(30),
        }
    );
    assert_eq!(success.creating(), 1);
    let orphaned = success
        .fail_create_for_pending()
        .expect("fail create after all waiters settled");
    assert_eq!(orphaned.rejected, None);
    assert!(orphaned.redispatch_next_turn);

    let mut failure = PoolState::canonical();
    failure
        .request_acquire(AcquireRequestId(401), validate_except(None))
        .expect("reserve failing create");
    failure
        .request_acquire(AcquireRequestId(402), validate_except(None))
        .expect("reserve surviving create");
    let failed = failure
        .fail_create_for_pending()
        .expect("reject oldest waiter on failure");
    assert_eq!(failed.rejected, Some(AcquireRequestId(401)));
    assert_eq!(
        failed.timer_effect,
        Some(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(401),
        })
    );
    assert!(failed.redispatch_next_turn);
    let completed = failure
        .complete_create_for_pending(ConnectionId(40), 0)
        .expect("complete remaining create");
    assert_eq!(
        completed.outcome,
        PendingDispatchOutcome::Granted {
            request: AcquireRequestId(402),
            connection: ConnectionId(40),
        }
    );
}

// drain rejects new calls while continuing already-admitted FIFO work
#[test]
fn drain_dispatches_existing_waiters_but_rejects_new_acquires() {
    let mut pool = PoolState::canonical();
    // force one waiter to remain queued before drain begins
    for id in 1..=15 {
        create_in_use(&mut pool, id);
    }
    pool.request_acquire(AcquireRequestId(501), validate_except(None))
        .expect("admit waiter before drain");
    let dispatch = pool.begin_drain_and_dispatch(validate_except(None));
    assert_eq!(dispatch.outcome, PendingDispatchOutcome::WaitAtCapacity);
    assert_eq!(
        pool.request_acquire(AcquireRequestId(502), validate_except(None)),
        Ok(AcquireStart::RejectedDraining)
    );
    let released = pool
        .release_and_dispatch(ConnectionId(1), 0, validate_except(None))
        .expect("release while draining");
    assert_eq!(
        released.dispatch.outcome,
        PendingDispatchOutcome::Granted {
            request: AcquireRequestId(501),
            connection: ConnectionId(1),
        }
    );
    assert_eq!(pool.waiting(), 0);
}

// compare source capture and installed package behavior without opening sockets
#[test]
fn local_node_oracle_matches_config_validation_and_retirement_trace() {
    let output = Command::new("/home/ubuntu/n/bin/node")
        .args([
            "scripts/register-esbuild.js",
            "rust/src/persistence/pool_policy_oracle.cjs",
        ])
        .env_clear()
        .env("PATH", "/home/ubuntu/n/bin:/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("NODE_DISABLE_COMPILE_CACHE", "1")
        .env("TS_NODE_PROJECT", "server/tsconfig.json")
        .current_dir(std::env::current_dir().expect("repository root"))
        .output()
        .expect("run local no-socket pool oracle");
    assert!(
        output.status.success(),
        "pool oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("oracle stdout utf8");
    assert_eq!(
        stdout.trim(),
        r#"{"config":{"acquire":60000,"evict":1000,"idle":10000,"max":15,"maxUses":null,"min":0},"createFailureTrace":{"createCalls":2,"firstOutcome":"first-create-failed","secondResource":2},"pendingTrace":{"acquireDelays":[60000,60000,60000],"expiredAs":"TimeoutError","sameConnection":true,"waitingAfterExpiry":0,"waitingAfterRelease":1,"waitingBeforeRelease":2},"postgresValidation":[true,false,false],"source":{"developmentSsl":false,"dialect":"postgres","logging":false,"max":15,"productionSsl":{"require":true,"rejectUnauthorized":false},"protocol":"postgres"},"trace":{"destroyed":[2,1],"fallback":1,"first":1,"idleDeadlines":[15000,15000],"newest":2,"second":2},"versions":{"sequelize":"6.37.8","sequelizePool":"7.1.0"}}"#
    );
}
