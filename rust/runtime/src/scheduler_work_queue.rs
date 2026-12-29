//! Poll independent leased work without giving up its bounded drain custody.

use super::live_scheduler::LiveSchedulerError;
use futures_util::{StreamExt, future::LocalBoxFuture, stream::FuturesUnordered};
use std::{collections::HashSet, future::Future};

const MAX_SCHEDULED: usize = 24;
const MAX_MANUAL: usize = 8;

/// Reserve acknowledgement-carrying mail work without borrowing ordinary slots.
#[derive(Clone, Copy)]
pub(super) enum MailJob {
    Maintenance,
    Render,
}

impl MailJob {
    /// Assign a fixed slot and log identity to each internal mail lane.
    const fn slot(self) -> usize {
        match self {
            Self::Maintenance => 0,
            Self::Render => 1,
        }
    }

    /// Report only the fixed non-admin diagnostic name.
    const fn name(self) -> &'static str {
        match self {
            Self::Maintenance => "ticket-email-reconciliation",
            Self::Render => "ticket-email-render",
        }
    }
}

enum Completion {
    Scheduled(&'static str, Result<(), LiveSchedulerError>),
    Mail(MailJob, Result<(), LiveSchedulerError>),
    Notifications(Result<(), LiveSchedulerError>),
    Manual,
}

pub(super) struct Jobs<'a> {
    pending: FuturesUnordered<LocalBoxFuture<'a, Completion>>,
    scheduled: HashSet<&'static str>,
    manual: usize,
    mail: [bool; 2],
    notifications: bool,
    diagnostics: bool,
}

impl<'a> Jobs<'a> {
    /// Retain bounded work and avoid starting it until the coordinator polls it.
    pub(super) fn new(diagnostics: bool) -> Self {
        Self {
            pending: FuturesUnordered::new(),
            scheduled: HashSet::default(),
            manual: 0,
            mail: [false; 2],
            notifications: false,
            diagnostics,
        }
    }

    /// Keep only one in-flight invocation per recurring operation.
    pub(super) fn schedule(
        &mut self,
        operation: &'static str,
        work: impl Future<Output = Result<(), LiveSchedulerError>> + 'a,
    ) -> bool {
        // scheduled capacity is independent of owner-request capacity
        if self.scheduled.len() < MAX_SCHEDULED && self.scheduled.insert(operation) {
            self.pending.push(Box::pin(async move {
                Completion::Scheduled(operation, work.await)
            }));
            return true;
        }
        false
    }

    /// Retain one job per fixed mail lane regardless of other scheduler load.
    pub(super) fn schedule_mail(
        &mut self,
        lane: MailJob,
        work: impl Future<Output = Result<(), LiveSchedulerError>> + 'a,
    ) -> bool {
        let active = &mut self.mail[lane.slot()];
        // recurring mail pulses never queue a successor of an active lane
        if *active {
            return false;
        }
        *active = true;
        self.pending
            .push(Box::pin(async move { Completion::Mail(lane, work.await) }));
        true
    }

    /// Report whether an owner request can be removed from the bounded ingress queue.
    pub(super) const fn admits_owner_request(&self) -> bool {
        self.manual < MAX_MANUAL
    }

    /// Capture the notification runner in its own owner-lifetime slot.
    pub(super) fn notifications(
        &mut self,
        work: impl Future<Output = Result<(), LiveSchedulerError>> + 'a,
    ) {
        assert!(!self.notifications);
        self.notifications = true;
        self.pending
            .push(Box::pin(async move { Completion::Notifications(work.await) }));
    }

    /// Retain one admitted owner request and its sealed reply until completion.
    pub(super) fn owner_request(&mut self, work: impl Future<Output = ()> + 'a) {
        assert!(self.admits_owner_request());
        self.manual += 1;
        self.pending.push(Box::pin(async move {
            work.await;
            Completion::Manual
        }));
    }

    /// Inspect outstanding work without transferring the provider outcome.
    pub(super) fn len(&self) -> usize {
        self.pending.len()
    }

    /// Poll every ready task and retire the first completion.
    pub(super) async fn advance(&mut self) {
        // an empty queue yields to the cadence timer or incoming request
        match self.pending.next().await {
            Some(Completion::Scheduled(name, result)) => {
                self.scheduled.remove(name);
                self.report(name, result);
            }
            Some(Completion::Mail(lane, result)) => {
                self.mail[lane.slot()] = false;
                self.report(lane.name(), result);
            }
            Some(Completion::Notifications(result)) => {
                self.report("push-queue-submit", result);
            }
            Some(Completion::Manual) => self.manual -= 1,
            None => std::future::pending::<()>().await,
        }
    }

    /// Isolate effect failures from the scheduler lifetime.
    fn report(&self, name: &'static str, result: Result<(), LiveSchedulerError>) {
        // keep only fixed job identity and stable outcome in diagnostics
        if let Err(error) = result
            && self.diagnostics
        {
            eprintln!("ferry scheduler job={name} outcome={error:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, time::Duration};
    use tokio::{sync::oneshot, time::timeout};

    /// Prove a held invocation neither blocks an unrelated failure nor prevents its retry.
    #[test]
    fn work_overlaps_without_replaying_a_held_job() {
        let executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        executor.block_on(async {
            let (release, held) = oneshot::channel();
            let started = Cell::new(0);
            let mut jobs = Jobs::new(false);
            jobs.schedule("slow", async {
                held.await.unwrap();
                Ok(())
            });
            jobs.schedule("slow", async { panic!("duplicate slow work started") });
            jobs.schedule("independent", async {
                started.set(started.get() + 1);
                Err(LiveSchedulerError::Provider)
            });
            timeout(Duration::from_secs(1), jobs.advance())
                .await
                .unwrap();
            assert_eq!((jobs.len(), started.get()), (1, 1));
            jobs.schedule("independent", async {
                started.set(started.get() + 1);
                Ok(())
            });
            timeout(Duration::from_secs(1), jobs.advance())
                .await
                .unwrap();
            assert_eq!((jobs.len(), started.get()), (1, 2));
            release.send(()).unwrap();
            timeout(Duration::from_secs(1), jobs.advance())
                .await
                .unwrap();
            assert_eq!(jobs.len(), 0);
        });
    }

    /// Keep both mail lanes runnable through saturation and independent coalescing.
    #[test]
    fn held_render_does_not_consume_maintenance_or_other_capacity() {
        const KEYS: [&str; MAX_SCHEDULED] = [
            "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q",
            "r", "s", "t", "u", "v", "w", "x",
        ];
        let executor = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        executor.block_on(async {
            let (release, held) = oneshot::channel();
            let render_starts = Cell::new(0);
            let maintenance_passes = Cell::new(0);
            let mut jobs = Jobs::new(false);
            jobs.notifications(std::future::pending());
            // exhaust ordinary and manual capacities before scheduling mail
            for name in KEYS {
                assert!(jobs.schedule(name, std::future::pending()));
            }
            // owner requests cannot borrow either reserved mail lane
            for _ in 0..MAX_MANUAL {
                jobs.owner_request(std::future::pending());
            }
            assert!(!jobs.admits_owner_request());
            assert!(!jobs.schedule("extra", std::future::pending()));
            assert!(jobs.schedule_mail(MailJob::Render, async {
                render_starts.set(render_starts.get() + 1);
                held.await.unwrap();
                Ok(())
            }));
            assert!(jobs.schedule_mail(MailJob::Maintenance, async {
                maintenance_passes.set(1);
                Ok(())
            }));
            assert_eq!(jobs.len(), 35);
            timeout(Duration::from_secs(1), jobs.advance())
                .await
                .unwrap();
            assert_eq!(maintenance_passes.get(), 1);
            // a later due pulse advances maintenance while the first render remains held
            assert!(!jobs.schedule_mail(MailJob::Render, async { panic!("duplicate render") }));
            assert!(jobs.schedule_mail(MailJob::Maintenance, async {
                maintenance_passes.set(2);
                Ok(())
            }));
            assert!(!jobs.schedule_mail(MailJob::Maintenance, async {
                panic!("duplicate maintenance")
            }));
            timeout(Duration::from_secs(1), jobs.advance())
                .await
                .unwrap();
            assert_eq!(maintenance_passes.get(), 2);
            assert_eq!(render_starts.get(), 1);
            assert_eq!(jobs.len(), 34);
            release.send(()).unwrap();
            timeout(Duration::from_secs(1), jobs.advance())
                .await
                .unwrap();
            assert_eq!(jobs.len(), 33);
            assert!(jobs.schedule_mail(MailJob::Render, async { Ok(()) }));
        });
    }
}
