//! Read public terminal dock overrides through the installed Sequelize model shape.

use std::{collections::BTreeMap, future::Future};

use crate::contract::TerminalPoint;

/// Match the installed `TerminalLocationSetting.findAll()` projection without adding order.
pub const WSF_TERMINAL_DOCKS_SCAN_SQL: &str = r#"SELECT "terminalId", "boothLatitude", "boothLongitude", "dockLatitude", "dockLongitude", "createdAt", "updatedAt" FROM "TerminalLocationSettings" AS "TerminalLocationSetting";"#;

/// Carry one driver-decoded PostgreSQL timestamp without selecting a database crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfTerminalDockTimestamp {
    pub unix_micros: i64,
}

/// Preserve every column returned by the installed model's unscoped scan.
pub struct WsfTerminalDockSqlRow {
    pub terminal_id: String,
    pub booth_latitude: Option<f64>,
    pub booth_longitude: Option<f64>,
    pub dock_latitude: Option<f64>,
    pub dock_longitude: Option<f64>,
    pub created_at: WsfTerminalDockTimestamp,
    pub updated_at: WsfTerminalDockTimestamp,
}

/// Keep driver failure private so the public service can apply its existing fallback.
#[derive(Debug, PartialEq)]
pub enum WsfTerminalDockSqlError<E> {
    Load(E),
}

/// Execute only the installed model scan through an injected PostgreSQL driver.
pub trait WsfTerminalDockSqlTransport {
    type Error;
    type LoadFuture<'a>: Future<Output = Result<Vec<WsfTerminalDockSqlRow>, Self::Error>> + 'a
    where
        Self: 'a;

    /// Return rows in unchanged driver order without adding a database sort.
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a>;
}

/// Read valid public dock overrides while omitting null, partial, or corrupt points.
pub async fn load_wsf_terminal_docks<T>(
    transport: &mut T,
) -> Result<BTreeMap<String, TerminalPoint>, WsfTerminalDockSqlError<T::Error>>
where
    T: WsfTerminalDockSqlTransport,
{
    let rows = transport
        .load_terminal_docks(WSF_TERMINAL_DOCKS_SCAN_SQL)
        .await
        .map_err(WsfTerminalDockSqlError::Load)?;
    let mut docks = BTreeMap::new();
    // source `toStoredLocations` validates each point before getDocks filters nulls
    for row in rows {
        let WsfTerminalDockSqlRow {
            terminal_id,
            booth_latitude,
            booth_longitude,
            dock_latitude,
            dock_longitude,
            created_at,
            updated_at,
        } = row;
        // toStoredLocations also validates the unused booth and carries both timestamps
        let _booth = valid_dock(booth_latitude, booth_longitude);
        let _timestamps = (created_at, updated_at);
        // omit invalid public docks
        if let Some(dock) = valid_dock(dock_latitude, dock_longitude) {
            docks.insert(terminal_id, dock);
        }
    }
    Ok(docks)
}

/// Match the shared `isTerminalPoint` finite and inclusive ferry-region checks.
fn valid_dock(latitude: Option<f64>, longitude: Option<f64>) -> Option<TerminalPoint> {
    let (Some(latitude), Some(longitude)) = (latitude, longitude) else {
        return None;
    };
    // preserve inclusive source bounds and reject nonfinite driver values defensively
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(45.0..=50.0).contains(&latitude)
        || !(-125.0..=-119.0).contains(&longitude)
    {
        return None;
    }
    Some(TerminalPoint {
        latitude,
        longitude,
    })
}

#[cfg(test)]
#[path = "wsf_terminal_docks_sql_tests.rs"]
mod tests;
