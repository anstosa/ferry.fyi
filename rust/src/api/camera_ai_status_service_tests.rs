use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Barrier, Mutex},
    task::{Context, Poll, Waker},
};

use crate::contract::generated_camera_diagnostics::{
    OpenaiDiagnosticRunSummary, OpenaiDiagnosticRunSummaryStatus,
};

use super::*;

/// poll only deliberately ready inert fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // fixture ports never yield to an executor
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FixtureError {
    message: &'static str,
    store_status: Option<u16>,
}

impl FixtureError {
    /// construct one generic non-store failure
    const fn generic(message: &'static str) -> Self {
        Self {
            message,
            store_status: None,
        }
    }

    /// construct one classified diagnostic-store failure
    const fn store(status: u16, message: &'static str) -> Self {
        Self {
            message,
            store_status: Some(status),
        }
    }
}

struct FixtureInitialization {
    result: Result<(), FixtureError>,
}

impl CameraAiStatusInitialization for FixtureInitialization {
    type Error = FixtureError;

    /// replay the memoized initialization result without recording another start
    fn settle(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(self.result.clone())
    }
}

struct FixtureEffects {
    configurations: Mutex<VecDeque<CameraAiRuntimeConfiguration>>,
    initialization: Result<(), FixtureError>,
    snapshots: Mutex<VecDeque<Result<CameraAiDiagnosticStorageSnapshot, FixtureError>>>,
    trace: Arc<Mutex<Vec<String>>>,
}

impl FixtureEffects {
    /// construct one successful inert adapter
    fn available() -> Self {
        Self {
            configurations: Mutex::new(VecDeque::from([configuration("model-a", true)])),
            initialization: Ok(()),
            snapshots: Mutex::new(VecDeque::from([Ok(snapshot())])),
            trace: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// return exact source-boundary calls in execution order
    fn trace(&self) -> Vec<String> {
        self.trace.lock().expect("fixture trace poisoned").clone()
    }
}

impl CameraAiStatusEffects for FixtureEffects {
    type Error = FixtureError;
    type Initialization = FixtureInitialization;

    /// read one queued runtime configuration
    fn read_configuration(&self) -> CameraAiRuntimeConfiguration {
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push(String::from("configuration"));
        let mut configurations = self
            .configurations
            .lock()
            .expect("fixture configurations poisoned");
        // repeat the last configured value when a multi-call case omits a replacement
        if configurations.len() == 1 {
            return configurations[0].clone();
        }
        configurations.pop_front().expect("configuration fixture")
    }

    /// start the one held initialization result
    fn start_storage_initialization(&self) -> Self::Initialization {
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push(String::from("initialize"));
        FixtureInitialization {
            result: self.initialization.clone(),
        }
    }

    /// return one queued typed snapshot and record forwarded pagination
    fn read_storage_snapshot<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> impl Future<Output = Result<CameraAiDiagnosticStorageSnapshot, Self::Error>> + Send + 'effect
    {
        self.trace
            .lock()
            .expect("fixture trace poisoned")
            .push(format!(
                "snapshot:{}:{}",
                cursor.unwrap_or("-"),
                limit.map_or_else(|| String::from("-"), |value| value.to_string())
            ));
        ready(
            self.snapshots
                .lock()
                .expect("fixture snapshots poisoned")
                .pop_front()
                .expect("snapshot fixture"),
        )
    }

    /// return only explicitly classified store statuses
    fn diagnostic_store_error_status(error: &Self::Error) -> Option<u16> {
        error.store_status
    }
}

/// build current runtime facts with an observable configuration variant
fn configuration(model: &str, configured: bool) -> CameraAiRuntimeConfiguration {
    CameraAiRuntimeConfiguration {
        configured,
        automatic_enabled: false,
        model: Some(model.into()),
        detail: "high".into(),
        // configured fixtures have no missing credential names
        missing_configuration: if configured {
            Vec::new()
        } else {
            vec!["OPENAI_CAMERA_API_KEY".into()]
        },
    }
}

/// build one active retained snapshot with deliberate newest-first order
fn snapshot() -> CameraAiDiagnosticStorageSnapshot {
    CameraAiDiagnosticStorageSnapshot {
        summary: CameraAiDiagnosticStorageSummary {
            storage_bytes: 321.0,
            storage_limit_bytes: 654.0,
            active_run_id: Some("run-new".into()),
            generation: "generation-a".into(),
        },
        history: CameraAiDiagnosticHistory {
            runs: vec![
                run("run-new", OpenaiDiagnosticRunSummaryStatus::Running, 20.0),
                run("run-old", OpenaiDiagnosticRunSummaryStatus::Completed, 10.0),
            ],
            next_cursor: Some("cursor-next".into()),
        },
    }
}

/// build one generated summary dto
fn run(
    run_id: &str,
    status: OpenaiDiagnosticRunSummaryStatus,
    started_at: f64,
) -> OpenaiDiagnosticRunSummary {
    OpenaiDiagnosticRunSummary {
        run_id: run_id.into(),
        generation: "generation-a".into(),
        started_at,
        completed_at: None,
        status,
        image_count: 2.0,
        attempt_count: 1.0,
        error: None,
    }
}

/// render stable public and effect evidence for actual-source comparison
fn outcome(result: Result<OpenaiDiagnosticStatus, FixtureError>, trace: &[String]) -> String {
    // keep successful projections distinct from the sole escaping failure
    match result {
        Ok(status) => format!(
            "OK\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            status.configured,
            status.automatic_enabled,
            status.model.as_deref().unwrap_or("null"),
            status.detail,
            status.missing_configuration.join(","),
            status.storage_available,
            status.storage_bytes,
            status.storage_limit_bytes,
            status.active_run_id.as_deref().unwrap_or("null"),
            status.generation.as_deref().unwrap_or("null"),
            status
                .runs
                .iter()
                .map(|run| format!("{}:{}", run.run_id, run.status.as_str()))
                .collect::<Vec<_>>()
                .join(","),
            [
                status.next_cursor.as_deref().unwrap_or("null"),
                status.error.as_deref().unwrap_or("null"),
                &trace.join(","),
            ]
            .join("\t")
        ),
        Err(error) => format!(
            "ERR\t{}\t{}\t{}",
            error
                .store_status
                .map_or_else(|| String::from("none"), |status| status.to_string()),
            error.message,
            trace.join(",")
        ),
    }
}

/// project configuration, active-run facts and ordered history
#[test]
fn projects_configuration_and_atomic_snapshot_in_source_order() {
    let service = CameraAiStatusService::new(FixtureEffects::available());
    let status = settle(service.status(Some("cursor-in"), Some(7))).expect("available");
    let effects = service.into_effects();

    assert_eq!(status.active_run_id.as_deref(), Some("run-new"));
    assert_eq!(status.generation.as_deref(), Some("generation-a"));
    assert_eq!(
        status
            .runs
            .iter()
            .map(|run| run.run_id.as_str())
            .collect::<Vec<_>>(),
        ["run-new", "run-old"]
    );
    assert_eq!(
        effects.trace(),
        ["configuration", "initialize", "snapshot:cursor-in:7"]
    );
}

/// reuse initialization while rereading runtime facts and storage
#[test]
fn initialization_is_started_once_but_configuration_and_snapshot_are_current() {
    let mut effects = FixtureEffects::available();
    effects.configurations = Mutex::new(VecDeque::from([
        configuration("model-a", true),
        configuration("model-b", false),
    ]));
    effects
        .snapshots
        .get_mut()
        .expect("fixture snapshots poisoned")
        .push_back(Ok(snapshot()));
    let service = CameraAiStatusService::new(effects);

    let first = settle(service.status(None, None)).expect("first status");
    let second = settle(service.status(None, Some(20))).expect("second status");
    let effects = service.into_effects();

    assert_eq!(first.model.as_deref(), Some("model-a"));
    assert_eq!(second.model.as_deref(), Some("model-b"));
    assert!(!second.configured);
    assert_eq!(
        effects.trace(),
        [
            "configuration",
            "initialize",
            "snapshot:-:-",
            "configuration",
            "snapshot:-:20",
        ]
    );
}

/// share one initialization receipt across concurrent status callers
#[test]
fn concurrent_status_calls_start_initialization_once_without_async_locking() {
    let mut effects = FixtureEffects::available();
    effects
        .snapshots
        .get_mut()
        .expect("fixture snapshots poisoned")
        .push_back(Ok(snapshot()));
    let service = Arc::new(CameraAiStatusService::new(effects));
    let gate = Arc::new(Barrier::new(3));
    std::thread::scope(|scope| {
        // release two callers into the same empty once cell
        for limit in [1, 2] {
            let service = Arc::clone(&service);
            let gate = Arc::clone(&gate);
            scope.spawn(move || {
                gate.wait();
                settle(service.status(None, Some(limit))).expect("concurrent status")
            });
        }
        gate.wait();
    });
    let service = Arc::try_unwrap(service).unwrap_or_else(|_| panic!("service still shared"));
    let trace = service.into_effects().trace();

    assert_eq!(
        trace
            .iter()
            .filter(|call| call.as_str() == "initialize")
            .count(),
        1
    );
    assert_eq!(
        trace
            .iter()
            .filter(|call| call.starts_with("snapshot:"))
            .count(),
        2
    );
}

/// retain a failed initialization and skip every snapshot read
#[test]
fn initialization_failure_is_memoized_and_never_reads_a_snapshot() {
    let mut effects = FixtureEffects::available();
    effects.initialization = Err(FixtureError::generic("initialization failed"));
    effects
        .snapshots
        .get_mut()
        .expect("fixture snapshots poisoned")
        .clear();
    let service = CameraAiStatusService::new(effects);

    let first = settle(service.status(None, None)).expect("unavailable status");
    let second = settle(service.status(None, Some(4))).expect("unavailable status");
    let effects = service.into_effects();

    assert!(!first.storage_available);
    assert_eq!(first.storage_limit_bytes, 0.0);
    assert_eq!(
        first.error.as_deref(),
        Some("Diagnostic storage is unavailable")
    );
    assert_eq!(second, first);
    assert_eq!(
        effects.trace(),
        ["configuration", "initialize", "configuration"]
    );
}

/// hide store detail behind the fixed unavailable projection
#[test]
fn snapshot_failure_returns_fixed_storage_unavailable_projection() {
    let mut effects = FixtureEffects::available();
    effects.snapshots = Mutex::new(VecDeque::from([Err(FixtureError::store(
        503,
        "private storage root",
    ))]));
    let service = CameraAiStatusService::new(effects);
    let status = settle(service.status(Some("cursor-in"), Some(8))).expect("unavailable");

    assert!(!status.storage_available);
    assert_eq!(status.storage_bytes, 0.0);
    assert_eq!(status.storage_limit_bytes, 0.0);
    assert_eq!(status.active_run_id, None);
    assert_eq!(status.generation, None);
    assert!(status.runs.is_empty());
    assert_eq!(status.next_cursor, None);
    assert_eq!(
        status.error.as_deref(),
        Some("Diagnostic storage is unavailable")
    );
}

/// preserve only the source pagination error class
#[test]
fn diagnostic_store_status_400_is_the_only_failure_that_escapes() {
    let mut effects = FixtureEffects::available();
    effects.snapshots = Mutex::new(VecDeque::from([Err(FixtureError::store(
        400,
        "bad cursor",
    ))]));
    let service = CameraAiStatusService::new(effects);
    let error = settle(service.status(Some("bad"), Some(1))).expect_err("pagination error");
    let effects = service.into_effects();

    assert_eq!(error, FixtureError::store(400, "bad cursor"));
    assert_eq!(
        effects.trace(),
        ["configuration", "initialize", "snapshot:bad:1"]
    );
}

/// emit deterministic actual-source comparison cases
#[test]
fn emits_camera_ai_status_service() {
    println!("camera ai status service begin");

    let service = CameraAiStatusService::new(FixtureEffects::available());
    let result = settle(service.status(Some("cursor-in"), Some(7)));
    let effects = service.into_effects();
    println!("available\t{}", outcome(result, &effects.trace()));

    let mut effects = FixtureEffects::available();
    effects.initialization = Err(FixtureError::generic("initialization failed"));
    effects
        .snapshots
        .get_mut()
        .expect("fixture snapshots poisoned")
        .clear();
    let service = CameraAiStatusService::new(effects);
    let result = settle(service.status(None, None));
    let trace = service.into_effects().trace();
    println!("initialize-failure\t{}", outcome(result, &trace));

    let mut effects = FixtureEffects::available();
    effects.snapshots = Mutex::new(VecDeque::from([Err(FixtureError::generic(
        "snapshot failed",
    ))]));
    let service = CameraAiStatusService::new(effects);
    let result = settle(service.status(None, Some(3)));
    let trace = service.into_effects().trace();
    println!("snapshot-failure\t{}", outcome(result, &trace));

    let mut effects = FixtureEffects::available();
    effects.snapshots = Mutex::new(VecDeque::from([Err(FixtureError::store(
        503,
        "private root",
    ))]));
    let service = CameraAiStatusService::new(effects);
    let result = settle(service.status(Some("cursor-x"), Some(9)));
    let trace = service.into_effects().trace();
    println!("store-503\t{}", outcome(result, &trace));

    let mut effects = FixtureEffects::available();
    effects.snapshots = Mutex::new(VecDeque::from([Err(FixtureError::store(
        400,
        "bad cursor",
    ))]));
    let service = CameraAiStatusService::new(effects);
    let result = settle(service.status(Some("bad"), Some(1)));
    let trace = service.into_effects().trace();
    println!("store-400\t{}", outcome(result, &trace));

    let mut effects = FixtureEffects::available();
    effects.configurations = Mutex::new(VecDeque::from([
        configuration("model-a", true),
        configuration("model-b", false),
    ]));
    effects
        .snapshots
        .get_mut()
        .expect("fixture snapshots poisoned")
        .push_back(Ok(snapshot()));
    let service = CameraAiStatusService::new(effects);
    let first = settle(service.status(None, None));
    let second = settle(service.status(None, Some(20)));
    let trace = service.into_effects().trace();
    println!("repeat-success-1\t{}", outcome(first, &trace));
    println!("repeat-success-2\t{}", outcome(second, &trace));

    let mut effects = FixtureEffects::available();
    effects.initialization = Err(FixtureError::generic("initialization failed"));
    effects
        .snapshots
        .get_mut()
        .expect("fixture snapshots poisoned")
        .clear();
    let service = CameraAiStatusService::new(effects);
    let first = settle(service.status(None, None));
    let second = settle(service.status(None, Some(4)));
    let trace = service.into_effects().trace();
    println!("repeat-initialize-failure-1\t{}", outcome(first, &trace));
    println!("repeat-initialize-failure-2\t{}", outcome(second, &trace));

    println!("camera ai status service end");
}
