use std::{
    future::{Future, Ready, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;

const SOURCE: &str = include_str!("../../../server/lib/googleRoutesUsage.ts");
const MODEL: &str = include_str!("../../../server/models/GoogleRoutesUsageMonth.ts");
const MIGRATION: &str =
    include_str!("../../../server/migrations/20261003000200-create-google-routes-usage-months.js");
const AUTOCOMPLETE_MIGRATION: &str =
    include_str!("../../../server/migrations/20261003000300-allow-autocomplete-usage.js");

/// Poll deterministic ready futures without an external executor.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = pin!(future);
    loop {
        // all fixture futures are ready, but keep the executor contract complete.
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::yield_now();
    }
}

#[derive(Default)]
struct State {
    alerts: Vec<GoogleRoutesUsageAlert>,
    model_timestamps: Vec<i64>,
    trace: Vec<&'static str>,
}

struct Transaction {
    row: GoogleRoutesUsageOpenRow,
    state: Arc<Mutex<State>>,
}

#[allow(
    refining_impl_trait,
    reason = "the fixture exposes concrete ready futures for deterministic polling"
)]
impl GoogleRoutesUsageTransaction for Transaction {
    type Error = &'static str;

    /// Return a distinct deterministic model clock sample.
    fn model_timestamp_millis(&mut self) -> i64 {
        let mut state = self.state.lock().unwrap();
        let timestamp = 101 + state.model_timestamps.len() as i64;
        state.model_timestamps.push(timestamp);
        timestamp
    }

    /// Record the source default insert.
    fn insert_if_missing<'a>(
        &'a mut self,
        sql: &'static str,
        _month: &'a str,
        _sku: GoogleRoutesSku,
        model_timestamp_millis: i64,
    ) -> Ready<Result<(), Self::Error>> {
        assert_eq!(sql, GOOGLE_ROUTES_USAGE_INSERT_SQL);
        assert_eq!(model_timestamp_millis, 101);
        self.state.lock().unwrap().trace.push("insert");
        ready(Ok(()))
    }

    /// Apply one fixture attempt increment.
    fn increment_attempt<'a>(
        &'a mut self,
        sql: &'static str,
        _month: &'a str,
        _sku: GoogleRoutesSku,
        model_timestamp_millis: i64,
    ) -> Ready<Result<GoogleRoutesUsageOpenRow, Self::Error>> {
        assert_eq!(sql, GOOGLE_ROUTES_USAGE_INCREMENT_SQL);
        assert_eq!(model_timestamp_millis, 102);
        self.state.lock().unwrap().trace.push("increment");
        self.row.attempt_count += 1;
        ready(Ok(self.row.clone()))
    }

    /// Verify the one threshold transition write.
    fn save_thresholds<'a>(
        &'a mut self,
        sql: &'static str,
        row: &'a GoogleRoutesUsageOpenRow,
        model_timestamp_millis: i64,
    ) -> Ready<Result<(), Self::Error>> {
        assert_eq!(sql, GOOGLE_ROUTES_USAGE_THRESHOLDS_SQL);
        assert_eq!(model_timestamp_millis, 103);
        assert_eq!(row.reached_80_at_millis, Some(1_795_608_000_000));
        self.state.lock().unwrap().trace.push("save");
        ready(Ok(()))
    }

    /// Record successful transaction completion.
    fn commit(&mut self) -> Ready<Result<(), Self::Error>> {
        self.state.lock().unwrap().trace.push("commit");
        ready(Ok(()))
    }

    /// Record a known pre-commit rollback.
    fn rollback(&mut self) -> Ready<Result<(), Self::Error>> {
        self.state.lock().unwrap().trace.push("rollback");
        ready(Ok(()))
    }

    /// Accept unused failed-commit retirement in this fixture.
    fn discard_failed_commit(&mut self) -> Ready<Result<(), Self::Error>> {
        ready(Ok(()))
    }

    /// Accept unused failed-rollback retirement in this fixture.
    fn discard_failed_rollback(&mut self) -> Ready<Result<(), Self::Error>> {
        ready(Ok(()))
    }
}

struct Database {
    row: Option<GoogleRoutesUsageOpenRow>,
    state: Arc<Mutex<State>>,
}

#[allow(
    refining_impl_trait,
    reason = "the fixture exposes concrete ready futures for deterministic polling"
)]
impl GoogleRoutesUsageDatabase for Database {
    type Error = &'static str;
    type Transaction = Transaction;

    /// Start one owned fixture transaction.
    fn begin(&mut self) -> Ready<Result<Self::Transaction, Self::Error>> {
        self.state.lock().unwrap().trace.push("begin");
        ready(Ok(Transaction {
            row: self.row.take().unwrap(),
            state: Arc::clone(&self.state),
        }))
    }

    /// Accept unused failed-begin retirement in this fixture.
    fn discard_failed_begin(&mut self) -> Ready<Result<(), Self::Error>> {
        ready(Ok(()))
    }

    /// Record one source-ordered privacy-safe alert.
    fn emit_alert(&mut self, alert: GoogleRoutesUsageAlert) -> Ready<Result<(), Self::Error>> {
        let mut state = self.state.lock().unwrap();
        // name the exact threshold transition without provider data.
        state.trace.push(match alert.threshold {
            GoogleRoutesUsageThreshold::Reached80 => "alert80",
            GoogleRoutesUsageThreshold::Reached100 => "alert100",
        });
        state.alerts.push(alert);
        ready(Ok(()))
    }
}

/// Preserve source ordering: open transaction, increment, alert, save, commit.
#[test]
fn opens_attempt_and_emits_one_threshold_before_provider_io() {
    let state = Arc::new(Mutex::new(State::default()));
    let mut database = Database {
        row: Some(GoogleRoutesUsageOpenRow {
            attempt_count: 7_999,
            known_failure_count: 1,
            month: "2026-11".to_owned(),
            reached_100_at_millis: None,
            reached_80_at_millis: None,
            sku: GoogleRoutesSku::ComputeRoutesEssentials,
            success_count: 7_990,
        }),
        state: Arc::clone(&state),
    };
    let handle = block_on(open_google_routes_usage(
        &mut database,
        "2026-11",
        GoogleRoutesSku::ComputeRoutesEssentials,
        1_795_608_000_000,
    ))
    .unwrap();
    assert_eq!(handle.month, "2026-11");
    assert_eq!(handle.sku, GoogleRoutesSku::ComputeRoutesEssentials);
    let state = state.lock().unwrap();
    assert_eq!(
        state.trace,
        ["begin", "insert", "increment", "alert80", "save", "commit"]
    );
    assert_eq!(state.alerts.len(), 1);
    assert_eq!(state.alerts[0].threshold.percentage(), 80);
    assert_eq!(state.alerts[0].estimated_billable, 8_000);
    assert_eq!(state.model_timestamps, [101, 102, 103]);
}

/// Preserve Sequelize's no-op save when no threshold field changed.
#[test]
fn ordinary_open_does_not_write_unchanged_thresholds() {
    let state = Arc::new(Mutex::new(State::default()));
    let mut database = Database {
        row: Some(GoogleRoutesUsageOpenRow {
            attempt_count: 0,
            known_failure_count: 0,
            month: "2026-11".to_owned(),
            reached_100_at_millis: None,
            reached_80_at_millis: None,
            sku: GoogleRoutesSku::ComputeRoutesPro,
            success_count: 0,
        }),
        state: Arc::clone(&state),
    };
    block_on(open_google_routes_usage(
        &mut database,
        "2026-11",
        GoogleRoutesSku::ComputeRoutesPro,
        1_795_608_000_000,
    ))
    .unwrap();
    let state = state.lock().unwrap();
    assert_eq!(state.trace, ["begin", "insert", "increment", "commit"]);
    assert_eq!(state.model_timestamps, [101, 102]);
    assert!(state.alerts.is_empty());
}

/// Keep an existing threshold marker from re-emitting or forcing a no-op save.
#[test]
fn existing_threshold_is_not_reemitted_or_rewritten() {
    let state = Arc::new(Mutex::new(State::default()));
    let mut database = Database {
        row: Some(GoogleRoutesUsageOpenRow {
            attempt_count: 8_000,
            known_failure_count: 0,
            month: "2026-11".to_owned(),
            reached_100_at_millis: None,
            reached_80_at_millis: Some(1_795_000_000_000),
            sku: GoogleRoutesSku::ComputeRoutesEssentials,
            success_count: 7_999,
        }),
        state: Arc::clone(&state),
    };
    block_on(open_google_routes_usage(
        &mut database,
        "2026-11",
        GoogleRoutesSku::ComputeRoutesEssentials,
        1_795_608_000_000,
    ))
    .unwrap();
    let state = state.lock().unwrap();
    assert_eq!(state.trace, ["begin", "insert", "increment", "commit"]);
    assert_eq!(state.model_timestamps, [101, 102]);
    assert!(state.alerts.is_empty());
}

/// Reject a malformed month without opening transaction or provider custody.
#[test]
fn invalid_month_fails_before_database() {
    let state = Arc::new(Mutex::new(State::default()));
    let mut database = Database { row: None, state };
    assert_eq!(
        block_on(open_google_routes_usage(
            &mut database,
            "2026-13",
            GoogleRoutesSku::ComputeRoutesPro,
            0,
        )),
        Err(GoogleRoutesUsageError::InvalidMonth)
    );
}

#[derive(Default)]
struct Store {
    calls: Vec<&'static str>,
    rows: Vec<GoogleRoutesUsageRow>,
}

#[allow(
    refining_impl_trait,
    reason = "the fixture exposes concrete ready futures for deterministic polling"
)]
impl GoogleRoutesUsageStore for Store {
    type Error = &'static str;

    /// Record the selected completion statement.
    fn complete<'a>(
        &'a mut self,
        sql: &'static str,
        _handle: &'a GoogleRoutesUsageHandle,
        _at_millis: i64,
    ) -> Ready<Result<u64, Self::Error>> {
        self.calls.push(sql);
        ready(Ok(1))
    }

    /// Return the scripted ordered monthly rows.
    fn list<'a>(
        &'a mut self,
        sql: &'static str,
        _month: &'a str,
    ) -> Ready<Result<Vec<GoogleRoutesUsageRow>, Self::Error>> {
        self.calls.push(sql);
        ready(Ok(self.rows.clone()))
    }

    /// Return one scripted retention count.
    fn delete_older_than<'a>(
        &'a mut self,
        sql: &'static str,
        _cutoff_month: &'a str,
    ) -> Ready<Result<u64, Self::Error>> {
        self.calls.push(sql);
        ready(Ok(3))
    }
}

/// Select exact settle SQL and preserve exporter arithmetic and retention scope.
#[test]
fn settles_lists_and_deletes_exact_handle_scope() {
    let mut store = Store {
        rows: vec![GoogleRoutesUsageRow {
            attempt_count: 5,
            known_failure_count: 1,
            month: "2026-11".to_owned(),
            sku: GoogleRoutesSku::ComputeRoutesPro,
            success_count: 2,
        }],
        ..Store::default()
    };
    let handle = GoogleRoutesUsageHandle {
        month: "2026-11".to_owned(),
        sku: GoogleRoutesSku::ComputeRoutesPro,
    };
    block_on(complete_google_routes_usage(
        &mut store,
        &handle,
        GoogleRoutesUsageOutcome::Success,
        1,
    ))
    .unwrap();
    let snapshots = block_on(list_google_routes_usage(&mut store, "2026-11")).unwrap();
    assert_eq!(snapshots[0].unresolved_count, 2);
    assert_eq!(snapshots[0].estimated_billable, 5);
    assert_eq!(
        block_on(delete_expired_google_routes_usage(&mut store, "2025-10")).unwrap(),
        3
    );
    assert_eq!(
        store.calls,
        [
            GOOGLE_ROUTES_USAGE_COMPLETE_SUCCESS_SQL,
            GOOGLE_ROUTES_USAGE_LIST_SQL,
            GOOGLE_ROUTES_USAGE_DELETE_SQL,
        ]
    );
}

/// Bind every SQL field and SKU to the installed model, migrations, and source.
#[test]
fn statements_match_installed_schema_and_source_boundaries() {
    assert!(MODEL.contains("tableName: \"GoogleRoutesUsageMonths\""));
    assert!(MIGRATION.contains("google_routes_usage_counts_valid"));
    assert!(AUTOCOMPLETE_MIGRATION.contains("\"autocomplete_requests\""));
    assert!(SOURCE.contains("await row.increment(\"attemptCount\""));
    assert!(SOURCE.contains("await row.save({ transaction })"));
    assert!(SOURCE.contains("where: { month: { [Op.lt]: cutoffMonth } }"));
    assert!(GOOGLE_ROUTES_USAGE_INCREMENT_SQL.contains("RETURNING"));
    assert!(GOOGLE_ROUTES_USAGE_DELETE_SQL.contains("\"month\" < $1"));
}
