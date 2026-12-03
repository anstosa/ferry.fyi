//! Terminate admitted ordinary public ads and the owner configuration read.
//!
//! Canonical dispatch chooses one existing ads owner before effects begin. Public exposure,
//! measurement, and click owners retain their optional authentication, origin policy, body
//! validation, and inert effect ports. The owner configuration route retains authorization.

use js_json_text::Json;

use crate::http::{
    application_auth::AuthorizedUser,
    application_owner::OwnerAuthorizer,
    buffered_response_writer::BufferedResponseSink,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
};

use super::{
    ad_exposure_route::AdExposureEffects,
    ad_mutation_route::AdMutationEffects,
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    ads_ordinary_dispatch::{
        AdsOrdinaryDispatch, AdsOrdinaryDispatchInput, AdsOrdinaryRouteFamily,
        dispatch_ads_ordinary,
    },
    ordinary_ads_application::{
        OrdinaryAdminAdConfigurationApplication, OrdinaryPublicAdsApplication,
        OrdinaryPublicAdsPorts, execute_ordinary_admin_ad_configuration_read,
        execute_ordinary_public_ads,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// Execute and write only a canonical public ads owner selected after ordinary admission.
pub async fn execute_ordinary_public_ads_terminal<'request, J, E, M, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, J::Node>,
    environment: OrdinaryRuntimeEnvironment,
    json: &J,
    ports: OrdinaryPublicAdsPorts<'_, '_, '_, '_, E, M, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, J::Node>>, OrdinaryTerminalError<O::Error>>
where
    J: Json,
    E: AdExposureEffects,
    M: AdMutationEffects,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every parser-owned or already-terminal outcome stays with its current owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    // canonical dispatch selects exactly one ads owner before any route effect can start
    let Some(family) = selected_ads_family(&request, environment) else {
        return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
    };

    // invoke only one selected public ads application
    let remaining = match family {
        AdsOrdinaryRouteFamily::AdExposure
        | AdsOrdinaryRouteFamily::AdMeasure
        | AdsOrdinaryRouteFamily::AdClick => {
            match execute_ordinary_public_ads(request, environment, json, ports)
                .await
                .map_err(Error::Wire)?
            {
                OrdinaryPublicAdsApplication::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryPublicAdsApplication::Other(request) => request,
            }
        }
        // every owner-admin route keeps its separately authenticated application owner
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
        | AdsOrdinaryRouteFamily::AdminPlacement => request,
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

/// Borrow the existing owner-only configuration effects for one selected read.
pub struct OrdinaryAdminAdConfigurationTerminalPorts<'ports, 'user, A, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'user>,
    pub effects: &'ports A,
    pub status: &'ports mut S,
}

/// Execute and write only the canonical owner-admin ad configuration read.
pub async fn execute_ordinary_admin_ad_configuration_terminal<'request, T, A, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAdminAdConfigurationTerminalPorts<'_, '_, A, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    A: AdminAdConfigurationEffects,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every parser-owned or already-terminal outcome stays with its current owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    // canonical dispatch excludes every public, mutation, campaign, report, and share owner
    if selected_ads_family(&request, environment)
        != Some(AdsOrdinaryRouteFamily::AdminConfiguration)
    {
        return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
    }
    match execute_ordinary_admin_ad_configuration_read(
        request,
        environment,
        ports.authorizer,
        ports.user,
        ports.effects,
        ports.status,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryAdminAdConfigurationApplication::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAdminAdConfigurationApplication::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// Select one canonical ads family without executing any route effect.
fn selected_ads_family<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<AdsOrdinaryRouteFamily> {
    let resolution = request.resolution(environment);
    match dispatch_ads_ordinary(&resolution, AdsOrdinaryDispatchInput::without_queries()) {
        AdsOrdinaryDispatch::Route(route) => Some(route.family()),
        AdsOrdinaryDispatch::Handoff(_) => None,
    }
}

#[cfg(test)]
#[path = "ordinary_ads_terminal_application_tests.rs"]
mod tests;
