//! Compose every admitted ordinary public read behind one typed terminal boundary.
//!
//! Parsing, policy, route selection, cache ownership, effects and wire formatting remain in
//! their existing owners. This boundary advances one dispatch in source order and stops after
//! the first owner either writes a response or reports a typed failure.

use std::sync::Arc;

use js_json_text::Json;

use crate::{
    http::{
        buffered_response_writer::BufferedResponseSink, freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch, rate_limit::IpPartition,
    },
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
        wsf_vessel_model_cache::WsfVesselModelCacheRead,
    },
    persistence::wsf_terminal_docks_sql::WsfTerminalDockSqlTransport,
};

use super::{
    bulletin_refresh::BulletinFreshness,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_fare_quote_application::OrdinaryFareQuotePorts,
    ordinary_fare_quote_terminal_application::execute_ordinary_fare_quote_terminal,
    ordinary_intake_terminal::{OrdinaryTerminalError, execute_ordinary_sync_terminal},
    ordinary_nonwsf_terminal_application::{
        OrdinaryNonWsfTerminalPorts, execute_ordinary_nonwsf_terminal,
    },
    ordinary_schedule_read_application::OrdinaryCurrentServiceDatePort,
    ordinary_wsf_schedule_terminal_application::{
        OrdinaryWsfScheduleTerminalPorts, execute_ordinary_wsf_schedule_terminal,
    },
    public_fare_catalog_service::PublicFareQueryEffects,
    public_fare_route::{PublicFareRoute, PublicFareRouteStatusPort},
    public_feature_read::PublicFeatureReadEffects,
    public_leaderboard_read::PublicLeaderboardReadEffects,
    public_nonwsf_dispatch::PublicNonWsfDispatchInput,
    public_schedule_route_wire::{PublicScheduleRouteErrorPort, PublicScheduleRouteStatusPort},
    public_schedule_service::{PublicScheduleActivePort, PublicScheduleService},
    public_schedule_wire::PublicScheduleLiveWire,
    wsf_public_route_wire::WsfPublicRouteStatusPort,
    wsf_terminal_public_wire::WsfTerminalPublicDockWarning,
};

/// Existing public owners borrowed for one admitted ordinary request.
pub struct OrdinaryPublicTerminalPorts<'ports, B, C, D, P, A, Q, W, S, F, E, FS, NS> {
    pub vessels: &'ports WsfVesselModelCacheRead,
    pub bulletins: &'ports B,
    pub cached_status: &'ports mut C,
    pub schedule_service: &'ports PublicScheduleService,
    pub dates: &'ports mut D,
    pub schedule: &'ports mut P,
    pub terminals: &'ports WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    pub docks: &'ports mut Q,
    pub warn: &'ports mut W,
    pub bulletin_authority: &'ports mut A,
    pub terminal_status: &'ports mut S,
    pub fare_owner: &'ports PublicFareRoute,
    pub fare_effects: Arc<F>,
    pub fare_status: &'ports mut FS,
    pub public_effects: &'ports mut E,
    pub public_status: &'ports mut NS,
    pub trusted_partition: IpPartition,
    pub partition_digest: [u8; 6],
    pub now_ms: u64,
}

/// Advance one parsed public request through the complete ordinary public owner chain.
pub async fn execute_ordinary_public_terminal<
    'request,
    J,
    B,
    C,
    D,
    P,
    A,
    Q,
    W,
    S,
    F,
    E,
    FS,
    NS,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, J::Node>,
    environment: OrdinaryRuntimeEnvironment,
    input: PublicNonWsfDispatchInput<'_>,
    json: &J,
    ports: OrdinaryPublicTerminalPorts<'_, B, C, D, P, A, Q, W, S, F, E, FS, NS>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, J::Node>>, OrdinaryTerminalError<O::Error>>
where
    J: Json,
    B: BulletinFreshness,
    C: WsfPublicRouteStatusPort,
    D: OrdinaryCurrentServiceDatePort,
    P: PublicScheduleActivePort
        + PublicScheduleRouteStatusPort
        + PublicScheduleRouteErrorPort<
            <P as crate::jobs::public_schedule_historical_read::PublicScheduleHistoricalPort>::Error,
        >,
    P::LiveSnapshot: PublicScheduleLiveWire,
    A: WsfBulletinNormalizationAuthority,
    Q: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
    S: WsfPublicRouteStatusPort,
    F: PublicFareQueryEffects + Send + 'static,
    E: PublicFeatureReadEffects + PublicLeaderboardReadEffects,
    FS: PublicFareRouteStatusPort,
    NS: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    let OrdinaryPublicTerminalPorts {
        vessels,
        bulletins,
        cached_status,
        schedule_service,
        dates,
        schedule,
        terminals,
        docks,
        warn,
        bulletin_authority,
        terminal_status,
        fare_owner,
        fare_effects,
        fare_status,
        public_effects,
        public_status,
        trusted_partition,
        partition_digest,
        now_ms,
    } = ports;

    // stop after synchronous policy or cache ownership writes a response
    let Some(dispatch) = execute_ordinary_sync_terminal(
        dispatch,
        environment,
        vessels,
        bulletins,
        cached_status,
        freshness,
        output,
    )?
    else {
        return Ok(None);
    };

    // stop after the selected schedule or terminal owner writes a response
    let Some(dispatch) = execute_ordinary_wsf_schedule_terminal(
        dispatch,
        environment,
        OrdinaryWsfScheduleTerminalPorts {
            schedule_service,
            dates,
            schedule,
            terminals,
            docks,
            warn,
            bulletin_authority,
            terminal_status,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };

    // stop after the selected public non-wsf read writes a response
    let Some(dispatch) = execute_ordinary_nonwsf_terminal(
        dispatch,
        environment,
        input,
        OrdinaryNonWsfTerminalPorts {
            fare_owner,
            fare_effects: Arc::clone(&fare_effects),
            fare_status,
            public_effects,
            status: public_status,
            trusted_partition,
            partition_digest,
            now_ms,
        },
        freshness,
        output,
    )
    .await?
    else {
        return Ok(None);
    };

    execute_ordinary_fare_quote_terminal(
        dispatch,
        environment,
        input,
        json,
        OrdinaryFareQuotePorts {
            owner: fare_owner,
            effects: fare_effects,
            trusted_partition,
            partition_digest,
            now_ms,
            status: fare_status,
        },
        freshness,
        output,
    )
    .await
}

#[cfg(test)]
#[path = "ordinary_public_terminal_application_tests.rs"]
mod tests;
