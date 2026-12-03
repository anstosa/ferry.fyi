//! Stage the shared HTTP security policy before any selected route can respond.

use super::{
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderValue as Value, BufferedResponseSink,
    },
    ingress_dispatch::BoundIngress,
};

// preserve the legacy directive order and spacing
const REPORT_ONLY_BASE: &str = concat!(
    "default-src 'self'; ",
    "base-uri 'self'; ",
    "object-src 'none'; ",
    "form-action 'self' https:; ",
    "script-src 'self' 'unsafe-inline' https://www.googletagmanager.com https://www.google-analytics.com; ",
    "style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; ",
    "font-src 'self' data: https://fonts.gstatic.com; ",
    "img-src 'self' data: blob: https:; ",
    "connect-src 'self' https: wss:; ",
    "worker-src 'self' blob:; ",
    "frame-src 'self' https:; ",
    "manifest-src 'self'",
);
const DENY_FRAMING: &str = "frame-ancestors 'none'";

struct ConfiguredReportOnly {
    production: String,
    nonproduction: String,
}

/// Retain startup-projected configuration outside the per-request hot path.
#[derive(Default)]
pub struct HttpSecurityPolicy {
    report_only: Option<ConfiguredReportOnly>,
}

/// A supplied adapter projection contradicted the serialized href contract.
#[derive(Debug, Eq, PartialEq)]
pub struct InvalidReportUriProjection;

impl HttpSecurityPolicy {
    /// Accept the trusted URL adapter's serialized HTTPS href, not raw environment text.
    ///
    /// The adapter owns WHATWG URL parsing and the legacy credential, query and fragment
    /// checks, supplying no projection when missing or rejected. An invalid projected
    /// value is a startup contract error, not an absent destination.
    pub fn from_report_uri_projection(
        href: Option<&str>,
    ) -> Result<Self, InvalidReportUriProjection> {
        // only the trusted parser can classify raw configuration as absent
        let Some(href) = href else {
            return Ok(Self::default());
        };
        // make adapter invariant violations explicit without leaking the value
        if !safe_projected_href(href) {
            return Err(InvalidReportUriProjection);
        }
        Ok(Self {
            report_only: Some(ConfiguredReportOnly {
                production: format!("{REPORT_ONLY_BASE}; {DENY_FRAMING}; report-uri {href}"),
                nonproduction: format!("{REPORT_ONLY_BASE}; report-uri {href}"),
            }),
        })
    }

    /// Stage headers before routing, allowing an exact later owner to override a field.
    pub(super) fn stage<S: BufferedResponseSink>(
        &self,
        ingress: &BoundIngress<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let production = ingress.request().production;
        // nonproduction permits framing and enables report-only even without a destination
        let report_only = match (&self.report_only, production) {
            (Some(configured), true) => Some(configured.production.as_str()),
            (Some(configured), false) => Some(configured.nonproduction.as_str()),
            (None, true) => None,
            (None, false) => Some(REPORT_ONLY_BASE),
        };
        // the sealed early policy already owns the trusted transport's hsts decision
        for (name, value) in [
            (
                Name::PermissionsPolicy,
                Some("camera=(self), geolocation=(self), microphone=()"),
            ),
            (
                Name::ReferrerPolicy,
                Some("strict-origin-when-cross-origin"),
            ),
            (Name::XContentTypeOptions, Some("nosniff")),
            (
                Name::ContentSecurityPolicy,
                production.then_some(DENY_FRAMING),
            ),
            (Name::XFrameOptions, production.then_some("DENY")),
            (Name::ContentSecurityPolicyReportOnly, report_only),
            (
                Name::StrictTransportSecurity,
                ingress.selection().strict_transport_security,
            ),
        ] {
            // optional fields leave any adapter-owned metadata untouched
            if let Some(value) = value {
                sink.set(name, Value::Text(value))?;
            }
        }
        Ok(())
    }
}

/// Reject unsafe header values without replacing the configuration URL parser.
fn safe_projected_href(href: &str) -> bool {
    // WHATWG may retain empty query or fragment markers in the serialized href
    let bare = href.strip_suffix('#').unwrap_or(href);
    let bare = bare.strip_suffix('?').unwrap_or(bare);
    let authority = bare
        .strip_prefix("https://")
        .and_then(|rest| rest.split_once('/'))
        .map(|(authority, _path)| authority);
    authority.is_some_and(|authority| !authority.is_empty() && !authority.contains('@'))
        && !bare.contains(['?', '#'])
        && href.bytes().all(|byte| (b'!'..=b'~').contains(&byte))
}

#[cfg(test)]
#[path = "http_security_tests.rs"]
mod tests;
