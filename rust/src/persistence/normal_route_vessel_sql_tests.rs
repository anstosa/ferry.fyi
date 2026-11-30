//! Inert prepared SQL and detached-save custody regressions for the daily assignment owner.

use super::*;
use std::{
    collections::VecDeque,
    future::{Ready, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const ROUTE: &str = "fixture-route";
const CLOCK: i64 = 1_795_610_096_789;

/// Construct one canonical assignment in the actual source's synthetic cohort.
fn assignment(vessel_id: &str) -> NormalRouteVesselAssignment {
    NormalRouteVesselAssignment {
        calculated_at: 1_795_608_000,
        days_observed: 2,
        inference_notes: "fixture".into(),
        is_normal: false,
        observed_dates: vec!["2026-11-25".into(), "2026-11-26".into()],
        positions: vec![1.0, 2.5],
        route_id: ROUTE.into(),
        sailings_observed: 3,
        sample_days: 28,
        sample_end_date: "2026-12-22".into(),
        sample_start_date: "2026-11-25".into(),
        vessel_id: vessel_id.into(),
        vessel_name: "Fixture".into(),
    }
}

/// Return the real shared model identity for one scoped fixture row.
fn row(id: i32, assignment: NormalRouteVesselAssignment) -> NormalRouteVesselSqlRow {
    NormalRouteVesselSqlRow { id, assignment }
}

#[derive(Debug)]
struct Call {
    label: String,
    sql: String,
    binds: Vec<NormalVesselBind>,
}

struct Driver {
    calls: Vec<Call>,
    selected: VecDeque<Option<NormalRouteVesselSqlRow>>,
    clocks: i64,
    detached: Vec<Arc<NormalVesselUpdate>>,
    completed_detached: Vec<Result<(), &'static str>>,
    fail: Option<&'static str>,
}

impl Driver {
    /// Construct one closed deterministic source transport.
    fn new(selected: Vec<Option<NormalRouteVesselSqlRow>>) -> Self {
        Self {
            calls: Vec::new(),
            selected: selected.into(),
            clocks: 0,
            detached: Vec::new(),
            completed_detached: Vec::new(),
            fail: None,
        }
    }

    /// Capture complete SQL and typed values without rendering any input into SQL.
    fn record(&mut self, label: &str, sql: &str, binds: &[NormalVesselBind]) {
        self.calls.push(Call {
            label: label.into(),
            sql: sql.into(),
            binds: binds.to_vec(),
        });
    }

    /// Settle retained detached work independently, even after the caller has returned.
    fn settle_detached(&mut self, result: Result<(), &'static str>) {
        self.detached.pop().expect("retained detached source write");
        self.completed_detached.push(result);
    }
}

impl NormalRouteVesselSqlTransport for Driver {
    type Error = &'static str;
    type UpdateReceipt = Ready<Result<(), Self::Error>>;

    /// Observe exact source deletion or insertion.
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [NormalVesselBind],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        let label = match sql {
            NORMAL_VESSEL_DELETE_ALL_SQL => "delete-all",
            NORMAL_VESSEL_DELETE_STALE_SQL => "delete-stale",
            NORMAL_VESSEL_CREATE_SQL => "create",
            _ => panic!("unexpected prepared query"),
        };
        self.record(label, sql, binds);
        ready(if self.fail == Some(label) {
            Err(label)
        } else {
            Ok(())
        })
    }

    /// Return a scripted actual row or absence in exact query order.
    fn find<'a>(
        &'a mut self,
        sql: &'static str,
        route: &'a str,
        vessel: &'a str,
    ) -> impl Future<Output = Result<Option<NormalRouteVesselSqlRow>, Self::Error>> + Send + 'a
    {
        assert_eq!(sql, NORMAL_VESSEL_FIND_SQL);
        self.record(
            &format!("find-{}", vessel.trim_start_matches("fixture-")),
            sql,
            &[
                NormalVesselBind::Text(route.into()),
                NormalVesselBind::Text(vessel.into()),
            ],
        );
        ready(if self.fail == Some("find") {
            Err("find")
        } else {
            Ok(self.selected.pop_front().expect("scripted read"))
        })
    }

    /// Give each source model save a distinct clock, including unchanged saves.
    fn model_timestamp_millis(&mut self) -> i64 {
        let clock = CLOCK + self.clocks;
        self.clocks += 1;
        clock
    }

    /// The transport retains the first source write independently of its dropped receipt.
    fn issue_update(
        &mut self,
        role: NormalVesselWriteRole,
        statement: Arc<NormalVesselUpdate>,
    ) -> Self::UpdateReceipt {
        match role {
            NormalVesselWriteRole::DetachedUpdate => {
                self.record("detached-update", &statement.sql, &statement.binds);
                self.detached.push(statement);
                // the observer is deliberately never polled; actual work remains retained
                ready(Ok(()))
            }
            NormalVesselWriteRole::AwaitedSave => {
                assert!(Arc::ptr_eq(
                    self.detached.last().expect("detached first"),
                    &statement
                ));
                self.record("awaited-save", &statement.sql, &statement.binds);
                ready(if self.fail == Some("save") {
                    Err("save")
                } else {
                    Ok(())
                })
            }
        }
    }
}

/// Poll only the closed, immediately ready foreground test operations.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("unexpected foreground pending effect"),
    }
}

/// The exact source delete/read/update/save/no-op/create sequence retains unawaited work.
#[test]
fn exact_source_writes_and_custody() {
    let mut changed = assignment("fixture-existing");
    changed.calculated_at -= 1;
    changed.vessel_name = "Old fixture".into();
    let unchanged = assignment("fixture-unchanged");
    let values = [
        assignment("fixture-existing"),
        unchanged.clone(),
        assignment("fixture-new"),
    ];
    let mut driver = Driver::new(vec![Some(row(7, changed)), Some(row(8, unchanged)), None]);
    settle(persist_normal_route_assignments(&mut driver, ROUTE, &[])).unwrap();
    settle(persist_normal_route_assignments(
        &mut driver,
        ROUTE,
        &values,
    ))
    .unwrap();
    assert_eq!(
        driver
            .calls
            .iter()
            .map(|call| call.label.as_str())
            .collect::<Vec<_>>(),
        [
            "delete-all",
            "delete-stale",
            "find-existing",
            "detached-update",
            "awaited-save",
            "find-unchanged",
            "find-new",
            "create"
        ]
    );
    assert_eq!(driver.clocks, 5);
    assert_eq!(driver.detached.len(), 1);
    assert!(driver.completed_detached.is_empty());
    assert_eq!(
        driver.detached[0].binds,
        [
            NormalVesselBind::Integer(1_795_608_000),
            NormalVesselBind::Text("Fixture".into()),
            NormalVesselBind::TimestampMillis(CLOCK + 1),
            NormalVesselBind::Integer(7),
        ]
    );
    // compare exact candidate statements and typed values with the actual installed oracle
    for call in &driver.calls {
        println!(
            "NORMAL_VESSEL_SQL\t{}\t{}\t{:?}",
            call.label, call.sql, call.binds
        );
    }
    println!(
        "NORMAL_VESSEL_SOURCE\t{}\t2-updates-first-outlives-second",
        driver.clocks
    );
    driver.settle_detached(Err("detached-failure"));
    assert_eq!(driver.completed_detached, [Err("detached-failure")]);
}

/// Preserve source field insertion order and JSON rather than JSONB values.
#[test]
fn dirty_update_full_field_order() {
    let mut prior = assignment("fixture-existing");
    prior.calculated_at -= 1;
    prior.days_observed = 1;
    prior.inference_notes = "old".into();
    prior.is_normal = true;
    prior.observed_dates.clear();
    prior.positions.clear();
    prior.sailings_observed = 1;
    prior.sample_days = 1;
    prior.sample_end_date.clear();
    prior.sample_start_date.clear();
    prior.vessel_name.clear();
    let values = [assignment("fixture-existing")];
    let mut driver = Driver::new(vec![Some(row(3, prior))]);
    settle(persist_normal_route_assignments(
        &mut driver,
        ROUTE,
        &values,
    ))
    .unwrap();
    let statement = &driver.detached[0];
    assert_eq!(
        statement.sql,
        r#"UPDATE "NormalRouteVessels" SET "calculatedAt"=$1,"daysObserved"=$2,"inferenceNotes"=$3,"isNormal"=$4,"observedDates"=$5,"positions"=$6,"sailingsObserved"=$7,"sampleDays"=$8,"sampleEndDate"=$9,"sampleStartDate"=$10,"vesselName"=$11,"updatedAt"=$12 WHERE "id" = $13"#
    );
    assert_eq!(
        statement.binds[4],
        NormalVesselBind::JsonDates(values[0].observed_dates.clone())
    );
    assert_eq!(
        statement.binds[5],
        NormalVesselBind::JsonPositions(values[0].positions.clone())
    );
    assert_eq!(statement.binds[12], NormalVesselBind::Integer(3));
}

/// A failed awaited save stops later assignments while the first issued update stays retained.
#[test]
fn awaited_failure_does_not_cancel_first_write() {
    let mut prior = assignment("fixture-existing");
    prior.calculated_at -= 1;
    let values = [assignment("fixture-existing"), assignment("fixture-new")];
    let mut driver = Driver::new(vec![Some(row(7, prior)), None]);
    driver.fail = Some("save");
    assert_eq!(
        settle(persist_normal_route_assignments(
            &mut driver,
            ROUTE,
            &values
        )),
        Err(NormalVesselSqlError::Save("save"))
    );
    assert_eq!(driver.calls.len(), 4);
    assert_eq!(driver.selected.len(), 1);
    assert_eq!(driver.detached.len(), 1);
    driver.settle_detached(Ok(()));
    assert_eq!(driver.completed_detached, [Ok(())]);
}

/// Source phase failures and impossible row/INTEGER values do not issue later mutations.
#[test]
fn phase_and_domain_failures() {
    let values = [assignment("fixture-new")];
    let mut driver = Driver::new(vec![None]);
    driver.fail = Some("delete-stale");
    assert_eq!(
        settle(persist_normal_route_assignments(
            &mut driver,
            ROUTE,
            &values
        )),
        Err(NormalVesselSqlError::Delete("delete-stale"))
    );
    assert_eq!(driver.calls.len(), 1);
    let mut driver = Driver::new(vec![None]);
    driver.fail = Some("find");
    assert_eq!(
        settle(persist_normal_route_assignments(
            &mut driver,
            ROUTE,
            &values
        )),
        Err(NormalVesselSqlError::Find("find"))
    );
    assert_eq!(driver.calls.len(), 2);
    let mut driver = Driver::new(vec![None]);
    driver.fail = Some("create");
    assert_eq!(
        settle(persist_normal_route_assignments(
            &mut driver,
            ROUTE,
            &values
        )),
        Err(NormalVesselSqlError::Create("create"))
    );
    assert_eq!(driver.calls.len(), 3);
    let mut driver = Driver::new(vec![Some(row(8, assignment("fixture-other")))]);
    assert_eq!(
        settle(persist_normal_route_assignments(
            &mut driver,
            ROUTE,
            &values
        )),
        Err(NormalVesselSqlError::IncoherentRow)
    );
    assert_eq!(driver.calls.len(), 2);
    let mut invalid = assignment("fixture-new");
    invalid.calculated_at = i64::MAX;
    let mut driver = Driver::new(vec![None]);
    assert_eq!(
        settle(persist_normal_route_assignments(
            &mut driver,
            ROUTE,
            &[invalid]
        )),
        Err(NormalVesselSqlError::InvalidInteger)
    );
    assert_eq!(driver.calls.len(), 2);
}
