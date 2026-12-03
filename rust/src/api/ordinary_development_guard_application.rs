//! Execute the canonical development-only guard before its child-router dispatch.

use crate::http::{
    cache::CacheHeaders, ordinary_request_body::BoundOrdinaryApplicationRequest,
    rate_limit::Draft8Headers,
};

use super::ordinary_api_dispatch::{OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment};

/// The installed direct end response does not invoke the API envelope or buffered sender.
pub struct OrdinaryDevelopmentGuardResponse<'request> {
    pub status: u16,
    pub cache: CacheHeaders,
    pub allow_origin: Option<&'request str>,
    pub vary_append: Option<&'static str>,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
}

/// Keep all other application/middleware paths at their original admitted request boundary.
pub enum OrdinaryDevelopmentGuard<'request, T> {
    End(OrdinaryDevelopmentGuardResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Terminate only the exact source-registered GET-only development guard.
pub fn execute_ordinary_development_guard<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryDevelopmentGuard<'request, T> {
    let OrdinaryApiResolutionKind::DevelopmentGuard(guard) = request.resolution(environment).kind()
    else {
        return OrdinaryDevelopmentGuard::Other(request);
    };
    // only the reviewed empty direct end has a native response owner here
    if guard.id != "guard.api-debug-camera.get-only"
        || guard.rejection.body != "empty"
        || guard.rejection.stage != "before-child-router"
    {
        return OrdinaryDevelopmentGuard::Other(request);
    }
    let ingress = request.ingress().selection();
    OrdinaryDevelopmentGuard::End(OrdinaryDevelopmentGuardResponse {
        status: guard.rejection.status,
        cache: ingress.cache.headers(),
        strict_transport_security: ingress.strict_transport_security,
        allow_origin: request.cors.origin,
        vary_append: request.cors.vary,
        rate: request.rate_headers,
    })
}

#[cfg(test)]
#[path = "ordinary_development_guard_application_tests.rs"]
mod tests;
