//! Poll independent leased work without giving up its bounded drain custody.

use super::live_scheduler::LiveSchedulerError;
use futures_util::{StreamExt, future::LocalBoxFuture, stream::FuturesUnordered};
use std::{collections::HashSet, future::Future};

const MAX_SCHEDULED: usize = 24;
const MAX_MANUAL: usize = 8;

enum Completion {
    Scheduled(&'static str, Result<(), LiveSchedulerError>),
    Manual,
}

pub(super) struct Jobs<'a> {
    pending: FuturesUnordered<LocalBoxFuture<'a, Completion>>,
    scheduled: HashSet<&'static str>,
    manual: usize,
    diagnostics: bool,
}

impl<'a> Jobs<'a> {
    /// Retain bounded work and avoid starting it until the coordinator polls it.
    pub(super) fn new(diagnostics: bool) -> Self {
        Self {
            pending: FuturesUnordered::new(),
            scheduled: HashSet::default(),
            manual: 0,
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

    /// Report whether an owner request can be removed from the bounded ingress queue.
    pub(super) const fn admits_owner_request(&self) -> bool {
        self.manual < MAX_MANUAL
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
                // one provider or suboperation failure cannot end the scheduler
                if let Err(error) = result
                    && self.diagnostics
                {
                    eprintln!("ferry scheduler job={name} outcome={error:?}");
                }
            }
            Some(Completion::Manual) => self.manual -= 1,
            None => std::future::pending::<()>().await,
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
}
