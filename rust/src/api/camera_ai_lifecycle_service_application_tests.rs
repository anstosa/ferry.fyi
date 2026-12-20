use std::{
    future::{Future, ready},
    pin::pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        camera_ai_crop_service::{
            CameraAiCropPreparationRequest, CameraAiPreparedCrop, CameraAiSavedCropConfig,
        },
        camera_ai_lifecycle_service::{
            CameraAiDiagnosticRunClaim, CameraAiLifecycleCancellation, CameraAiLifecycleTask,
            CameraAiRunCancellation,
        },
        camera_ai_status_service::{CameraAiRuntimeConfiguration, CameraAiStatusInitialization},
    },
    http::application_owner::OwnerIdentity,
};

use super::*;

/// Poll only deliberately ready inert fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every application fixture effect completes in the caller's poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending application fixture"),
    }
}

#[derive(Clone, Debug)]
struct FixtureError {
    message: &'static str,
    status: Option<u16>,
}

impl FixtureError {
    /// Construct one unclassified held-effect failure.
    const fn unexpected(message: &'static str) -> Self {
        Self {
            message,
            status: None,
        }
    }

    /// Construct one retained diagnostic-store failure.
    const fn expected(status: u16, message: &'static str) -> Self {
        Self {
            message,
            status: Some(status),
        }
    }
}

#[derive(Clone, Default)]
struct Cancellation(Arc<AtomicBool>);

impl CameraAiLifecycleCancellation for Cancellation {
    /// Request cooperative cancellation idempotently.
    fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Observe the current cooperative cancellation state.
    fn cancellation_requested(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

struct Initialization;

impl CameraAiStatusInitialization for Initialization {
    type Error = FixtureError;

    /// Return one inert successful storage initialization.
    fn settle(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
}

struct LifecycleEffects {
    configured: bool,
    reset: Mutex<Result<String, FixtureError>>,
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl CameraAiLifecycleEffects for LifecycleEffects {
    type Error = FixtureError;
    type Initialization = Initialization;
    type ManualCancellation = Cancellation;
    type DrainCancellation = Cancellation;
    type Plan = ();
    type Handle = ();
    type TaskError = ();

    /// Return credential-free readiness selected by the fixture.
    fn read_configuration(&self) -> CameraAiRuntimeConfiguration {
        self.trace.lock().unwrap().push("configuration");
        CameraAiRuntimeConfiguration {
            configured: self.configured,
            automatic_enabled: false,
            model: Some("fixture-model".into()),
            detail: "auto".into(),
            missing_configuration: Vec::new(),
        }
    }

    /// Create one inert local cancellation source.
    fn create_manual_cancellation(&self) -> Self::ManualCancellation {
        Cancellation::default()
    }

    /// Keep request background admission open.
    fn can_start_background(&self) -> bool {
        true
    }

    /// Execute the transferred task immediately under inert runtime custody.
    fn issue_background_task(
        &self,
        task: CameraAiLifecycleTask<Self::DrainCancellation>,
    ) -> Result<(), Self::TaskError> {
        self.trace.lock().unwrap().push("task");
        settle(task(Cancellation::default()));
        Ok(())
    }

    /// Create the memoized inert initialization receipt.
    fn start_storage_initialization(&self) -> Self::Initialization {
        self.trace.lock().unwrap().push("initialize");
        Initialization
    }

    /// return one selected or complete validated definition set without a physical read.
    fn load_run_plan<'effect>(
        &'effect self,
        camera_id: Option<&'effect str>,
    ) -> impl Future<Output = Result<Option<Self::Plan>, Self::Error>> + Send + 'effect {
        // retain whether the application delegated a scoped plan request
        if camera_id.is_some() {
            self.trace.lock().unwrap().push("plan-camera");
        } else {
            self.trace.lock().unwrap().push("plan");
        }
        ready(Ok(Some(())))
    }

    /// Return one inert durable active-run publication.
    fn begin_run(
        &self,
    ) -> impl Future<Output = Result<CameraAiDiagnosticRunClaim<Self::Handle>, Self::Error>> + Send
    {
        self.trace.lock().unwrap().push("begin");
        ready(Ok(CameraAiDiagnosticRunClaim {
            run_id: "run-native".into(),
            handle: (),
        }))
    }

    /// Terminalize the inert claimed run without a provider or storage effect.
    fn execute_run(
        &self,
        _claim: CameraAiDiagnosticRunClaim<Self::Handle>,
        _plan: Self::Plan,
        _cancellation: CameraAiRunCancellation<Self::ManualCancellation, Self::DrainCancellation>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("execute");
        ready(Ok(()))
    }

    /// Return the configured reset result without physical storage.
    fn reset_storage(&self) -> impl Future<Output = Result<String, Self::Error>> + Send {
        self.trace.lock().unwrap().push("reset");
        ready(self.reset.lock().unwrap().clone())
    }

    /// Keep the unused close boundary inert.
    fn close_storage(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.lock().unwrap().push("close");
        ready(Ok(()))
    }

    /// Classify only explicitly tagged fixture store errors.
    fn diagnostic_store_failure(error: &Self::Error) -> Option<(u16, String)> {
        error.status.map(|status| (status, error.message.into()))
    }
}

struct Identity {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for Identity {
    type Error = ();

    /// Return the retained owner cache clock.
    fn now_ms(&self) -> u64 {
        1_234
    }

    /// Return one inert verified owner identity.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("identity");
        ready(Ok(OwnerIdentity {
            email: Some("owner@example.invalid".into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Return no compatibility email from the inert identity owner.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Ok(None))
    }
}

impl AdminConfirmationComparison for Identity {
    /// Delegate one deterministic byte comparison.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation");
        provided == expected
    }
}

struct CropEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl CameraAiCropServiceEffects for CropEffects {
    type ReadError = ();
    type PreparationError = ();

    /// Return one held read failure before preparation can execute.
    fn read_saved_config(
        &mut self,
        _camera_id: &str,
    ) -> impl Future<Output = Result<CameraAiSavedCropConfig, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("crop-read");
        ready(Err(()))
    }

    /// Reject unexpected preparation after the configured read failure.
    fn prepare(
        &mut self,
        _request: &CameraAiCropPreparationRequest,
        _timeout_ms: u64,
    ) -> impl Future<Output = Result<CameraAiPreparedCrop, Self::PreparationError>> + Send {
        ready(Err(()))
    }

    /// Reject unexpected hashing after the configured read failure.
    fn sha256_hex(&mut self, _value: &str) -> String {
        panic!("crop digest must not run")
    }
}

struct CropOwner {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

type FixtureApplication =
    CameraAiLifecycleServiceApplication<Identity, CropOwner, LifecycleEffects>;
type FixtureTrace = Arc<Mutex<Vec<&'static str>>>;

impl CameraAiLifecycleCropOwner for CropOwner {
    type CropEffects = CropEffects;

    /// Create one observable request-local crop owner.
    fn crop_effects(&self) -> Self::CropEffects {
        self.trace.lock().unwrap().push("crop-owner");
        CropEffects {
            trace: Arc::clone(&self.trace),
        }
    }

    /// Keep preparation failures unexpected in the unreachable fixture branch.
    fn classify_preparation_failure(_error: ()) -> CameraAiMutationFailure {
        CameraAiMutationFailure::Unexpected
    }
}

/// Construct one actual mutation effects composition around inert held ports.
fn application(
    configured: bool,
    reset: Result<String, FixtureError>,
) -> (FixtureApplication, FixtureTrace) {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let lifecycle = CameraAiLifecycleService::new(LifecycleEffects {
        configured,
        reset: Mutex::new(reset),
        trace: Arc::clone(&trace),
    });
    (
        CameraAiLifecycleServiceApplication::new(
            Identity {
                trace: Arc::clone(&trace),
            },
            CropOwner {
                trace: Arc::clone(&trace),
            },
            lifecycle,
        ),
        trace,
    )
}

/// Delegate retained identity, confirmation, crop, and successful native lifecycle effects.
#[test]
fn delegates_retained_application_and_native_lifecycle() {
    let (application, trace) = application(true, Ok("generation-native".into()));

    assert_eq!(application.now_ms(), 1_234);
    let identity = settle(application.user_info("token")).expect("identity");
    assert_eq!(identity.subject, "auth0|owner");
    assert!(application.timing_safe_equal(b"same", b"same"));
    let crop = settle(application.crop_preview("camera-a"));
    let Err(CameraAiMutationFailure::Expected { status, message }) = crop else {
        panic!("crop must preserve its fixed failure")
    };
    assert_eq!(
        (status, message.as_str()),
        (422, "Saved camera annotations are unavailable")
    );
    let Ok(run_id) = settle(application.start_run()) else {
        panic!("native start must succeed")
    };
    assert_eq!(run_id, "run-native");
    let Ok(generation) = settle(application.reset()) else {
        panic!("native reset must succeed")
    };
    assert_eq!(generation, "generation-native");
    let Ok(()) = settle(application.close()) else {
        panic!("native close must succeed")
    };
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "identity",
            "confirmation",
            "crop-owner",
            "crop-read",
            "configuration",
            "task",
            "initialize",
            "plan",
            "begin",
            "execute",
            "reset",
            "close",
        ]
    );
}

/// prove the mutation adapter delegates one camera through native plan loading.
#[test]
fn delegates_selected_camera_to_native_lifecycle() {
    let (application, trace) = application(true, Ok("unused".into()));
    let Ok(run_id) = settle(application.start_camera_run("9048")) else {
        panic!("selected native start must succeed")
    };
    assert_eq!(run_id, "run-native");
    assert_eq!(
        *trace.lock().unwrap(),
        [
            "configuration",
            "task",
            "initialize",
            "plan-camera",
            "begin",
            "execute",
        ]
    );
}

/// Preserve the lifecycle's exact expected start status and message.
#[test]
fn maps_expected_lifecycle_failure_exactly() {
    let (application, _) = application(false, Ok("unused".into()));
    let Err(CameraAiMutationFailure::Expected { status, message }) =
        settle(application.start_run())
    else {
        panic!("unconfigured start must remain expected")
    };
    assert_eq!(status, 412);
    assert_eq!(
        message,
        "Configure the dedicated camera key, model and preprocessor first"
    );
}

/// Preserve a classified store reset failure at the mutation boundary.
#[test]
fn maps_classified_reset_failure_exactly() {
    let (application, _) = application(
        true,
        Err(FixtureError::expected(507, "Diagnostic storage is full")),
    );
    let Err(CameraAiMutationFailure::Expected { status, message }) = settle(application.reset())
    else {
        panic!("classified reset failure must remain expected")
    };
    assert_eq!(
        (status, message.as_str()),
        (507, "Diagnostic storage is full")
    );
}

/// Hide an unclassified reset cause behind the existing unexpected mutation class.
#[test]
fn maps_unclassified_reset_failure_to_unexpected() {
    let (application, _) =
        application(true, Err(FixtureError::unexpected("private storage cause")));
    assert!(matches!(
        settle(application.reset()),
        Err(CameraAiMutationFailure::Unexpected)
    ));
}
