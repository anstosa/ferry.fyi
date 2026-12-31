//! generated contract metadata from canonical typescript authorities

mod generated;
mod generated_schedule;

pub use generated::{HEALTH_OPERATIONS, PUBLIC_API_OPERATIONS, SOURCE_PROVENANCE, WsfStatus};
pub use generated_schedule::*;

/// canonical http methods present in generated operation metadata
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HttpMethod {
    Delete,
    Get,
    Head,
    Post,
}

impl HttpMethod {
    /// parse an exact canonical method token
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "DELETE" => Some(Self::Delete),
            "GET" => Some(Self::Get),
            "HEAD" => Some(Self::Head),
            "POST" => Some(Self::Post),
            _ => None,
        }
    }

    /// return the canonical method token
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "DELETE",
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
        }
    }
}

/// canonical public authentication classes
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AuthClass {
    Bearer,
    Public,
    SensitiveId,
}

/// canonical public cache classes
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum CacheClass {
    LiveNoStore,
    PrivateNoStore,
}

/// canonical public feature gates
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FeatureGate {
    Leaderboards,
}

/// canonical public rate classes
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RateClass {
    AnonymousRead,
    Authenticated,
    PaidProvider,
    SensitiveLookup,
    UpstreamRefresh,
}

/// canonical public response shapes
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ResponseClass {
    Collection,
    Resource,
    Status,
}

/// one generated public api operation
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicApiOperation {
    pub advertise_in_llms: bool,
    pub auth: AuthClass,
    pub cache: CacheClass,
    pub document_in_data_sources: bool,
    pub effect_ids: &'static [&'static str],
    pub feature_gate: Option<FeatureGate>,
    pub freshness: &'static str,
    pub include_in_open_api: bool,
    pub method: HttpMethod,
    pub operation_id: &'static str,
    pub path: &'static str,
    pub rate: RateClass,
    pub request_example_json: Option<&'static str>,
    pub request_schema_json: Option<&'static str>,
    pub response_class: ResponseClass,
    pub response_example_json: Option<&'static str>,
    pub response_schema_json: Option<&'static str>,
    pub error_statuses: Option<&'static [u16]>,
    pub summary: &'static str,
}

/// one generated health operation from the backend inventory
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HealthOperation {
    pub auth: &'static str,
    pub effect_ids: &'static [&'static str],
    pub id: &'static str,
    pub implicit_head: bool,
    pub methods: &'static [HttpMethod],
    pub path: &'static str,
    pub policy: &'static [&'static str],
}

/// canonical inputs that produced this rust metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContractSourceProvenance {
    pub backend_operations_format_version: &'static str,
    pub backend_operations_manifest_version: &'static str,
    pub backend_operations_semantic_hash: &'static str,
    pub backend_source_sha256: &'static str,
    pub public_source_sha256: &'static str,
    pub public_schema_source_sha256: &'static str,
    pub shared_api_source_sha256: &'static str,
}
