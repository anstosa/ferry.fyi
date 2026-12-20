//! Serve owner-verified local previews from the current saved annotation file only.

use super::{
    InvalidOutput, Output,
    camera_capture_runtime::CameraCaptureRuntime,
    camera_debug_detect,
    camera_diagnostic_runtime::Manual,
    camera_diagnostic_store::Error as StorageError,
    feature_auth::{FeatureAuth, FeatureAuthFailure},
    openai_camera_annotation_json::Canonical,
    openai_camera_prepare::{Geometry, Processor, lower_hash},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use ferry_application::{
    api::{
        camera_ai_mutation::{
            CameraAiCropPreview, CameraAiMutationAdmission, CameraAiMutationEffects,
            CameraAiMutationFailure,
        },
        camera_ai_read_application::{
            CameraAiArtifactReply, CameraAiExpectedFailure, CameraAiQueryEntry, CameraAiQueryValue,
            CameraAiReadEffects,
        },
        camera_ai_read_wire::{CameraAiReadMethod, CameraAiWireResponse},
        camera_capture_lifecycle_service::CameraCaptureLifecycleApplication,
        camera_capture_mutation::{CameraCaptureFailure, CameraCaptureRateInput},
        camera_capture_mutation_wire::CameraCaptureMutationWireResponse,
        camera_capture_summary_service::list_camera_capture_runs,
        camera_capture_validation::CameraCaptureValidationEffects,
        camera_detect_current::{
            CameraDetectCurrentEffects, CameraDetectCurrentFailure, CameraDetectCurrentRateInput,
            CameraDetectorImage, CameraDetectorMask,
        },
        camera_detect_current_wire::CameraDetectCurrentWireResponse,
        camera_diagnostic_dispatch::{
            CameraDiagnosticDispatch, CameraDiagnosticDispatchBody, CameraDiagnosticDispatchInput,
            CameraDiagnosticRoute, dispatch_camera_diagnostic,
        },
        camera_diagnostic_document_mutation::{
            CameraDiagnosticBenchmarkFrame, CameraDiagnosticBenchmarkInputs,
            CameraDiagnosticDocumentMutationEffects, CameraDiagnosticJsonValue,
            CameraDiagnosticRateInput, CameraDiagnosticWritableDocument,
            is_camera_detection_areas_config,
        },
        camera_diagnostic_document_mutation_wire::{
            CameraDiagnosticDocumentMutationWireResponse, encode_camera_diagnostic_document,
        },
        camera_diagnostic_read_wire::{CameraDiagnosticWireMethod, CameraDiagnosticWireResponse},
        camera_diagnostic_reads::{
            CameraCaptureRunSummary, CameraDiagnosticDocument, CameraDiagnosticFrame,
            CameraDiagnosticReadEffects, CameraDiagnosticReadRate, DevelopmentCameraDiagnostics,
        },
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        ordinary_camera_ai_mutation_application::{
            OrdinaryCameraAiMutationPorts, execute_ordinary_camera_ai_mutation_terminal,
        },
    },
    contract::{
        WsfStatus,
        generated_camera_diagnostics::{
            OpenaiCameraCropPreviewSource, OpenaiDiagnosticRun, OpenaiDiagnosticStatus,
        },
    },
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        buffered_response_writer::{
            BufferedHeaderName as Name, BufferedHeaderValue as Header, BufferedResponseHeaders,
            BufferedResponseSink, write_buffered_response,
        },
        cache::CacheHeaders,
        camera_diagnostic_rate::CameraDiagnosticRateLimits,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::IpPartition,
    },
};
use ring::hmac;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    env, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::Semaphore,
};

const MAX_SAVED_ANNOTATIONS: u64 = 2 * 1024 * 1024;
const MAX_CAMERA_DOCUMENT: u64 = 4 * 1024 * 1024;
const MAX_BENCHMARK_FRAME: u64 = 16 * 1024 * 1024;
const MAX_DEBUGGER_PAGE: u64 = 2 * 1024 * 1024;
static DOCUMENT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

const PUBLIC_ANNOTATIONS: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-detection-areas-json";
const PUBLIC_OVERRIDES: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-display-overrides-json";
const PUBLIC_BENCHMARK: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-json";
const PUBLIC_LABELS: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-labels-json";
const PUBLIC_FRAME: &str =
    "http.api-debug-camera.get.api-debug-camera-detection-camera-benchmark-frame-filename";
const PUBLIC_CAPTURES: &str = "http.api-debug-camera.get.api-debug-camera-detection-capture-runs";
const OWNER_ANNOTATIONS: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-detection-areas-json";
const OWNER_OVERRIDES: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-display-overrides-json";
const OWNER_BENCHMARK: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-json";
const OWNER_LABELS: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-labels-json";
const OWNER_FRAME: &str =
    "http.api-admin-camera-debug.get.api-admin-camera-detection-camera-benchmark-frame-filename";
const SAVE_ANNOTATIONS: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-save-annotations";
const SAVE_LABELS: &str =
    "http.api-admin-camera-debug.post.api-admin-camera-detection-save-benchmark-labels";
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

#[derive(Deserialize)]
struct SavedCameras {
    cameras: BTreeMap<String, Canonical>,
}

pub(super) struct Crop {
    capture: CameraCaptureRuntime,
    processor: Arc<Processor>,
    preview_enabled: bool,
    debug_detector: Option<camera_debug_detect::Port>,
    manual: Option<Arc<Manual>>,
    documents: DocumentStore,
    limits: CameraDiagnosticRateLimits,
    slots: Arc<Semaphore>,
    authorizer: OwnerAuthorizer,
}

struct DocumentStore {
    root: PathBuf,
}

impl DocumentStore {
    /// Retain the canonical repository root so replies never disclose relative traversal.
    async fn open() -> io::Result<Self> {
        let fixture = env::var_os("FERRY_LOCAL_CAMERA_EDITOR_FIXTURE_ROOT");
        // a writable alternate root exists only inside the already-signed local fixture profile
        let root = match fixture {
            Some(root)
                if env::var("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").as_deref() == Ok("1") =>
            {
                let root = PathBuf::from(root);
                if !root.is_absolute() {
                    return Err(io::Error::other(
                        "camera editor fixture root must be absolute",
                    ));
                }
                root
            }
            Some(_) => {
                return Err(io::Error::other(
                    "camera editor fixture root requires signed fixture auth",
                ));
            }
            None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."),
        };
        let root = tokio::fs::canonicalize(root)
            .await
            .map_err(|_| io::Error::other("camera editor repository is unavailable"))?;
        Ok(Self { root })
    }

    /// Select one fixed debugger artifact without accepting a caller path.
    fn document(&self, document: CameraDiagnosticDocument) -> PathBuf {
        self.root.join(match document {
            CameraDiagnosticDocument::Annotations => "shared/data/camera-detection-areas.json",
            CameraDiagnosticDocument::DisplayOverrides => "shared/data/cameras.json",
            CameraDiagnosticDocument::BenchmarkManifest => {
                "benchmarks/camera-detection/manifest.json"
            }
            CameraDiagnosticDocument::BenchmarkLabels => "benchmarks/camera-detection/labels.json",
        })
    }

    /// Select only one of the two application-authorized writable documents.
    fn writable(&self, document: CameraDiagnosticWritableDocument) -> PathBuf {
        self.document(match document {
            CameraDiagnosticWritableDocument::Annotations => CameraDiagnosticDocument::Annotations,
            CameraDiagnosticWritableDocument::BenchmarkLabels => {
                CameraDiagnosticDocument::BenchmarkLabels
            }
        })
    }

    /// Select the checked-in development page without accepting a request path.
    fn page(&self) -> PathBuf {
        self.root
            .join("scripts/camera-polygon-annotator/index.html")
    }
}

impl Crop {
    /// Install only an explicitly marked local development owner and its fixed processor.
    pub(super) async fn local() -> io::Result<Self> {
        let documents = DocumentStore::open().await?;
        let capture = CameraCaptureRuntime::open(documents.root.clone());
        let explicit = env::var("FERRY_LOCAL_CAMERA_CROP_FIXTURE_PREPARE").ok();
        let signed_fixture =
            env::var("FERRY_LOCAL_ENABLE_FEATURE_AUTH_FIXTURE").as_deref() == Ok("1");
        let preview_enabled = explicit.is_some() || !signed_fixture;
        let debug_detector = camera_debug_detect::Port::configure(signed_fixture)?;
        let processor = if let Some(endpoint) = explicit {
            let (source, roots) = super::configure_provider_fixture(
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_ENDPOINT",
                "FERRY_LOCAL_CAMERA_FRAME_FIXTURE_CA",
            )?;
            Processor::fixture(source, roots, &endpoint)
        } else {
            let roots = super::production_http::load_system_roots()
                .map_err(|_| io::Error::other("invalid camera preview certificates"))?;
            let endpoint = env::var("OPENAI_CAMERA_PREPROCESSOR_ENDPOINT")
                .ok()
                .filter(|url| !url.is_empty())
                .or_else(|| {
                    env::var("FERRY_DETECTOR_URL")
                        .ok()
                        .or_else(|| env::var("CAR_DETECTION_ENDPOINT").ok())
                        .and_then(|url| {
                            url.trim_end_matches('/')
                                .strip_suffix("/detect")
                                .map(|base| format!("{base}/prepare"))
                        })
                })
                .unwrap_or_else(|| "http://127.0.0.1:8001/prepare".to_owned());
            Processor::production(roots, &endpoint)
        }
        .map_err(|_| io::Error::other("invalid camera preview detector"))?;
        let processor = Arc::new(processor);
        let manual = if let Some(root) = env::var_os("FERRY_LOCAL_CAMERA_AI_TRIAL_DIR") {
            Some(Manual::open_trial(PathBuf::from(root), Arc::clone(&processor)).await?)
        } else if let Some(root) = env::var_os("FERRY_LOCAL_CAMERA_AI_STORE") {
            Some(
                Manual::open(
                    PathBuf::from(root),
                    Arc::clone(&processor),
                    documents.document(CameraDiagnosticDocument::Annotations),
                )
                .await?,
            )
        } else {
            None
        };
        Ok(Self {
            capture,
            processor,
            preview_enabled,
            debug_detector,
            manual,
            documents,
            limits: CameraDiagnosticRateLimits::default(),
            slots: Arc::new(Semaphore::new(2)),
            authorizer: OwnerAuthorizer::new(),
        })
    }

    /// Select only installed AI operations before opening the authenticated owner.
    pub(super) fn accepts(&self, id: &str) -> bool {
        matches!(
            id,
            OWNER_ANNOTATIONS
                | OWNER_OVERRIDES
                | OWNER_BENCHMARK
                | OWNER_LABELS
                | OWNER_FRAME
                | OWNER_CAPTURES
                | SAVE_ANNOTATIONS
                | SAVE_LABELS
                | START_CAPTURE
                | STOP_CAPTURE
                | IMPORT_CAPTURE
                | DELETE_CAPTURE
                | "http.api-admin-camera-debug.post.api-admin-camera-detection-detect-current-image"
        ) || id == "http.api-admin-camera-ai.post.api-admin-camera-detection-crop-preview"
            || (self.manual.is_some() && id.starts_with("http.api-admin-camera-ai."))
    }

    /// Select only checked-in JSON documents exposed by the public development router.
    pub(super) fn accepts_public(&self, id: &str) -> bool {
        matches!(
            id,
            PUBLIC_ANNOTATIONS
                | PUBLIC_OVERRIDES
                | PUBLIC_BENCHMARK
                | PUBLIC_LABELS
                | PUBLIC_FRAME
                | PUBLIC_CAPTURES
        )
    }

    /// Resolve one manifest frame ID through the same bounded benchmark containment owner.
    pub(super) async fn benchmark_frame_by_id(
        &self,
        frame_id: &str,
    ) -> Result<Option<CameraDetectorImage>, ReadFailure> {
        let frame = read_benchmark_frame_by_id(&self.documents, frame_id).await?;
        Ok(frame.map(|frame| CameraDetectorImage {
            bytes: frame.bytes,
            content_type: frame.content_type,
        }))
    }

    /// Lend a passive prediction reader without borrowing the production camera store.
    pub(super) fn install_terminals(
        &self,
        terminal: Arc<super::terminal_actor::TerminalActor>,
    ) -> bool {
        self.manual
            .as_ref()
            .is_none_or(|manual| manual.install_terminals(terminal))
    }

    /// Start the separately persisted shadow schedule only after the outer runtime is ready.
    pub(super) async fn start_trial(&self) -> io::Result<()> {
        match &self.manual {
            Some(manual) => manual.start_trial().await,
            None => Err(io::Error::other("camera AI trial owner is unavailable")),
        }
    }

    /// Quiesce accepted diagnostics before the independent development resources stop.
    pub(super) async fn close(&self) {
        if let Some(manual) = &self.manual {
            manual.close().await;
        }
    }

    /// Serve one canonical public development document through the typed read owner.
    pub(super) async fn write_public(
        &self,
        request: BoundOrdinaryApplicationRequest<'_, Value>,
        source: std::net::IpAddr,
        freshness: Freshness<'_>,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let partition = IpPartition::from_trusted_text(&source.to_string()).ok_or(InvalidOutput)?;
        let digest = Sha256::digest(partition.to_string().as_bytes());
        let development =
            DevelopmentCameraDiagnostics::admit(Some("development")).expect("development owner");
        let selected = dispatch_camera_diagnostic(
            &request.resolution(OrdinaryRuntimeEnvironment::Development),
            development,
            CameraDiagnosticDispatchInput::without_body(),
        );
        let CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::PublicRead(route)) = selected
        else {
            return Ok(false);
        };
        let effects = Documents { crop: self };
        let response = route
            .execute(
                CameraDiagnosticReadRate {
                    limits: &self.limits,
                    partition,
                    now_ms: unix_milliseconds(),
                    partition_digest: digest[..6].try_into().expect("digest width"),
                },
                &effects,
            )
            .await
            .map_err(|_| InvalidOutput)?;
        write_diagnostic_response(response, CameraDiagnosticWireMethod::Get, freshness, output)?;
        Ok(true)
    }

    /// Serve the checked-in debugger page only on its five canonical development routes.
    pub(super) async fn write_page(
        &self,
        method: &str,
        target: &str,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let path = target.split_once('?').map_or(target, |(path, _)| path);
        // do not turn an arbitrary development path into repository file access
        if !matches!(method, "GET" | "HEAD")
            || !matches!(
                path,
                "/dev/camera-detection"
                    | "/dev/camera-detection/editor"
                    | "/dev/camera-detection/ai"
                    | "/dev/camera-detection/benchmarks"
                    | "/dev/camera-detection/capture"
            )
        {
            return Ok(false);
        }
        let bytes = read_bounded(&self.documents.page(), MAX_DEBUGGER_PAGE)
            .await
            .map_err(|_| InvalidOutput)?;
        output.status(200)?;
        output.set(Name::CacheControl, Header::Text("no-store"))?;
        output.set(Name::CdnCacheControl, Header::Text("no-store"))?;
        output.set(Name::SurrogateControl, Header::Text("no-store"))?;
        output.set(Name::ContentType, Header::Text("text/html; charset=utf-8"))?;
        output.set(Name::ContentLength, Header::Length(bytes.len()))?;
        output.set(Name::XRobotsTag, Header::Text("noindex, noarchive"))?;
        output.end((method == "GET").then_some(bytes.as_slice()))?;
        Ok(true)
    }

    /// Enter the typed document response owner after canonical signed token verification.
    pub(super) async fn write(
        &self,
        request: BoundOrdinaryApplicationRequest<'_, Value>,
        auth: &FeatureAuth,
        user: &AuthorizedUser<'_>,
        source: std::net::IpAddr,
        freshness: Freshness<'_>,
        mut status: impl FnMut() -> WsfStatus,
        output: &mut Output,
    ) -> Result<bool, InvalidOutput> {
        let partition = IpPartition::from_trusted_text(&source.to_string()).ok_or(InvalidOutput)?;
        let digest = Sha256::digest(partition.to_string().as_bytes());
        let effects = Effects { crop: self, auth };
        let proof = digest[..6].try_into().expect("digest width");
        let env = OrdinaryRuntimeEnvironment::Development;
        let development =
            DevelopmentCameraDiagnostics::admit(Some("development")).expect("development owner");
        // keep sealed review operations separate from the paid and document mutation owners
        if let CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::TrialReview(route)) =
            dispatch_camera_diagnostic(
                &request.resolution(env),
                development,
                CameraDiagnosticDispatchInput::without_body(),
            )
        {
            let method = route.method();
            let response = route
                .execute(
                    &self.authorizer,
                    user,
                    &mut status,
                    &effects,
                    CameraDiagnosticReadRate {
                        limits: &self.limits,
                        partition,
                        now_ms: auth.owner_now_ms(),
                        partition_digest: proof,
                    },
                    || self.trial_review(method, request.body()),
                )
                .await
                .map_err(|_| InvalidOutput)?;
            write_ai_read_response(response, method, freshness, output)?;
            return Ok(true);
        }
        // route raw status and evidence separately from the post mutation owner
        if matches!(request.ingress().request().method, "GET" | "HEAD") {
            let query = request
                .ingress()
                .request()
                .target
                .split_once('?')
                .map(|(_, query)| query)
                .unwrap_or_default();
            let fields: Vec<_> = query
                .split('&')
                .take(1_000)
                .filter(|pair| !pair.is_empty())
                .map(|pair| {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    (
                        super::request_query::decode_form(key),
                        super::request_query::decode_form(value),
                    )
                })
                .collect();
            let typed: Vec<_> = fields
                .iter()
                .map(|(key, value)| CameraAiQueryEntry {
                    key,
                    value: CameraAiQueryValue::Scalar(value),
                })
                .collect();
            let chosen = dispatch_camera_diagnostic(
                &request.resolution(env),
                development,
                CameraDiagnosticDispatchInput {
                    body: CameraDiagnosticDispatchBody::None,
                    query: &typed,
                },
            );
            let rate = CameraDiagnosticReadRate {
                limits: &self.limits,
                partition,
                now_ms: auth.owner_now_ms(),
                partition_digest: proof,
            };
            // retain the distinct raw document and AI response owners after canonical selection
            match chosen {
                CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::OwnerRead(route)) => {
                    let method = route.method();
                    let response = route
                        .execute(&self.authorizer, user, rate, &mut status, &effects)
                        .await
                        .map_err(|_| InvalidOutput)?;
                    write_diagnostic_response(response, method, freshness, output)?;
                    return Ok(true);
                }
                CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::AiRead(route)) => {
                    let method = route.method();
                    let response = route
                        .execute(&self.authorizer, user, &mut status, &effects, rate)
                        .await
                        .map_err(|_| InvalidOutput)?;
                    write_ai_read_response(response, method, freshness, output)?;
                    return Ok(true);
                }
                _ => return Ok(false),
            }
        }
        let document_body = request
            .body()
            .map(diagnostic_json)
            .unwrap_or(CameraDiagnosticJsonValue::Null);
        let document = dispatch_camera_diagnostic(
            &request.resolution(env),
            development,
            CameraDiagnosticDispatchInput {
                body: CameraDiagnosticDispatchBody::DiagnosticJson(document_body),
                query: &[],
            },
        );
        // document and one-shot detector operations have no paid AI capability
        match document {
            CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::DocumentMutation(route)) => {
                let response = route
                    .execute(
                        &self.authorizer,
                        user,
                        &self.limits,
                        CameraDiagnosticRateInput {
                            now_ms: auth.owner_now_ms(),
                            partition,
                            partition_digest: proof,
                        },
                        &effects,
                        &mut status,
                    )
                    .await
                    .map_err(|_| InvalidOutput)?;
                write_document_response(response, freshness, output)?;
                return Ok(true);
            }
            CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::DetectCurrent(route)) => {
                let response = route
                    .execute(
                        &self.authorizer,
                        user,
                        &self.limits,
                        CameraDetectCurrentRateInput {
                            now_ms: auth.owner_now_ms(),
                            partition,
                            partition_digest: proof,
                        },
                        &effects,
                        &mut status,
                    )
                    .await
                    .map_err(|_| InvalidOutput)?;
                write_current_response(response, freshness, output)?;
                return Ok(true);
            }
            CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::CaptureMutation(route)) => {
                let application = CameraCaptureLifecycleApplication {
                    identity: &effects,
                    validation: &effects,
                    lifecycle: &self.capture,
                    imports: &self.capture,
                };
                let response = route
                    .execute(
                        &self.authorizer,
                        user,
                        &self.limits,
                        CameraCaptureRateInput {
                            now_ms: auth.owner_now_ms(),
                            partition,
                            partition_digest: proof,
                        },
                        &application,
                        &mut status,
                    )
                    .await
                    .map_err(|_| InvalidOutput)?;
                write_capture_response(response, freshness, output)?;
                return Ok(true);
            }
            _ => {}
        }
        // only a literal confirmation object is accepted by the AI mutation parser
        let body = request
            .body()
            .and_then(Value::as_object)
            .map(|map| {
                AdminTypedConfirmationBody::Object(
                    map.iter()
                        .map(|(key, value)| (key.clone(), confirmation_json(value.clone())))
                        .collect(),
                )
            })
            .unwrap_or(AdminTypedConfirmationBody::Other);
        let target_path = request
            .ingress()
            .request()
            .target
            .split_once('?')
            .map_or(request.ingress().request().target, |(path, _)| path);
        // retain the historical bodyless start without weakening other AI mutation decoders
        let ai_body =
            if request.body().is_none() && target_path == "/api/admin/camera-detection/ai/runs" {
                CameraDiagnosticDispatchBody::None
            } else {
                CameraDiagnosticDispatchBody::AdminConfirmation(body)
            };
        execute_ordinary_camera_ai_mutation_terminal(
            OrdinaryParsedDispatch::Admitted(request),
            env,
            development,
            CameraDiagnosticDispatchInput {
                body: ai_body,
                query: &[],
            },
            OrdinaryCameraAiMutationPorts {
                authorizer: &self.authorizer,
                user,
                status: &mut status,
                effects: &effects,
                admission: CameraAiMutationAdmission {
                    limits: &self.limits,
                    partition,
                    now_ms: auth.owner_now_ms(),
                    partition_digest: proof,
                },
            },
            freshness,
            output,
        )
        .await
        .map(|next| next.is_none())
        .map_err(|_| InvalidOutput)
    }

    /// Touch only the completed trial's human-evidence sidecar after owner admission.
    async fn trial_review(
        &self,
        method: CameraAiReadMethod,
        body: Option<&Value>,
    ) -> Result<Vec<u8>, CameraAiExpectedFailure<'static>> {
        let unavailable = CameraAiExpectedFailure {
            status: 503,
            message: "Trial review storage is unavailable",
        };
        let manual = self.manual.as_ref().ok_or(unavailable)?;
        let response = match method {
            CameraAiReadMethod::Get | CameraAiReadMethod::Head => manual.trial_reviews().await,
            CameraAiReadMethod::Post => {
                manual
                    .save_trial_review(body.cloned().unwrap_or(Value::Null))
                    .await
            }
        }
        .map_err(|error| {
            let (status, message) = error.reply();
            CameraAiExpectedFailure { status, message }
        })?;
        let mut bytes = serde_json::to_vec(&response).map_err(|_| unavailable)?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Reread the bounded current annotations before opening any image source.
    async fn preview(&self, id: &str) -> Result<CameraAiCropPreview, CameraAiMutationFailure> {
        // a signed auth fixture without an explicit detector must never reach a real camera host
        if !self.preview_enabled {
            return Err(expected(503, "Failed to create cropped preview"));
        }
        let _slot = self
            .slots
            .try_acquire()
            .map_err(|_| expected(503, "Camera preview is busy"))?;
        let (bytes, value) = read_annotations(
            &self
                .documents
                .document(CameraDiagnosticDocument::Annotations),
        )
        .await?;
        let camera = &value["cameras"][id];
        if !value["cameraIds"]
            .as_array()
            .expect("validated IDs")
            .iter()
            .any(|camera| camera.as_str() == Some(id))
            || camera["allowedAreas"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(expected(422, "This camera has no saved target polygons"));
        }
        let geometry = Geometry::new(id, camera)
            .map_err(|_| expected(422, "Saved camera geometry is unavailable"))?;
        let order: SavedCameras = serde_json::from_str(&bytes)
            .map_err(|_| expected(422, "Saved camera annotations are invalid"))?;
        let saved = order
            .cameras
            .get(id)
            .ok_or_else(|| expected(422, "Saved camera annotations are invalid"))?;
        let frame = self
            .processor
            .prepare(&geometry)
            .await
            .map_err(|_| expected(503, "Failed to create cropped preview"))?;
        let prepared = match confirmation_json(frame.prepared) {
            AdminConfirmationJsonValue::Object(fields) => fields,
            _ => return Err(expected(503, "Source preview evidence is unavailable")),
        };
        Ok(CameraAiCropPreview {
            camera_id: id.to_owned(),
            annotation_digest: lower_hash(&Sha256::digest(saved.0.as_bytes())),
            saved_config_json: saved.0.clone(),
            source: OpenaiCameraCropPreviewSource {
                image_base64: STANDARD.encode(frame.source),
                content_type: frame.content_type.to_owned(),
            },
            prepared,
        })
    }
}

/// Reread the bounded current saved file, rejecting malformed geometry before any transport.
pub(super) async fn read_annotations(
    path: &Path,
) -> Result<(String, Value), CameraAiMutationFailure> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| expected(422, "Saved camera annotations are unavailable"))?;
    let mut bytes = Vec::new();
    file.take(MAX_SAVED_ANNOTATIONS + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| expected(422, "Saved camera annotations are unavailable"))?;
    if bytes.len() as u64 > MAX_SAVED_ANNOTATIONS {
        return Err(expected(422, "Saved camera annotations are unavailable"));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| expected(422, "Saved camera annotations are unavailable"))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| expected(422, "Saved camera annotations are unavailable"))?;
    // retain the editor's exact schema and reject duplicate identities across the document
    if !is_camera_detection_areas_config(&diagnostic_json(&value)) || !unique_saved_ids(&value) {
        return Err(expected(422, "Saved camera annotations are invalid"));
    }

    Ok((text, value))
}

struct Effects<'a> {
    crop: &'a Crop,
    auth: &'a FeatureAuth,
}

impl OwnerIdentityEffects for Effects<'_> {
    type Error = ReadFailure;

    /// Match the identity verifier's active clock without trusting request timestamps.
    fn now_ms(&self) -> u64 {
        self.auth.owner_now_ms()
    }

    /// Resolve the fixed issuer for the signed caller.
    async fn user_info(&self, token: &str) -> Result<OwnerIdentity, Self::Error> {
        self.auth
            .owner_identity(token)
            .await
            .map_err(|_: FeatureAuthFailure| ReadFailure::Identity)
    }

    /// Use only the retained account compatibility scope.
    async fn user_email(&self, subject: &str) -> Result<Option<String>, Self::Error> {
        self.auth
            .owner_email(subject)
            .await
            .map_err(|_: FeatureAuthFailure| ReadFailure::Identity)
    }
}

impl AdminConfirmationComparison for Effects<'_> {
    /// Require exact length and verify a fixed-width MAC instead of comparing plaintext.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        if provided.len() != expected.len() {
            return false;
        }
        let key = hmac::Key::new(hmac::HMAC_SHA256, b"ferry-admin-confirmation-compare-v1");
        hmac::verify(&key, expected, hmac::sign(&key, provided).as_ref()).is_ok()
    }
}

impl CameraAiMutationEffects for Effects<'_> {
    /// Execute only the crop owner's bounded saved-file/image path.
    async fn crop_preview<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> Result<CameraAiCropPreview, CameraAiMutationFailure> {
        self.crop.preview(id).await
    }

    /// Dispatch only to the explicitly installed isolated manual owner.
    async fn start_run(&self) -> Result<String, CameraAiMutationFailure> {
        let manual = self
            .crop
            .manual
            .as_ref()
            .ok_or(CameraAiMutationFailure::Unexpected)?;
        manual.start().await
    }

    /// dispatch one saved camera through the same isolated manual production engine.
    async fn start_camera_run(&self, camera_id: &str) -> Result<String, CameraAiMutationFailure> {
        let manual = self
            .crop
            .manual
            .as_ref()
            .ok_or(CameraAiMutationFailure::Unexpected)?;
        manual.start_camera(camera_id).await
    }

    /// Reset only the explicitly installed isolated manual owner.
    async fn reset(&self) -> Result<String, CameraAiMutationFailure> {
        let manual = self
            .crop
            .manual
            .as_ref()
            .ok_or(CameraAiMutationFailure::Unexpected)?;
        manual.reset().await
    }
}

pub(super) enum ReadFailure {
    Identity,
    Document,
    Detector,
    Storage(StorageError),
}

struct Documents<'a> {
    crop: &'a Crop,
}

impl CameraDiagnosticReadEffects for Documents<'_> {
    type Error = ReadFailure;

    /// Return exact checked-in bytes from one fixed document identity.
    async fn read_document(
        &self,
        document: CameraDiagnosticDocument,
    ) -> Result<Vec<u8>, Self::Error> {
        read_bounded(&self.crop.documents.document(document), MAX_CAMERA_DOCUMENT)
            .await
            .map_err(|_| ReadFailure::Document)
    }

    /// List physically retained capture sessions through the typed selection owner.
    async fn list_capture_runs(&self) -> Result<Vec<CameraCaptureRunSummary>, Self::Error> {
        list_camera_capture_runs(&self.crop.capture)
            .await
            .map_err(|_| ReadFailure::Document)
    }

    /// Refuse frame storage because this owner admits document operations only.
    async fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> Result<Option<CameraDiagnosticFrame>, Self::Error> {
        read_benchmark_frame(&self.crop.documents, filename).await
    }
}

impl CameraDiagnosticReadEffects for Effects<'_> {
    type Error = ReadFailure;

    /// Share the fixed public document store after owner authorization succeeds.
    async fn read_document(
        &self,
        document: CameraDiagnosticDocument,
    ) -> Result<Vec<u8>, Self::Error> {
        Documents { crop: self.crop }.read_document(document).await
    }

    /// Share the same physically retained capture list after owner authorization.
    async fn list_capture_runs(&self) -> Result<Vec<CameraCaptureRunSummary>, Self::Error> {
        list_camera_capture_runs(&self.crop.capture)
            .await
            .map_err(|_| ReadFailure::Document)
    }

    /// Refuse frame storage because this owner admits document operations only.
    async fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> Result<Option<CameraDiagnosticFrame>, Self::Error> {
        read_benchmark_frame(&self.crop.documents, filename).await
    }
}

impl CameraCaptureValidationEffects for Effects<'_> {
    type Error = CameraCaptureFailure;

    /// Reread the current saved annotation file before validating capture eligibility.
    async fn read_saved_config(
        &self,
    ) -> Result<ferry_application::contract::CameraDetectionAreasConfig, Self::Error> {
        self.crop.capture.read_saved_config().await
    }
}

impl CameraDiagnosticDocumentMutationEffects for Effects<'_> {
    type MutationError = ReadFailure;

    /// Read the current annotations and manifest before validating any label write.
    async fn benchmark_inputs(
        &self,
    ) -> Result<CameraDiagnosticBenchmarkInputs, Self::MutationError> {
        benchmark_inputs(&self.crop.documents).await
    }

    /// Stamp labels with the same millisecond UTC representation as Date.toISOString.
    fn now_iso8601(&self) -> String {
        iso8601_now()
    }

    /// Encode and atomically replace only the application-selected repository document.
    async fn write_document(
        &self,
        document: CameraDiagnosticWritableDocument,
        payload: CameraDiagnosticJsonValue,
    ) -> Result<String, Self::MutationError> {
        let bytes =
            encode_camera_diagnostic_document(&payload).map_err(|_| ReadFailure::Document)?;
        if bytes.len() as u64 > MAX_CAMERA_DOCUMENT {
            return Err(ReadFailure::Document);
        }
        let target = self.crop.documents.writable(document);
        atomic_replace(&target, &bytes)
            .await
            .map_err(|_| ReadFailure::Document)?;
        Ok(target.to_string_lossy().into_owned())
    }
}

impl CameraDetectCurrentEffects for Effects<'_> {
    type ValidatedImageUrl = hyper::Uri;

    /// Strip all unproved authority before opening source effects.
    fn validate_wsdot_image_url(
        &self,
        raw: Option<&CameraDiagnosticJsonValue>,
    ) -> Result<Self::ValidatedImageUrl, ReadFailure> {
        camera_debug_detect::validate(raw).map_err(|_| ReadFailure::Detector)
    }

    /// Reuse the benchmark store's exact manifest identity and file containment check.
    async fn read_benchmark_frame<'effect>(
        &'effect self,
        id: &'effect str,
    ) -> Result<Option<CameraDetectorImage>, ReadFailure> {
        self.crop.benchmark_frame_by_id(id).await
    }

    /// Fetch the bounded frame from the pinned camera host only.
    async fn fetch_wsdot_image<'effect>(
        &'effect self,
        url: &'effect Self::ValidatedImageUrl,
    ) -> Result<CameraDetectorImage, ReadFailure> {
        self.crop
            .debug_detector
            .as_ref()
            .ok_or(ReadFailure::Detector)?
            .fetch(url)
            .await
            .map_err(|_| ReadFailure::Detector)
    }

    /// Run the private detector without exposing a live model key or its authority.
    async fn detect<'effect>(
        &'effect self,
        image: CameraDetectorImage,
        mask: CameraDetectorMask<'effect>,
    ) -> Result<CameraDiagnosticJsonValue, ReadFailure> {
        self.crop
            .debug_detector
            .as_ref()
            .ok_or(ReadFailure::Detector)?
            .detect(image, mask)
            .await
            .map_err(|_| ReadFailure::Detector)
    }

    /// Report the closed operation category without leaking frame data or diagnostics.
    fn log_failure(&self, _: &CameraDetectCurrentFailure<ReadFailure>) {
        eprintln!("development one-shot camera detector rejected request");
    }
}

impl CameraAiReadEffects for Effects<'_> {
    /// Expose only bounded and route-specific diagnostic failures.
    fn expected_failure(error: &Self::Error) -> Option<CameraAiExpectedFailure<'_>> {
        let ReadFailure::Storage(error) = error else {
            return None;
        };
        let (status, message) = error.reply();
        Some(CameraAiExpectedFailure { status, message })
    }

    /// Open no inference or image transport for credential-free status.
    async fn status<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> Result<OpenaiDiagnosticStatus, Self::Error> {
        self.manual()?
            .status(cursor, limit)
            .await
            .map_err(ReadFailure::Storage)
    }

    /// Return only an owner-visible committed history manifest.
    async fn get_run<'effect>(
        &'effect self,
        run_id: &'effect str,
    ) -> Result<OpenaiDiagnosticRun, Self::Error> {
        self.manual()?
            .run(run_id)
            .await
            .map_err(ReadFailure::Storage)
    }

    /// Read only verified, manifest-listed bytes and never an arbitrary path.
    async fn read_artifact<'effect>(
        &'effect self,
        run_id: &'effect str,
        artifact_id: &'effect str,
    ) -> Result<CameraAiArtifactReply, Self::Error> {
        self.manual()?
            .artifact(run_id, artifact_id)
            .await
            .map_err(ReadFailure::Storage)
    }
}

impl Effects<'_> {
    /// Keep the crop-only configuration from opening history storage.
    fn manual(&self) -> Result<&Manual, ReadFailure> {
        self.crop
            .manual
            .as_deref()
            .ok_or(ReadFailure::Storage(StorageError::Storage))
    }
}

/// Write one typed raw debugger read or its buffered owner refusal.
fn write_diagnostic_response(
    response: CameraDiagnosticWireResponse,
    method: CameraDiagnosticWireMethod,
    freshness: Freshness<'_>,
    output: &mut Output,
) -> Result<(), InvalidOutput> {
    let meta = &response.metadata;
    if let Some(plan) = response.buffered_plan(method, freshness) {
        return write_buffered_response(
            output,
            debugger_headers(
                meta.cache_control,
                meta.cdn_cache_control,
                meta.surrogate_control,
                &meta.content_type,
                meta.x_robots_tag,
                &meta.rate_headers,
            ),
            plan,
        );
    }
    output.status(meta.status)?;
    write_raw_debugger_headers(
        output,
        meta.cache_control,
        meta.cdn_cache_control,
        meta.surrogate_control,
        &meta.content_type,
        meta.x_robots_tag,
        &meta.rate_headers,
    )?;
    output.end(response.transmitted_body(method))
}

/// Write one typed AI diagnostic read without changing its artifact-specific headers.
fn write_ai_read_response(
    response: CameraAiWireResponse,
    method: CameraAiReadMethod,
    freshness: Freshness<'_>,
    output: &mut Output,
) -> Result<(), InvalidOutput> {
    let meta = &response.metadata;
    if let Some(plan) = response.buffered_plan(method, freshness) {
        return write_buffered_response(
            output,
            BufferedResponseHeaders {
                cache: CacheHeaders {
                    cache_control: Some(meta.cache_control),
                    cdn_cache_control: Some(meta.cdn_cache_control),
                    surrogate_control: Some(meta.surrogate_control),
                },
                allow_origin: None,
                strict_transport_security: None,
                vary_append: &[],
                rate: &[],
                nested_rate: &meta.rate_headers,
                retry_after: None,
                www_authenticate: None,
                robots: meta.x_robots_tag,
                content_disposition: meta.content_disposition,
                content_type: Some(&meta.content_type),
                x_content_type_options: meta.x_content_type_options,
                additional: &[],
            },
            plan,
        );
    }
    output.status(meta.status)?;
    for (name, value) in [
        (Name::CacheControl, Some(meta.cache_control)),
        (Name::CdnCacheControl, Some(meta.cdn_cache_control)),
        (Name::SurrogateControl, Some(meta.surrogate_control)),
        (Name::ContentType, Some(meta.content_type.as_str())),
        (Name::ContentDisposition, meta.content_disposition),
        (Name::XContentTypeOptions, meta.x_content_type_options),
    ] {
        if let Some(value) = value {
            output.set(name, Header::Text(value))?;
        }
    }
    if let Some(length) = meta.content_length {
        output.set(Name::ContentLength, Header::Length(length))?;
    }
    write_rate_headers(output, &meta.rate_headers)?;
    output.end(response.transmitted_body(method))
}

/// Write one raw save reply or its buffered owner refusal.
fn write_document_response(
    response: CameraDiagnosticDocumentMutationWireResponse,
    freshness: Freshness<'_>,
    output: &mut Output,
) -> Result<(), InvalidOutput> {
    let meta = &response.metadata;
    if let Some(plan) = response.buffered_plan(freshness) {
        return write_buffered_response(
            output,
            debugger_headers(
                meta.cache_control,
                meta.cdn_cache_control,
                meta.surrogate_control,
                meta.content_type,
                meta.x_robots_tag,
                &meta.rate_headers,
            ),
            plan,
        );
    }
    output.status(meta.status)?;
    write_raw_debugger_headers(
        output,
        meta.cache_control,
        meta.cdn_cache_control,
        meta.surrogate_control,
        meta.content_type,
        meta.x_robots_tag,
        &meta.rate_headers,
    )?;
    output.end(Some(response.representation()))
}

/// Apply the one-shot detector's exact raw or parent-owner response contract.
fn write_current_response(
    response: CameraDetectCurrentWireResponse,
    freshness: Freshness<'_>,
    output: &mut Output,
) -> Result<(), InvalidOutput> {
    let meta = &response.metadata;
    if let Some(plan) = response.buffered_plan(freshness) {
        return write_buffered_response(
            output,
            debugger_headers(
                meta.cache_control,
                meta.cdn_cache_control,
                meta.surrogate_control,
                meta.content_type,
                meta.x_robots_tag,
                &meta.rate_headers,
            ),
            plan,
        );
    }
    output.status(meta.status)?;
    write_raw_debugger_headers(
        output,
        meta.cache_control,
        meta.cdn_cache_control,
        meta.surrogate_control,
        meta.content_type,
        meta.x_robots_tag,
        &meta.rate_headers,
    )?;
    output.end(Some(response.representation()))
}

/// Apply the capture lifecycle owner's exact raw or parent-owner response contract.
fn write_capture_response(
    response: CameraCaptureMutationWireResponse,
    freshness: Freshness<'_>,
    output: &mut Output,
) -> Result<(), InvalidOutput> {
    let meta = &response.metadata;
    // preserve the ordinary buffered owner rejection before writing raw capture JSON
    if let Some(plan) = response.buffered_plan(freshness) {
        return write_buffered_response(
            output,
            debugger_headers(
                meta.cache_control,
                meta.cdn_cache_control,
                meta.surrogate_control,
                meta.content_type,
                meta.x_robots_tag,
                &meta.rate_headers,
            ),
            plan,
        );
    }
    output.status(meta.status)?;
    write_raw_debugger_headers(
        output,
        meta.cache_control,
        meta.cdn_cache_control,
        meta.surrogate_control,
        meta.content_type,
        meta.x_robots_tag,
        &meta.rate_headers,
    )?;
    output.end(Some(response.representation()))
}

/// Assemble common buffered debugger headers without inventing transport policy.
fn debugger_headers<'a>(
    cache_control: &'static str,
    cdn_cache_control: &'static str,
    surrogate_control: &'static str,
    content_type: &'a str,
    robots: Option<&'static str>,
    nested_rate: &'a [ferry_application::http::rate_limit::Draft8Headers],
) -> BufferedResponseHeaders<'a> {
    BufferedResponseHeaders {
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        allow_origin: None,
        strict_transport_security: None,
        vary_append: &[],
        rate: &[],
        nested_rate,
        retry_after: None,
        www_authenticate: None,
        robots,
        content_disposition: None,
        content_type: Some(content_type),
        x_content_type_options: None,
        additional: &[],
    }
}

/// Stage common raw debugger metadata before its unwrapped representation.
fn write_raw_debugger_headers(
    output: &mut Output,
    cache_control: &str,
    cdn_cache_control: &str,
    surrogate_control: &str,
    content_type: &str,
    robots: Option<&str>,
    rate: &[ferry_application::http::rate_limit::Draft8Headers],
) -> Result<(), InvalidOutput> {
    output.set(Name::CacheControl, Header::Text(cache_control))?;
    output.set(Name::CdnCacheControl, Header::Text(cdn_cache_control))?;
    output.set(Name::SurrogateControl, Header::Text(surrogate_control))?;
    output.set(Name::ContentType, Header::Text(content_type))?;
    if let Some(robots) = robots {
        output.set(Name::XRobotsTag, Header::Text(robots))?;
    }
    write_rate_headers(output, rate)
}

/// Preserve repeated draft-8 limiter fields and one selected retry delay.
fn write_rate_headers(
    output: &mut Output,
    rate: &[ferry_application::http::rate_limit::Draft8Headers],
) -> Result<(), InvalidOutput> {
    for rate in rate {
        output.append(Name::RateLimit, Header::Text(&rate.rate_limit))?;
        output.append(Name::RateLimitPolicy, Header::Text(&rate.policy))?;
        if let Some(seconds) = rate.retry_after {
            output.set(Name::RetryAfter, Header::Seconds(seconds))?;
        }
    }
    Ok(())
}

/// Load a bounded regular file without allowing an oversized partial success.
async fn read_bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let file = tokio::fs::File::open(path).await?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::other("camera editor document exceeds its limit"));
    }
    Ok(bytes)
}

/// Project current annotations and manifest into the typed benchmark validator input.
async fn benchmark_inputs(
    store: &DocumentStore,
) -> Result<CameraDiagnosticBenchmarkInputs, ReadFailure> {
    let annotations = read_bounded(
        &store.document(CameraDiagnosticDocument::Annotations),
        MAX_CAMERA_DOCUMENT,
    )
    .await
    .map_err(|_| ReadFailure::Document)?;
    let manifest = read_bounded(
        &store.document(CameraDiagnosticDocument::BenchmarkManifest),
        MAX_CAMERA_DOCUMENT,
    )
    .await
    .map_err(|_| ReadFailure::Document)?;
    let annotations: Value =
        serde_json::from_slice(&annotations).map_err(|_| ReadFailure::Document)?;
    let manifest: Value = serde_json::from_slice(&manifest).map_err(|_| ReadFailure::Document)?;
    if !is_camera_detection_areas_config(&diagnostic_json(&annotations))
        || !unique_saved_ids(&annotations)
    {
        return Err(ReadFailure::Document);
    }
    let camera_ids = annotations["cameraIds"]
        .as_array()
        .ok_or(ReadFailure::Document)?;
    let mut camera_area_ids = Vec::with_capacity(camera_ids.len());
    // retain source camera and polygon order for deterministic first-error selection
    for camera_id in camera_ids {
        let camera_id = camera_id.as_str().ok_or(ReadFailure::Document)?;
        let areas = annotations["cameras"][camera_id]["allowedAreas"]
            .as_array()
            .ok_or(ReadFailure::Document)?;
        let area_ids = areas
            .iter()
            .map(|area| {
                area.get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or(ReadFailure::Document)
            })
            .collect::<Result<Vec<_>, _>>()?;
        camera_area_ids.push((camera_id.to_owned(), area_ids));
    }
    let frames = manifest["frames"]
        .as_array()
        .ok_or(ReadFailure::Document)?
        .iter()
        .map(|frame| {
            Ok(CameraDiagnosticBenchmarkFrame {
                camera_id: frame["cameraId"]
                    .as_str()
                    .ok_or(ReadFailure::Document)?
                    .to_owned(),
                frame_id: frame["frameId"]
                    .as_str()
                    .ok_or(ReadFailure::Document)?
                    .to_owned(),
            })
        })
        .collect::<Result<Vec<_>, ReadFailure>>()?;
    Ok(CameraDiagnosticBenchmarkInputs {
        camera_area_ids,
        frames,
    })
}

/// Read only a manifest-selected benchmark basename contained by the benchmark root.
async fn read_benchmark_frame(
    store: &DocumentStore,
    filename: &str,
) -> Result<Option<CameraDiagnosticFrame>, ReadFailure> {
    if filename.is_empty() || filename.len() > 255 || filename.contains(['/', '\\', '\0']) {
        return Ok(None);
    }
    let manifest = read_bounded(
        &store.document(CameraDiagnosticDocument::BenchmarkManifest),
        MAX_CAMERA_DOCUMENT,
    )
    .await
    .map_err(|_| ReadFailure::Document)?;
    let manifest: Value = serde_json::from_slice(&manifest).map_err(|_| ReadFailure::Document)?;
    let frames = manifest["frames"].as_array().ok_or(ReadFailure::Document)?;
    let selected = frames.iter().find_map(|frame| {
        let file = frame.get("file")?.as_str()?;
        (Path::new(file).file_name()?.to_str()? == filename)
            .then_some((file, frame.get("contentType")?.as_str()?))
    });
    let Some((file, content_type)) = selected else {
        return Ok(None);
    };
    read_selected_benchmark_frame(store, file, content_type)
        .await
        .map(Some)
}

/// Read one manifest-selected benchmark frame by its opaque frame identity.
async fn read_benchmark_frame_by_id(
    store: &DocumentStore,
    frame_id: &str,
) -> Result<Option<CameraDiagnosticFrame>, ReadFailure> {
    if frame_id.is_empty() || frame_id.len() > 512 {
        return Ok(None);
    }
    let manifest = read_bounded(
        &store.document(CameraDiagnosticDocument::BenchmarkManifest),
        MAX_CAMERA_DOCUMENT,
    )
    .await
    .map_err(|_| ReadFailure::Document)?;
    let manifest: Value = serde_json::from_slice(&manifest).map_err(|_| ReadFailure::Document)?;
    let frames = manifest["frames"].as_array().ok_or(ReadFailure::Document)?;
    let selected = frames.iter().find_map(|frame| {
        (frame.get("frameId")?.as_str()? == frame_id).then_some((
            frame.get("file")?.as_str()?,
            frame.get("contentType")?.as_str()?,
        ))
    });
    let Some((file, content_type)) = selected else {
        return Ok(None);
    };
    read_selected_benchmark_frame(store, file, content_type)
        .await
        .map(Some)
}

/// Enforce canonical benchmark-root containment before opening one manifest file.
async fn read_selected_benchmark_frame(
    store: &DocumentStore,
    file: &str,
    content_type: &str,
) -> Result<CameraDiagnosticFrame, ReadFailure> {
    let benchmark_root = tokio::fs::canonicalize(store.root.join("benchmarks/camera-detection"))
        .await
        .map_err(|_| ReadFailure::Document)?;
    let selected = tokio::fs::canonicalize(benchmark_root.join(file))
        .await
        .map_err(|_| ReadFailure::Document)?;
    // a checked-in manifest entry cannot escape through traversal or a symlink
    if !selected.starts_with(&benchmark_root) {
        return Err(ReadFailure::Document);
    }
    let bytes = read_bounded(&selected, MAX_BENCHMARK_FRAME)
        .await
        .map_err(|_| ReadFailure::Document)?;
    Ok(CameraDiagnosticFrame {
        content_type: content_type.to_owned(),
        bytes,
    })
}

/// Atomically replace one fixed document and remove a failed private temporary file.
async fn atomic_replace(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("camera editor target has no parent"))?;
    let filename = target
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::other("camera editor target has no filename"))?;
    let sequence = DOCUMENT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(".{filename}.{}.{sequence}.tmp", std::process::id()));
    let mut file = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temporary)
        .await?;
    let result = async {
        file.write_all(bytes).await?;
        file.sync_all().await?;
        drop(file);
        tokio::fs::rename(&temporary, target).await
    }
    .await;
    // never retain a failed payload beside a checked-in repository document
    if result.is_err() {
        let _ = tokio::fs::remove_file(&temporary).await;
    }
    result
}

/// Return the current epoch in bounded milliseconds for the process-local limiter.
fn unix_milliseconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

/// Format the current UTC instant with the exact JavaScript millisecond suffix.
pub(super) fn iso8601_now() -> String {
    let milliseconds = unix_milliseconds();
    let seconds = milliseconds / 1_000;
    let days = (seconds / 86_400) as i64;
    let within_day = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        within_day / 3_600,
        (within_day % 3_600) / 60,
        within_day % 60,
        milliseconds % 1_000,
    )
}

/// Convert days since the Unix epoch to one proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Return only known public preview failure descriptions.
fn expected(status: u16, message: &str) -> CameraAiMutationFailure {
    CameraAiMutationFailure::Expected {
        status,
        message: message.to_owned(),
    }
}

/// Extend schema validation with the source duplicate camera/target check.
fn unique_saved_ids(value: &Value) -> bool {
    let mut cameras = HashSet::new();
    value["cameraIds"]
        .as_array()
        .expect("validated IDs")
        .iter()
        .all(|entry| {
            let id = entry.as_str().expect("validated ID");
            let mut areas = HashSet::new();
            cameras.insert(id)
                && value["cameras"][id]["allowedAreas"]
                    .as_array()
                    .expect("validated areas")
                    .iter()
                    .all(|area| areas.insert(area["id"].as_str().expect("validated area ID")))
        })
}

/// Project all saved JSON kinds through the original schema guard's vocabulary.
fn diagnostic_json(value: &Value) -> CameraDiagnosticJsonValue {
    match value {
        Value::Array(values) => {
            CameraDiagnosticJsonValue::Array(values.iter().map(diagnostic_json).collect())
        }
        Value::Bool(value) => CameraDiagnosticJsonValue::Bool(*value),
        Value::Null => CameraDiagnosticJsonValue::Null,
        Value::Number(value) => {
            CameraDiagnosticJsonValue::Number(value.as_f64().expect("finite json"))
        }
        Value::Object(fields) => CameraDiagnosticJsonValue::Object(
            fields
                .iter()
                .map(|(key, value)| (key.clone(), diagnostic_json(value)))
                .collect(),
        ),
        Value::String(value) => CameraDiagnosticJsonValue::String(value.clone()),
    }
}

/// Preserve the source proof body or validated prepared fields without additional interpretation.
fn confirmation_json(value: Value) -> AdminConfirmationJsonValue {
    match value {
        Value::Array(values) => {
            AdminConfirmationJsonValue::Array(values.into_iter().map(confirmation_json).collect())
        }
        Value::Bool(value) => AdminConfirmationJsonValue::Bool(value),
        Value::Null => AdminConfirmationJsonValue::Null,
        Value::Number(value) => {
            AdminConfirmationJsonValue::Number(value.as_f64().expect("finite json"))
        }
        Value::Object(fields) => AdminConfirmationJsonValue::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, confirmation_json(value)))
                .collect(),
        ),
        Value::String(value) => AdminConfirmationJsonValue::String(value),
    }
}
