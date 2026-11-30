//! development-only read boundaries for camera debugger artifacts

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
        },
        camera_diagnostic_rate::{
            CameraDiagnosticRateAdmission, CameraDiagnosticRateLimits, CameraDiagnosticRatePath,
        },
        rate_limit::{Draft8Headers, IpPartition},
    },
};

/// prove that camera debugger routes were mounted only in development
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DevelopmentCameraDiagnostics(());

impl DevelopmentCameraDiagnostics {
    /// admit only the exact source environment literal
    pub fn admit(node_environment: Option<&str>) -> Option<Self> {
        (node_environment == Some("development")).then_some(Self(()))
    }
}

/// prove that the public debugger guard admitted the exact GET method
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicCameraDiagnosticRead(());

impl PublicCameraDiagnosticRead {
    /// combine the development mount and GET-only public guard
    pub fn admit(environment: Option<DevelopmentCameraDiagnostics>, method: &str) -> Option<Self> {
        (environment.is_some() && method == "GET").then_some(Self(()))
    }
}

/// identify one exact repository JSON document without accepting a path
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticDocument {
    Annotations,
    DisplayOverrides,
    BenchmarkManifest,
    BenchmarkLabels,
}

/// select one read-only development debugger operation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticRead<'request> {
    Document(CameraDiagnosticDocument),
    CaptureRuns,
    BenchmarkFrame { filename: &'request str },
}

/// exact ordinary benchmark frame selected through manifest metadata
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraDiagnosticFrame {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// existing capture-list projection in its source constructor order
#[derive(Clone, Debug, PartialEq)]
pub struct CameraCaptureRunSummary {
    pub camera_ids: Vec<String>,
    pub created_at: Option<String>,
    pub duplicate_frames: f64,
    pub failed_frames: f64,
    pub image_limit: f64,
    pub imported_frames: f64,
    pub interval_seconds: f64,
    pub log_tail: String,
    pub rounds_completed: f64,
    pub session_id: String,
    pub status: String,
    pub stored_bytes: f64,
    pub stored_frames: f64,
}

/// read-only metadata and file ports owned by the existing debugger services
pub trait CameraDiagnosticReadEffects {
    type Error: Send;

    /// return one exact repository JSON file without reserializing it
    fn read_document(
        &self,
        document: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send;

    /// list already-summarized capture sessions without creating or mutating storage
    fn list_capture_runs(
        &self,
    ) -> impl Future<Output = Result<Vec<CameraCaptureRunSummary>, Self::Error>> + Send;

    /// select and read one manifest-known frame without exposing filesystem paths
    fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect;
}

/// exact raw body, typed capture list, or wrapped owner rejection
#[derive(Clone, Debug, PartialEq)]
pub enum CameraDiagnosticResponseBody {
    Exact(Vec<u8>),
    CaptureRuns(Vec<CameraCaptureRunSummary>),
    OwnerError {
        error: &'static str,
        wsf_status: WsfStatus,
    },
}

/// response metadata selected before the transport writes any bytes
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CameraDiagnosticResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: String,
    pub rate_headers: Vec<Draft8Headers>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one raw debugger response that bypasses the ordinary success envelope
#[derive(Clone, Debug, PartialEq)]
pub struct CameraDiagnosticResponse {
    pub body: CameraDiagnosticResponseBody,
    pub metadata: CameraDiagnosticResponseMetadata,
}

/// Bind one trusted ingress partition and the retained process limiter to this read.
pub struct CameraDiagnosticReadRate<'rate> {
    pub limits: &'rate CameraDiagnosticRateLimits,
    pub partition: IpPartition,
    pub now_ms: u64,
    pub partition_digest: [u8; 6],
}

impl CameraDiagnosticReadRate<'_> {
    /// Count the installed router traversal before entering its read handler.
    fn hit(self, path: CameraDiagnosticRatePath) -> CameraDiagnosticRateAdmission {
        self.limits
            .admit(path, self.partition, self.now_ms, self.partition_digest)
    }
}

/// Preserve headers already emitted before a forwarded read effect error.
#[derive(Debug)]
pub struct CameraDiagnosticReadFailure<E> {
    pub error: E,
    pub rate_headers: Vec<Draft8Headers>,
}

/// execute one admitted public development read
pub async fn handle_public_camera_diagnostic_read<E: CameraDiagnosticReadEffects>(
    _permit: PublicCameraDiagnosticRead,
    request: CameraDiagnosticRead<'_>,
    rate: CameraDiagnosticReadRate<'_>,
    effects: &E,
) -> Result<CameraDiagnosticResponse, CameraDiagnosticReadFailure<E::Error>> {
    admitted_read(
        request,
        rate.hit(CameraDiagnosticRatePath::PublicDebugger),
        effects,
    )
    .await
}

/// authorize an owner before executing one mounted development read
pub async fn handle_owner_camera_diagnostic_read<E>(
    _environment: DevelopmentCameraDiagnostics,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    request: CameraDiagnosticRead<'_>,
    rate: CameraDiagnosticReadRate<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<
    CameraDiagnosticResponse,
    CameraDiagnosticReadFailure<<E as CameraDiagnosticReadEffects>::Error>,
>
where
    E: CameraDiagnosticReadEffects + OwnerIdentityEffects,
{
    // stop before metadata or file reads until owner authorization succeeds
    if let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await {
        let message = match error.status {
            403 => "Administrator access required",
            503 => "Administrator identity verification unavailable",
            _ => "internal_error",
        };
        return Ok(owner_error(error.status, message, status()));
    }
    admitted_read(
        request,
        rate.hit(CameraDiagnosticRatePath::OwnerDebugger),
        effects,
    )
    .await
}

/// Retain both installed limiter headers through successful and forwarded-error responses.
async fn admitted_read<E: CameraDiagnosticReadEffects>(
    request: CameraDiagnosticRead<'_>,
    admission: CameraDiagnosticRateAdmission,
    effects: &E,
) -> Result<CameraDiagnosticResponse, CameraDiagnosticReadFailure<E::Error>> {
    // the source limiter responds raw before any file or capture service work
    if let Some(body) = admission.refusal() {
        let mut response = raw_response(body.to_vec(), 429, "application/json; charset=utf-8");
        response.metadata.rate_headers = admission.headers;
        return Ok(response);
    }
    match execute_read(request, effects).await {
        Ok(mut response) => {
            response.metadata.rate_headers = admission.headers;
            Ok(response)
        }
        Err(error) => Err(CameraDiagnosticReadFailure {
            error,
            rate_headers: admission.headers,
        }),
    }
}

/// route one typed request to exactly one read-only effect
async fn execute_read<E: CameraDiagnosticReadEffects>(
    request: CameraDiagnosticRead<'_>,
    effects: &E,
) -> Result<CameraDiagnosticResponse, E::Error> {
    match request {
        CameraDiagnosticRead::Document(document) => {
            let bytes = effects.read_document(document).await?;
            Ok(raw_response(bytes, 200, "application/json; charset=utf-8"))
        }
        CameraDiagnosticRead::CaptureRuns => Ok(CameraDiagnosticResponse {
            body: CameraDiagnosticResponseBody::CaptureRuns(effects.list_capture_runs().await?),
            metadata: metadata(200, "application/json; charset=utf-8", None),
        }),
        CameraDiagnosticRead::BenchmarkFrame { filename } => {
            match effects.read_benchmark_frame(filename).await? {
                Some(frame) => Ok(raw_response(frame.bytes, 200, &frame.content_type)),
                None => Ok(raw_response(
                    b"{\"error\":\"Unknown benchmark frame\"}\n".to_vec(),
                    404,
                    "application/json; charset=utf-8",
                )),
            }
        }
    }
}

/// retain one exact source byte sequence without a JSON envelope
fn raw_response(bytes: Vec<u8>, status: u16, content_type: &str) -> CameraDiagnosticResponse {
    CameraDiagnosticResponse {
        body: CameraDiagnosticResponseBody::Exact(bytes),
        metadata: metadata(status, content_type, None),
    }
}

/// wrap only owner middleware errors through the ordinary API response policy
fn owner_error(
    status: u16,
    error: &'static str,
    wsf_status: WsfStatus,
) -> CameraDiagnosticResponse {
    CameraDiagnosticResponse {
        body: CameraDiagnosticResponseBody::OwnerError { error, wsf_status },
        metadata: metadata(
            status,
            "application/json; charset=utf-8",
            Some("noindex, noarchive"),
        ),
    }
}

/// retain live API cache policy for both public and owner debugger mounts
fn metadata(
    status: u16,
    content_type: &str,
    x_robots_tag: Option<&'static str>,
) -> CameraDiagnosticResponseMetadata {
    CameraDiagnosticResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: content_type.into(),
        rate_headers: Vec::new(),
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}

#[cfg(test)]
#[path = "camera_diagnostic_reads_tests.rs"]
mod tests;
