//! resolve held enrollment issuance configuration from trusted runtime inputs

use crate::{
    contract::generated_native_checkin_policy::AutomaticNativeEndpointUrlsV1,
    http::{
        native_configuration::ParsedNativeConfigurationUrl,
        native_enrollment_crypto::NativeEnrollmentPepper,
    },
    persistence::native_enrollment_token_timing::{
        EnrollmentTokenPolicy, EnrollmentTokenPolicyOverrides,
    },
};

use super::authenticated_enrollment_lifecycle_route::{
    EnrollmentLifecycleIssueConfiguration, EnrollmentLifecycleIssueConfigurationPort,
};

/// one WHATWG-normalized URL and its hostname from the same parser
pub struct ParsedEnrollmentIssueOrigin {
    pub url: ParsedNativeConfigurationUrl,
    pub hostname: String,
}

/// require the configured runtime URL authority rather than parsing origins independently
pub trait EnrollmentIssueOriginParser {
    /// return the complete normalized fields from the approved URL parser
    fn parse_enrollment_issue_origin(
        &self,
        configured: &str,
    ) -> Option<ParsedEnrollmentIssueOrigin>;
}

/// held runtime configuration values without environment or secret reads in the route
pub struct EnrollmentIssueConfigurationInput<'a> {
    pub base_url: Option<&'a str>,
    pub dedicated_pepper: Option<&'a str>,
    pub production: bool,
    pub token_overrides: EnrollmentTokenPolicyOverrides,
}

/// all configuration failures remain fixed and detail-free
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnrollmentIssueConfigurationUnavailable;

/// adapt the already held server configuration to the existing lifecycle route port
pub struct EnrollmentIssueConfigurationAdapter<'a, P> {
    pub input: EnrollmentIssueConfigurationInput<'a>,
    pub parser: &'a P,
}

/// require internally consistent canonical origin and hostname fields from the URL owner
fn origin_matches_hostname(parsed: &ParsedEnrollmentIssueOrigin) -> bool {
    let prefix = format!("{}//", parsed.url.protocol);
    let Some(authority) = parsed.url.origin.strip_prefix(&prefix) else {
        return false;
    };
    let Some(port) = authority.strip_prefix(&parsed.hostname) else {
        return false;
    };
    // normalized origins contain only the exact hostname and an optional numeric port
    !parsed.hostname.is_empty()
        && (port.is_empty()
            || port.strip_prefix(':').is_some_and(|digits| {
                !digits.is_empty()
                    && digits.bytes().all(|byte| byte.is_ascii_digit())
                    && digits.parse::<u16>().is_ok()
            }))
}

impl<P: EnrollmentIssueOriginParser> EnrollmentLifecycleIssueConfigurationPort
    for EnrollmentIssueConfigurationAdapter<'_, P>
{
    type Error = EnrollmentIssueConfigurationUnavailable;

    /// resolve origin, pepper and timing without generating a credential or opening a transaction
    fn resolve_validated_issue_configuration(
        &mut self,
    ) -> Result<EnrollmentLifecycleIssueConfiguration, Self::Error> {
        // preserve configuration validation order from the canonical runtime
        let configured = self
            .input
            .base_url
            .ok_or(EnrollmentIssueConfigurationUnavailable)?;
        let parsed = self
            .parser
            .parse_enrollment_issue_origin(configured)
            .ok_or(EnrollmentIssueConfigurationUnavailable)?;
        let debug_local = !self.input.production
            && parsed.url.protocol == "http:"
            && matches!(parsed.hostname.as_str(), "127.0.0.1" | "::1" | "localhost");
        // require a normalized root origin with no credential, path, query or fragment components
        if (parsed.url.protocol != "https:" && !debug_local)
            || !parsed.url.username.is_empty()
            || !parsed.url.password.is_empty()
            || parsed.url.pathname != "/"
            || !parsed.url.search.is_empty()
            || !parsed.url.hash.is_empty()
            || !origin_matches_hostname(&parsed)
        {
            return Err(EnrollmentIssueConfigurationUnavailable);
        }
        NativeEnrollmentPepper::parse(self.input.dedicated_pepper)
            .map_err(|_| EnrollmentIssueConfigurationUnavailable)?;
        let token_policy = EnrollmentTokenPolicy::resolve(self.input.token_overrides)
            .map_err(|_| EnrollmentIssueConfigurationUnavailable)?;
        let origin = parsed.url.origin;
        Ok(EnrollmentLifecycleIssueConfiguration {
            token_policy,
            urls: AutomaticNativeEndpointUrlsV1 {
                candidates: format!("{origin}/api/leaderboards/native/candidates"),
                config: format!("{origin}/api/leaderboards/native/config"),
                enrollment: format!("{origin}/api/leaderboards/native/enrollment"),
                status: format!("{origin}/api/leaderboards/native/status"),
            },
        })
    }
}

#[cfg(test)]
#[path = "authenticated_enrollment_lifecycle_configuration_tests.rs"]
mod tests;
