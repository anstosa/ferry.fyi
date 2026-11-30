//! Bounded drain ordering for the transport and pool adapters.

use std::future::Future;
use std::time::Duration;

pub const APPLICATION_DRAIN_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShutdownSignal {
    Terminate,
    Interrupt,
    Restart,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DrainTelemetry {
    Started,
    Completed,
    Forced,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Termination {
    ExitSuccess,
    Restart,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DrainResult {
    pub fully_drained: bool,
    pub termination: Termination,
}

/// Wait methods receive the same absolute monotonic deadline, never a renewal.
pub trait DrainEffects {
    fn mark_unready(&mut self);
    fn record(&mut self, stage: DrainTelemetry);
    fn now(&mut self) -> Duration;
    fn start_http_close(&mut self);
    fn close_idle_http(&mut self);
    /// Refuse new work, cancel timers/jobs, abort cooperative tasks, then wait.
    fn stop_background(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send;
    fn wait_http_closed(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send;
    /// Start closure even at an exhausted deadline; absent development is success.
    fn close_development(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send;
    /// Start closure even after earlier failures or timeouts.
    fn close_database(&mut self, deadline: Duration) -> impl Future<Output = bool> + Send;
    fn force_close_http(&mut self);
}

/// The runtime must serialize signals onto one control task and keep it alive.
#[derive(Default, Debug)]
pub struct ApplicationDrain {
    started: bool,
}

impl ApplicationDrain {
    /// Run on the control task, not in the signal handler or request executor.
    pub async fn shutdown(
        &mut self,
        signal: ShutdownSignal,
        effects: &mut impl DrainEffects,
    ) -> Option<DrainResult> {
        // only the first signal selects the exit kind and closes resources
        if self.started {
            return None;
        }
        self.started = true;
        effects.mark_unready();
        effects.record(DrainTelemetry::Started);
        // clamp an unrepresentable end of the monotonic clock instead of wrapping
        let deadline = effects.now().saturating_add(APPLICATION_DRAIN_TIMEOUT);
        effects.start_http_close();
        effects.close_idle_http();
        let background = effects.stop_background(deadline).await;
        let http = effects.wait_http_closed(deadline).await;
        let development = effects.close_development(deadline).await;
        let database = effects.close_database(deadline).await;
        let fully_drained = background && http && development && database;
        // force transports only after the ordered cleanup attempts finish
        if fully_drained {
            effects.record(DrainTelemetry::Completed);
        } else {
            effects.record(DrainTelemetry::Forced);
            effects.force_close_http();
        }
        // the outer runtime alone applies the first signal's terminal action
        let termination = match signal {
            ShutdownSignal::Restart => Termination::Restart,
            ShutdownSignal::Terminate | ShutdownSignal::Interrupt => Termination::ExitSuccess,
        };
        Some(DrainResult {
            fully_drained,
            termination,
        })
    }
}
