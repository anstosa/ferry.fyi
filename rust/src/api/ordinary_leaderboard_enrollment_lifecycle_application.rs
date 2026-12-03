//! execute admitted authenticated enrollment lifecycle requests through existing typed owners.
//!
//! required authentication and common JSON decoding remain outside this boundary. Each exact
//! route owner retains feature admission, policy, persistence, credential and response custody.

use crate::{
    http::{
        application_auth::AuthorizedUser,
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
    persistence::automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
};

use super::{
    authenticated_enrollment_lifecycle_route::{
        EnrollmentLifecycleCreatePorts, EnrollmentLifecycleHealthAckPorts,
        EnrollmentLifecycleIssueConfigurationPort, EnrollmentLifecycleNonceHasher,
        EnrollmentLifecycleRotatePorts,
    },
    authenticated_enrollment_lifecycle_wire::EnrollmentLifecycleWireResponse,
    authenticated_enrollment_revoke_route::{
        AuthenticatedEnrollmentAdmission, AuthenticatedEnrollmentRevokeStatusPort,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatchInput, LeaderboardOrdinaryRoute, LeaderboardOrdinaryRouteFamily,
        select_leaderboard_mutation,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};
use crate::persistence::{
    native_enrollment_create::NativeEnrollmentCreateReadiness,
    native_enrollment_create_service::{
        NativeEnrollmentCreateServiceDatabase, NativeEnrollmentCreateServiceIssuer,
    },
    native_enrollment_health_ack_service::NativeEnrollmentHealthAckServiceDatabase,
    native_enrollment_rotate::NativeEnrollmentRotationReadiness,
    native_enrollment_rotate_service::{
        NativeEnrollmentRotationCredentialIssuer, NativeEnrollmentRotationServiceDatabase,
    },
};

/// exact lifecycle owner selected by the ordinary registered operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryLeaderboardEnrollmentLifecycleKind {
    Create,
    HealthUpdate,
    Rotate,
    RotationAcknowledgement,
}

/// a completed lifecycle request retaining admitted and route-owned response fields.
pub struct OrdinaryLeaderboardEnrollmentLifecycleResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    kind: OrdinaryLeaderboardEnrollmentLifecycleKind,
    response: EnrollmentLifecycleWireResponse,
}

impl OrdinaryLeaderboardEnrollmentLifecycleResponse<'_> {
    /// apply the route-owned lifecycle method to the retained private response.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryLeaderboardEnrollmentLifecycleResponsePlan<'body, 'headers> {
        let metadata = self.response.metadata();
        let buffered = self.response.plan(freshness);
        OrdinaryLeaderboardEnrollmentLifecycleResponsePlan {
            content_type: (!buffered.strip_content_type).then_some(metadata.content_type),
            robots: metadata.x_robots_tag,
            buffered,
        }
    }

    /// return the exact selected lifecycle owner.
    pub const fn kind(&self) -> OrdinaryLeaderboardEnrollmentLifecycleKind {
        self.kind
    }

    /// lend only the existing route owner's private representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryLeaderboardEnrollmentLifecycleResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return unrelated requests to their original application owner unchanged.
pub enum OrdinaryLeaderboardEnrollmentLifecycle<'request, T> {
    Response(OrdinaryLeaderboardEnrollmentLifecycleResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: LeaderboardOrdinaryDispatchInput<'request>,
    },
}

/// return the parser and exact decoded lifecycle input to the next terminal owner.
pub struct OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: LeaderboardOrdinaryDispatchInput<'request>,
}

/// authenticated identity, time and exact creation owners for one terminal request.
pub struct OrdinaryLeaderboardEnrollmentCreateTerminalPorts<'ports, A, H, S, C, R, D, I> {
    pub user: &'ports AuthorizedUser<'ports>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub route: EnrollmentLifecycleCreatePorts<'ports, A, H, S, C, R, D, I>,
}

/// authenticated identity, time and exact health owners for one terminal request.
pub struct OrdinaryLeaderboardEnrollmentHealthTerminalPorts<'ports, A, H, S, D> {
    pub user: &'ports AuthorizedUser<'ports>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub route: EnrollmentLifecycleHealthAckPorts<'ports, A, H, S, D>,
}

/// authenticated identity, time and exact rotation owners for one terminal request.
pub struct OrdinaryLeaderboardEnrollmentRotateTerminalPorts<'ports, A, H, S, C, R, D, I> {
    pub user: &'ports AuthorizedUser<'ports>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub route: EnrollmentLifecycleRotatePorts<'ports, A, H, S, C, R, D, I>,
}

/// authenticated identity, time and exact acknowledgement owners for one terminal request.
pub struct OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts<'ports, A, H, S, D> {
    pub user: &'ports AuthorizedUser<'ports>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub route: EnrollmentLifecycleHealthAckPorts<'ports, A, H, S, D>,
}

/// execute one decoded enrollment creation after ordinary admission.
pub async fn execute_ordinary_leaderboard_enrollment_create<'request, T, A, H, S, C, R, D, I>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    ports: EnrollmentLifecycleCreatePorts<'_, A, H, S, C, R, D, I>,
) -> Result<OrdinaryLeaderboardEnrollmentLifecycle<'request, T>, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentCreateReadiness,
    D: NativeEnrollmentCreateServiceDatabase,
    I: NativeEnrollmentCreateServiceIssuer,
{
    let resolution = request.resolution(environment);
    let route = match select_leaderboard_mutation(
        &resolution,
        input,
        &[LeaderboardOrdinaryRouteFamily::EnrollmentCreate],
    ) {
        Ok(LeaderboardOrdinaryRoute::EnrollmentCreate(route)) => route,
        Ok(_) => unreachable!("create selector returned an unlisted family"),
        Err(input) => {
            return Ok(OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input });
        }
    };
    let response = route.execute(user, now, ports).await?;
    Ok(OrdinaryLeaderboardEnrollmentLifecycle::Response(
        finish_leaderboard_enrollment_lifecycle(
            request,
            OrdinaryLeaderboardEnrollmentLifecycleKind::Create,
            response,
        ),
    ))
}

/// execute one decoded enrollment health update after ordinary admission.
pub async fn execute_ordinary_leaderboard_enrollment_health_update<'request, T, A, H, S, D>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    ports: EnrollmentLifecycleHealthAckPorts<'_, A, H, S, D>,
) -> Result<OrdinaryLeaderboardEnrollmentLifecycle<'request, T>, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
{
    let resolution = request.resolution(environment);
    let route = match select_leaderboard_mutation(
        &resolution,
        input,
        &[LeaderboardOrdinaryRouteFamily::EnrollmentHealthUpdate],
    ) {
        Ok(LeaderboardOrdinaryRoute::EnrollmentHealthUpdate(route)) => route,
        Ok(_) => unreachable!("health selector returned an unlisted family"),
        Err(input) => {
            return Ok(OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input });
        }
    };
    let response = route.execute(user, now, ports).await?;
    Ok(OrdinaryLeaderboardEnrollmentLifecycle::Response(
        finish_leaderboard_enrollment_lifecycle(
            request,
            OrdinaryLeaderboardEnrollmentLifecycleKind::HealthUpdate,
            response,
        ),
    ))
}

/// execute one decoded enrollment rotation after ordinary admission.
pub async fn execute_ordinary_leaderboard_enrollment_rotate<'request, T, A, H, S, C, R, D, I>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    ports: EnrollmentLifecycleRotatePorts<'_, A, H, S, C, R, D, I>,
) -> Result<OrdinaryLeaderboardEnrollmentLifecycle<'request, T>, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentRotationReadiness,
    D: NativeEnrollmentRotationServiceDatabase,
    I: NativeEnrollmentRotationCredentialIssuer,
{
    let resolution = request.resolution(environment);
    let route = match select_leaderboard_mutation(
        &resolution,
        input,
        &[LeaderboardOrdinaryRouteFamily::EnrollmentRotate],
    ) {
        Ok(LeaderboardOrdinaryRoute::EnrollmentRotate(route)) => route,
        Ok(_) => unreachable!("rotation selector returned an unlisted family"),
        Err(input) => {
            return Ok(OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input });
        }
    };
    let response = route.execute(user, now, ports).await?;
    Ok(OrdinaryLeaderboardEnrollmentLifecycle::Response(
        finish_leaderboard_enrollment_lifecycle(
            request,
            OrdinaryLeaderboardEnrollmentLifecycleKind::Rotate,
            response,
        ),
    ))
}

/// execute one decoded enrollment rotation acknowledgement after ordinary admission.
pub async fn execute_ordinary_leaderboard_enrollment_rotation_acknowledgement<
    'request,
    T,
    A,
    H,
    S,
    D,
>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    user: &AuthorizedUser<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    ports: EnrollmentLifecycleHealthAckPorts<'_, A, H, S, D>,
) -> Result<OrdinaryLeaderboardEnrollmentLifecycle<'request, T>, ScheduleWireError>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
{
    let resolution = request.resolution(environment);
    let route = match select_leaderboard_mutation(
        &resolution,
        input,
        &[LeaderboardOrdinaryRouteFamily::EnrollmentRotationAcknowledgement],
    ) {
        Ok(LeaderboardOrdinaryRoute::EnrollmentRotationAcknowledgement(route)) => route,
        Ok(_) => unreachable!("acknowledgement selector returned an unlisted family"),
        Err(input) => {
            return Ok(OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input });
        }
    };
    let response = route.execute(user, now, ports).await?;
    Ok(OrdinaryLeaderboardEnrollmentLifecycle::Response(
        finish_leaderboard_enrollment_lifecycle(
            request,
            OrdinaryLeaderboardEnrollmentLifecycleKind::RotationAcknowledgement,
            response,
        ),
    ))
}

/// execute and write only one exact admitted enrollment creation.
pub async fn execute_ordinary_leaderboard_enrollment_create_terminal<
    'request,
    T,
    A,
    H,
    S,
    C,
    R,
    D,
    I,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    ports: OrdinaryLeaderboardEnrollmentCreateTerminalPorts<'_, A, H, S, C, R, D, I>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentCreateReadiness,
    D: NativeEnrollmentCreateServiceDatabase,
    I: NativeEnrollmentCreateServiceIssuer,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff { dispatch, input },
        ));
    };
    match execute_ordinary_leaderboard_enrollment_create(
        request,
        environment,
        input,
        ports.user,
        ports.now,
        ports.route,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardEnrollmentLifecycle::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input } => Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            },
        )),
    }
}

/// execute and write only one exact admitted enrollment health update.
pub async fn execute_ordinary_leaderboard_enrollment_health_update_terminal<
    'request,
    T,
    A,
    H,
    S,
    D,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    ports: OrdinaryLeaderboardEnrollmentHealthTerminalPorts<'_, A, H, S, D>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff { dispatch, input },
        ));
    };
    match execute_ordinary_leaderboard_enrollment_health_update(
        request,
        environment,
        input,
        ports.user,
        ports.now,
        ports.route,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardEnrollmentLifecycle::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input } => Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            },
        )),
    }
}

/// execute and write only one exact admitted enrollment rotation.
pub async fn execute_ordinary_leaderboard_enrollment_rotate_terminal<
    'request,
    T,
    A,
    H,
    S,
    C,
    R,
    D,
    I,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    ports: OrdinaryLeaderboardEnrollmentRotateTerminalPorts<'_, A, H, S, C, R, D, I>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentRotationReadiness,
    D: NativeEnrollmentRotationServiceDatabase,
    I: NativeEnrollmentRotationCredentialIssuer,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff { dispatch, input },
        ));
    };
    match execute_ordinary_leaderboard_enrollment_rotate(
        request,
        environment,
        input,
        ports.user,
        ports.now,
        ports.route,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardEnrollmentLifecycle::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input } => Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            },
        )),
    }
}

/// execute and write only one exact admitted enrollment rotation acknowledgement.
pub async fn execute_ordinary_leaderboard_enrollment_rotation_acknowledgement_terminal<
    'request,
    T,
    A,
    H,
    S,
    D,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    ports: OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts<'_, A, H, S, D>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff { dispatch, input },
        ));
    };
    match execute_ordinary_leaderboard_enrollment_rotation_acknowledgement(
        request,
        environment,
        input,
        ports.user,
        ports.now,
        ports.route,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardEnrollmentLifecycle::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardEnrollmentLifecycle::Other { request, input } => Ok(Some(
            OrdinaryLeaderboardEnrollmentLifecycleTerminalHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            },
        )),
    }
}

/// bind exact private route metadata to the already-admitted outer response fields.
fn finish_leaderboard_enrollment_lifecycle<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryLeaderboardEnrollmentLifecycleKind,
    response: EnrollmentLifecycleWireResponse,
) -> OrdinaryLeaderboardEnrollmentLifecycleResponse<'request> {
    let metadata = response.metadata();
    let cache = CacheHeaders {
        cache_control: Some(metadata.cache_control),
        cdn_cache_control: Some(metadata.cdn_cache_control),
        surrogate_control: Some(metadata.surrogate_control),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryLeaderboardEnrollmentLifecycleResponse {
        allow_origin: request.cors.origin,
        cache,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        kind,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_leaderboard_enrollment_lifecycle_application_tests.rs"]
mod tests;
