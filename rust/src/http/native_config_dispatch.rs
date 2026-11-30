//! Bind the guarded config permit to access, one service read and exact output validation.

use std::{borrow::Cow, future::Future};

use super::super::{
    body_policy::native_checkin_policy::AutomaticCheckinOutcome,
    native_config_service_output::NativeConfigServiceOutput,
    native_configuration::{
        AutomaticNativeConfiguration, AutomaticNativeEndpointUrls, AutomaticTerminalRegion,
        NativeConfigurationPorts, NativeConfigurationValue, parse_automatic_native_config_v1,
    },
    native_ingress_gate::{NativeBodyFreeEndpoint, NativeBodyFreePermit},
};
use super::{
    AuthorizedNativeAccess, Draft8Headers, IpPartition, NativeAccessCode, NativeAccessEffects,
    NativeAccessOperation, NativeAccessRefusal, authorize_native_body_free,
};

/// Preserve only the source's distinguished config handler error classes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeConfigEffectFailure {
    Statusless,
    MalformedPayload,
    PayloadTooLarge,
}

/// Admit only decoded values or a sealed, checked durable snapshot.
pub enum NativeConfigHandlerResponse {
    Durable(NativeConfigServiceOutput),
    Decoded(NativeConfigurationValue<'static>),
}

/// Keep the single authorized config effect behind the verified context.
pub trait NativeConfigEffects: NativeAccessEffects {
    /// Resolve config once for the exact authenticated enrollment context.
    fn get_config(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<NativeConfigHandlerResponse, NativeConfigEffectFailure>> + Send;
}

/// Reject a status or revoke permit before every limiter and handler effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WrongNativeConfigEndpoint;

/// Own only the validated public configuration returned at HTTP 200.
pub struct NativeConfigSuccess {
    pub config: AutomaticNativeConfiguration<'static>,
}

impl NativeConfigSuccess {
    /// Return the exact successful config status.
    pub const fn status(&self) -> u16 {
        200
    }
}

/// Retain every reached draft-8 header beside the terminal config result.
pub struct NativeConfigDispatchReport {
    result: Result<NativeConfigSuccess, NativeAccessRefusal>,
    rate_headers: [Option<Draft8Headers>; 4],
}

impl NativeConfigDispatchReport {
    /// Consume one sealed dispatch report into its validated result and reached limits.
    pub fn into_parts(
        self,
    ) -> (
        Result<NativeConfigSuccess, NativeAccessRefusal>,
        [Option<Draft8Headers>; 4],
    ) {
        (self.result, self.rate_headers)
    }

    /// Construct an isolated report fixture without opening production construction.
    #[cfg(test)]
    pub(crate) fn test_report(
        result: Result<NativeConfigSuccess, NativeAccessRefusal>,
        rate_headers: [Option<Draft8Headers>; 4],
    ) -> Self {
        Self {
            result,
            rate_headers,
        }
    }
}

/// Consume one exact config permit and validate the sole handler output before emission.
pub async fn dispatch_native_config<E, P>(
    permit: NativeBodyFreePermit,
    ip: IpPartition,
    authorization: Option<&str>,
    trusted_origin: Option<&str>,
    ports: &P,
    effects: &mut E,
) -> Result<NativeConfigDispatchReport, WrongNativeConfigEndpoint>
where
    E: NativeConfigEffects,
    P: NativeConfigurationPorts,
{
    // another guarded body-free subtype grants no config or access effects
    if permit.endpoint() != NativeBodyFreeEndpoint::Config {
        return Err(WrongNativeConfigEndpoint);
    }
    let access = authorize_native_body_free(permit, ip, authorization, effects).await;
    let result = match access.decision {
        Err(refusal) => Err(refusal),
        Ok(authorized) => {
            debug_assert_eq!(authorized.operation(), NativeAccessOperation::Config);
            // retain verified generation before the handler consumes authorization
            let authentication_generation = authorized.generation();
            match effects.get_config(authorized).await {
                Ok(output) => {
                    // missing trusted configuration still consumes exactly the selected handler
                    let parsed = trusted_origin.and_then(|origin| match output {
                        NativeConfigHandlerResponse::Durable(output) => {
                            output.into_validated(origin, ports)
                        }
                        NativeConfigHandlerResponse::Decoded(value) => {
                            validate_decoded_config_response(&value, origin, ports)
                        }
                    });
                    parsed.map_or_else(
                        || Err(invalid_output(authentication_generation)),
                        |config| Ok(NativeConfigSuccess { config }),
                    )
                }
                Err(failure) => Err(handler_failure(failure, authentication_generation)),
            }
        }
    };
    Ok(NativeConfigDispatchReport {
        result,
        rate_headers: access.rate_headers,
    })
}

/// Validate a decoded external service response without trusting its shape or hash.
pub fn validate_decoded_config_response<P: NativeConfigurationPorts>(
    value: &NativeConfigurationValue<'_>,
    origin: &str,
    ports: &P,
) -> Option<AutomaticNativeConfiguration<'static>> {
    parse_automatic_native_config_v1(value, origin, ports).map(own_config)
}

/// Transfer every validated borrowed string before the handler output is released.
fn own_config(config: AutomaticNativeConfiguration<'_>) -> AutomaticNativeConfiguration<'static> {
    // map only already-validated regions into owned public values
    let regions = config.regions.into_iter().map(own_region).collect();
    AutomaticNativeConfiguration {
        config_generation: config.config_generation,
        content_hash: Cow::Owned(config.content_hash.into_owned()),
        detectors: config.detectors,
        generated_at_ms: config.generated_at_ms,
        parameters: config.parameters,
        regions,
        schema_version: config.schema_version,
        server_policy_generation: config.server_policy_generation,
        server_time_ms: config.server_time_ms,
        urls: AutomaticNativeEndpointUrls {
            candidates: Cow::Owned(config.urls.candidates.into_owned()),
            config: Cow::Owned(config.urls.config.into_owned()),
            enrollment: Cow::Owned(config.urls.enrollment.into_owned()),
            status: Cow::Owned(config.urls.status.into_owned()),
        },
    }
}

/// Own one validated terminal identifier without changing its geometry.
fn own_region(region: AutomaticTerminalRegion<'_>) -> AutomaticTerminalRegion<'static> {
    AutomaticTerminalRegion {
        config_generation: region.config_generation,
        latitude_e7: region.latitude_e7,
        longitude_e7: region.longitude_e7,
        radius_millimeters: region.radius_millimeters,
        terminal_id: Cow::Owned(region.terminal_id.into_owned()),
    }
}

/// Reject invalid handler output with the verified authenticated generation.
const fn invalid_output(authentication_generation: u64) -> NativeAccessRefusal {
    NativeAccessRefusal {
        status: 503,
        code: NativeAccessCode::NativeInternalError,
        server_policy_generation: Some(authentication_generation),
        bearer_challenge: false,
    }
}

/// Map only known error-handler classes without exposing service diagnostics.
const fn handler_failure(
    failure: NativeConfigEffectFailure,
    authentication_generation: u64,
) -> NativeAccessRefusal {
    let (status, code, server_policy_generation) = match failure {
        NativeConfigEffectFailure::Statusless => (
            500,
            NativeAccessCode::NativeInternalError,
            Some(authentication_generation),
        ),
        NativeConfigEffectFailure::MalformedPayload => (
            400,
            NativeAccessCode::NativeOutcome(AutomaticCheckinOutcome::MalformedPayload),
            None,
        ),
        NativeConfigEffectFailure::PayloadTooLarge => (
            413,
            NativeAccessCode::NativeOutcome(AutomaticCheckinOutcome::PayloadTooLarge),
            None,
        ),
    };
    NativeAccessRefusal {
        status,
        code,
        server_policy_generation,
        bearer_challenge: false,
    }
}

#[cfg(test)]
#[path = "native_config_dispatch_tests.rs"]
mod tests;
