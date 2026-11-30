//! Native manual camera-AI diagnostic status projection.
//!
//! The service retains one reusable storage-initialization operation, then reads one
//! atomic typed summary/history snapshot. Physical storage and provider execution stay
//! behind the injected adapter.

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;
use std::sync::OnceLock;

use crate::contract::generated_camera_diagnostics::{
    OpenaiDiagnosticRunSummary, OpenaiDiagnosticStatus, TsNumber,
};

/// credential-free runtime facts read at the start of every status request
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiRuntimeConfiguration {
    pub configured: bool,
    pub automatic_enabled: bool,
    pub model: Option<String>,
    pub detail: String,
    pub missing_configuration: Vec<String>,
}

/// storage accounting and active-run facts from one committed index
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiDiagnosticStorageSummary {
    pub storage_bytes: TsNumber,
    pub storage_limit_bytes: TsNumber,
    pub active_run_id: Option<String>,
    pub generation: String,
}

/// newest-first retained history from the same committed index
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiDiagnosticHistory {
    pub runs: Vec<OpenaiDiagnosticRunSummary>,
    pub next_cursor: Option<String>,
}

/// atomic store result that prevents summary/history generation drift
#[derive(Clone, Debug, PartialEq)]
pub struct CameraAiDiagnosticStorageSnapshot {
    pub summary: CameraAiDiagnosticStorageSummary,
    pub history: CameraAiDiagnosticHistory,
}

/// reusable observation of the source service's memoized initialization promise
pub trait CameraAiStatusInitialization {
    type Error: Send;

    /// await the same result while adapter custody survives observer cancellation
    fn settle(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// runtime configuration and typed diagnostic-storage ports
pub trait CameraAiStatusEffects {
    type Error: Send;
    type Initialization: CameraAiStatusInitialization<Error = Self::Error> + Send + Sync;

    /// read current credential-free configuration without executing a provider
    fn read_configuration(&self) -> CameraAiRuntimeConfiguration;

    /// start storage initialization exactly once for this service instance
    fn start_storage_initialization(&self) -> Self::Initialization;

    /// read summary and newest-first history from one committed store snapshot
    fn read_storage_snapshot<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> impl Future<Output = Result<CameraAiDiagnosticStorageSnapshot, Self::Error>> + Send + 'effect;

    /// identify only the retained diagnostic-store error family
    fn diagnostic_store_error_status(error: &Self::Error) -> Option<u16>;
}

/// stateful status owner with the source service's initialization memoization
pub struct CameraAiStatusService<E: CameraAiStatusEffects> {
    effects: E,
    initialization: OnceLock<E::Initialization>,
}

impl<E: CameraAiStatusEffects> CameraAiStatusService<E> {
    /// bind inert ports without starting storage initialization
    pub const fn new(effects: E) -> Self {
        Self {
            effects,
            initialization: OnceLock::new(),
        }
    }

    /// recover the adapter after the service is no longer needed
    pub fn into_effects(self) -> E {
        self.effects
    }

    /// project current configuration and one retained diagnostic snapshot
    pub async fn status(
        &self,
        cursor: Option<&str>,
        limit: Option<u8>,
    ) -> Result<OpenaiDiagnosticStatus, E::Error> {
        let configuration = self.effects.read_configuration();
        // concurrent callers share the single synchronously-created initialization receipt
        let initialization = self
            .initialization
            .get_or_init(|| self.effects.start_storage_initialization())
            .settle()
            .await;
        // initialization failures use the same catch policy as snapshot failures
        if let Err(error) = initialization {
            return storage_failure::<E>(configuration, error);
        }
        // the source reads exactly one atomic store snapshot after initialization
        match self.effects.read_storage_snapshot(cursor, limit).await {
            Ok(snapshot) => Ok(available_status(configuration, snapshot)),
            Err(error) => storage_failure::<E>(configuration, error),
        }
    }
}

/// compose one successful status without reordering retained history
fn available_status(
    configuration: CameraAiRuntimeConfiguration,
    snapshot: CameraAiDiagnosticStorageSnapshot,
) -> OpenaiDiagnosticStatus {
    OpenaiDiagnosticStatus {
        configured: configuration.configured,
        automatic_enabled: configuration.automatic_enabled,
        model: configuration.model,
        detail: configuration.detail,
        missing_configuration: configuration.missing_configuration,
        storage_available: true,
        storage_bytes: snapshot.summary.storage_bytes,
        storage_limit_bytes: snapshot.summary.storage_limit_bytes,
        active_run_id: snapshot.summary.active_run_id,
        generation: Some(snapshot.summary.generation),
        runs: snapshot.history.runs,
        next_cursor: snapshot.history.next_cursor,
        error: None,
    }
}

/// rethrow malformed pagination and hide every other storage failure
fn storage_failure<E: CameraAiStatusEffects>(
    configuration: CameraAiRuntimeConfiguration,
    error: E::Error,
) -> Result<OpenaiDiagnosticStatus, E::Error> {
    // the source preserves only a diagnostic-store status 400 outside its catch
    if E::diagnostic_store_error_status(&error) == Some(400) {
        return Err(error);
    }
    Ok(OpenaiDiagnosticStatus {
        configured: configuration.configured,
        automatic_enabled: configuration.automatic_enabled,
        model: configuration.model,
        detail: configuration.detail,
        missing_configuration: configuration.missing_configuration,
        storage_available: false,
        storage_bytes: 0.0,
        storage_limit_bytes: 0.0,
        active_run_id: None,
        generation: None,
        runs: Vec::new(),
        next_cursor: None,
        error: Some(String::from("Diagnostic storage is unavailable")),
    })
}

#[cfg(test)]
#[path = "camera_ai_status_service_tests.rs"]
mod tests;
