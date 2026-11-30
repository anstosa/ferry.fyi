#![allow(dead_code)]

mod pool_policy;
mod pool_timers;

use std::process::Command;

use pool_policy::{
    AcquireRequestId, AcquireStart, AcquireTimerEffect, ConnectionId, PendingDispatchOutcome,
    PoolState, PostgresConnectionFlags,
};
use pool_timers::{
    ACQUIRE_TIMEOUT_MS, AcquireTimerTransition, IdleReapTransition, NextTurnCommand, NextTurnId,
    NextWake, PoolTimerCallback, PoolTimerError, PoolTimerReducer,
};

/// Builds one canonical schedule effect for a fake acquire identity.
fn schedule(request: u64) -> AcquireTimerEffect {
    AcquireTimerEffect::ScheduleAfter {
        request: AcquireRequestId(request),
        delay_ms: ACQUIRE_TIMEOUT_MS,
    }
}

/// Returns reusable fake PostgreSQL flags for timer integration tests.
fn reusable(_: ConnectionId) -> PostgresConnectionFlags {
    PostgresConnectionFlags {
        invalid: false,
        ending: false,
    }
}

// schedule and cancellation remain exact and immune to stale identity reuse
#[test]
fn acquire_timers_schedule_cancel_and_reject_identity_reuse() {
    let mut timers = PoolTimerReducer::new(100);
    assert_eq!(
        timers.apply_acquire_effect(schedule(1)),
        Ok(AcquireTimerTransition::Scheduled { due_at_ms: 60_100 })
    );
    assert_eq!(
        timers.apply_acquire_effect(schedule(1)),
        Ok(AcquireTimerTransition::AlreadyScheduled)
    );
    assert_eq!(timers.next_wake(), Some(NextWake::AtMillis(60_100)));
    assert_eq!(
        timers.apply_acquire_effect(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(1),
        }),
        Ok(AcquireTimerTransition::Cancelled)
    );
    assert_eq!(
        timers.apply_acquire_effect(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(1),
        }),
        Ok(AcquireTimerTransition::NotScheduled)
    );
    assert_eq!(
        timers.apply_acquire_effect(schedule(1)),
        Err(PoolTimerError::ReusedAcquireIdentity)
    );
    assert_eq!(
        timers.apply_acquire_effect(schedule(2)),
        Ok(AcquireTimerTransition::Scheduled { due_at_ms: 60_100 })
    );
    assert_eq!(
        timers.apply_acquire_effect(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(1),
        }),
        Ok(AcquireTimerTransition::NotScheduled)
    );
    assert_eq!(timers.next_wake(), Some(NextWake::AtMillis(60_100)));
    assert_eq!(timers.active_acquire_timers(), 1);
    assert_eq!(timers.scheduled_timers(), 1);
    assert_eq!(timers.acquire_watermark(), Some(AcquireRequestId(2)));
}

// settled acquire identities collapse into one watermark under high churn
#[test]
fn settled_acquire_tracking_remains_constant_space_under_high_churn() {
    let mut timers = PoolTimerReducer::new(0);
    // schedule and settle ten thousand globally unique Deferred surrogates
    for request in 1..=10_000 {
        assert!(matches!(
            timers.apply_acquire_effect(schedule(request)),
            Ok(AcquireTimerTransition::Scheduled { .. })
        ));
        assert_eq!(
            timers.apply_acquire_effect(AcquireTimerEffect::Cancel {
                request: AcquireRequestId(request),
            }),
            Ok(AcquireTimerTransition::Cancelled)
        );
    }
    assert_eq!(timers.active_acquire_timers(), 0);
    assert_eq!(timers.scheduled_timers(), 0);
    assert_eq!(timers.acquire_watermark(), Some(AcquireRequestId(10_000)));
    assert_eq!(timers.next_wake(), None);
    assert_eq!(
        timers.apply_acquire_effect(schedule(9_999)),
        Err(PoolTimerError::ReusedAcquireIdentity)
    );
    assert_eq!(
        timers.apply_acquire_effect(schedule(10_001)),
        Ok(AcquireTimerTransition::Scheduled { due_at_ms: 60_000 })
    );
}

// nextTurn FIFO preempts equal-deadline timers after every callback
#[test]
fn ready_callbacks_preserve_next_turn_and_same_deadline_fifo_order() {
    let mut timers = PoolTimerReducer::new(0);
    timers
        .apply_acquire_effect(schedule(1))
        .expect("schedule one");
    timers
        .apply_acquire_effect(schedule(2))
        .expect("schedule two");
    timers.enqueue_next_turn(NextTurnCommand { id: NextTurnId(10) });
    timers.enqueue_next_turn(NextTurnCommand { id: NextTurnId(11) });
    timers.advance_to(60_000).expect("advance to deadline");
    assert_eq!(timers.next_wake(), Some(NextWake::Immediate));
    assert_eq!(
        timers.pop_ready(),
        Some(PoolTimerCallback::NextTurn(NextTurnCommand {
            id: NextTurnId(10),
        }))
    );
    assert_eq!(
        timers.pop_ready(),
        Some(PoolTimerCallback::NextTurn(NextTurnCommand {
            id: NextTurnId(11),
        }))
    );
    assert_eq!(
        timers.pop_ready(),
        Some(PoolTimerCallback::AcquireExpired(AcquireRequestId(1)))
    );
    assert_eq!(
        timers.apply_acquire_effect(AcquireTimerEffect::Cancel {
            request: AcquireRequestId(1),
        }),
        Ok(AcquireTimerTransition::NotScheduled)
    );
    timers.enqueue_next_turn(NextTurnCommand { id: NextTurnId(12) });
    assert_eq!(
        timers.pop_ready(),
        Some(PoolTimerCallback::NextTurn(NextTurnCommand {
            id: NextTurnId(12),
        }))
    );
    assert_eq!(
        timers.pop_ready(),
        Some(PoolTimerCallback::AcquireExpired(AcquireRequestId(2)))
    );
    assert_eq!(timers.pop_ready(), None);
}

// clock errors and unexpected policy inputs leave all scheduled ownership intact
#[test]
fn clock_and_delay_errors_are_atomic() {
    let mut timers = PoolTimerReducer::new(500);
    assert_eq!(
        timers.apply_acquire_effect(AcquireTimerEffect::ScheduleAfter {
            request: AcquireRequestId(1),
            delay_ms: 59_999,
        }),
        Err(PoolTimerError::UnexpectedAcquireDelay)
    );
    assert_eq!(timers.next_wake(), None);
    timers
        .apply_acquire_effect(schedule(2))
        .expect("schedule exact delay");
    assert_eq!(
        timers.advance_to(499),
        Err(PoolTimerError::ClockWentBackward)
    );
    assert_eq!(timers.now_ms(), 500);
    assert_eq!(timers.next_wake(), Some(NextWake::AtMillis(60_500)));

    let mut overflow = PoolTimerReducer::new(u64::MAX);
    assert_eq!(
        overflow.apply_acquire_effect(schedule(3)),
        Err(PoolTimerError::ClockOverflow)
    );
    assert_eq!(overflow.next_wake(), None);
    assert_eq!(overflow.active_acquire_timers(), 0);
    assert_eq!(overflow.scheduled_timers(), 0);
    assert_eq!(overflow.acquire_watermark(), None);
}

// idle reap arms once, re-arms from callback completion, and stops when empty
#[test]
fn idle_reap_rearms_only_while_available_resources_remain() {
    let mut timers = PoolTimerReducer::new(1_000);
    assert_eq!(
        timers.arm_idle_reap(),
        Ok(IdleReapTransition::Armed { due_at_ms: 2_000 })
    );
    assert_eq!(
        timers.arm_idle_reap(),
        Ok(IdleReapTransition::AlreadyArmed { due_at_ms: 2_000 })
    );
    timers.advance_to(1_999).expect("advance before reap");
    assert_eq!(timers.pop_ready(), None);
    timers.advance_to(2_000).expect("advance to reap");
    assert_eq!(timers.pop_ready(), Some(PoolTimerCallback::IdleReap));
    assert_eq!(
        timers.complete_idle_reap(2),
        Ok(IdleReapTransition::Armed { due_at_ms: 3_000 })
    );
    timers.advance_to(3_000).expect("advance to second reap");
    assert_eq!(timers.pop_ready(), Some(PoolTimerCallback::IdleReap));
    assert_eq!(
        timers.complete_idle_reap(0),
        Ok(IdleReapTransition::Stopped)
    );
    assert_eq!(timers.next_wake(), None);
    assert_eq!(timers.cancel_idle_reap(), IdleReapTransition::NotArmed);
}

// destroy-all cancellation removes exactly the live idle wake
#[test]
fn idle_reap_cancellation_is_idempotent() {
    let mut timers = PoolTimerReducer::new(0);
    timers.arm_idle_reap().expect("arm idle reap");
    assert_eq!(timers.cancel_idle_reap(), IdleReapTransition::Cancelled);
    assert_eq!(timers.cancel_idle_reap(), IdleReapTransition::NotArmed);
    assert_eq!(timers.next_wake(), None);
}

// consume the exact schedule, cancel, and next-turn effects emitted by PoolState
#[test]
fn timer_reducer_executes_pool_policy_effects_without_translation() {
    let mut pool = PoolState::canonical();
    let mut timers = PoolTimerReducer::new(1_000);
    let first = pool
        .request_acquire(AcquireRequestId(10), reusable)
        .expect("admit first acquire");
    let AcquireStart::Admitted { schedule, dispatch } = first else {
        panic!("first acquire must be admitted");
    };
    assert_eq!(dispatch.outcome, PendingDispatchOutcome::CreateReserved);
    assert_eq!(
        timers.apply_acquire_effect(schedule),
        Ok(AcquireTimerTransition::Scheduled { due_at_ms: 61_000 })
    );
    let granted = pool
        .complete_create_for_pending(ConnectionId(1), 1_000)
        .expect("complete first acquire");
    assert_eq!(
        granted.outcome,
        PendingDispatchOutcome::Granted {
            request: AcquireRequestId(10),
            connection: ConnectionId(1),
        }
    );
    assert_eq!(
        timers.apply_acquire_effect(granted.timer_effect.expect("grant cancellation")),
        Ok(AcquireTimerTransition::Cancelled)
    );
    assert_eq!(timers.next_wake(), None);

    assert_eq!(
        pool.request_acquire(AcquireRequestId(9), reusable),
        Err(pool_policy::PoolPolicyError::NonMonotonicAcquireRequest)
    );
    assert_eq!(pool.acquire_watermark(), Some(AcquireRequestId(10)));
    assert_eq!(timers.acquire_watermark(), Some(AcquireRequestId(10)));
    let second = pool
        .request_acquire(AcquireRequestId(11), reusable)
        .expect("admit second acquire");
    let AcquireStart::Admitted { schedule, .. } = second else {
        panic!("second acquire must be admitted");
    };
    timers
        .apply_acquire_effect(schedule)
        .expect("schedule second acquire");
    let failed = pool.fail_create_for_pending().expect("fail second create");
    assert_eq!(failed.rejected, Some(AcquireRequestId(11)));
    assert_eq!(
        timers.apply_acquire_effect(failed.timer_effect.expect("failure cancellation")),
        Ok(AcquireTimerTransition::Cancelled)
    );
    // installed create failure always requests a next-turn redispatch
    if failed.redispatch_next_turn {
        timers.enqueue_next_turn(NextTurnCommand { id: NextTurnId(20) });
    }
    assert_eq!(
        timers.pop_ready(),
        Some(PoolTimerCallback::NextTurn(NextTurnCommand {
            id: NextTurnId(20),
        }))
    );
    assert_eq!(timers.next_wake(), None);
}

// compare Node 24 and installed pool scheduling without sockets or real DB state
#[test]
fn local_node_oracle_matches_next_turn_and_idle_reap_order() {
    let output = Command::new("/home/ubuntu/n/bin/node")
        .arg("rust/src/persistence/pool_timers_oracle.cjs")
        .env_clear()
        .env("PATH", "/home/ubuntu/n/bin:/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("NODE_DISABLE_COMPILE_CACHE", "1")
        .current_dir(std::env::current_dir().expect("repository root"))
        .output()
        .expect("run local no-socket timer oracle");
    assert!(
        output.status.success(),
        "timer oracle failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("oracle stdout utf8");
    assert_eq!(
        stdout.trim(),
        r#"{"eventOrder":["next-a","next-b","timer-a","next-inside","timer-b"],"idle":{"destroyed":[1],"idleDelays":[1000,1000],"sameConnection":true,"timersAfterEmptyTick":0,"timersAfterRetirement":0}}"#
    );
}
