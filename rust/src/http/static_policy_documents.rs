//! Public OpenAPI and security policy responses before output compression.

use std::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};

use super::{
    buffered_response::{BufferedResponse, ContentLengthPlan, plan_buffered},
    cache::CacheHeaders,
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
    rate_limit::{LimitHit, LimitPolicy, draft8_headers},
    static_sitemap_policy::SitemapError,
};

pub const STATIC_POLICY: LimitPolicy = LimitPolicy {
    identifier: "static-policy",
    environment_variable: "",
    default_limit: 600,
    window_ms: 60_000,
};
const REFUSAL: &[u8] = b"Too many requests, please try again later.";

/// The only published file identities this route may probe or read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublishedPolicyFile {
    OpenApiRoot,
    OpenApiStatic,
    SecurityWellKnown,
    SecurityStatic,
}

impl PublishedPolicyFile {
    /// Resolve the canonical static root-relative name, never a client path.
    pub const fn relative_path(self) -> &'static str {
        match self {
            Self::OpenApiRoot => "openapi.json",
            Self::OpenApiStatic => "static/openapi.json",
            Self::SecurityWellKnown => ".well-known/security.txt",
            Self::SecurityStatic => "static/security.txt",
        }
    }
}

/// Header values from one of the independent static rate limit buckets.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct StaticPolicyQuota {
    pub rate_limit: Option<String>,
    pub rate_limit_policy: Option<String>,
    pub retry_after_secs: Option<u64>,
    pub blocked: bool,
}

impl StaticPolicyQuota {
    /// Retain the generic draft-8 fields for the one shared discovery limiter.
    pub fn from_hit(hit: LimitHit, now_ms: u64, trusted_partition_sha_prefix: [u8; 6]) -> Self {
        Self::from_limit_hit(STATIC_POLICY, hit, now_ms, trusted_partition_sha_prefix)
    }

    /// Keep both static buckets on the same draft-8 header composition.
    pub(super) fn from_limit_hit(
        policy: LimitPolicy,
        hit: LimitHit,
        now_ms: u64,
        trusted_partition_sha_prefix: [u8; 6],
    ) -> Self {
        let headers = draft8_headers(policy, hit, now_ms, trusted_partition_sha_prefix);
        Self {
            rate_limit: Some(headers.rate_limit),
            rate_limit_policy: Some(headers.policy),
            retry_after_secs: headers.retry_after,
            blocked: hit.is_blocked(),
        }
    }
}

/// Effects are limited to the two known file-backed public documents.
pub trait StaticPolicyFiles {
    type Error;

    /// Mirror existsSync: absent or inaccessible locations report false.
    fn exists(&mut self, location: PublishedPolicyFile) -> bool;

    /// Read the one selected location or propagate its error to the outer handler.
    fn read(&mut self, location: PublishedPolicyFile) -> Result<Vec<u8>, Self::Error>;
}

/// Route-level failure is forwarded and must not fall through to bundled files.
#[derive(Debug, Eq, PartialEq)]
pub enum StaticPolicyFailure<E> {
    Missing(PublishedPolicyFile),
    Read(E),
    Sitemap(SitemapError<E>),
}

/// Final uncompressed response or fallthrough for an unrelated route.
#[derive(Debug, Eq, PartialEq)]
pub enum StaticPolicyOutcome<E> {
    Continue,
    Options(StaticOptions),
    Forward {
        failure: StaticPolicyFailure<E>,
        cache: CacheHeaders,
        quota: StaticPolicyQuota,
    },
    Send {
        status: u16,
        cache: CacheHeaders,
        quota: StaticPolicyQuota,
        content_type: Option<&'static str>,
        etag: Option<String>,
        content_length: Option<usize>,
        body: Option<Vec<u8>>,
    },
}

/// The installed router synthesizes OPTIONS before calling GET middleware.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StaticOptions {
    pub cache: CacheHeaders,
}

impl StaticOptions {
    pub const STATUS: u16 = 200;
    pub const ALLOW: &str = "GET, HEAD";
    pub const CONTENT_TYPE: &str = "text/plain";
    pub const CONTENT_TYPE_OPTIONS: &str = "nosniff";
    pub const CONTENT_LENGTH: usize = Self::ALLOW.len();
}

/// The authoritative candidate identities and response media types.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PolicyDocument {
    OpenApi,
    Security,
}

/// Resolve the first existing file and never try the fallback after a failed read.
pub(super) fn read_static_policy_file<F: StaticPolicyFiles>(
    document: PolicyDocument,
    files: &mut F,
) -> Result<(&'static str, Vec<u8>), StaticPolicyFailure<F::Error>> {
    let (first, second, content_type) = match document {
        PolicyDocument::OpenApi => (
            PublishedPolicyFile::OpenApiRoot,
            PublishedPolicyFile::OpenApiStatic,
            "application/json; charset=utf-8",
        ),
        PolicyDocument::Security => (
            PublishedPolicyFile::SecurityWellKnown,
            PublishedPolicyFile::SecurityStatic,
            "text/plain; charset=utf-8",
        ),
    };
    // existence probes select exactly one candidate before any read
    let location = if files.exists(first) {
        first
    } else if files.exists(second) {
        second
    } else {
        return Err(StaticPolicyFailure::Missing(first));
    };
    let payload = files.read(location).map_err(StaticPolicyFailure::Read)?;
    Ok((content_type, decode_node_utf8(payload)))
}

/// Match readFileSync utf-8, retaining existing bytes when already well-formed.
pub(super) fn decode_node_utf8(mut bytes: Vec<u8>) -> Vec<u8> {
    if let Err(error) = core::str::from_utf8(&bytes) {
        // retain the clean ASCII/UTF-8 prefix without an intermediate full string
        let repaired = String::from_utf8_lossy(&bytes[error.valid_up_to()..]);
        let mut output = Vec::with_capacity(error.valid_up_to() + repaired.len());
        output.extend_from_slice(&bytes[..error.valid_up_to()]);
        output.extend_from_slice(repaired.as_bytes());
        bytes = output;
    }
    bytes
}

/// Reuse the installed static quota's normal HTML string body.
pub(super) fn policy_refusal<E>(
    method: &str,
    freshness: Freshness<'_>,
    cache: CacheHeaders,
    quota: StaticPolicyQuota,
) -> StaticPolicyOutcome<E> {
    response(
        method,
        429,
        "text/html; charset=utf-8",
        REFUSAL.to_vec(),
        freshness,
        cache,
        quota,
    )
}

/// Reuse the ordinary buffered response rule for exact ETag, HEAD and 304 behavior.
pub(super) fn response<E>(
    method: &str,
    status: u16,
    content_type: &'static str,
    bytes: Vec<u8>,
    freshness: Freshness<'_>,
    cache: CacheHeaders,
    quota: StaticPolicyQuota,
) -> StaticPolicyOutcome<E> {
    finish_response(
        method,
        status,
        content_type,
        PolicyBody::Owned(bytes),
        freshness,
        cache,
        quota,
    )
}

/// Send prevalidated immutable bytes without copying or hashing bodyless responses.
pub(super) fn frozen_response<E>(
    method: &str,
    content_type: &'static str,
    bytes: &'static [u8],
    etag: &'static str,
    freshness: Freshness<'_>,
    cache: CacheHeaders,
    quota: StaticPolicyQuota,
) -> StaticPolicyOutcome<E> {
    finish_response(
        method,
        200,
        content_type,
        PolicyBody::Frozen(bytes, etag),
        freshness,
        cache,
        quota,
    )
}

enum PolicyBody {
    Owned(Vec<u8>),
    Frozen(&'static [u8], &'static str),
}

/// Select the exact final headers while retaining ownership of any dynamic bytes.
fn finish_response<E>(
    method: &str,
    status: u16,
    content_type: &'static str,
    body: PolicyBody,
    freshness: Freshness<'_>,
    cache: CacheHeaders,
    quota: StaticPolicyQuota,
) -> StaticPolicyOutcome<E> {
    let (bytes, preset) = match &body {
        PolicyBody::Owned(bytes) => (bytes.as_slice(), None),
        PolicyBody::Frozen(bytes, etag) => (*bytes, Some(*etag)),
    };
    let plan = plan_buffered(
        BufferedResponse {
            method,
            status,
            body: Some(bytes),
            entity: ResponseEntity {
                etag: preset,
                last_modified_ms: None,
            },
            freshness,
            transfer_encoding_present: false,
            generate_strong_etag: true,
        },
        legacy_entity_tag_digest,
    );
    let content_length = match plan.content_length {
        ContentLengthPlan::Set(value) => Some(value),
        ContentLengthPlan::Remove | ContentLengthPlan::Preserve => None,
    };
    let send_body = plan.body.is_some();
    StaticPolicyOutcome::Send {
        cache,
        quota,
        status: plan.status,
        content_type: (!plan.strip_content_type).then_some(content_type),
        etag: plan.etag.map(|etag| etag.into_owned()),
        content_length,
        body: send_body.then(|| match body {
            PolicyBody::Owned(bytes) => bytes,
            PolicyBody::Frozen(bytes, _) => bytes.to_vec(),
        }),
    }
}

/// Poll both reads even when the first fails; their adapter owns issued read lifetime.
pub(super) async fn join_policy_reads<A, B, E>(
    first: impl Future<Output = Result<A, E>>,
    second: impl Future<Output = Result<B, E>>,
) -> Result<(A, B), E> {
    let mut first = pin!(first);
    let mut second = pin!(second);
    let mut left = None;
    let mut right = None;
    poll_fn(|context| {
        let one = left.is_none().then(|| first.as_mut().poll(context));
        let two = right.is_none().then(|| second.as_mut().poll(context));
        // both polling attempts precede any rejection, mirroring Promise.all admission
        if let Some(Poll::Ready(value)) = one {
            match value {
                Ok(value) => left = Some(value),
                Err(error) => return Poll::Ready(Err(error)),
            }
        }
        if let Some(Poll::Ready(value)) = two {
            match value {
                Ok(value) => right = Some(value),
                Err(error) => return Poll::Ready(Err(error)),
            }
        }
        match (left.take(), right.take()) {
            (Some(left), Some(right)) => Poll::Ready(Ok((left, right))),
            (waiting_left, waiting_right) => {
                left = waiting_left;
                right = waiting_right;
                Poll::Pending
            }
        }
    })
    .await
}
