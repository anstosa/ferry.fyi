//! execute admitted legacy feature and ticket settings routes through existing owners.
//!
//! authentication, owner authorization, typed confirmation, feature policy and persistence
//! remain outside this boundary. This application only selects the four exact registered route
//! variants and binds their existing responses to ordinary admission fields.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
};

use super::{
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_feature_route_wire::AdminFeatureWireResponse,
    admin_ticket_settings::AdminTicketSettingsEffects,
    admin_ticket_settings_route_wire::{
        AdminTicketSettingsReadMethod, AdminTicketSettingsWireResponse,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatchInput, OwnerAdminLegacyFeatureInput, OwnerAdminLegacySettingsRoute,
        select_owner_admin_legacy_settings,
    },
    public_feature_read::PublicFeatureReadEffects,
    public_schedule_json::ScheduleWireError,
};

/// decoded input supplied by the existing common JSON owner for one selected route.
pub enum OrdinaryAdminLegacySettingsInput {
    None,
    LegacyFeature(OwnerAdminLegacyFeatureInput),
    TicketSettings(AdminTypedConfirmationBody),
}

impl OrdinaryAdminLegacySettingsInput {
    /// project only the three existing dispatcher input profiles covered here.
    fn into_dispatch_input(self) -> OwnerAdminDispatchInput {
        // preserve the already-decoded input without parsing or interpreting it
        match self {
            Self::None => OwnerAdminDispatchInput::None,
            Self::LegacyFeature(input) => OwnerAdminDispatchInput::LegacyFeature(input),
            Self::TicketSettings(body) => OwnerAdminDispatchInput::AdminConfirmation(body),
        }
    }

    /// recover the exact application input returned unchanged by the consuming selector.
    fn from_dispatch_input(input: OwnerAdminDispatchInput) -> Self {
        // reverse only variants this application can project into the shared dispatcher type
        match input {
            OwnerAdminDispatchInput::None => Self::None,
            OwnerAdminDispatchInput::LegacyFeature(input) => Self::LegacyFeature(input),
            OwnerAdminDispatchInput::AdminConfirmation(body) => Self::TicketSettings(body),
            OwnerAdminDispatchInput::UserDirectory(_) | OwnerAdminDispatchInput::UserSupport(_) => {
                unreachable!("legacy settings selector returned an input it was never given")
            }
        }
    }
}

/// existing owner and business ports borrowed for one settings request.
pub struct OrdinaryAdminLegacySettingsPorts<'ports, I, F, P, T, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub identity: &'ports I,
    pub feature_effects: &'ports F,
    pub feature_reads: &'ports mut P,
    pub ticket_effects: &'ports T,
    pub status: &'ports mut S,
}

/// identify the exact existing settings route owner retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminLegacySettingsKind {
    LegacyFeatureRead,
    LegacyFeatureUpdate,
    TicketSettingsRead,
    TicketSettingsUpdate,
}

enum OrdinaryAdminLegacySettingsWireResponse {
    LegacyFeature {
        method: &'static str,
        response: AdminFeatureWireResponse,
    },
    TicketSettingsRead {
        method: AdminTicketSettingsReadMethod,
        response: AdminTicketSettingsWireResponse,
    },
    TicketSettingsUpdate(AdminTicketSettingsWireResponse),
}

/// one completed settings route with admitted and route-owned response fields.
pub struct OrdinaryAdminLegacySettingsResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminLegacySettingsKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAdminLegacySettingsWireResponse,
}

impl OrdinaryAdminLegacySettingsResponse<'_> {
    /// apply the selected existing GET, HEAD or PUT response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminLegacySettingsPlan<'body, 'headers> {
        // retain each route owner's exact method and response metadata
        match &self.response {
            OrdinaryAdminLegacySettingsWireResponse::LegacyFeature { method, response } => {
                let buffered = response.plan(method, freshness);
                OrdinaryAdminLegacySettingsPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryAdminLegacySettingsWireResponse::TicketSettingsRead { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAdminLegacySettingsPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryAdminLegacySettingsWireResponse::TicketSettingsUpdate(response) => {
                let buffered = response.plan_put(freshness);
                OrdinaryAdminLegacySettingsPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
        }
    }

    /// lend the exact existing route owner's private representation.
    pub fn representation(&self) -> &[u8] {
        // preserve both response families without re-encoding either body
        match &self.response {
            OrdinaryAdminLegacySettingsWireResponse::LegacyFeature { response, .. } => {
                response.representation()
            }
            OrdinaryAdminLegacySettingsWireResponse::TicketSettingsRead { response, .. }
            | OrdinaryAdminLegacySettingsWireResponse::TicketSettingsUpdate(response) => {
                response.representation()
            }
        }
    }
}

/// final route fields beside the shared buffered sender result.
pub struct OrdinaryAdminLegacySettingsPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every unrelated owner-admin route to its original application owner.
pub enum OrdinaryAdminLegacySettingsApplication<'request, T> {
    Response(OrdinaryAdminLegacySettingsResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: OrdinaryAdminLegacySettingsInput,
    },
}

/// one unselected parser outcome retaining its independently decoded settings input.
pub struct OrdinaryAdminLegacySettingsHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: OrdinaryAdminLegacySettingsInput,
}

/// execute one legacy feature or ticket settings route through its exact typed owner.
pub async fn execute_ordinary_admin_legacy_settings<'request, T, I, F, P, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: OrdinaryAdminLegacySettingsInput,
    ports: OrdinaryAdminLegacySettingsPorts<'_, I, F, P, E, S>,
) -> Result<OrdinaryAdminLegacySettingsApplication<'request, T>, ScheduleWireError>
where
    I: crate::http::application_owner::OwnerIdentityEffects,
    F: AdminFeaturePolicyEffects,
    P: PublicFeatureReadEffects,
    E: AdminTicketSettingsEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // move input only after exact settings selection and recover it on every mismatch
    let route = match select_owner_admin_legacy_settings(&resolution, input.into_dispatch_input()) {
        Ok(route) => route,
        Err(input) => {
            return Ok(OrdinaryAdminLegacySettingsApplication::Other {
                request,
                input: OrdinaryAdminLegacySettingsInput::from_dispatch_input(input),
            });
        }
    };
    // invoke exactly the existing settings owner selected before input custody moved
    let (kind, response) = match route {
        OwnerAdminLegacySettingsRoute::LegacyFeatureRead(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    ports.identity,
                    ports.feature_reads,
                    &mut *ports.status,
                )
                .await?;
            (
                OrdinaryAdminLegacySettingsKind::LegacyFeatureRead,
                OrdinaryAdminLegacySettingsWireResponse::LegacyFeature {
                    method: method.as_str(),
                    response,
                },
            )
        }
        OwnerAdminLegacySettingsRoute::LegacyFeatureUpdate(route) => {
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    ports.feature_effects,
                    ports.feature_reads,
                    &mut *ports.status,
                )
                .await?;
            (
                OrdinaryAdminLegacySettingsKind::LegacyFeatureUpdate,
                OrdinaryAdminLegacySettingsWireResponse::LegacyFeature {
                    method: "PUT",
                    response,
                },
            )
        }
        OwnerAdminLegacySettingsRoute::TicketSettingsRead(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.ticket_effects,
                )
                .await?;
            (
                OrdinaryAdminLegacySettingsKind::TicketSettingsRead,
                OrdinaryAdminLegacySettingsWireResponse::TicketSettingsRead { method, response },
            )
        }
        OwnerAdminLegacySettingsRoute::TicketSettingsUpdate(route) => {
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.ticket_effects,
                )
                .await?;
            (
                OrdinaryAdminLegacySettingsKind::TicketSettingsUpdate,
                OrdinaryAdminLegacySettingsWireResponse::TicketSettingsUpdate(response),
            )
        }
    };
    Ok(OrdinaryAdminLegacySettingsApplication::Response(
        finish_legacy_settings(request, kind, response),
    ))
}

/// execute and write one admitted legacy feature or ticket settings route.
pub async fn execute_ordinary_admin_legacy_settings_terminal<'request, T, I, F, P, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: OrdinaryAdminLegacySettingsInput,
    ports: OrdinaryAdminLegacySettingsPorts<'_, I, F, P, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryAdminLegacySettingsHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    I: crate::http::application_owner::OwnerIdentityEffects,
    F: AdminFeaturePolicyEffects,
    P: PublicFeatureReadEffects,
    E: AdminTicketSettingsEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every parser-owned or already-terminal outcome retains its decoded settings sidecar
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryAdminLegacySettingsHandoff { dispatch, input }));
        }
    };
    // the existing application retains canonical route selection and all business ownership
    match execute_ordinary_admin_legacy_settings(request, environment, input, ports)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryAdminLegacySettingsApplication::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAdminLegacySettingsApplication::Other { request, input } => {
            Ok(Some(OrdinaryAdminLegacySettingsHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// bind existing route metadata to the already-admitted outer response fields.
fn finish_legacy_settings<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminLegacySettingsKind,
    response: OrdinaryAdminLegacySettingsWireResponse,
) -> OrdinaryAdminLegacySettingsResponse<'request> {
    // copy only immutable metadata shared by the two existing response families
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryAdminLegacySettingsWireResponse::LegacyFeature { response, .. } => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAdminLegacySettingsWireResponse::TicketSettingsRead { response, .. }
        | OrdinaryAdminLegacySettingsWireResponse::TicketSettingsUpdate(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminLegacySettingsResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        kind,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_legacy_settings_application_tests.rs"]
mod tests;
