//! Assemble the native config response without rehashing a sealed durable snapshot.

use std::borrow::Cow;

use super::{
    native_access::{AuthorizedNativeAccess, config::NativeConfigEffectFailure},
    native_config_service_reads::{
        NativeConfigClock, NativeConfigServiceReadEffects, read_native_config_service_inputs,
    },
    native_configuration::{
        AutomaticNativeConfiguration, AutomaticNativeDetectors, AutomaticNativeEndpointUrls,
        AutomaticNativeParameters, NativeConfigurationPorts, validate_native_publication_urls,
    },
    native_policy_service_adapter::CommittedNativeBootstrapPolicy,
    native_terminal_config_loader::{LoadedNativeTerminalConfig, PublishedNativeTerminalConfig},
};
use crate::native_checkin_policy::{
    AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS, AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS,
    AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES, AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS,
    AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS,
};

/// Own the durable read and the committed scoped policy until route validation.
pub struct NativeConfigServiceOutput {
    config: PublishedNativeTerminalConfig,
    policy: CommittedNativeBootstrapPolicy,
    clock: NativeConfigClock,
    urls: AutomaticNativeEndpointUrls<'static>,
}

/// Resolve endpoint configuration only after both scoped store results succeeded.
pub async fn read_native_config_service_output<F>(
    effects: &F,
    authorization: AuthorizedNativeAccess,
    resolve_urls: impl FnOnce() -> Option<AutomaticNativeEndpointUrls<'static>>,
) -> Result<NativeConfigServiceOutput, NativeConfigEffectFailure>
where
    F: NativeConfigServiceReadEffects<ImmutableConfig = LoadedNativeTerminalConfig>,
{
    let reads = read_native_config_service_inputs(effects, authorization)
        .await
        .map_err(|_| NativeConfigEffectFailure::Statusless)?;
    let urls = resolve_urls().ok_or(NativeConfigEffectFailure::Statusless)?;
    Ok(NativeConfigServiceOutput {
        config: reads.config.into_publication(),
        policy: reads.policy,
        clock: reads.server_clock,
        urls,
    })
}

impl NativeConfigServiceOutput {
    /// Recheck wire-only time/origin facts and move the prevalidated region data.
    pub(super) fn into_validated<P: NativeConfigurationPorts>(
        self,
        origin: &str,
        ports: &P,
    ) -> Option<AutomaticNativeConfiguration<'static>> {
        let publication = self.config;
        let policy = self.policy.into_policy();
        let generated_at_ms = u64::try_from(publication.generated_at.get()).ok()?;
        let server_time_ms = u64::try_from(self.clock.time().get()).ok()?;
        let fleet_context_max_age_ms =
            u32::try_from(AUTOMATIC_NATIVE_FLEET_CONTEXT_MAX_AGE_MS).ok()?;
        let future_tolerance_ms = u32::try_from(AUTOMATIC_RECEIPT_FUTURE_TOLERANCE_MS).ok()?;
        // typed publication preserves the raw transport parser's positive fields
        if fleet_context_max_age_ms == 0
            || AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS == 0
            || AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES == 0
        {
            return None;
        }
        validate_native_publication_urls(&self.urls, origin, ports)?;
        let vessel_enabled = policy.vessel_enabled();
        Some(AutomaticNativeConfiguration {
            config_generation: publication.config_generation,
            content_hash: Cow::Owned(publication.content_hash),
            detectors: AutomaticNativeDetectors {
                terminal_enabled: policy.terminal_enabled,
                vessel_enabled,
            },
            generated_at_ms,
            parameters: AutomaticNativeParameters {
                candidate_retention_ms: AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS,
                fleet_context_max_age_ms,
                future_tolerance_ms,
                max_location_accuracy_millimeters:
                    AUTOMATIC_TERMINAL_MAX_LOCATION_ACCURACY_MILLIMETERS,
                max_pending_candidates: AUTOMATIC_NATIVE_MAX_PENDING_CANDIDATES,
            },
            regions: publication.regions,
            schema_version: publication.schema_version,
            server_policy_generation: policy.server_policy_generation.get(),
            server_time_ms,
            urls: self.urls,
        })
    }
}
