//! Bind canonical development-camera registrations to their existing typed handlers.
//!
//! This boundary neither authenticates nor emits routing errors. It consumes only an
//! already-sealed ordinary resolution plus decoded body/query values, and returns every
//! outer-middleware or decoder condition as a nonterminal handoff.

#[path = "camera_diagnostic_existing_mutation_selectors.rs"]
mod existing_mutation_selectors;
pub(super) use existing_mutation_selectors::{
    CameraDiagnosticExistingMutationRoute, select_camera_ai_mutation,
    select_camera_diagnostic_mutation,
};
#[path = "camera_diagnostic_mutation_selectors.rs"]
mod mutation_selectors;
pub(super) use mutation_selectors::select_owner_camera_detect_current;

use crate::{
    contract::{WsfStatus, generated_backend_operations::BackendHttpOperation},
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentityEffects},
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
    },
};

use super::{
    camera_ai_mutation::{
        CameraAiMutationAdmission, CameraAiMutationEffects, CameraAiMutationRequest,
        CameraAiMutationResponse, decode_camera_ai_start_body, mutate_camera_ai_route,
    },
    camera_ai_read_application::{
        CameraAiExpectedFailure, CameraAiQueryEntry, CameraAiReadEffects, CameraAiReadRequest,
        handle_owner_camera_trial_review,
    },
    camera_ai_read_wire::{
        CameraAiReadMethod, CameraAiWireResponse, encode_camera_ai_read_response,
        read_owner_camera_ai_route,
    },
    camera_capture_mutation::{
        CameraCaptureAdmission, CameraCaptureMutation, CameraCaptureMutationEffects,
        CameraCaptureRateInput,
    },
    camera_capture_mutation_wire::{
        CameraCaptureMutationWireResponse, mutate_camera_capture_route,
    },
    camera_detect_current::{
        CameraDetectCurrentAdmission, CameraDetectCurrentEffects, CameraDetectCurrentRateInput,
        detect_current_image,
    },
    camera_detect_current_wire::{CameraDetectCurrentWireResponse, encode_camera_detect_current},
    camera_diagnostic_document_mutation::{
        CameraDiagnosticDocumentMutationEffects, CameraDiagnosticJsonValue,
        CameraDiagnosticMutationAdmission, CameraDiagnosticRateInput,
    },
    camera_diagnostic_document_mutation_wire::{
        CameraDiagnosticDocumentMutationRouteError, CameraDiagnosticDocumentMutationWireResponse,
        save_camera_annotations_route, save_camera_benchmark_labels_route,
    },
    camera_diagnostic_read_wire::{
        CameraDiagnosticRouteError, CameraDiagnosticWireMethod, CameraDiagnosticWireResponse,
        read_owner_camera_diagnostic_route, read_public_camera_diagnostic_route,
    },
    camera_diagnostic_reads::{
        CameraDiagnosticDocument, CameraDiagnosticRead, CameraDiagnosticReadEffects,
        CameraDiagnosticReadRate, DevelopmentCameraDiagnostics, PublicCameraDiagnosticRead,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolution, OrdinaryApiResolutionKind,
        RouteParameterDecodeError,
    },
    public_schedule_json::ScheduleWireError,
};

const PUBLIC_ANNOTATIONS: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-detection-areas-json";
const PUBLIC_OVERRIDES: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-display-overrides-json";
const PUBLIC_BENCHMARK: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-json";
const PUBLIC_LABELS: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-labels-json";
const PUBLIC_CAPTURES: &str = "http.api-debug-camera.get.api-debug-camera-detection-capture-runs";
const PUBLIC_FRAME: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-frame-filename";

const AI_CROP_PREVIEW: &str =
    "http.api-admin-camera-ai.post.api-admin-camera-detection-crop-preview";
const AI_STATUS: &str = "http.api-admin-camera-ai.get.api-admin-camera-detection-ai";
const AI_START_RUN: &str = "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-runs";
const AI_RUN: &str = "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-runs-runid";
const AI_ARTIFACT: &str =
    "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-runs-runid-artifacts-artifactid";
const AI_RESET: &str = "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-reset";
const AI_TRIAL_REVIEWS: &str =
    "http.api-admin-camera-ai.get.api-admin-camera-detection-ai-trial-reviews";
const AI_SAVE_TRIAL_REVIEW: &str =
    "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-trial-reviews";

const OWNER_ANNOTATIONS: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-detection-areas-json";
const OWNER_OVERRIDES: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-display-overrides-json";
const SAVE_ANNOTATIONS: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-save-annotations";
const OWNER_BENCHMARK: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-json";
const OWNER_LABELS: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-labels-json";
const OWNER_CAPTURES: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-capture-runs";
const START_CAPTURE: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-capture-runs";
const STOP_CAPTURE: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-capture-runs-sessionid-stop";
const IMPORT_CAPTURE: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-capture-runs-sessionid-import";
const DELETE_CAPTURE: &str =
    "http.api-admin-camera-debug.delete.api-admin-camera-detection-capture-runs-sessionid";
const OWNER_FRAME: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-frame-filename";
const SAVE_LABELS: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-save-benchmark-labels";
const DETECT_CURRENT: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-detect-current-image";

/// Decoded body variants supplied by the already-selected ordinary JSON boundary.
pub enum CameraDiagnosticDispatchBody {
    None,
    AdminConfirmation(AdminTypedConfirmationBody),
    DiagnosticJson(CameraDiagnosticJsonValue),
}

/// Typed request values retained after common query/body decoding.
pub struct CameraDiagnosticDispatchInput<'request> {
    pub body: CameraDiagnosticDispatchBody,
    pub query: &'request [CameraAiQueryEntry<'request>],
}

impl<'request> CameraDiagnosticDispatchInput<'request> {
    /// Construct an input for a route whose registered handler does not consume a body.
    pub const fn without_body() -> Self {
        Self {
            body: CameraDiagnosticDispatchBody::None,
            query: &[],
        }
    }
}

/// Body profile still owed by the existing common JSON decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticBodyProfile {
    AdminConfirmation,
    DiagnosticJson,
}

/// A nonterminal return to an already-installed outer routing or decoder owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticDispatchHandoff {
    OrdinaryMiddleware,
    NotCameraDiagnostic,
    PublicGetGuard,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
    BodyDecoder(CameraDiagnosticBodyProfile),
}

/// Exact handler family selected from one canonical registered operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticRouteFamily {
    PublicRead,
    OwnerRead,
    AiRead,
    AiMutation,
    TrialReview,
    DocumentMutation,
    CaptureMutation,
    DetectCurrent,
}

/// A canonical route ready for one existing handler, or a nonterminal handoff.
pub enum CameraDiagnosticDispatch<'request> {
    Route(CameraDiagnosticRoute<'request>),
    Handoff(CameraDiagnosticDispatchHandoff),
}

/// Every generated development-camera registration grouped by its actual handler owner.
pub enum CameraDiagnosticRoute<'request> {
    PublicRead(PublicCameraDiagnosticRoute),
    OwnerRead(OwnerCameraDiagnosticRoute),
    AiRead(OwnerCameraAiReadRoute<'request>),
    AiMutation(OwnerCameraAiMutationRoute),
    TrialReview(OwnerCameraTrialReviewRoute),
    DocumentMutation(OwnerCameraDocumentMutationRoute),
    CaptureMutation(OwnerCameraCaptureMutationRoute),
    DetectCurrent(OwnerCameraDetectCurrentRoute),
}

impl CameraDiagnosticRoute<'_> {
    /// Return the selected handler family without consuming its typed request.
    pub const fn family(&self) -> CameraDiagnosticRouteFamily {
        match self {
            Self::PublicRead(_) => CameraDiagnosticRouteFamily::PublicRead,
            Self::OwnerRead(_) => CameraDiagnosticRouteFamily::OwnerRead,
            Self::AiRead(_) => CameraDiagnosticRouteFamily::AiRead,
            Self::AiMutation(_) => CameraDiagnosticRouteFamily::AiMutation,
            Self::TrialReview(_) => CameraDiagnosticRouteFamily::TrialReview,
            Self::DocumentMutation(_) => CameraDiagnosticRouteFamily::DocumentMutation,
            Self::CaptureMutation(_) => CameraDiagnosticRouteFamily::CaptureMutation,
            Self::DetectCurrent(_) => CameraDiagnosticRouteFamily::DetectCurrent,
        }
    }

    /// Return the exact generated operation retained by the ordinary resolver.
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        match self {
            Self::PublicRead(route) => route.operation,
            Self::OwnerRead(route) => route.operation,
            Self::AiRead(route) => route.operation,
            Self::AiMutation(route) => route.operation,
            Self::TrialReview(route) => route.operation,
            Self::DocumentMutation(route) => route.operation,
            Self::CaptureMutation(route) => route.operation,
            Self::DetectCurrent(route) => route.operation,
        }
    }
}

/// A canonical owner-only development operation on the completed trial's human labels.
pub struct OwnerCameraTrialReviewRoute {
    operation: &'static BackendHttpOperation,
    environment: DevelopmentCameraDiagnostics,
    method: CameraAiReadMethod,
}

impl OwnerCameraTrialReviewRoute {
    /// Preserve implicit HEAD suppression without changing the admitted operation.
    pub const fn method(&self) -> CameraAiReadMethod {
        self.method
    }

    /// Run exactly one runtime-owned review effect through the existing owner and limiter gates.
    pub async fn execute<E, F>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
        rate: CameraDiagnosticReadRate<'_>,
        operation: impl FnOnce() -> F,
    ) -> Result<CameraAiWireResponse, ScheduleWireError>
    where
        E: OwnerIdentityEffects,
        F: core::future::Future<Output = Result<Vec<u8>, CameraAiExpectedFailure<'static>>>,
    {
        encode_camera_ai_read_response(
            handle_owner_camera_trial_review(
                self.environment,
                authorizer,
                user,
                status,
                effects,
                rate,
                operation,
            )
            .await,
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum OwnedCameraDiagnosticRead {
    Document(CameraDiagnosticDocument),
    CaptureRuns,
    BenchmarkFrame { filename: String },
}

impl OwnedCameraDiagnosticRead {
    /// Borrow an owned route parameter only for the duration of the actual handler call.
    fn borrowed(&self) -> CameraDiagnosticRead<'_> {
        match self {
            Self::Document(document) => CameraDiagnosticRead::Document(*document),
            Self::CaptureRuns => CameraDiagnosticRead::CaptureRuns,
            Self::BenchmarkFrame { filename } => CameraDiagnosticRead::BenchmarkFrame { filename },
        }
    }
}

/// One guarded public GET routed to the existing raw diagnostic read handler.
pub struct PublicCameraDiagnosticRoute {
    operation: &'static BackendHttpOperation,
    permit: PublicCameraDiagnosticRead,
    request: OwnedCameraDiagnosticRead,
}

impl PublicCameraDiagnosticRoute {
    /// Execute through the public GET guard and shared diagnostic limiter.
    pub async fn execute<E: CameraDiagnosticReadEffects>(
        self,
        rate: CameraDiagnosticReadRate<'_>,
        effects: &E,
    ) -> Result<CameraDiagnosticWireResponse, CameraDiagnosticRouteError<E::Error>> {
        let Self {
            operation: _,
            permit,
            request,
        } = self;
        read_public_camera_diagnostic_route(permit, request.borrowed(), rate, effects).await
    }
}

/// One owner read retaining the development proof and GET/HEAD response variant.
pub struct OwnerCameraDiagnosticRoute {
    operation: &'static BackendHttpOperation,
    environment: DevelopmentCameraDiagnostics,
    method: CameraDiagnosticWireMethod,
    request: OwnedCameraDiagnosticRead,
}

impl OwnerCameraDiagnosticRoute {
    /// Preserve the registered GET/HEAD transmission branch for the transport owner.
    pub const fn method(&self) -> CameraDiagnosticWireMethod {
        self.method
    }

    /// Authorize inside the actual owner handler before using the shared limiter or effects.
    pub async fn execute<E>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        rate: CameraDiagnosticReadRate<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<
        CameraDiagnosticWireResponse,
        CameraDiagnosticRouteError<<E as CameraDiagnosticReadEffects>::Error>,
    >
    where
        E: CameraDiagnosticReadEffects + crate::http::application_owner::OwnerIdentityEffects,
    {
        let Self {
            operation: _,
            environment,
            method: _,
            request,
        } = self;
        read_owner_camera_diagnostic_route(
            environment,
            authorizer,
            user,
            request.borrowed(),
            rate,
            status,
            effects,
        )
        .await
    }
}

enum OwnedCameraAiRead {
    Status,
    Run { run_id: String },
    Artifact { run_id: String, artifact_id: String },
}

impl OwnedCameraAiRead {
    /// Borrow decoded query and path values only for the actual AI read call.
    fn borrowed<'route, 'request>(
        &'route self,
        query: &'request [CameraAiQueryEntry<'request>],
    ) -> CameraAiReadRequest<'route>
    where
        'request: 'route,
    {
        match self {
            Self::Status => CameraAiReadRequest::Status { query },
            Self::Run { run_id } => CameraAiReadRequest::Run { run_id },
            Self::Artifact {
                run_id,
                artifact_id,
            } => CameraAiReadRequest::Artifact {
                run_id,
                artifact_id,
            },
        }
    }
}

/// One owner AI GET/HEAD retaining typed pagination and decoded opaque identifiers.
pub struct OwnerCameraAiReadRoute<'request> {
    operation: &'static BackendHttpOperation,
    environment: DevelopmentCameraDiagnostics,
    method: CameraAiReadMethod,
    request: OwnedCameraAiRead,
    query: &'request [CameraAiQueryEntry<'request>],
}

impl OwnerCameraAiReadRoute<'_> {
    /// Preserve the registered GET/HEAD transmission branch for the transport owner.
    pub const fn method(&self) -> CameraAiReadMethod {
        self.method
    }

    /// Authorize and execute through the existing AI read application and wire boundary.
    pub async fn execute<E: CameraAiReadEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
        rate: CameraDiagnosticReadRate<'_>,
    ) -> Result<CameraAiWireResponse, ScheduleWireError> {
        let Self {
            operation: _,
            environment,
            method: _,
            request,
            query,
        } = self;
        read_owner_camera_ai_route(
            environment,
            authorizer,
            user,
            request.borrowed(query),
            status,
            effects,
            rate,
        )
        .await
    }
}

/// One owner AI POST retaining its exact decoded body variant.
pub struct OwnerCameraAiMutationRoute {
    operation: &'static BackendHttpOperation,
    environment: DevelopmentCameraDiagnostics,
    request: CameraAiMutationRequest,
}

impl OwnerCameraAiMutationRoute {
    /// Execute with owner authorization and the existing owner-AI limiter ordering.
    pub async fn execute<E: CameraAiMutationEffects>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        admission: CameraAiMutationAdmission<'_>,
        status: impl FnMut() -> WsfStatus,
        effects: &E,
    ) -> Result<CameraAiMutationResponse, ScheduleWireError> {
        mutate_camera_ai_route(
            self.environment,
            authorizer,
            user,
            self.request,
            admission,
            status,
            effects,
        )
        .await
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CameraDocumentMutationKind {
    Annotations,
    BenchmarkLabels,
}

/// One editable owner document retaining its already-decoded JSON value.
pub struct OwnerCameraDocumentMutationRoute {
    operation: &'static BackendHttpOperation,
    environment: DevelopmentCameraDiagnostics,
    kind: CameraDocumentMutationKind,
    body: CameraDiagnosticJsonValue,
}

impl OwnerCameraDocumentMutationRoute {
    /// Authorize and execute through the selected existing document route.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        limits: &CameraDiagnosticRateLimits,
        rate: CameraDiagnosticRateInput,
        effects: &E,
        status: S,
    ) -> Result<
        CameraDiagnosticDocumentMutationWireResponse,
        CameraDiagnosticDocumentMutationRouteError<E::MutationError>,
    >
    where
        E: CameraDiagnosticDocumentMutationEffects,
        S: FnOnce() -> WsfStatus,
    {
        let admission = CameraDiagnosticMutationAdmission {
            environment: self.environment,
            authorizer,
            user,
            limits,
            rate,
        };
        match self.kind {
            CameraDocumentMutationKind::Annotations => {
                save_camera_annotations_route(admission, self.body, effects, status).await
            }
            CameraDocumentMutationKind::BenchmarkLabels => {
                save_camera_benchmark_labels_route(admission, self.body, effects, status).await
            }
        }
    }
}

enum OwnedCameraCaptureMutation {
    Start { body: CameraDiagnosticJsonValue },
    Stop { session_id: String },
    Import { session_id: String },
    Delete { session_id: String },
}

/// One owner capture lifecycle operation retaining decoded body or session identity.
pub struct OwnerCameraCaptureMutationRoute {
    operation: &'static BackendHttpOperation,
    environment: DevelopmentCameraDiagnostics,
    request: OwnedCameraCaptureMutation,
}

impl OwnerCameraCaptureMutationRoute {
    /// Execute through owner authorization and both existing camera limiters.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        limits: &CameraDiagnosticRateLimits,
        rate: CameraCaptureRateInput,
        effects: &E,
        status: S,
    ) -> Result<CameraCaptureMutationWireResponse, ScheduleWireError>
    where
        E: CameraCaptureMutationEffects,
        S: FnOnce() -> WsfStatus,
    {
        let admission = CameraCaptureAdmission {
            environment: self.environment,
            authorizer,
            user,
            limits,
            rate,
        };
        match self.request {
            OwnedCameraCaptureMutation::Start { body } => {
                mutate_camera_capture_route(
                    admission,
                    CameraCaptureMutation::Start { body },
                    effects,
                    status,
                )
                .await
            }
            OwnedCameraCaptureMutation::Stop { session_id } => {
                mutate_camera_capture_route(
                    admission,
                    CameraCaptureMutation::Stop {
                        session_id: &session_id,
                    },
                    effects,
                    status,
                )
                .await
            }
            OwnedCameraCaptureMutation::Import { session_id } => {
                mutate_camera_capture_route(
                    admission,
                    CameraCaptureMutation::Import {
                        session_id: &session_id,
                    },
                    effects,
                    status,
                )
                .await
            }
            OwnedCameraCaptureMutation::Delete { session_id } => {
                mutate_camera_capture_route(
                    admission,
                    CameraCaptureMutation::Delete {
                        session_id: &session_id,
                    },
                    effects,
                    status,
                )
                .await
            }
        }
    }
}

/// One owner one-shot detector call retaining the typed diagnostic JSON body.
pub struct OwnerCameraDetectCurrentRoute {
    operation: &'static BackendHttpOperation,
    environment: DevelopmentCameraDiagnostics,
    body: CameraDiagnosticJsonValue,
}

impl OwnerCameraDetectCurrentRoute {
    /// Execute the existing detector handler and its raw wire encoder without new effects.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        limits: &CameraDiagnosticRateLimits,
        rate: CameraDetectCurrentRateInput,
        effects: &E,
        status: S,
    ) -> Result<CameraDetectCurrentWireResponse, ScheduleWireError>
    where
        E: CameraDetectCurrentEffects,
        S: FnOnce() -> WsfStatus,
    {
        let admission = CameraDetectCurrentAdmission {
            environment: self.environment,
            authorizer,
            user,
            limits,
            rate,
        };
        let response = detect_current_image(admission, self.body, effects, status).await;
        encode_camera_detect_current(response)
    }
}

/// Dispatch one canonical registered camera operation without owning any error response.
pub fn dispatch_camera_diagnostic<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    environment: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'request>,
) -> CameraDiagnosticDispatch<'request> {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => {
            return CameraDiagnosticDispatch::Handoff(
                CameraDiagnosticDispatchHandoff::OrdinaryMiddleware,
            );
        }
    };
    match operation.surface {
        "api-debug-camera" | "api-admin-camera-ai" | "api-admin-camera-debug" => {}
        _ => {
            return CameraDiagnosticDispatch::Handoff(
                CameraDiagnosticDispatchHandoff::NotCameraDiagnostic,
            );
        }
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return CameraDiagnosticDispatch::Handoff(
                CameraDiagnosticDispatchHandoff::RouteParameters(error),
            );
        }
    };
    let method = resolution.ingress().request().method;
    dispatch_registered_camera(operation, method, environment, parameters, input)
}

/// Bind one generated camera operation to its already-owned typed handler family.
fn dispatch_registered_camera<'request>(
    operation: &'static BackendHttpOperation,
    method: &str,
    environment: DevelopmentCameraDiagnostics,
    parameters: Vec<super::ordinary_api_dispatch::DecodedRouteParameter<'_>>,
    input: CameraDiagnosticDispatchInput<'request>,
) -> CameraDiagnosticDispatch<'request> {
    let CameraDiagnosticDispatchInput { body, query } = input;
    let route = match operation.id {
        PUBLIC_ANNOTATIONS | PUBLIC_OVERRIDES | PUBLIC_BENCHMARK | PUBLIC_LABELS
        | PUBLIC_CAPTURES | PUBLIC_FRAME => {
            let Some(permit) = PublicCameraDiagnosticRead::admit(Some(environment), method) else {
                return CameraDiagnosticDispatch::Handoff(
                    CameraDiagnosticDispatchHandoff::PublicGetGuard,
                );
            };
            let request = match diagnostic_read(operation.id, &parameters) {
                Ok(request) => request,
                Err(handoff) => return CameraDiagnosticDispatch::Handoff(handoff),
            };
            CameraDiagnosticRoute::PublicRead(PublicCameraDiagnosticRoute {
                operation,
                permit,
                request,
            })
        }
        OWNER_ANNOTATIONS | OWNER_OVERRIDES | OWNER_BENCHMARK | OWNER_LABELS | OWNER_CAPTURES
        | OWNER_FRAME => {
            let request = match diagnostic_read(operation.id, &parameters) {
                Ok(request) => request,
                Err(handoff) => return CameraDiagnosticDispatch::Handoff(handoff),
            };
            CameraDiagnosticRoute::OwnerRead(OwnerCameraDiagnosticRoute {
                operation,
                environment,
                method: diagnostic_wire_method(method),
                request,
            })
        }
        AI_STATUS | AI_RUN | AI_ARTIFACT => {
            let request = match ai_read(operation.id, &parameters) {
                Ok(request) => request,
                Err(handoff) => return CameraDiagnosticDispatch::Handoff(handoff),
            };
            CameraDiagnosticRoute::AiRead(OwnerCameraAiReadRoute {
                operation,
                environment,
                method: ai_read_method(method),
                request,
                query,
            })
        }
        // hold trial review operations apart from paid manual AI mutations
        AI_TRIAL_REVIEWS | AI_SAVE_TRIAL_REVIEW => {
            CameraDiagnosticRoute::TrialReview(OwnerCameraTrialReviewRoute {
                operation,
                environment,
                method: ai_read_method(method),
            })
        }
        AI_CROP_PREVIEW | AI_START_RUN | AI_RESET => {
            let request = match ai_mutation(operation.id, body) {
                Ok(request) => request,
                Err(handoff) => return CameraDiagnosticDispatch::Handoff(handoff),
            };
            CameraDiagnosticRoute::AiMutation(OwnerCameraAiMutationRoute {
                operation,
                environment,
                request,
            })
        }
        SAVE_ANNOTATIONS | SAVE_LABELS => {
            let body = match diagnostic_body(body) {
                Ok(body) => body,
                Err(handoff) => return CameraDiagnosticDispatch::Handoff(handoff),
            };
            let kind = match operation.id {
                SAVE_ANNOTATIONS => CameraDocumentMutationKind::Annotations,
                SAVE_LABELS => CameraDocumentMutationKind::BenchmarkLabels,
                _ => unreachable!("document operation selected above"),
            };
            CameraDiagnosticRoute::DocumentMutation(OwnerCameraDocumentMutationRoute {
                operation,
                environment,
                kind,
                body,
            })
        }
        START_CAPTURE | STOP_CAPTURE | IMPORT_CAPTURE | DELETE_CAPTURE => {
            let request = match capture_mutation(operation.id, &parameters, body) {
                Ok(request) => request,
                Err(handoff) => return CameraDiagnosticDispatch::Handoff(handoff),
            };
            CameraDiagnosticRoute::CaptureMutation(OwnerCameraCaptureMutationRoute {
                operation,
                environment,
                request,
            })
        }
        DETECT_CURRENT => {
            let body = match diagnostic_body(body) {
                Ok(body) => body,
                Err(handoff) => return CameraDiagnosticDispatch::Handoff(handoff),
            };
            CameraDiagnosticRoute::DetectCurrent(OwnerCameraDetectCurrentRoute {
                operation,
                environment,
                body,
            })
        }
        _ => {
            return CameraDiagnosticDispatch::Handoff(
                CameraDiagnosticDispatchHandoff::NotCameraDiagnostic,
            );
        }
    };
    CameraDiagnosticDispatch::Route(route)
}

/// Select the exact raw read request shared by public and owner debugger routers.
fn diagnostic_read(
    operation_id: &str,
    parameters: &[super::ordinary_api_dispatch::DecodedRouteParameter<'_>],
) -> Result<OwnedCameraDiagnosticRead, CameraDiagnosticDispatchHandoff> {
    match operation_id {
        PUBLIC_ANNOTATIONS | OWNER_ANNOTATIONS => Ok(OwnedCameraDiagnosticRead::Document(
            CameraDiagnosticDocument::Annotations,
        )),
        PUBLIC_OVERRIDES | OWNER_OVERRIDES => Ok(OwnedCameraDiagnosticRead::Document(
            CameraDiagnosticDocument::DisplayOverrides,
        )),
        PUBLIC_BENCHMARK | OWNER_BENCHMARK => Ok(OwnedCameraDiagnosticRead::Document(
            CameraDiagnosticDocument::BenchmarkManifest,
        )),
        PUBLIC_LABELS | OWNER_LABELS => Ok(OwnedCameraDiagnosticRead::Document(
            CameraDiagnosticDocument::BenchmarkLabels,
        )),
        PUBLIC_CAPTURES | OWNER_CAPTURES => Ok(OwnedCameraDiagnosticRead::CaptureRuns),
        PUBLIC_FRAME | OWNER_FRAME => Ok(OwnedCameraDiagnosticRead::BenchmarkFrame {
            filename: parameter(parameters, "filename")?,
        }),
        _ => unreachable!("read operation selected above"),
    }
}

/// Select one AI read while retaining typed query parsing for the status handler.
fn ai_read(
    operation_id: &str,
    parameters: &[super::ordinary_api_dispatch::DecodedRouteParameter<'_>],
) -> Result<OwnedCameraAiRead, CameraDiagnosticDispatchHandoff> {
    match operation_id {
        AI_STATUS => Ok(OwnedCameraAiRead::Status),
        AI_RUN => Ok(OwnedCameraAiRead::Run {
            run_id: parameter(parameters, "runId")?,
        }),
        AI_ARTIFACT => Ok(OwnedCameraAiRead::Artifact {
            run_id: parameter(parameters, "runId")?,
            artifact_id: parameter(parameters, "artifactId")?,
        }),
        _ => unreachable!("AI read operation selected above"),
    }
}

/// Preserve the exact body representation expected by each existing AI mutation handler.
fn ai_mutation(
    operation_id: &str,
    body: CameraDiagnosticDispatchBody,
) -> Result<CameraAiMutationRequest, CameraDiagnosticDispatchHandoff> {
    match (operation_id, body) {
        (AI_CROP_PREVIEW, CameraDiagnosticDispatchBody::AdminConfirmation(body)) => {
            Ok(CameraAiMutationRequest::CropPreview(body))
        }
        (AI_START_RUN, CameraDiagnosticDispatchBody::None) => Ok(CameraAiMutationRequest::StartRun),
        (AI_START_RUN, CameraDiagnosticDispatchBody::AdminConfirmation(body)) => {
            Ok(decode_camera_ai_start_body(body))
        }
        (AI_START_RUN, CameraDiagnosticDispatchBody::DiagnosticJson(body)) => {
            Ok(decode_camera_ai_start_json(body))
        }
        (AI_RESET, CameraDiagnosticDispatchBody::AdminConfirmation(body)) => {
            Ok(CameraAiMutationRequest::Reset(body))
        }
        (AI_CROP_PREVIEW | AI_RESET, _) => Err(CameraDiagnosticDispatchHandoff::BodyDecoder(
            CameraDiagnosticBodyProfile::AdminConfirmation,
        )),
        _ => unreachable!("AI mutation operation selected above"),
    }
}

/// decode the common diagnostic JSON profile without accepting any caller-owned image input.
fn decode_camera_ai_start_json(body: CameraDiagnosticJsonValue) -> CameraAiMutationRequest {
    let CameraDiagnosticJsonValue::Object(entries) = body else {
        return CameraAiMutationRequest::InvalidStartRun;
    };
    // preserve the historical empty object as a full diagnostic request
    if entries.is_empty() {
        return CameraAiMutationRequest::StartRun;
    }
    let [(key, CameraDiagnosticJsonValue::String(camera_id))] = entries.as_slice() else {
        return CameraAiMutationRequest::InvalidStartRun;
    };
    // mirror the shared request grammar before the mutation application takes custody
    if key != "cameraId"
        || camera_id.is_empty()
        || camera_id.len() > 16
        || !camera_id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return CameraAiMutationRequest::InvalidStartRun;
    }
    CameraAiMutationRequest::StartCamera(camera_id.clone())
}

/// Preserve decoded capture JSON for start and decoded opaque identities for lifecycle routes.
fn capture_mutation(
    operation_id: &str,
    parameters: &[super::ordinary_api_dispatch::DecodedRouteParameter<'_>],
    body: CameraDiagnosticDispatchBody,
) -> Result<OwnedCameraCaptureMutation, CameraDiagnosticDispatchHandoff> {
    match operation_id {
        START_CAPTURE => Ok(OwnedCameraCaptureMutation::Start {
            body: diagnostic_body(body)?,
        }),
        STOP_CAPTURE => Ok(OwnedCameraCaptureMutation::Stop {
            session_id: parameter(parameters, "sessionId")?,
        }),
        IMPORT_CAPTURE => Ok(OwnedCameraCaptureMutation::Import {
            session_id: parameter(parameters, "sessionId")?,
        }),
        DELETE_CAPTURE => Ok(OwnedCameraCaptureMutation::Delete {
            session_id: parameter(parameters, "sessionId")?,
        }),
        _ => unreachable!("capture operation selected above"),
    }
}

/// Require the ordinary camera JSON decoder without emitting a local error response.
fn diagnostic_body(
    body: CameraDiagnosticDispatchBody,
) -> Result<CameraDiagnosticJsonValue, CameraDiagnosticDispatchHandoff> {
    match body {
        CameraDiagnosticDispatchBody::DiagnosticJson(body) => Ok(body),
        _ => Err(CameraDiagnosticDispatchHandoff::BodyDecoder(
            CameraDiagnosticBodyProfile::DiagnosticJson,
        )),
    }
}

/// Copy one actual decoded route component, never its encoded request spelling.
fn parameter(
    parameters: &[super::ordinary_api_dispatch::DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, CameraDiagnosticDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(CameraDiagnosticDispatchHandoff::MissingRouteParameter(name))
}

/// Project the already-matched owner diagnostic GET/HEAD registration.
fn diagnostic_wire_method(method: &str) -> CameraDiagnosticWireMethod {
    match method {
        "HEAD" => CameraDiagnosticWireMethod::Head,
        _ => CameraDiagnosticWireMethod::Get,
    }
}

/// Project the already-matched owner AI GET/HEAD registration.
fn ai_read_method(method: &str) -> CameraAiReadMethod {
    match method {
        "HEAD" => CameraAiReadMethod::Head,
        "POST" => CameraAiReadMethod::Post,
        _ => CameraAiReadMethod::Get,
    }
}

#[cfg(test)]
#[path = "camera_diagnostic_dispatch_tests.rs"]
mod tests;
