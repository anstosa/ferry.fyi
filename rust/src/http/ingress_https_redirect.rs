//! Complete the global HTTPS redirect selected before any application or parser effect.

use super::{
    browser_ssr_response::permanent_redirect_representation,
    cache::CacheHeaders,
    ingress_dispatch::{BoundIngress, IngressMount},
};

/// The global redirect preserves the previously installed cache and transport headers.
#[derive(Debug, Eq, PartialEq)]
pub struct EarlyHttpsRedirect {
    pub status: u16,
    pub location: String,
    pub cache: CacheHeaders,
    pub strict_transport_security: Option<&'static str>,
    pub vary: &'static str,
    pub content_type: Option<&'static str>,
    pub content_length: usize,
    pub body: Option<Vec<u8>>,
}

/// Render only the exact redirect target selected by the sealed early ingress.
pub fn plan_early_https_redirect(
    ingress: &BoundIngress<'_>,
    accept: Option<&str>,
) -> Option<EarlyHttpsRedirect> {
    let selection = ingress.selection();
    // all other mounts retain their own terminal response boundary
    let IngressMount::HttpsRedirect { status, location } = &selection.mount else {
        return None;
    };
    let reply = permanent_redirect_representation(ingress.request().method, accept, location);
    Some(EarlyHttpsRedirect {
        status: *status,
        location: reply.location,
        cache: selection.cache.headers(),
        strict_transport_security: selection.strict_transport_security,
        vary: "Accept",
        content_type: reply.content_type,
        content_length: reply.content_length,
        body: reply.body,
    })
}

#[cfg(test)]
#[path = "ingress_https_redirect_tests.rs"]
mod tests;
