//! Pure command custody between the admitted camera actor and transport contracts.

use std::collections::VecDeque;

use crate::{
    api::admin_operations_route::AdminOperationName,
    contract::{
        CAMERA_LINE_DETECTION_CAMERA_IDS, CameraLineDetectionStatus, VehicleDetection,
        camera_detection_areas_config,
    },
};

use super::{
    admitted_camera_line_detection_refresh::{
        AdmittedCameraLineDetectionEffects, AdmittedCameraLineDetectionIntentionSubmission,
        AdmittedCameraLineDetectionRefresh, CameraLineDetectorMode, CameraLineDetectorToken,
        CameraLineImageToken,
    },
    camera_detection_projection::{
        DetectorJsonValue, DetectorResponseError, empty_detection_status, strip_detection_details,
        successful_detection_status,
    },
    camera_line_detection_refresh::{
        CameraLineDetectionCacheState, CameraLineDetectionFailurePhase,
    },
    camera_line_detection_transport::{
        CAMERA_LINE_DETECTION_TRANSPORT_POLICY, CameraLineDetectionDetectorRequest,
        CameraLineDetectionHttpError, CameraLineDetectionHttpMethod,
        CameraLineDetectionImageBodyRead, CameraLineDetectionImageRequest,
        CameraLineDetectionJsonBodyRead, CameraLineDetectionTransportSelectionError,
        CameraLineDetectorConfiguration, CameraLineDetectorContext, CameraLineDetectorDispatch,
        CameraLineInjectedDetectorInput, DetectorEndpointMissing, detector_response_error_message,
        select_camera_line_detection_transport,
    },
    ownership::SchedulerOwnership,
};

/// classify every failure that can be returned to the admitted actor.
#[derive(Debug, Eq, PartialEq)]
pub enum CameraLineDetectionCommandError {
    CommandSlotOccupied,
    ConfigurationMismatch,
    DetectorBodyRead(String),
    DetectorEndpointMissing,
    DetectorRequest(String),
    DetectorResponse(DetectorResponseError),
    HeaderTimeoutMismatch,
    Http(CameraLineDetectionHttpError),
    ImageBodyRead(String),
    ImageRequest(String),
    TransportSelection(CameraLineDetectionTransportSelectionError),
}

impl CameraLineDetectionCommandError {
    /// return source text for provider failures and bounded adapter text otherwise.
    pub fn source_message(&self) -> String {
        // preserve the accepted transport and detector response strings exactly
        match self {
            Self::CommandSlotOccupied => {
                "Camera line detection command slot is occupied".to_owned()
            }
            Self::ConfigurationMismatch => "Camera detection configuration mismatch".to_owned(),
            Self::DetectorBodyRead(error)
            | Self::DetectorRequest(error)
            | Self::ImageBodyRead(error)
            | Self::ImageRequest(error) => error.clone(),
            Self::DetectorEndpointMissing => DetectorEndpointMissing.source_message().to_owned(),
            Self::DetectorResponse(error) => detector_response_error_message(*error).to_owned(),
            Self::HeaderTimeoutMismatch => {
                "Camera line detection header timeout mismatch".to_owned()
            }
            Self::Http(error) => error.source_message(),
            Self::TransportSelection(
                CameraLineDetectionTransportSelectionError::CatalogMismatch,
            ) => "Camera detection configuration mismatch".to_owned(),
            Self::TransportSelection(CameraLineDetectionTransportSelectionError::UnknownCamera) => {
                "Camera is not configured".to_owned()
            }
            Self::TransportSelection(
                CameraLineDetectionTransportSelectionError::UnsupportedOperation,
            ) => "Camera line detection operation is not supported".to_owned(),
        }
    }
}

/// retain an exact callback token beside a pure transport result.
#[derive(Debug)]
#[must_use = "callback custody must settle through the admitted actor"]
pub struct CameraLineDetectionCallback<T, K> {
    token: K,
    value: T,
}

impl<T, K> CameraLineDetectionCallback<T, K> {
    /// consume callback custody into its exact token and value.
    pub fn into_parts(self) -> (K, T) {
        (self.token, self.value)
    }

    /// borrow the retained callback value without consuming its token.
    pub const fn value(&self) -> &T {
        &self.value
    }
}

impl<T, K: Copy> CameraLineDetectionCallback<T, K> {
    /// copy the opaque actor callback token for equality checks or dispatch.
    pub const fn token(&self) -> K {
        self.token
    }
}

/// expose a borrowed image GET only during synchronous admitted submission.
pub struct CameraLineDetectionImageSubmission<'a> {
    request: &'a CameraLineDetectionImageRequest,
}

impl CameraLineDetectionImageSubmission<'_> {
    /// preserve the source's implicit GET method.
    pub const fn method(&self) -> CameraLineDetectionHttpMethod {
        self.request.method()
    }

    /// return the exact canonical image URL.
    pub fn url(&self) -> &'static str {
        self.request.url()
    }

    /// return the header-only image timeout.
    pub const fn header_timeout_ms(&self) -> i64 {
        self.request.header_timeout_ms()
    }
}

/// expose a borrowed detector POST only during synchronous admitted submission.
pub struct CameraLineDetectionEndpointSubmission<'a, 'endpoint> {
    request: &'a CameraLineDetectionDetectorRequest<'endpoint>,
}

impl CameraLineDetectionEndpointSubmission<'_, '_> {
    /// preserve the source's explicit POST method.
    pub const fn method(&self) -> CameraLineDetectionHttpMethod {
        self.request.method()
    }

    /// return the configured endpoint borrowed by the adapter.
    pub const fn url(&self) -> &str {
        self.request.url()
    }

    /// borrow the exact image bytes submitted as the POST body.
    pub fn body(&self) -> &[u8] {
        self.request.body()
    }

    /// return exact source headers in construction order.
    pub fn headers(&self) -> [(&'static str, &str); 4] {
        self.request.headers()
    }

    /// return the header-only detector timeout.
    pub const fn header_timeout_ms(&self) -> i64 {
        self.request.header_timeout_ms()
    }
}

/// expose borrowed injected input only during synchronous admitted submission.
pub struct CameraLineDetectionInjectedSubmission<'a> {
    input: &'a CameraLineInjectedDetectorInput,
}

impl CameraLineDetectionInjectedSubmission<'_> {
    /// return the exact configured camera identifier.
    pub const fn camera_id(&self) -> &'static str {
        self.input.camera_id()
    }

    /// borrow the original image content type.
    pub fn content_type(&self) -> &str {
        self.input.content_type()
    }

    /// borrow the already-read image bytes.
    pub fn image(&self) -> &[u8] {
        self.input.image()
    }

    /// return the exact canonical image URL.
    pub fn image_url(&self) -> &'static str {
        self.input.image_url()
    }
}

/// restrict executable request views to the fresh owner-gated closure lifetime.
pub enum CameraLineDetectionSubmissionView<'a, 'endpoint> {
    DetectorEndpoint(CameraLineDetectionEndpointSubmission<'a, 'endpoint>),
    DetectorInjected(CameraLineDetectionInjectedSubmission<'a>),
    Image(CameraLineDetectionImageSubmission<'a>),
}

/// carry one exact image observation handle after synchronous submission.
#[must_use = "submitted image headers and body must settle through this observation"]
pub struct CameraLineDetectionImageCommand {
    request: CameraLineDetectionImageRequest,
    token: CameraLineImageToken,
}

impl CameraLineDetectionImageCommand {
    /// return the exact actor callback token for this request.
    pub const fn token(&self) -> CameraLineImageToken {
        self.token
    }

    /// classify already-observed headers without executing image transport.
    pub fn observe_headers(
        self,
        status: u16,
        content_type: Option<String>,
    ) -> Result<
        CameraLineDetectionCallback<CameraLineDetectionPendingImageBody, CameraLineImageToken>,
        CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineImageToken>,
    > {
        // retain the same token on either observed header result
        match self.request.observe_headers(status, content_type) {
            Ok(body) => Ok(CameraLineDetectionCallback {
                token: self.token,
                value: CameraLineDetectionPendingImageBody { body },
            }),
            Err(error) => Err(CameraLineDetectionCallback {
                token: self.token,
                value: CameraLineDetectionCommandError::Http(error),
            }),
        }
    }

    /// preserve one consuming image-header rejection with exact callback custody.
    pub fn fail_headers(
        self,
        error: String,
    ) -> CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineImageToken> {
        CameraLineDetectionCallback {
            token: self.token,
            value: CameraLineDetectionCommandError::ImageRequest(error),
        }
    }

    /// preserve the source image timeout string without synthesizing transport execution.
    pub fn timeout_headers(
        self,
    ) -> CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineImageToken> {
        self.fail_headers("Image request timed out".to_owned())
    }
}

/// retain successful image headers while the external body read remains pending.
#[must_use = "the image body must settle before an actor callback"]
pub struct CameraLineDetectionPendingImageBody {
    body: CameraLineDetectionImageBodyRead,
}

impl CameraLineDetectionPendingImageBody {
    /// complete from bytes already read by an external executor.
    pub fn complete(self, image: Vec<u8>) -> CameraLineDetectorContext {
        self.body.complete(image)
    }

    /// preserve an external image-body failure without advancing to detection.
    pub fn fail(self, error: String) -> CameraLineDetectionCommandError {
        let failure = self.body.fail(error);
        CameraLineDetectionCommandError::ImageBodyRead(failure.error)
    }
}

/// carry one exact detector POST intention and its actor callback token.
#[must_use = "submitted detector headers and body must settle through this observation"]
pub struct CameraLineDetectionEndpointCommand<'a> {
    checked_at: i64,
    request: CameraLineDetectionDetectorRequest<'a>,
    token: CameraLineDetectorToken,
}

impl CameraLineDetectionEndpointCommand<'_> {
    /// return the exact actor callback token for this request.
    pub const fn token(&self) -> CameraLineDetectorToken {
        self.token
    }

    /// classify already-observed headers without executing detector transport.
    pub fn observe_headers(
        self,
        status: u16,
    ) -> Result<
        CameraLineDetectionCallback<
            CameraLineDetectionPendingDetectorBody,
            CameraLineDetectorToken,
        >,
        CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineDetectorToken>,
    > {
        // retain the same token on either observed header result
        match self.request.observe_headers(status) {
            Ok(body) => Ok(CameraLineDetectionCallback {
                token: self.token,
                value: CameraLineDetectionPendingDetectorBody {
                    body,
                    checked_at: self.checked_at,
                },
            }),
            Err(error) => Err(CameraLineDetectionCallback {
                token: self.token,
                value: CameraLineDetectionCommandError::Http(error),
            }),
        }
    }

    /// preserve one consuming detector-header rejection with exact callback custody.
    pub fn fail_headers(
        self,
        error: String,
    ) -> CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineDetectorToken> {
        CameraLineDetectionCallback {
            token: self.token,
            value: CameraLineDetectionCommandError::DetectorRequest(error),
        }
    }

    /// preserve the source detector timeout string without synthesizing transport execution.
    pub fn timeout_headers(
        self,
    ) -> CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineDetectorToken> {
        self.fail_headers("Detector request timed out".to_owned())
    }
}

/// retain successful detector headers while external JSON decoding remains pending.
#[must_use = "the detector body must settle before an actor callback"]
pub struct CameraLineDetectionPendingDetectorBody {
    body: CameraLineDetectionJsonBodyRead,
    checked_at: i64,
}

impl CameraLineDetectionPendingDetectorBody {
    /// validate decoded JSON and project one canonical configured status.
    pub fn complete(
        self,
        body: &DetectorJsonValue,
    ) -> Result<CameraLineDetectionStatus, CameraLineDetectionCommandError> {
        let camera_id = self.body.camera_id();
        let detections = self
            .body
            .complete(body)
            .map_err(CameraLineDetectionCommandError::DetectorResponse)?;
        project_status(camera_id, self.checked_at, &detections)
    }

    /// preserve an external detector-body failure without parsing partial JSON.
    pub fn fail(self, error: String) -> CameraLineDetectionCommandError {
        let failure = self.body.fail(error);
        CameraLineDetectionCommandError::DetectorBodyRead(failure.error)
    }
}

/// carry one exact untimed injected-detector intention and actor callback token.
#[must_use = "submitted injected work must settle through this observation"]
pub struct CameraLineDetectionInjectedCommand {
    checked_at: i64,
    input: CameraLineInjectedDetectorInput,
    token: CameraLineDetectorToken,
}

impl CameraLineDetectionInjectedCommand {
    /// return the exact actor callback token for this input.
    pub const fn token(&self) -> CameraLineDetectorToken {
        self.token
    }

    /// project typed injected output through the canonical geometry contract.
    pub fn complete(
        self,
        detections: Vec<VehicleDetection>,
    ) -> Result<
        CameraLineDetectionCallback<CameraLineDetectionStatus, CameraLineDetectorToken>,
        CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineDetectorToken>,
    > {
        let camera_id = self.input.camera_id();
        // retain callback custody when catalog consistency rejects projection
        match project_status(camera_id, self.checked_at, &detections) {
            Ok(status) => Ok(CameraLineDetectionCallback {
                token: self.token,
                value: status,
            }),
            Err(error) => Err(CameraLineDetectionCallback {
                token: self.token,
                value: error,
            }),
        }
    }

    /// preserve one consuming untimed injected failure with exact callback custody.
    pub fn fail(
        self,
        error: String,
    ) -> CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineDetectorToken> {
        CameraLineDetectionCallback {
            token: self.token,
            value: CameraLineDetectionCommandError::DetectorRequest(error),
        }
    }
}

/// retain executable intention ownership only inside the adapter.
#[must_use = "commands must be consumed exactly once"]
enum CameraLineDetectionCommand<'a> {
    DetectorEndpoint(CameraLineDetectionEndpointCommand<'a>),
    DetectorInjected(CameraLineDetectionInjectedCommand),
    Image(CameraLineDetectionImageCommand),
}

impl<'a> CameraLineDetectionCommand<'a> {
    /// run one synchronous borrowed submission and retain only callback observation custody.
    fn submit<R>(
        self,
        submit: impl for<'request> FnOnce(CameraLineDetectionSubmissionView<'request, 'a>) -> R,
    ) -> (CameraLineDetectionSubmittedObservation<'a>, R) {
        // executable request ownership never leaves this adapter method
        match self {
            Self::DetectorEndpoint(command) => {
                let result = submit(CameraLineDetectionSubmissionView::DetectorEndpoint(
                    CameraLineDetectionEndpointSubmission {
                        request: &command.request,
                    },
                ));
                (
                    CameraLineDetectionSubmittedObservation::DetectorEndpoint(command),
                    result,
                )
            }
            Self::DetectorInjected(command) => {
                let result = submit(CameraLineDetectionSubmissionView::DetectorInjected(
                    CameraLineDetectionInjectedSubmission {
                        input: &command.input,
                    },
                ));
                (
                    CameraLineDetectionSubmittedObservation::DetectorInjected(command),
                    result,
                )
            }
            Self::Image(command) => {
                let result = submit(CameraLineDetectionSubmissionView::Image(
                    CameraLineDetectionImageSubmission {
                        request: &command.request,
                    },
                ));
                (
                    CameraLineDetectionSubmittedObservation::Image(command),
                    result,
                )
            }
        }
    }
}

/// expose only move-only callback observation after admitted synchronous submission.
#[must_use = "submitted callbacks must settle through the admitted actor"]
pub enum CameraLineDetectionSubmittedObservation<'a> {
    DetectorEndpoint(CameraLineDetectionEndpointCommand<'a>),
    DetectorInjected(CameraLineDetectionInjectedCommand),
    Image(CameraLineDetectionImageCommand),
}

/// retain a setup failure with the exact callback stage needed to settle it.
#[must_use = "rejections must be returned to the admitted actor"]
pub enum CameraLineDetectionCommandRejection {
    Detector(CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineDetectorToken>),
    Image(CameraLineDetectionCallback<CameraLineDetectionCommandError, CameraLineImageToken>),
}

/// report whether fresh actor authority handed one intention to its submitter.
pub enum CameraLineDetectionCommandSubmission<'a, R> {
    Submitted {
        observation: CameraLineDetectionSubmittedObservation<'a>,
        result: R,
    },
    AuthorityLost(super::admin_operation_run::AdminOperationEffectAdmissionError),
    Displaced,
    Rejected,
    NotPending,
}

#[derive(Clone, Copy)]
enum CameraLineDetectionAdapterDetector<'a> {
    Endpoint(Option<&'a str>),
    Injected,
}

/// translate admitted actor effects into one externally consumed command at a time.
pub struct CameraLineDetectionCommandAdapter<'a, C> {
    clock: C,
    command: Option<CameraLineDetectionCommand<'a>>,
    detector: CameraLineDetectionAdapterDetector<'a>,
    rejections: VecDeque<CameraLineDetectionCommandRejection>,
}

impl<'a, C> CameraLineDetectionCommandAdapter<'a, C> {
    /// construct endpoint mode from already-read static or synthetic configuration.
    pub const fn endpoint(clock: C, endpoint: Option<&'a str>) -> Self {
        Self {
            clock,
            command: None,
            detector: CameraLineDetectionAdapterDetector::Endpoint(endpoint),
            rejections: VecDeque::new(),
        }
    }

    /// construct injected mode without an endpoint or transport timer.
    pub const fn injected(clock: C) -> Self {
        Self {
            clock,
            command: None,
            detector: CameraLineDetectionAdapterDetector::Injected,
            rejections: VecDeque::new(),
        }
    }

    /// transfer the oldest explicit setup rejection without losing later failures.
    pub fn take_rejection(&mut self) -> Option<CameraLineDetectionCommandRejection> {
        self.rejections.pop_front()
    }

    /// submit the sole intention through its exact actor stage and fresh owner gate.
    pub fn submit_command<R>(
        &mut self,
        actor: &mut AdmittedCameraLineDetectionRefresh<CameraLineDetectionStatus>,
        scheduler: &SchedulerOwnership,
        cache: &mut CameraLineDetectionCacheState<CameraLineDetectionStatus>,
        submit: impl for<'request> FnOnce(CameraLineDetectionSubmissionView<'request, 'a>) -> R,
    ) -> CameraLineDetectionCommandSubmission<'a, R> {
        let Some(command) = self.command.take() else {
            return CameraLineDetectionCommandSubmission::NotPending;
        };
        let submitted = match command {
            CameraLineDetectionCommand::Image(image) => {
                let token = image.token();
                actor.submit_image_intention(
                    scheduler,
                    cache,
                    token,
                    CameraLineDetectionCommand::Image(image),
                    |command| command.submit(submit),
                )
            }
            CameraLineDetectionCommand::DetectorEndpoint(detector) => {
                let token = detector.token();
                actor.submit_detector_intention(
                    scheduler,
                    cache,
                    token,
                    CameraLineDetectionCommand::DetectorEndpoint(detector),
                    |command| command.submit(submit),
                )
            }
            CameraLineDetectionCommand::DetectorInjected(detector) => {
                let token = detector.token();
                actor.submit_detector_intention(
                    scheduler,
                    cache,
                    token,
                    CameraLineDetectionCommand::DetectorInjected(detector),
                    |command| command.submit(submit),
                )
            }
        };
        // only an admitted closure may permanently consume provider intention custody
        match submitted {
            AdmittedCameraLineDetectionIntentionSubmission::Submitted((observation, result)) => {
                CameraLineDetectionCommandSubmission::Submitted {
                    observation,
                    result,
                }
            }
            AdmittedCameraLineDetectionIntentionSubmission::AuthorityLost { intention, source } => {
                drop(intention);
                CameraLineDetectionCommandSubmission::AuthorityLost(source)
            }
            AdmittedCameraLineDetectionIntentionSubmission::Displaced(intention) => {
                drop(intention);
                CameraLineDetectionCommandSubmission::Displaced
            }
            AdmittedCameraLineDetectionIntentionSubmission::Rejected(intention) => {
                self.command = Some(intention);
                CameraLineDetectionCommandSubmission::Rejected
            }
        }
    }

    /// retain a command only when no earlier actor effect still owns the slot.
    fn retain_command(
        &mut self,
        command: CameraLineDetectionCommand<'a>,
        token: CameraLineDetectionRejectionToken,
    ) {
        // an outstanding command always keeps custody and is never overwritten
        if self.command.is_some() {
            self.reject(token, CameraLineDetectionCommandError::CommandSlotOccupied);
            return;
        }
        self.command = Some(command);
    }

    /// enqueue one typed rejection because the effect trait cannot return errors.
    fn reject(
        &mut self,
        token: CameraLineDetectionRejectionToken,
        error: CameraLineDetectionCommandError,
    ) {
        // retain every failure in arrival order instead of overwriting one rejection
        match token {
            CameraLineDetectionRejectionToken::Detector(token) => {
                self.rejections
                    .push_back(CameraLineDetectionCommandRejection::Detector(
                        CameraLineDetectionCallback {
                            token,
                            value: error,
                        },
                    ));
            }
            CameraLineDetectionRejectionToken::Image(token) => {
                self.rejections
                    .push_back(CameraLineDetectionCommandRejection::Image(
                        CameraLineDetectionCallback {
                            token,
                            value: error,
                        },
                    ));
            }
        }
    }
}

enum CameraLineDetectionRejectionToken {
    Detector(CameraLineDetectorToken),
    Image(CameraLineImageToken),
}

impl<'a, C: FnMut() -> i64> AdmittedCameraLineDetectionEffects
    for CameraLineDetectionCommandAdapter<'a, C>
{
    type Error = CameraLineDetectionCommandError;
    type Image = CameraLineDetectorContext;
    type Status = CameraLineDetectionStatus;

    /// snapshot the exact generated active roster in canonical order.
    fn camera_ids(&mut self) -> Vec<String> {
        CAMERA_LINE_DETECTION_CAMERA_IDS
            .iter()
            .map(|camera_id| (*camera_id).to_owned())
            .collect()
    }

    /// read one caller-injected clock sample without timers or runtime access.
    fn now_ms(&mut self) -> i64 {
        (self.clock)()
    }

    /// return exact generated allowed-area IDs for one active camera.
    fn detector_area_allowlist(&mut self, camera_id: &str) -> Option<Vec<String>> {
        let config = camera_detection_areas_config().cameras.get(camera_id)?;
        Some(
            config
                .allowed_areas
                .iter()
                .map(|area| area.id.clone())
                .collect(),
        )
    }

    /// build the source unknown-camera status without entering the cache.
    fn unconfigured_status(&mut self, camera_id: &str, checked_at: i64) -> Self::Status {
        empty_detection_status(
            camera_id,
            checked_at as f64,
            "Camera is not configured".to_owned(),
            None,
        )
    }

    /// retain one exact pure image request or an explicit token-bound rejection.
    fn start_image(
        &mut self,
        camera_id: &str,
        header_timeout_ms: i64,
        token: CameraLineImageToken,
    ) {
        let target = match select_camera_line_detection_transport(
            AdminOperationName::CameraLineDetectionRefresh,
            camera_id,
        ) {
            Ok(target) => target,
            Err(error) => {
                self.reject(
                    CameraLineDetectionRejectionToken::Image(token),
                    CameraLineDetectionCommandError::TransportSelection(error),
                );
                return;
            }
        };
        let request = target.image_request();
        // actor and accepted request must agree on the header-only budget
        if request.header_timeout_ms() != header_timeout_ms {
            self.reject(
                CameraLineDetectionRejectionToken::Image(token),
                CameraLineDetectionCommandError::HeaderTimeoutMismatch,
            );
            return;
        }
        self.retain_command(
            CameraLineDetectionCommand::Image(CameraLineDetectionImageCommand { request, token }),
            CameraLineDetectionRejectionToken::Image(token),
        );
    }

    /// expose whether the future executor receives injected work or an HTTP intention.
    fn detector_mode(&mut self) -> CameraLineDetectorMode {
        // configuration is fixed for the adapter lifetime
        match self.detector {
            CameraLineDetectionAdapterDetector::Endpoint(_) => CameraLineDetectorMode::Endpoint,
            CameraLineDetectionAdapterDetector::Injected => CameraLineDetectorMode::Injected,
        }
    }

    /// retain one exact detector intention after validating actor-derived configuration.
    fn start_detector(
        &mut self,
        camera_id: &str,
        image: Self::Image,
        checked_at: i64,
        allowed_area_ids: &[String],
        header_timeout_ms: Option<i64>,
        token: CameraLineDetectorToken,
    ) {
        let expected_timeout = match self.detector {
            CameraLineDetectionAdapterDetector::Endpoint(_) => {
                Some(CAMERA_LINE_DETECTION_TRANSPORT_POLICY.detector_header_timeout_ms)
            }
            CameraLineDetectionAdapterDetector::Injected => None,
        };
        // injected work is untimed while endpoint headers retain exactly five seconds
        if header_timeout_ms != expected_timeout {
            self.reject(
                CameraLineDetectionRejectionToken::Detector(token),
                CameraLineDetectionCommandError::HeaderTimeoutMismatch,
            );
            return;
        }
        let Some(config) = camera_detection_areas_config().cameras.get(camera_id) else {
            self.reject(
                CameraLineDetectionRejectionToken::Detector(token),
                CameraLineDetectionCommandError::ConfigurationMismatch,
            );
            return;
        };
        // image identity and actor allowlist must still match the canonical row
        if image.camera_id() != camera_id
            || allowed_area_ids
                .iter()
                .map(String::as_str)
                .ne(config.allowed_areas.iter().map(|area| area.id.as_str()))
        {
            self.reject(
                CameraLineDetectionRejectionToken::Detector(token),
                CameraLineDetectionCommandError::ConfigurationMismatch,
            );
            return;
        }
        let configuration = match self.detector {
            CameraLineDetectionAdapterDetector::Endpoint(endpoint) => {
                CameraLineDetectorConfiguration::endpoint(endpoint)
            }
            CameraLineDetectionAdapterDetector::Injected => {
                CameraLineDetectorConfiguration::injected(None)
            }
        };
        let dispatch = match image.prepare_detector(configuration) {
            Ok(dispatch) => dispatch,
            Err(_) => {
                self.reject(
                    CameraLineDetectionRejectionToken::Detector(token),
                    CameraLineDetectionCommandError::DetectorEndpointMissing,
                );
                return;
            }
        };
        let command = match dispatch {
            CameraLineDetectorDispatch::Endpoint(request) => {
                CameraLineDetectionCommand::DetectorEndpoint(CameraLineDetectionEndpointCommand {
                    checked_at,
                    request,
                    token,
                })
            }
            CameraLineDetectorDispatch::Injected(input) => {
                CameraLineDetectionCommand::DetectorInjected(CameraLineDetectionInjectedCommand {
                    checked_at,
                    input,
                    token,
                })
            }
        };
        self.retain_command(command, CameraLineDetectionRejectionToken::Detector(token));
    }

    /// project one source-shaped empty configured status for a failed stage.
    fn fallback_status(
        &mut self,
        camera_id: &str,
        checked_at: i64,
        _phase: CameraLineDetectionFailurePhase,
        error: &Self::Error,
    ) -> Self::Status {
        empty_detection_status(
            camera_id,
            checked_at as f64,
            error.source_message(),
            camera_detection_areas_config().cameras.get(camera_id),
        )
    }

    /// remove optional QA detections before actor publication.
    fn strip_detection_details(&mut self, status: &Self::Status) -> Self::Status {
        strip_detection_details(status)
    }
}

/// project typed detections against the exact generated camera row.
fn project_status(
    camera_id: &str,
    checked_at: i64,
    detections: &[VehicleDetection],
) -> Result<CameraLineDetectionStatus, CameraLineDetectionCommandError> {
    let Some(config) = camera_detection_areas_config().cameras.get(camera_id) else {
        return Err(CameraLineDetectionCommandError::ConfigurationMismatch);
    };
    Ok(successful_detection_status(
        camera_id,
        checked_at as f64,
        config,
        detections,
        false,
    ))
}
