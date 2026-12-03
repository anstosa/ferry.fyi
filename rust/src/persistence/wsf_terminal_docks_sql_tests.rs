use std::{future::Future, task::Poll};

use super::*;

/// Drive one immediately-ready injected SQL future without a runtime dependency.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture SQL future unexpectedly pending"),
    }
}

/// Build one complete selected row while leaving unrelated booth values observable.
fn row(
    terminal_id: &str,
    dock_latitude: Option<f64>,
    dock_longitude: Option<f64>,
) -> WsfTerminalDockSqlRow {
    WsfTerminalDockSqlRow {
        terminal_id: terminal_id.to_owned(),
        booth_latitude: Some(47.0),
        booth_longitude: Some(-122.0),
        dock_latitude,
        dock_longitude,
        created_at: WsfTerminalDockTimestamp { unix_micros: 10 },
        updated_at: WsfTerminalDockTimestamp { unix_micros: 20 },
    }
}

struct Transport {
    result: Option<Result<Vec<WsfTerminalDockSqlRow>, &'static str>>,
    calls: Vec<&'static str>,
}

impl Transport {
    /// Construct one single-use scan result.
    fn rows(rows: Vec<WsfTerminalDockSqlRow>) -> Self {
        Self {
            result: Some(Ok(rows)),
            calls: Vec::new(),
        }
    }
}

impl WsfTerminalDockSqlTransport for Transport {
    type Error = &'static str;
    type LoadFuture<'a> = std::future::Ready<Result<Vec<WsfTerminalDockSqlRow>, Self::Error>>;

    /// Capture the exact statement and return the one installed scan result.
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        self.calls.push(sql);
        std::future::ready(self.result.take().expect("one terminal dock scan"))
    }
}

/// Pin the actual installed Sequelize projection and absence of invented ordering.
#[test]
fn statement_matches_installed_model_scan() {
    assert_eq!(
        WSF_TERMINAL_DOCKS_SCAN_SQL,
        r#"SELECT "terminalId", "boothLatitude", "boothLongitude", "dockLatitude", "dockLongitude", "createdAt", "updatedAt" FROM "TerminalLocationSettings" AS "TerminalLocationSetting";"#
    );
    assert!(!WSF_TERMINAL_DOCKS_SCAN_SQL.contains("ORDER BY"));
    assert!(!WSF_TERMINAL_DOCKS_SCAN_SQL.contains("WHERE"));
}

/// Keep inclusive source bounds and project directly to the shared terminal point.
#[test]
fn scan_retains_valid_docks() {
    let mut transport = Transport::rows(vec![
        row("20", Some(45.0), Some(-125.0)),
        row("10", Some(50.0), Some(-119.0)),
    ]);
    let docks = block_on_ready(load_wsf_terminal_docks(&mut transport)).expect("valid scan");
    assert_eq!(transport.calls, [WSF_TERMINAL_DOCKS_SCAN_SQL]);
    assert_eq!(
        docks.get("20"),
        Some(&TerminalPoint {
            latitude: 45.0,
            longitude: -125.0,
        })
    );
    assert_eq!(
        docks.get("10"),
        Some(&TerminalPoint {
            latitude: 50.0,
            longitude: -119.0,
        })
    );
    let ten = docks.get("10").expect("terminal 10 dock");
    let twenty = docks.get("20").expect("terminal 20 dock");
    let sql = format!("{WSF_TERMINAL_DOCKS_SCAN_SQL:?}");
    let trace = [
        "TRACE [\"terminal-docks-sql\",{\"sql\":",
        &sql,
        ",\"docks\":{\"10\":{\"latitude\":",
        &ten.latitude.to_string(),
        ",\"longitude\":",
        &ten.longitude.to_string(),
        "},\"20\":{\"latitude\":",
        &twenty.latitude.to_string(),
        ",\"longitude\":",
        &twenty.longitude.to_string(),
        "}}}]",
    ]
    .concat();
    println!("{trace}");
}

/// Omit null, partial, nonfinite, and out-of-region points exactly like getDocks.
#[test]
fn scan_omits_every_invalid_dock_without_rejecting_other_rows() {
    let mut transport = Transport::rows(vec![
        row("null", None, None),
        row("partial-latitude", Some(47.0), None),
        row("partial-longitude", None, Some(-122.0)),
        row("nan", Some(f64::NAN), Some(-122.0)),
        row("infinite", Some(47.0), Some(f64::INFINITY)),
        row("north", Some(50.000_001), Some(-122.0)),
        row("east", Some(47.0), Some(-118.999_999)),
        row("valid", Some(47.6), Some(-122.3)),
    ]);
    let docks = block_on_ready(load_wsf_terminal_docks(&mut transport)).expect("valid scan");
    assert_eq!(docks.len(), 1);
    assert!(docks.contains_key("valid"));
    assert!(!docks.contains_key("null"));
    assert!(!docks.is_empty());
}

/// Match Object.fromEntries lookup if an impossible duplicate escapes the primary key.
#[test]
fn duplicate_terminal_lookup_uses_last_physical_row() {
    let mut transport = Transport::rows(vec![
        row("7", Some(47.0), Some(-122.0)),
        row("7", Some(48.0), Some(-123.0)),
    ]);
    let docks = block_on_ready(load_wsf_terminal_docks(&mut transport)).expect("valid scan");
    assert_eq!(docks.len(), 1);
    assert_eq!(
        docks.get("7"),
        Some(&TerminalPoint {
            latitude: 48.0,
            longitude: -123.0,
        })
    );
}

/// Keep one driver failure typed without returning a partial directory.
#[test]
fn driver_failure_is_returned_without_retry() {
    let mut transport = Transport {
        result: Some(Err("driver")),
        calls: Vec::new(),
    };
    assert!(matches!(
        block_on_ready(load_wsf_terminal_docks(&mut transport)),
        Err(WsfTerminalDockSqlError::Load("driver"))
    ));
    assert_eq!(transport.calls, [WSF_TERMINAL_DOCKS_SCAN_SQL]);
}
