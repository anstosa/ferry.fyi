//! Compose all canonical owner-admin ads mutations behind one admitted terminal.
//!
//! The selected leaf owns confirmation, policy, persistence and response behavior. Method-level
//! dispatch keeps the configuration path independent of the campaign/share mutation paths.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody, application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer, buffered_response_writer::BufferedResponseSink,
        freshness::Freshness, ordinary_request_body::OrdinaryParsedDispatch,
    },
};

use super::{
    admin_ad_campaign_routes::AdminAdCampaignRoutesEffects,
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    ordinary_admin_ads_campaign_mutation_application::{
        OrdinaryAdminAdsCampaignMutationPorts,
        execute_ordinary_admin_ads_campaign_mutation_terminal,
    },
    ordinary_admin_ads_configuration_mutation_application::{
        OrdinaryAdminAdsConfigurationMutationPorts,
        execute_ordinary_admin_ads_configuration_mutation_terminal,
    },
    ordinary_admin_ads_report_share_mutation_application::{
        OrdinaryAdminAdsReportShareMutationPorts,
        execute_ordinary_admin_ads_report_share_mutation_terminal,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// Preserve the original parser and confirmation owners on nonselection.
pub struct OrdinaryAdminAdsMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub body: AdminTypedConfirmationBody,
}

/// Borrow the existing configuration and campaign effect owners.
pub struct OrdinaryAdminAdsMutationPorts<'ports, 'identity, A, C, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub configuration: &'ports A,
    pub campaign: &'ports C,
    pub status: &'ports mut S,
}

/// Execute at most one registered configuration, campaign or share write.
pub async fn execute_ordinary_admin_ads_mutation_composition_terminal<
    'request,
    'ports,
    'identity,
    T,
    A,
    C,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminAdsMutationPorts<'ports, 'identity, A, C, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryAdminAdsMutationHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    'identity: 'ports,
    A: AdminAdConfigurationEffects,
    C: AdminAdCampaignRoutesEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    // only registered ads mutations may enter a leaf selection
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(Some(OrdinaryAdminAdsMutationHandoff { dispatch, body }));
    };
    let resolution = request.resolution(environment);
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return Ok(Some(OrdinaryAdminAdsMutationHandoff { dispatch, body }));
    };
    // leave every other surface with its original sidecar
    if operation.surface != "api-admin-ads" {
        return Ok(Some(OrdinaryAdminAdsMutationHandoff { dispatch, body }));
    }
    let method = resolution.ingress().request().method;
    let OrdinaryAdminAdsMutationPorts {
        authorizer,
        user,
        configuration,
        campaign,
        status,
    } = ports;
    // the selected method determines the only compatible mutation subtree
    match method {
        "PUT" => execute_ordinary_admin_ads_configuration_mutation_terminal(
            dispatch,
            environment,
            body,
            OrdinaryAdminAdsConfigurationMutationPorts {
                authorizer,
                user,
                effects: configuration,
                status,
            },
            freshness,
            output,
        )
        .await
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryAdminAdsMutationHandoff {
                dispatch: handoff.dispatch,
                body: handoff.body,
            })
        }),
        "POST" => {
            // selected campaign effects and output errors are terminal before sharing
            let Some(handoff) = execute_ordinary_admin_ads_campaign_mutation_terminal(
                dispatch,
                environment,
                body,
                OrdinaryAdminAdsCampaignMutationPorts {
                    authorizer,
                    user,
                    effects: campaign,
                    status: &mut *status,
                },
                freshness,
                output,
            )
            .await?
            else {
                return Ok(None);
            };
            execute_ordinary_admin_ads_report_share_mutation_terminal(
                handoff.dispatch,
                environment,
                handoff.body,
                OrdinaryAdminAdsReportShareMutationPorts {
                    authorizer,
                    user,
                    effects: campaign,
                    status,
                },
                freshness,
                output,
            )
            .await
            .map(|handoff| {
                handoff.map(|handoff| OrdinaryAdminAdsMutationHandoff {
                    dispatch: handoff.dispatch,
                    body: handoff.body,
                })
            })
        }
        _ => Ok(Some(OrdinaryAdminAdsMutationHandoff { dispatch, body })),
    }
}

#[cfg(test)]
#[path = "ordinary_admin_ads_mutation_composition_application_tests.rs"]
mod tests;
