//! Actual terminal-location owner over retained terminal records and prepared SQL.

use std::{cmp::Ordering, collections::BTreeMap, future::Future};

use super::wsf_terminal_docks_sql::{WSF_TERMINAL_DOCKS_SCAN_SQL, WsfTerminalDockSqlRow};
use crate::{
    api::public_content_read::StartedPublicRead,
    contract::{
        AdminTerminalLocation, AdminTerminalLocationsResponse, TerminalLocationPoints,
        TerminalPoint,
    },
    jobs::{
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
        wsf_terminal_refresh::WsfTerminalCoordinatePresence,
        wsf_terminal_static_authority::WsfTerminalStaticAuthority,
    },
    ssr::snapshot_scalars::ecmascript_iso,
};

/// Preserve the existing unscoped settings scan.
pub const ADMIN_TERMINAL_LOCATION_LIST_SQL: &str = WSF_TERMINAL_DOCKS_SCAN_SQL;
/// Resolve only the exact requested primary key for the ordinary booth read.
pub const TERMINAL_LOCATION_READ_SQL: &str = r#"SELECT "terminalId", "boothLatitude", "boothLongitude", "dockLatitude", "dockLongitude", "createdAt", "updatedAt" FROM "TerminalLocationSettings" AS "TerminalLocationSetting" WHERE "TerminalLocationSetting"."terminalId" = $1;"#;
/// Replace both coordinate pairs together, retaining the original model-managed creation time.
pub const ADMIN_TERMINAL_LOCATION_UPSERT_SQL: &str = r#"INSERT INTO "TerminalLocationSettings" ("terminalId","boothLatitude","boothLongitude","dockLatitude","dockLongitude","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT ("terminalId") DO UPDATE SET "terminalId"=EXCLUDED."terminalId","boothLatitude"=EXCLUDED."boothLatitude","boothLongitude"=EXCLUDED."boothLongitude","dockLatitude"=EXCLUDED."dockLatitude","dockLongitude"=EXCLUDED."dockLongitude","updatedAt"=EXCLUDED."updatedAt" RETURNING "terminalId","boothLatitude","boothLongitude","dockLatitude","dockLongitude","createdAt","updatedAt";"#;

/// Own only the terminal identity and raw coordinates needed after the SQL read.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminTerminalLocationRecord {
    terminal_id: String,
    name: String,
    abbreviation: String,
    default_dock: Option<TerminalPoint>,
}

/// Bind nullable point pairs as individual SQL columns with one model timestamp.
#[derive(Clone, Debug, PartialEq)]
pub struct AdminTerminalLocationUpsertBind {
    pub terminal_id: String,
    pub booth_latitude: Option<f64>,
    pub booth_longitude: Option<f64>,
    pub dock_latitude: Option<f64>,
    pub dock_longitude: Option<f64>,
    pub created_updated_at_millis: i64,
}

/// Preserve the bounded validation failures returned by the existing owner route.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminTerminalLocationValidation {
    InvalidTerminalLocations,
    TerminalUnavailable,
}
impl AdminTerminalLocationValidation {
    /// Return the exact reviewed public owner error message.
    pub const fn message(self) -> &'static str {
        match self {
            Self::InvalidTerminalLocations => "Invalid terminal locations",
            Self::TerminalUnavailable => "Terminal unavailable",
        }
    }
}

/// Keep private database and output-shape failures separate from domain validation.
#[derive(Debug, PartialEq)]
pub enum AdminTerminalLocationSqlError<E> {
    Driver(E),
    InvalidTimestamp,
    IncoherentSavedRow,
}

/// Send exact prepared statements through the future PostgreSQL transport.
pub trait AdminTerminalLocationSqlTransport: Send + 'static {
    type Error: Send + 'static;

    /// Return all settings in unmodified driver order.
    fn list(
        &mut self,
        sql: &'static str,
    ) -> impl Future<Output = Result<Vec<WsfTerminalDockSqlRow>, Self::Error>> + Send;

    /// Return the exact primary-key row or actual absence.
    fn read(
        &mut self,
        sql: &'static str,
        terminal_id: String,
    ) -> impl Future<Output = Result<Option<WsfTerminalDockSqlRow>, Self::Error>> + Send;

    /// Sample one Sequelize-equivalent creation/update clock after validation.
    fn model_timestamp_millis(&mut self) -> i64;

    /// Return the actual persisted upsert row, not the input or a reread.
    fn upsert(
        &mut self,
        sql: &'static str,
        bind: AdminTerminalLocationUpsertBind,
    ) -> impl Future<Output = Result<WsfTerminalDockSqlRow, Self::Error>> + Send;
}

/// Retain issued SQL tasks independently of request observer cancellation.
pub trait AdminTerminalLocationTaskOwner {
    type Transport: AdminTerminalLocationSqlTransport;
    type Read<T: Send + 'static>: StartedPublicRead<
            Output = T,
            Error = AdminTerminalLocationSqlError<
                <Self::Transport as AdminTerminalLocationSqlTransport>::Error,
            >,
        >;

    /// Take one driver capability after the required source validation.
    fn transport(&mut self) -> Self::Transport;

    /// Start the owned source operation before returning a noncanceling observer.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<
            Output = Result<
                T,
                AdminTerminalLocationSqlError<
                    <Self::Transport as AdminTerminalLocationSqlTransport>::Error,
                >,
            >,
        > + Send
        + 'static,
    ) -> Self::Read<T>;
}

/// Capture the actual terminal directory's own-key order before beginning the SQL read.
pub fn capture_admin_terminal_locations(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
) -> Vec<AdminTerminalLocationRecord> {
    cache
        .ordered_handles()
        .into_iter()
        .map(|handle| {
            let publication = handle.publication();
            let record = &publication.record;
            AdminTerminalLocationRecord {
                terminal_id: record.id.clone(),
                abbreviation: record.abbreviation.clone(),
                name: record.name.clone(),
                default_dock: valid_point(
                    coordinate(record.latitude),
                    coordinate(record.longitude),
                ),
            }
        })
        .collect()
}

/// Capture the exact matching current source record after validating the requested route ID.
fn select_admin_terminal(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    terminal_id: &str,
) -> Option<AdminTerminalLocationRecord> {
    // the source searches the actual serialized directory, not a static fallback
    cache.ordered_handles().into_iter().find_map(|handle| {
        let publication = handle.publication();
        let record = &publication.record;
        (record.id == terminal_id).then(|| AdminTerminalLocationRecord {
            terminal_id: record.id.clone(),
            abbreviation: record.abbreviation.clone(),
            name: record.name.clone(),
            default_dock: valid_point(coordinate(record.latitude), coordinate(record.longitude)),
        })
    })
}

/// Start the actual list after retaining one synchronous directory capture.
pub fn start_list_admin_terminal_locations<O, C>(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    owner: &mut O,
    compare_names: C,
) -> O::Read<AdminTerminalLocationsResponse>
where
    O: AdminTerminalLocationTaskOwner,
    C: Fn(&str, &str) -> Ordering + Send + 'static,
{
    let records = capture_admin_terminal_locations(cache);
    let mut transport = owner.transport();
    owner.issue(async move {
        let rows = transport
            .list(ADMIN_TERMINAL_LOCATION_LIST_SQL)
            .await
            .map_err(AdminTerminalLocationSqlError::Driver)?;
        project_list(records, rows, compare_names)
    })
}

/// Reject malformed or unavailable terminals before opening any write capability.
pub fn start_save_admin_terminal_locations<O: AdminTerminalLocationTaskOwner>(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    terminal_id: &str,
    points: TerminalLocationPoints,
    owner: &mut O,
) -> Result<O::Read<AdminTerminalLocation>, AdminTerminalLocationValidation> {
    // source validation precedes the live terminal directory and every SQL effect
    if !canonical_terminal(terminal_id)
        || !valid_optional_point(points.booth.as_ref())
        || !valid_optional_point(points.dock.as_ref())
    {
        return Err(AdminTerminalLocationValidation::InvalidTerminalLocations);
    }
    let terminal = select_admin_terminal(cache, terminal_id)
        .ok_or(AdminTerminalLocationValidation::TerminalUnavailable)?;
    let mut transport = owner.transport();
    Ok(owner.issue(async move {
        let bind = AdminTerminalLocationUpsertBind {
            terminal_id: terminal.terminal_id.clone(),
            booth_latitude: points.booth.as_ref().map(|point| point.latitude),
            booth_longitude: points.booth.as_ref().map(|point| point.longitude),
            dock_latitude: points.dock.as_ref().map(|point| point.latitude),
            dock_longitude: points.dock.as_ref().map(|point| point.longitude),
            created_updated_at_millis: transport.model_timestamp_millis(),
        };
        let row = transport
            .upsert(ADMIN_TERMINAL_LOCATION_UPSERT_SQL, bind)
            .await
            .map_err(AdminTerminalLocationSqlError::Driver)?;
        // the actual upsert row must remain in the exact admitted terminal scope
        if row.terminal_id != terminal.terminal_id {
            return Err(AdminTerminalLocationSqlError::IncoherentSavedRow);
        }
        project_terminal(terminal, Some(&row))
    }))
}

/// Read the current booth directly; no dock or generic coordinate is substituted.
pub fn start_read_terminal_booth<O: AdminTerminalLocationTaskOwner>(
    terminal_id: String,
    owner: &mut O,
) -> O::Read<Option<TerminalPoint>> {
    let mut transport = owner.transport();
    owner.issue(async move {
        let row = transport
            .read(TERMINAL_LOCATION_READ_SQL, terminal_id)
            .await
            .map_err(AdminTerminalLocationSqlError::Driver)?;
        Ok(row.and_then(|row| valid_point(row.booth_latitude, row.booth_longitude)))
    })
}

/// Match the source catalog membership without synthesizing a missing live terminal.
fn canonical_terminal(id: &str) -> bool {
    WsfTerminalStaticAuthority
        .public_terminal_slug(id)
        .is_some()
}

/// Match the validated source point allow-list; absence remains absent.
fn valid_optional_point(point: Option<&TerminalPoint>) -> bool {
    point.is_none_or(|point| valid_point(Some(point.latitude), Some(point.longitude)).is_some())
}

/// Expose the actual raw coordinate regardless of default- or provider-owned origin.
fn coordinate(value: WsfTerminalCoordinatePresence) -> Option<f64> {
    match value {
        WsfTerminalCoordinatePresence::Value(value) => Some(value),
        WsfTerminalCoordinatePresence::Absent | WsfTerminalCoordinatePresence::Null => None,
    }
}

/// Preserve the finite inclusive Washington-region point bounds.
fn valid_point(latitude: Option<f64>, longitude: Option<f64>) -> Option<TerminalPoint> {
    let (latitude, longitude) = (latitude?, longitude?);
    // range comparison rejects nonfinite numbers and retains both endpoints
    if !(45.0..=50.0).contains(&latitude) || !(-125.0..=-119.0).contains(&longitude) {
        return None;
    }
    Some(TerminalPoint {
        latitude,
        longitude,
    })
}

/// Match the source list's last stored row per ID and stable localeCompare ordering.
fn project_list<E>(
    records: Vec<AdminTerminalLocationRecord>,
    rows: Vec<WsfTerminalDockSqlRow>,
    compare_names: impl Fn(&str, &str) -> Ordering,
) -> Result<AdminTerminalLocationsResponse, AdminTerminalLocationSqlError<E>> {
    let rows_by_id = rows
        .into_iter()
        .map(|row| (row.terminal_id.clone(), row))
        .collect::<BTreeMap<_, _>>();
    let mut terminals = Vec::with_capacity(records.len());
    // only currently published canonical terminals are editable
    for record in records {
        if canonical_terminal(&record.terminal_id) {
            let row = rows_by_id.get(&record.terminal_id);
            terminals.push(project_terminal(record, row)?);
        }
    }
    terminals.sort_by(|a, b| compare_names(&a.name, &b.name));
    Ok(AdminTerminalLocationsResponse { terminals })
}

/// Project one owner record from the frozen terminal and the actual returned settings row.
fn project_terminal<E>(
    record: AdminTerminalLocationRecord,
    row: Option<&WsfTerminalDockSqlRow>,
) -> Result<AdminTerminalLocation, AdminTerminalLocationSqlError<E>> {
    let (booth, dock, updated_at) = match row {
        Some(row) => (
            valid_point(row.booth_latitude, row.booth_longitude),
            valid_point(row.dock_latitude, row.dock_longitude),
            Some(
                ecmascript_iso(row.updated_at.unix_micros.div_euclid(1000))
                    .ok_or(AdminTerminalLocationSqlError::InvalidTimestamp)?,
            ),
        ),
        None => (None, None, None),
    };
    Ok(AdminTerminalLocation {
        terminal_id: record.terminal_id,
        name: record.name,
        abbreviation: record.abbreviation,
        default_dock: record.default_dock,
        booth,
        dock,
        updated_at,
    })
}

#[cfg(test)]
#[path = "admin_terminal_locations_sql_tests.rs"]
mod tests;
