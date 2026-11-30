//! serialize held Terminal model publications without fabricating shared contracts.

use std::{collections::BTreeMap, rc::Rc};

use crate::{
    contract::TerminalPoint,
    jobs::{
        wsf_bulletin_cache::{WsfBulletinNormalizationAuthority, WsfCachedBulletin},
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::{
            WsfRefreshTerminalCache, WsfRefreshTerminalCacheRead, WsfRefreshTerminalHandle,
        },
        wsf_terminal_model_cache::{WsfTerminalPayloadHandle, WsfTerminalPayloadPublication},
        wsf_terminal_refresh::{
            TerminalAddressRecord, TerminalInfoRecord, WsfTerminalCoordinatePresence,
            WsfTerminalLocationOrder, WsfTerminalTextPresence,
        },
    },
    persistence::wsf_terminal_docks_sql::{WsfTerminalDockSqlTransport, load_wsf_terminal_docks},
};

use super::{
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
    terminals::TerminalDockReadOutcome,
    wsf_camera_public_wire::write_wsf_camera_publication,
    wsf_route_public_wire::write_wsf_route_publication,
};

/// preserve bounded numeric-format failures at the public wire boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfTerminalPublicWireError {
    Wire(ScheduleWireError),
}

impl From<ScheduleWireError> for WsfTerminalPublicWireError {
    /// retain the shared scalar writer failure.
    fn from(source: ScheduleWireError) -> Self {
        Self::Wire(source)
    }
}

/// preserve the source service's available, warming and not-found observations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WsfPublicTerminalWireResult {
    Available(Vec<u8>),
    NotFound,
    Warming,
}

/// expose only the installed fixed warning, never private SQL diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTerminalPublicDockWarning {
    FallbackToWsfLocations,
}

impl WsfTerminalPublicDockWarning {
    /// return the source service's exact warning text.
    pub const fn message(self) -> &'static str {
        match self {
            Self::FallbackToWsfLocations => {
                "Terminal dock overrides unavailable; using WSF locations"
            }
        }
    }
}

type ActualTerminalPayload = WsfTerminalPayloadPublication<
    crate::jobs::wsf_bulletin_cache::WsfBulletinHandle,
    crate::jobs::wsf_camera_model_cache::WsfCameraHandle,
    Vec<crate::jobs::wsf_route_model_cache::WsfRouteHandle<WsfRouteStaticMetadata>>,
>;

type ActualTerminalPayloadHandle = WsfTerminalPayloadHandle<
    crate::jobs::wsf_bulletin_cache::WsfBulletinHandle,
    crate::jobs::wsf_camera_model_cache::WsfCameraHandle,
    Vec<crate::jobs::wsf_route_model_cache::WsfRouteHandle<WsfRouteStaticMetadata>>,
>;

/// freeze one terminal publication plus source-filtered bulletin and mate children.
struct PreparedTerminal {
    publication: Rc<ActualTerminalPayload>,
    bulletins: Vec<PreparedBulletin>,
    mates: Option<Vec<PreparedTerminal>>,
}

/// retain one exact bulletin revision plus its authority-resolved route prefix.
struct PreparedBulletin {
    publication: Rc<WsfCachedBulletin>,
    route_prefix: String,
}

/// encode one current held Terminal with optional public dock coordinates.
pub fn encode_wsf_terminal_public_wire<A>(
    terminal: &WsfRefreshTerminalHandle<WsfRouteStaticMetadata>,
    docks: &BTreeMap<String, TerminalPoint>,
    bulletin_authority: &mut A,
) -> Result<Vec<u8>, WsfTerminalPublicWireError>
where
    A: WsfBulletinNormalizationAuthority,
{
    let prepared = prepare_terminal(terminal, bulletin_authority);
    let mut writer = ScheduleJsonWriter::new();
    write_terminal(&mut writer, &prepared, docks)?;
    Ok(writer.finish())
}

/// resolve a current model before consulting readiness on a miss.
pub fn read_wsf_public_terminal_wire<A>(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    terminal_id: &str,
    dock_outcome: TerminalDockReadOutcome,
    bulletin_authority: &mut A,
    core_ready: impl FnOnce() -> bool,
) -> Result<WsfPublicTerminalWireResult, WsfTerminalPublicWireError>
where
    A: WsfBulletinNormalizationAuthority,
{
    // an available model suppresses readiness sampling
    if let Some(terminal) = cache.get(terminal_id) {
        let docks = public_docks(dock_outcome);
        return encode_wsf_terminal_public_wire(&terminal, &docks, bulletin_authority)
            .map(WsfPublicTerminalWireResult::Available);
    }
    Ok(if core_ready() {
        WsfPublicTerminalWireResult::NotFound
    } else {
        WsfPublicTerminalWireResult::Warming
    })
}

/// load actual dock SQL only after resolving one available terminal.
pub async fn read_wsf_public_terminal_wire_from_sql<A, T, W>(
    terminal: Option<WsfRefreshTerminalHandle<WsfRouteStaticMetadata>>,
    dock_transport: &mut T,
    warn: &mut W,
    bulletin_authority: &mut A,
    core_ready: impl FnOnce() -> bool,
) -> Result<WsfPublicTerminalWireResult, WsfTerminalPublicWireError>
where
    A: WsfBulletinNormalizationAuthority,
    T: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
{
    // a miss returns readiness without querying optional dock storage
    let Some(terminal) = terminal else {
        return Ok(if core_ready() {
            WsfPublicTerminalWireResult::NotFound
        } else {
            WsfPublicTerminalWireResult::Warming
        });
    };
    let docks = load_public_docks(dock_transport, warn).await;
    encode_wsf_terminal_public_wire(&terminal, &docks, bulletin_authority)
        .map(WsfPublicTerminalWireResult::Available)
}

/// encode the current held directory in JavaScript object-key order.
pub fn encode_wsf_terminal_directory_wire<A>(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    dock_outcome: TerminalDockReadOutcome,
    bulletin_authority: &mut A,
) -> Result<Vec<u8>, WsfTerminalPublicWireError>
where
    A: WsfBulletinNormalizationAuthority,
{
    let docks = public_docks(dock_outcome);
    encode_wsf_terminal_directory_handles_wire(cache.ordered_handles(), &docks, bulletin_authority)
}

/// Encode source-ordered stable handles while reading their current publications late.
fn encode_wsf_terminal_directory_handles_wire<A>(
    terminals: Vec<WsfRefreshTerminalHandle<WsfRouteStaticMetadata>>,
    docks: &BTreeMap<String, TerminalPoint>,
    bulletin_authority: &mut A,
) -> Result<Vec<u8>, WsfTerminalPublicWireError>
where
    A: WsfBulletinNormalizationAuthority,
{
    let prepared = terminals
        .iter()
        .map(|terminal| prepare_terminal(terminal, bulletin_authority))
        .collect::<Vec<_>>();
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|entries| {
        // prepared handles already follow numeric-key then insertion order
        for terminal in &prepared {
            entries.field(&terminal.publication.record.id, |writer| {
                write_terminal(writer, terminal, docks)
            })?;
        }
        Ok(())
    })?;
    Ok(writer.finish())
}

/// load one actual dock directory before reading current Terminal membership
pub async fn encode_wsf_terminal_directory_wire_from_sql<A, T, W>(
    terminals: &WsfRefreshTerminalCacheRead<WsfRouteStaticMetadata>,
    dock_transport: &mut T,
    warn: &mut W,
    bulletin_authority: &mut A,
) -> Result<Vec<u8>, WsfTerminalPublicWireError>
where
    A: WsfBulletinNormalizationAuthority,
    T: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
{
    let docks = load_public_docks(dock_transport, warn).await;
    encode_wsf_terminal_directory_handles_wire(
        terminals.ordered_handles(),
        &docks,
        bulletin_authority,
    )
}

/// hide dock SQL rejection behind the fixed source warning and empty overrides.
async fn load_public_docks<T, W>(
    dock_transport: &mut T,
    warn: &mut W,
) -> BTreeMap<String, TerminalPoint>
where
    T: WsfTerminalDockSqlTransport,
    W: FnMut(WsfTerminalPublicDockWarning),
{
    match load_wsf_terminal_docks(dock_transport).await {
        Ok(docks) => docks,
        Err(_) => {
            warn(WsfTerminalPublicDockWarning::FallbackToWsfLocations);
            BTreeMap::new()
        }
    }
}

/// collapse optional dock storage failure to the source's empty override set.
fn public_docks(outcome: TerminalDockReadOutcome) -> BTreeMap<String, TerminalPoint> {
    match outcome {
        TerminalDockReadOutcome::Completed(docks) => docks,
        TerminalDockReadOutcome::Failed => BTreeMap::new(),
    }
}

/// freeze actual model revisions before any response bytes are emitted.
fn prepare_terminal<A>(
    terminal: &WsfRefreshTerminalHandle<WsfRouteStaticMetadata>,
    bulletin_authority: &mut A,
) -> PreparedTerminal
where
    A: WsfBulletinNormalizationAuthority,
{
    let publication = terminal.publication();
    let mates = publication
        .links
        .as_ref()
        .map(|links| links.mates.as_slice());
    prepare_payload(publication.payload(), mates, bulletin_authority)
}

/// snapshot one live payload and optionally its current root mate array.
fn prepare_payload<A>(
    publication: Rc<ActualTerminalPayload>,
    mates: Option<&[ActualTerminalPayloadHandle]>,
    bulletin_authority: &mut A,
) -> PreparedTerminal
where
    A: WsfBulletinNormalizationAuthority,
{
    let bulletins = publication
        .record
        .bulletins
        .iter()
        .filter_map(|bulletin| {
            let publication = bulletin.publication();
            // source-suppressed bulletins never resolve a public route prefix
            if publication.ignore_all {
                return None;
            }
            let route_prefix = publication.public_route_prefix(bulletin_authority);
            Some(PreparedBulletin {
                publication,
                route_prefix,
            })
        })
        .collect();
    let mates = mates.map(|mates| {
        mates
            .iter()
            .map(|mate| prepare_payload(mate.publication(), None, bulletin_authority))
            .collect()
    });
    PreparedTerminal {
        publication,
        bulletins,
        mates,
    }
}

/// write Terminal.serialize and CacheableModel.serialize property order exactly.
fn write_terminal(
    writer: &mut ScheduleJsonWriter,
    prepared: &PreparedTerminal,
    docks: &BTreeMap<String, TerminalPoint>,
) -> Result<(), ScheduleWireError> {
    let publication = &prepared.publication;
    let record = &publication.record;
    writer.object(|object| {
        object.string("abbreviation", &record.abbreviation)?;
        object.field("bulletins", |writer| {
            writer.array(&prepared.bulletins, write_bulletin)
        })?;
        object.field("cameras", |writer| {
            writer.array(&record.cameras, |writer, camera| {
                let publication = camera.publication();
                write_wsf_camera_publication(writer, &publication)
            })
        })?;
        object.boolean("hasElevator", record.has_elevator)?;
        object.boolean("hasOverheadLoading", record.has_overhead_loading)?;
        object.boolean("hasRestroom", record.has_restroom)?;
        object.boolean("hasWaitingRoom", record.has_waiting_room)?;
        object.boolean("hasFood", record.has_food)?;
        object.string("id", &record.id)?;
        object.field("info", |writer| write_info(writer, &record.info))?;
        object.field("location", |writer| {
            write_location(writer, record, docks.get(&record.id))
        })?;
        object.string("name", &record.name)?;
        object.field("waitTimes", |writer| {
            writer.array(&record.wait_times, |writer, wait| {
                writer.object(|wait_time| {
                    text_field(wait_time, "title", &wait.title)?;
                    wait_time.string("description", &wait.description)?;
                    wait_time.number("time", wait.time)?;
                    Ok(())
                })
            })
        })?;
        // withoutMates removes the property while an unpublished link is undefined
        if let Some(mates) = &prepared.mates {
            object.field("mates", |writer| {
                writer.array(mates, |writer, mate| write_terminal(writer, mate, docks))
            })?;
        }
        if let Some(static_data) = &publication.static_data {
            object.number("popularity", static_data.popularity)?;
        }
        if let Some(route_handles) = &publication.routes {
            object.field("routes", |writer| {
                writer.object(|route_object| {
                    // route handles retain Object.values key order from the source cache
                    for route in route_handles.iter() {
                        let publication = route.publication();
                        route_object.field(&publication.projection.details.route_id, |writer| {
                            write_wsf_route_publication(writer, &publication)
                        })?;
                    }
                    Ok(())
                })
            })?;
        }
        if let Some(static_data) = &publication.static_data {
            object.string("vesselWatchUrl", &static_data.vessel_watch_url)?;
        }
        object.string("terminalUrl", &record.terminal_url)?;
        Ok(())
    })
}

/// write one normalized Bulletin.serialize result.
fn write_bulletin(
    writer: &mut ScheduleJsonWriter,
    prepared: &PreparedBulletin,
) -> Result<(), ScheduleWireError> {
    let bulletin = &prepared.publication;
    writer.object(|object| {
        object.string("bodyHTML", &bulletin.body_html)?;
        object.string("bodyText", &bulletin.body_text)?;
        object.number("date", bulletin.date)?;
        object.string("level", bulletin.level.as_str())?;
        object.string("routePrefix", &prepared.route_prefix)?;
        object.string("terminalId", &bulletin.terminal_id)?;
        object.string("title", &bulletin.title)?;
        // Bulletin.serialize includes only a truthy normalized URL
        if let Some(url) = bulletin.url.as_ref().filter(|url| !url.is_empty()) {
            object.string("url", url)?;
        }
        Ok(())
    })
}

/// write the source info object's fixed own-key order.
fn write_info(
    writer: &mut ScheduleJsonWriter,
    info: &TerminalInfoRecord,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        text_field(object, "ada", &info.ada)?;
        object.string("airport", &info.airport)?;
        text_field(object, "bicycle", &info.bicycle)?;
        text_field(object, "construction", &info.construction)?;
        text_field(object, "food", &info.food)?;
        text_field(object, "lost", &info.lost)?;
        text_field(object, "motorcycle", &info.motorcycle)?;
        object.string("parking", &info.parking)?;
        text_field(object, "security", &info.security)?;
        text_field(object, "train", &info.train)?;
        text_field(object, "truck", &info.truck)?;
        Ok(())
    })
}

/// write provider or static location insertion order before dock value overlay.
fn write_location<B, C>(
    writer: &mut ScheduleJsonWriter,
    record: &crate::jobs::wsf_terminal_refresh::TerminalCacheRecord<B, C>,
    dock: Option<&TerminalPoint>,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        match record.location_order {
            WsfTerminalLocationOrder::Provider => {
                text_field(object, "link", &record.location_link)?;
                coordinate_field(
                    object,
                    "latitude",
                    record.latitude,
                    dock.map(|dock| dock.latitude),
                )?;
                coordinate_field(
                    object,
                    "longitude",
                    record.longitude,
                    dock.map(|dock| dock.longitude),
                )?;
            }
            WsfTerminalLocationOrder::Static => {
                coordinate_field(
                    object,
                    "latitude",
                    record.latitude,
                    dock.map(|dock| dock.latitude),
                )?;
                coordinate_field(
                    object,
                    "longitude",
                    record.longitude,
                    dock.map(|dock| dock.longitude),
                )?;
                text_field(object, "link", &record.location_link)?;
            }
        }
        object.field("address", |writer| {
            write_address(writer, &record.location_address)
        })?;
        Ok(())
    })
}

/// write the source address object's fixed own-key order.
fn write_address(
    writer: &mut ScheduleJsonWriter,
    address: &TerminalAddressRecord,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        text_field(object, "line1", &address.line_one)?;
        text_field(object, "line2", &address.line_two)?;
        text_field(object, "city", &address.city)?;
        text_field(object, "state", &address.state)?;
        text_field(object, "zip", &address.zip)?;
        Ok(())
    })
}

/// emit omitted, explicit-null or present source text.
fn text_field(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: &WsfTerminalTextPresence,
) -> Result<(), ScheduleWireError> {
    match value {
        WsfTerminalTextPresence::Absent => Ok(()),
        WsfTerminalTextPresence::Null => object.null(key),
        WsfTerminalTextPresence::Value(value) => object.string(key, value),
    }
}

/// overlay a dock value or emit the original coordinate presence exactly.
fn coordinate_field(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    source: WsfTerminalCoordinatePresence,
    dock: Option<f64>,
) -> Result<(), ScheduleWireError> {
    // object spread overwrites even an undefined source property when a dock exists
    if let Some(dock) = dock {
        return object.number(key, dock);
    }
    match source {
        WsfTerminalCoordinatePresence::Absent => Ok(()),
        WsfTerminalCoordinatePresence::Null => object.null(key),
        WsfTerminalCoordinatePresence::Value(value) => object.number(key, value),
    }
}

#[cfg(test)]
#[path = "wsf_terminal_public_wire_tests.rs"]
mod tests;
