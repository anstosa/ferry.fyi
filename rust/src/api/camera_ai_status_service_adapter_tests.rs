use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::camera_ai_read_application::{CameraAiArtifactReply, CameraAiReadEffects},
    contract::generated_camera_diagnostics::{
        OpenaiDiagnosticArtifact, OpenaiDiagnosticArtifactKind, OpenaiDiagnosticRun,
        OpenaiDiagnosticRunSummaryStatus,
    },
    http::application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::*;
use crate::api::camera_ai_status_service::{
    CameraAiDiagnosticHistory, CameraAiDiagnosticStorageSnapshot, CameraAiDiagnosticStorageSummary,
    CameraAiRuntimeConfiguration, CameraAiStatusInitialization,
};

/// poll only deliberately ready inert adapter futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // adapter fixtures never yield to an executor
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending adapter fixture"),
    }
}

struct Initialization;

impl CameraAiStatusInitialization for Initialization {
    type Error = &'static str;

    /// return the one successful held initialization result
    fn settle(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
}

struct StatusEffects {
    trace: Mutex<Vec<String>>,
}

impl CameraAiStatusEffects for StatusEffects {
    type Error = &'static str;
    type Initialization = Initialization;

    /// return current credential-free status facts
    fn read_configuration(&self) -> CameraAiRuntimeConfiguration {
        self.trace.lock().unwrap().push("configuration".into());
        CameraAiRuntimeConfiguration {
            configured: true,
            automatic_enabled: false,
            model: Some("fixture-model".into()),
            detail: "low".into(),
            missing_configuration: Vec::new(),
        }
    }

    /// start one in-memory held initialization receipt
    fn start_storage_initialization(&self) -> Self::Initialization {
        self.trace.lock().unwrap().push("initialize".into());
        Initialization
    }

    /// return one typed in-memory empty history snapshot
    fn read_storage_snapshot<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> impl Future<Output = Result<CameraAiDiagnosticStorageSnapshot, Self::Error>> + Send + 'effect
    {
        self.trace
            .lock()
            .unwrap()
            .push(format!("native-status:{cursor:?}:{limit:?}"));
        ready(Ok(CameraAiDiagnosticStorageSnapshot {
            summary: CameraAiDiagnosticStorageSummary {
                storage_bytes: 3.0,
                storage_limit_bytes: 9.0,
                active_run_id: None,
                generation: "generation-native".into(),
            },
            history: CameraAiDiagnosticHistory {
                runs: Vec::new(),
                next_cursor: None,
            },
        }))
    }

    /// classify the fixture pagination failure only
    fn diagnostic_store_error_status(error: &Self::Error) -> Option<u16> {
        (*error == "bad cursor").then_some(400)
    }
}

struct RetainedReads {
    trace: Mutex<Vec<String>>,
}

impl OwnerIdentityEffects for RetainedReads {
    type Error = &'static str;

    /// return one inert owner-cache clock
    fn now_ms(&self) -> u64 {
        self.trace.lock().unwrap().push("clock".into());
        17
    }

    /// return one inert retained identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("user-info:{access_token}"));
        ready(Ok(OwnerIdentity {
            email: Some("owner@example.invalid".into()),
            subject: "auth0|fixture".into(),
        }))
    }

    /// return one inert retained compatibility email
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("user-email:{subject}"));
        ready(Ok(Some("owner@example.invalid".into())))
    }
}

impl CameraAiReadEffects for RetainedReads {
    /// preserve one retained expected failure classification
    fn expected_failure(
        error: &Self::Error,
    ) -> Option<crate::api::camera_ai_read_application::CameraAiExpectedFailure<'_>> {
        (*error == "missing").then_some(
            crate::api::camera_ai_read_application::CameraAiExpectedFailure {
                status: 404,
                message: error,
            },
        )
    }

    /// record any accidental use of the replaced status implementation
    fn status<'effect>(
        &'effect self,
        _cursor: Option<&'effect str>,
        _limit: Option<u8>,
    ) -> impl Future<
        Output = Result<
            crate::contract::generated_camera_diagnostics::OpenaiDiagnosticStatus,
            Self::Error,
        >,
    > + Send
    + 'effect {
        self.trace.lock().unwrap().push("retained-status".into());
        ready(Err("retained status must not run"))
    }

    /// return one retained committed run
    fn get_run<'effect>(
        &'effect self,
        run_id: &'effect str,
    ) -> impl Future<Output = Result<OpenaiDiagnosticRun, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push(format!("run:{run_id}"));
        ready(Ok(run(run_id)))
    }

    /// return one retained manifest-selected artifact
    fn read_artifact<'effect>(
        &'effect self,
        run_id: &'effect str,
        artifact_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiArtifactReply, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("artifact:{run_id}:{artifact_id}"));
        ready(Ok(CameraAiArtifactReply {
            bytes: b"inert".to_vec(),
            artifact: OpenaiDiagnosticArtifact {
                artifact_id: artifact_id.into(),
                kind: OpenaiDiagnosticArtifactKind::Response,
                content_type: "application/json".into(),
                size: 5.0,
                sha256: "fixture".into(),
            },
        }))
    }
}

/// construct one minimal retained run
fn run(run_id: &str) -> OpenaiDiagnosticRun {
    OpenaiDiagnosticRun {
        run_id: run_id.into(),
        generation: "generation-retained".into(),
        started_at: 1.0,
        completed_at: Some(2.0),
        status: OpenaiDiagnosticRunSummaryStatus::Completed,
        image_count: 0.0,
        attempt_count: 0.0,
        error: None,
        images: Vec::new(),
        attempts: Vec::new(),
        state_json: None,
    }
}

/// construct one adapter with disjoint observable owners
fn adapter() -> CameraAiReadStatusAdapter<StatusEffects, RetainedReads> {
    CameraAiReadStatusAdapter::new(
        CameraAiStatusService::new(StatusEffects {
            trace: Mutex::new(Vec::new()),
        }),
        RetainedReads {
            trace: Mutex::new(Vec::new()),
        },
    )
}

/// replace only status while preserving current run and artifact owners
#[test]
fn adapter_uses_native_status_and_delegates_other_reads() {
    let adapter = adapter();
    let status = settle(adapter.status(Some("cursor"), Some(5))).expect("native status");
    let run = settle(adapter.get_run("run-retained")).expect("retained run");
    let artifact =
        settle(adapter.read_artifact("run-retained", "response")).expect("retained artifact");
    let (status_owner, retained) = adapter.into_parts();
    let status_trace = status_owner.into_effects().trace.into_inner().unwrap();
    let retained_trace = retained.trace.into_inner().unwrap();

    assert_eq!(status.model.as_deref(), Some("fixture-model"));
    assert_eq!(run.run_id, "run-retained");
    assert_eq!(artifact.bytes, b"inert");
    assert_eq!(
        status_trace,
        [
            "configuration",
            "initialize",
            "native-status:Some(\"cursor\"):Some(5)"
        ]
    );
    assert_eq!(
        retained_trace,
        ["run:run-retained", "artifact:run-retained:response"]
    );
}

/// delegate identity and expected-failure behavior without touching status storage
#[test]
fn adapter_preserves_identity_and_failure_classification() {
    let adapter = adapter();
    assert_eq!(adapter.now_ms(), 17);
    let identity = settle(adapter.user_info("token-fixture")).expect("identity");
    let email = settle(adapter.user_email("auth0|fixture")).expect("email");
    let failure = <CameraAiReadStatusAdapter<StatusEffects, RetainedReads> as CameraAiReadEffects>::expected_failure(
        &"missing",
    )
    .expect("expected failure");
    let (status_owner, retained) = adapter.into_parts();

    assert_eq!(identity.subject, "auth0|fixture");
    assert_eq!(email.as_deref(), Some("owner@example.invalid"));
    assert_eq!((failure.status, failure.message), (404, "missing"));
    assert!(
        status_owner
            .into_effects()
            .trace
            .into_inner()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        retained.trace.into_inner().unwrap(),
        [
            "clock",
            "user-info:token-fixture",
            "user-email:auth0|fixture"
        ]
    );
}
