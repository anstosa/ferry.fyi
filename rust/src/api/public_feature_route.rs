//! Actual anonymous feature read composed with the ordinary buffered sender.

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    public_feature_read::{PublicFeatureReadEffects, respond_public_features},
    public_features::PublicFeaturesResponse,
};

/// GET and implicit HEAD are the only methods mounted at the public feature path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicFeatureReadMethod {
    Get,
    Head,
}

impl PublicFeatureReadMethod {
    /// Return the method token consumed by the shared buffered sender.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// Keep exact feature bytes and metadata together until the HTTP writer runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicFeatureRouteResponse {
    response: PublicFeaturesResponse,
}

impl PublicFeatureRouteResponse {
    /// Return the exact serialized representation retained for GET and HEAD metadata.
    pub fn representation(&self) -> &[u8] {
        self.response.body.as_bytes()
    }

    /// Return the existing public feature response metadata without copying its body.
    pub const fn response(&self) -> &PublicFeaturesResponse {
        &self.response
    }

    /// Apply strong ETag, conditional-read, content-length, and HEAD behavior once.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: PublicFeatureReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.token(),
                status: self.response.status,
                body: Some(self.representation()),
                entity: ResponseEntity {
                    etag: None,
                    last_modified_ms: None,
                },
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Execute both current global flag reads and sample WSF status only before encoding.
pub async fn read_public_feature_route<E: PublicFeatureReadEffects>(
    effects: &mut E,
    status: impl FnOnce() -> WsfStatus,
) -> PublicFeatureRouteResponse {
    PublicFeatureRouteResponse {
        response: respond_public_features(effects, status).await,
    }
}

#[cfg(test)]
#[path = "public_feature_route_tests.rs"]
mod tests;
