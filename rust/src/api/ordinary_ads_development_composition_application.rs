//! Select ordinary public-ad and development-alert terminals before building request-local ports.
//!
//! The physical adapter remains responsible for deriving authentication and decoded values from
//! the admitted request supplied to its async factory. This source-only boundary keeps unopened
//! factories with every unrelated or held parser outcome and delegates selected work to the
//! existing application and response owners.
//! The broader public-auxiliary chain also requires camera ports, so exact ads selection enters
//! its existing ads leaf directly instead of constructing unrelated camera sidecars.

use std::future::Future;

use js_json_text::Json;

use crate::{
    http::{
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    },
    jobs::wsf_bulletin_cache::{WsfBulletinInput, WsfBulletinNormalizationAuthority},
};

use super::{
    ad_exposure_route::AdExposureEffects,
    ad_mutation_route::AdMutationEffects,
    ads_ordinary_dispatch::{
        AdsOrdinaryDispatch, AdsOrdinaryDispatchInput, AdsOrdinaryRouteFamily,
        dispatch_ads_ordinary,
    },
    development_alert_route::{DevelopmentAlertDispatch, dispatch_development_alert},
    development_alert_route_wire::DevelopmentAlertWireError,
    ordinary_ads_application::OrdinaryPublicAdsPorts,
    ordinary_ads_terminal_application::execute_ordinary_public_ads_terminal,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_development_alert_application::{
        OrdinaryDevelopmentAlertDelivery, OrdinaryDevelopmentAlertPorts,
        execute_ordinary_development_alert_terminal,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// The four exact existing terminal families accepted by this composition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdsDevelopmentFamily {
    AdExposure,
    AdMeasure,
    AdClick,
    DevelopmentAlert,
}

/// Retain either completed terminal custody or the exact unopened factory and request.
#[expect(
    clippy::large_enum_variant,
    reason = "unselected parser and factory custody stays inline without another allocation"
)]
pub enum OrdinaryAdsDevelopmentCompositionOutcome<'request, T, C, F> {
    Completed(C),
    Other {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        make_bundle: F,
    },
}

/// Preserve an intake failure with the exact admitted request that produced it.
#[expect(
    clippy::large_enum_variant,
    reason = "an intake failure retains the exact admitted request inline for the response owner"
)]
pub enum OrdinaryAdsDevelopmentCompositionError<'request, T, I, E> {
    Intake {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        error: I,
    },
    Terminal(E),
}

impl<T, I: std::fmt::Debug, E: std::fmt::Debug> std::fmt::Debug
    for OrdinaryAdsDevelopmentCompositionError<'_, T, I, E>
{
    /// Format the typed error without exposing the retained request.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Intake { error, .. } => formatter.debug_tuple("Intake").field(error).finish(),
            Self::Terminal(error) => formatter.debug_tuple("Terminal").field(error).finish(),
        }
    }
}

// only the concrete public-ad and development-alert bundles below can enter selected execution
mod sealed {
    pub trait Bundle {}
}

/// A selection proof only the exact root intake can construct.
pub struct OrdinaryAdsDevelopmentSelectionProof(());

/// Execute one existing terminal after exact canonical preselection.
pub trait OrdinaryAdsDevelopmentTerminalBundle<'request, T, O>: sealed::Bundle + Sized
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdsDevelopmentFamily;
    type Completion;
    type Error;

    /// Enter the exact leaf after immutable root selection proves its family.
    fn run_selected(
        self,
        proof: OrdinaryAdsDevelopmentSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> impl Future<Output = Result<Self::Completion, Self::Error>>;
}

/// Select the exact canonical family without authenticating, decoding, or opening effects.
pub fn select_ordinary_ads_development_family<T>(
    dispatch: &OrdinaryParsedDispatch<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<OrdinaryAdsDevelopmentFamily> {
    // held parser and already-terminal outcomes never open a request-local factory
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return None;
    };
    let resolution = request.resolution(environment);
    // public ads use only registrations whose query-free selector is exact
    if let AdsOrdinaryDispatch::Route(route) =
        dispatch_ads_ordinary(&resolution, AdsOrdinaryDispatchInput::without_queries())
    {
        let family = match route.family() {
            AdsOrdinaryRouteFamily::AdExposure => Some(OrdinaryAdsDevelopmentFamily::AdExposure),
            AdsOrdinaryRouteFamily::AdMeasure => Some(OrdinaryAdsDevelopmentFamily::AdMeasure),
            AdsOrdinaryRouteFamily::AdClick => Some(OrdinaryAdsDevelopmentFamily::AdClick),
            AdsOrdinaryRouteFamily::AdminConfiguration
            | AdsOrdinaryRouteFamily::AdminGlobal
            | AdsOrdinaryRouteFamily::AdminCampaigns
            | AdsOrdinaryRouteFamily::AdminCreateCampaign
            | AdsOrdinaryRouteFamily::AdminEndCampaign
            | AdsOrdinaryRouteFamily::AdminInventory
            | AdsOrdinaryRouteFamily::AdminCampaignReportCsv
            | AdsOrdinaryRouteFamily::AdminCampaignReport
            | AdsOrdinaryRouteFamily::AdminReportShares
            | AdsOrdinaryRouteFamily::AdminCreateReportShare
            | AdsOrdinaryRouteFamily::AdminRevokeReportShare
            | AdsOrdinaryRouteFamily::AdminPlacement => None,
        };
        // stop after an exact public ads registration is found
        if family.is_some() {
            return family;
        }
    }
    // only the existing development registration can claim the remaining request
    match dispatch_development_alert(&resolution) {
        DevelopmentAlertDispatch::Route(_) => Some(OrdinaryAdsDevelopmentFamily::DevelopmentAlert),
        DevelopmentAlertDispatch::Handoff(_) => None,
    }
}

/// Build request-local ports only after exact family selection and execute one existing terminal.
pub async fn execute_ordinary_ads_development_composition_terminal<'request, T, B, F, I, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    OrdinaryAdsDevelopmentCompositionOutcome<'request, T, B::Completion, F>,
    OrdinaryAdsDevelopmentCompositionError<'request, T, I, B::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryAdsDevelopmentTerminalBundle<'request, T, O>,
    F: AsyncFnOnce(&BoundOrdinaryApplicationRequest<'request, T>) -> Result<B, I>,
{
    // every unrelated route retains the exact unopened factory and parser owner
    if select_ordinary_ads_development_family(&dispatch, environment) != Some(B::FAMILY) {
        return Ok(OrdinaryAdsDevelopmentCompositionOutcome::Other {
            dispatch,
            make_bundle,
        });
    }
    // exact family selection can succeed only for an admitted request
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(OrdinaryAdsDevelopmentCompositionOutcome::Other {
            dispatch,
            make_bundle,
        });
    };
    // only the selected request may authenticate or decode its terminal-specific values
    let bundle = match make_bundle(request).await {
        Ok(bundle) => bundle,
        Err(error) => {
            return Err(OrdinaryAdsDevelopmentCompositionError::Intake { dispatch, error });
        }
    };
    let completion = bundle
        .run_selected(
            OrdinaryAdsDevelopmentSelectionProof(()),
            dispatch,
            environment,
            freshness,
            output,
        )
        .await
        .map_err(OrdinaryAdsDevelopmentCompositionError::Terminal)?;
    Ok(OrdinaryAdsDevelopmentCompositionOutcome::Completed(
        completion,
    ))
}

/// Existing public-ad ports retained beside their exact JSON graph.
pub struct OrdinaryPublicAdsTerminalBundle<'ports, 'decision, 'identity, 'origin, J, E, M, S>
where
    J: Json,
{
    pub json: &'ports J,
    pub ports: OrdinaryPublicAdsPorts<'ports, 'decision, 'identity, 'origin, E, M, S>,
}

/// Typed exposure marker over the shared public-ad terminal.
pub struct OrdinaryAdExposureTerminal<'ports, 'decision, 'identity, 'origin, J, E, M, S>(
    pub OrdinaryPublicAdsTerminalBundle<'ports, 'decision, 'identity, 'origin, J, E, M, S>,
)
where
    J: Json;

/// Typed measurement marker over the shared public-ad terminal.
pub struct OrdinaryAdMeasureTerminal<'ports, 'decision, 'identity, 'origin, J, E, M, S>(
    pub OrdinaryPublicAdsTerminalBundle<'ports, 'decision, 'identity, 'origin, J, E, M, S>,
)
where
    J: Json;

/// Typed click marker over the shared public-ad terminal.
pub struct OrdinaryAdClickTerminal<'ports, 'decision, 'identity, 'origin, J, E, M, S>(
    pub OrdinaryPublicAdsTerminalBundle<'ports, 'decision, 'identity, 'origin, J, E, M, S>,
)
where
    J: Json;

macro_rules! impl_public_ads_terminal {
    ($bundle:ident, $family:ident) => {
        impl<J: Json, E, M, S> sealed::Bundle for $bundle<'_, '_, '_, '_, J, E, M, S> {}

        impl<'request, 'ports, 'decision, 'identity, 'origin, J, E, M, S, O>
            OrdinaryAdsDevelopmentTerminalBundle<'request, J::Node, O>
            for $bundle<'ports, 'decision, 'identity, 'origin, J, E, M, S>
        where
            J: Json,
            E: AdExposureEffects,
            M: AdMutationEffects,
            S: FnMut() -> crate::contract::WsfStatus,
            O: BufferedResponseSink,
        {
            const FAMILY: OrdinaryAdsDevelopmentFamily = OrdinaryAdsDevelopmentFamily::$family;
            type Completion = ();
            type Error = OrdinaryTerminalError<O::Error>;

            /// Execute the same immutable family established by the root selection proof.
            async fn run_selected(
                self,
                _: OrdinaryAdsDevelopmentSelectionProof,
                dispatch: OrdinaryParsedDispatch<'request, J::Node>,
                environment: OrdinaryRuntimeEnvironment,
                freshness: Freshness<'_>,
                output: &mut O,
            ) -> Result<(), Self::Error> {
                let Self(OrdinaryPublicAdsTerminalBundle { json, ports }) = self;
                let OrdinaryPublicAdsPorts {
                    auth,
                    origin,
                    exposure_effects,
                    mutation_effects,
                    status,
                } = ports;
                let remaining = execute_ordinary_public_ads_terminal(
                    dispatch,
                    environment,
                    json,
                    OrdinaryPublicAdsPorts {
                        auth,
                        origin,
                        exposure_effects,
                        mutation_effects,
                        status: &mut *status,
                    },
                    freshness,
                    output,
                )
                .await?;
                // the same immutable dispatcher and family were proven before bundle creation
                if remaining.is_some() {
                    unreachable!("selected public ads family diverged during immutable execution");
                }
                Ok(())
            }
        }
    };
}

impl_public_ads_terminal!(OrdinaryAdExposureTerminal, AdExposure);
impl_public_ads_terminal!(OrdinaryAdMeasureTerminal, AdMeasure);
impl_public_ads_terminal!(OrdinaryAdClickTerminal, AdClick);

/// Exact development-alert input retained with the existing cache and projection ports.
pub struct OrdinaryDevelopmentAlertTerminalBundle<'ports, A, S> {
    pub input: WsfBulletinInput,
    pub ports: OrdinaryDevelopmentAlertPorts<'ports, A, S>,
}

impl<A, S> sealed::Bundle for OrdinaryDevelopmentAlertTerminalBundle<'_, A, S> {}

impl<'request, T, A, S, O> OrdinaryAdsDevelopmentTerminalBundle<'request, T, O>
    for OrdinaryDevelopmentAlertTerminalBundle<'_, A, S>
where
    A: WsfBulletinNormalizationAuthority,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdsDevelopmentFamily = OrdinaryAdsDevelopmentFamily::DevelopmentAlert;
    type Completion = OrdinaryDevelopmentAlertDelivery<O::Error>;
    type Error = DevelopmentAlertWireError<A::HtmlError>;

    /// Reborrow cache owners and preserve notification custody even on physical output failure.
    async fn run_selected(
        self,
        _: OrdinaryAdsDevelopmentSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<Self::Completion, Self::Error> {
        let Self { input, ports } = self;
        let OrdinaryDevelopmentAlertPorts {
            cache,
            authority,
            status,
        } = ports;
        match execute_ordinary_development_alert_terminal(
            dispatch,
            environment,
            &input,
            OrdinaryDevelopmentAlertPorts {
                cache: &mut *cache,
                authority: &mut *authority,
                status: &mut *status,
            },
            freshness,
            output,
        )? {
            Ok(delivery) => Ok(delivery),
            Err(_) => {
                unreachable!("selected development alert diverged during immutable execution")
            }
        }
    }
}

#[cfg(test)]
#[path = "ordinary_ads_development_composition_application_tests.rs"]
mod tests;
