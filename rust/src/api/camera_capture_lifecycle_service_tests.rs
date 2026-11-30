use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::api::camera_capture_summary_service::{
    CameraCaptureRequestFacts, CameraCaptureSessionFacts,
};

/// Poll one deliberately ready inert effect graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every fixture future settles during its first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture unexpectedly pending"),
    }
}

#[derive(Clone)]
struct Run(String);

impl CameraCaptureRunHandle for Run {
    /// Expose the exact inert repository-selected identity.
    fn session_id(&self) -> &str {
        &self.0
    }
}

#[derive(Default)]
struct Effects {
    trace: Mutex<Vec<String>>,
    status: Mutex<Option<String>>,
    missing: bool,
    mismatched: bool,
    mismatched_facts: bool,
    launch_failure: bool,
    detach_failure: bool,
    close_failure: bool,
}

impl Effects {
    /// Record one deterministic source-order observation.
    fn record(&self, event: impl Into<String>) {
        self.trace.lock().unwrap().push(event.into());
    }

    /// Return and clear the current source-order observation list.
    fn take_trace(&self) -> String {
        std::mem::take(&mut *self.trace.lock().unwrap()).join("|")
    }
}

impl CameraCaptureLifecycleEffects for Effects {
    type Error = &'static str;
    type Run = Run;
    type Log = &'static str;
    type Recorder = &'static str;

    /// Observe root admission without touching storage.
    fn ensure_capture_root(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record("root");
        ready(Ok(()))
    }

    /// Mint one inert run capability with optional contract violation injection.
    fn create_capture_run<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<Self::Run, Self::Error>> + Send + 'effect {
        self.record(format!("create:{session_id}"));
        // inject a repository identity contract violation only when requested
        let selected = if self.mismatched {
            "other-run"
        } else {
            session_id
        };
        ready(Ok(Run(selected.into())))
    }

    /// Verify the complete typed request at its exact source position.
    fn write_capture_request<'effect>(
        &'effect self,
        run: &'effect Self::Run,
        request: &'effect CameraCaptureRunRequest,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.record(format!(
            "request:{}:{}:{}:{}:{}",
            run.session_id(),
            request.camera_ids.join(","),
            request.duration_seconds,
            request.image_limit,
            request.interval_seconds
        ));
        ready(Ok(()))
    }

    /// Return one stable inert epoch sample after observing its source position.
    fn now_epoch_milliseconds(&self) -> f64 {
        self.record("now");
        1_790_000_000_000.0
    }

    /// Mint one inert append-log capability.
    fn open_capture_log<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<Self::Log, Self::Error>> + Send + 'effect {
        self.record(format!("open:{}", run.session_id()));
        ready(Ok("log"))
    }

    /// Verify the typed recorder intent without launching a process.
    fn launch_recorder<'effect>(
        &'effect self,
        run: &'effect Self::Run,
        log: &'effect Self::Log,
        plan: CameraCaptureRecorderPlan<'effect>,
    ) -> impl Future<Output = Result<Self::Recorder, Self::Error>> + Send + 'effect {
        assert_eq!(*log, "log");
        let ending = match plan.ending {
            CameraCaptureRecorderEnding::Once => "once".into(),
            CameraCaptureRecorderEnding::StopAtEpochMilliseconds(value) => {
                format!("stop:{value}")
            }
        };
        self.record(format!(
            "launch:{}:{}:{}:{}:{ending}",
            run.session_id(),
            plan.camera_ids.join(","),
            plan.image_limit,
            plan.interval_seconds
        ));
        // inject either the launch failure or its ordinary recorder capability
        ready(if self.launch_failure {
            Err("launch")
        } else {
            Ok("recorder")
        })
    }

    /// Observe detached-handle release without retaining a process.
    fn detach_recorder(
        &self,
        recorder: Self::Recorder,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record(format!("detach:{recorder}"));
        // inject one unref-equivalent failure after a successful launch
        ready(if self.detach_failure {
            Err("detach")
        } else {
            Ok(())
        })
    }

    /// Observe log closure and optionally inject its finally override.
    fn close_capture_log(
        &self,
        log: Self::Log,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record(format!("close:{log}"));
        // inject one finally failure to verify its source precedence
        ready(if self.close_failure {
            Err("close")
        } else {
            Ok(())
        })
    }

    /// Return one complete inert post-launch summary observation.
    fn read_capture_run_facts<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<CameraCaptureRunFacts, Self::Error>> + Send + 'effect {
        self.record(format!("facts:{}", run.session_id()));
        let session_id = if self.mismatched_facts {
            "other-run"
        } else {
            run.session_id()
        };
        ready(Ok(CameraCaptureRunFacts {
            session_id: session_id.into(),
            request: Some(CameraCaptureRequestFacts {
                camera_ids: Some(vec!["camera-a".into(), "camera-b".into()]),
                image_limit: Some(3.0),
                interval_seconds: Some(5.0),
            }),
            session: Some(CameraCaptureSessionFacts::default()),
            stored_bytes: 0.0,
            log_tail: String::new(),
        }))
    }

    /// Select one inert existing capability or the injected missing result.
    fn select_existing_capture_run<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<Option<Self::Run>, Self::Error>> + Send + 'effect {
        self.record(format!("select:{session_id}"));
        // select the requested normal, absent or inconsistent repository result
        let selected = if self.missing {
            None
        } else if self.mismatched {
            Some(Run("other-run".into()))
        } else {
            Some(Run(session_id.into()))
        };
        ready(Ok(selected))
    }

    /// Observe one inert graceful-stop marker write.
    fn write_stop_request<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.record(format!("stop:{}", run.session_id()));
        ready(Ok(()))
    }

    /// Return the injected source-equivalent session status string.
    fn read_capture_status<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.record(format!("status:{}", run.session_id()));
        ready(Ok(self.status.lock().unwrap().clone()))
    }

    /// Observe one inert recursive removal after the terminal guard.
    fn remove_capture_run(
        &self,
        run: Self::Run,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.record(format!("remove:{}", run.session_id()));
        ready(Ok(()))
    }
}

/// Build one validated multi-image request for normal source-parity observations.
fn request() -> CameraCaptureRunRequest {
    CameraCaptureRunRequest {
        camera_ids: vec!["camera-a".into(), "camera-b".into()],
        duration_seconds: 12.0,
        image_limit: 3.0,
        interval_seconds: 5.0,
        session_id: "run-new".into(),
    }
}

/// Emit the normal actual-source protocol consumed by the isolated checker.
#[test]
fn source_parity_protocol() {
    let effects = Effects::default();
    let summary = settle(start_camera_capture_run(request(), &effects)).unwrap();
    println!("camera capture lifecycle begin");
    println!(
        "start\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        summary.session_id,
        summary.status,
        summary.camera_ids.join(","),
        summary.image_limit,
        summary.interval_seconds,
        summary.stored_bytes,
        summary.stored_frames
    );
    println!("trace\t{}", effects.take_trace());

    settle(stop_camera_capture_run("run-stop", &effects)).unwrap();
    println!("stop\t{}", effects.take_trace());

    *effects.status.lock().unwrap() = Some("completed".into());
    settle(delete_camera_capture_run("run-done", &effects)).unwrap();
    println!("delete\t{}", effects.take_trace());

    *effects.status.lock().unwrap() = Some("running".into());
    assert_eq!(
        settle(delete_camera_capture_run("run-active", &effects)),
        Err(CameraCaptureLifecycleError::StopBeforeDelete)
    );
    println!(
        "active\tStop the capture run before deleting its files\t{}",
        effects.take_trace()
    );
    println!("camera capture lifecycle end");
}

/// Preserve the source's single-image branch after its unconditional clock sample.
#[test]
fn single_image_uses_once_after_clock() {
    let effects = Effects::default();
    let mut request = request();
    request.image_limit = 1.0;
    settle(start_camera_capture_run(request, &effects)).unwrap();
    let trace = effects.take_trace();
    assert!(trace.contains("launch:run-new:camera-a,camera-b:1:5:once"));
    assert!(trace.contains("request:run-new:camera-a,camera-b:12:1:5|now|open:run-new"));
}

/// Close the log after launch failure and preserve JavaScript finally precedence.
#[test]
fn close_failure_replaces_launch_failure() {
    let effects = Effects {
        launch_failure: true,
        close_failure: true,
        ..Default::default()
    };
    assert_eq!(
        settle(start_camera_capture_run(request(), &effects)),
        Err(CameraCaptureLifecycleError::Effect("close"))
    );
    let trace = effects.take_trace();
    assert!(trace.ends_with("launch:run-new:camera-a,camera-b:3:5:stop:1790000012000|close:log"));
    assert!(!trace.contains("facts"));
}

/// Close the log after detach failure before returning the original failure.
#[test]
fn detach_failure_still_closes_log() {
    let effects = Effects {
        detach_failure: true,
        ..Default::default()
    };
    assert_eq!(
        settle(start_camera_capture_run(request(), &effects)),
        Err(CameraCaptureLifecycleError::Effect("detach"))
    );
    assert!(effects.take_trace().ends_with("detach:recorder|close:log"));
}

/// Reject invalid and mismatched identities before any mutation capability is used.
#[test]
fn identity_guards_fail_closed() {
    let effects = Effects::default();
    assert_eq!(
        settle(stop_camera_capture_run("../bad", &effects)),
        Err(CameraCaptureLifecycleError::InvalidSessionId)
    );
    assert!(effects.take_trace().is_empty());

    let effects = Effects {
        mismatched: true,
        ..Default::default()
    };
    assert_eq!(
        settle(stop_camera_capture_run("run-safe", &effects)),
        Err(CameraCaptureLifecycleError::CaptureRunDoesNotExist)
    );
    assert_eq!(effects.take_trace(), "select:run-safe");

    let effects = Effects {
        mismatched_facts: true,
        ..Default::default()
    };
    assert_eq!(
        settle(start_camera_capture_run(request(), &effects)),
        Err(CameraCaptureLifecycleError::CaptureRunDoesNotExist)
    );
    assert!(effects.take_trace().ends_with("facts:run-new"));
}

/// Admit every and only source terminal status before inert removal.
#[test]
fn delete_requires_terminal_status() {
    // every source terminal literal independently reaches removal
    for status in ["completed", "failed", "stopped"] {
        let effects = Effects::default();
        *effects.status.lock().unwrap() = Some(status.into());
        settle(delete_camera_capture_run("run-done", &effects)).unwrap();
        assert_eq!(
            effects.take_trace(),
            "select:run-done|status:run-done|remove:run-done"
        );
    }
    let effects = Effects::default();
    assert_eq!(
        settle(delete_camera_capture_run("run-done", &effects)),
        Err(CameraCaptureLifecycleError::StopBeforeDelete)
    );
    assert_eq!(effects.take_trace(), "select:run-done|status:run-done");
}

/// Convert every native guard to exact errors rather than the controller fallback class.
#[test]
fn adapter_guard_errors_are_explicit() {
    assert_eq!(
        lifecycle_failure(CameraCaptureLifecycleError::InvalidSessionId),
        CameraCaptureFailure::Error("Invalid capture session id".into())
    );
    assert_eq!(
        lifecycle_failure(CameraCaptureLifecycleError::CaptureRunDoesNotExist),
        CameraCaptureFailure::Error("Capture run does not exist".into())
    );
    assert_eq!(
        lifecycle_failure(CameraCaptureLifecycleError::StopBeforeDelete),
        CameraCaptureFailure::Error("Stop the capture run before deleting its files".into())
    );
}
