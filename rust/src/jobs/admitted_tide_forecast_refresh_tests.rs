//! verify manually admitted forced tide refresh custody

use super::*;
use crate::{
    admin_operation::{LeaseToken, OperationStatus},
    admin_operation_acquisition::{
        AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
        AdminOperationAcquisitionInputs, AdminOperationLeaseRow, MarkAdminOperationRunning,
        acquire_admin_operation_lease,
    },
    admin_operation_run::{
        AdminOperationRunDatabase, AdminOperationRunInputs, FinishAdminOperationLease,
        RenewAdminOperationLease,
    },
    ownership::OwnerEpoch,
    persistence::admin_operation_sql::AdminOperationStatement,
    tide_forecast_refresh::{
        TideForecastDateRange, TideForecastFailureReason, TideForecastUpsertPolicy,
        TideForecastWrite,
    },
};
use std::collections::VecDeque;

#[derive(Default)]
struct Inputs {
    acquisition_now_ms: i64,
    lease_times: VecDeque<i64>,
    model_times: VecDeque<i64>,
    tokens: VecDeque<LeaseToken>,
}

impl AdminOperationAcquisitionInputs for Inputs {
    type Error = &'static str;

    /// return one acquisition clock
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(self.acquisition_now_ms)
    }

    /// return one model clock
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("missing model clock")
    }

    /// return one opaque token
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        self.tokens.pop_front().ok_or("missing token")
    }
}

impl AdminOperationRunInputs for Inputs {
    type Error = &'static str;

    /// return one lease clock
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.lease_times.pop_front().ok_or("missing lease clock")
    }

    /// return one terminal model clock
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("missing model clock")
    }
}

#[derive(Default)]
struct LeaseDatabase {
    row: Option<AdminOperationLeaseRow>,
}

impl AdminOperationAcquisitionDatabase for LeaseDatabase {
    type Error = &'static str;

    /// accept begin
    fn begin(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }

    /// reject unused begin disposal
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Err("unexpected begin disposal")
    }

    /// return the current row
    fn lock_row(
        &mut self,
        _: AdminOperationStatement,
        _: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(self.row.clone().into_iter().collect())
    }

    /// insert one idle row
    fn ensure_row(
        &mut self,
        _: AdminOperationStatement,
        operation: &'static str,
        at_ms: i64,
    ) -> Result<u64, Self::Error> {
        // only the first acquisition inserts
        if self.row.is_some() {
            return Ok(0);
        }
        self.row = Some(AdminOperationLeaseRow {
            created_at_ms: at_ms,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: None,
            lease_token: None,
            operation: operation.to_owned(),
            result: None,
            started_at_ms: None,
            status: OperationStatus::Idle,
            updated_at_ms: at_ms,
        });
        Ok(1)
    }

    /// apply one running mutation
    fn mark_running(
        &mut self,
        _: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        let row = AdminOperationLeaseRow {
            created_at_ms: self.row.as_ref().unwrap().created_at_ms,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: Some(mutation.lease_expires_at_ms),
            lease_token: Some(mutation.lease_token.to_owned()),
            operation: mutation.operation.to_owned(),
            result: None,
            started_at_ms: Some(mutation.started_at_ms),
            status: OperationStatus::Running,
            updated_at_ms: mutation.updated_at_ms,
        };
        self.row = Some(row.clone());
        Ok(vec![row])
    }

    /// accept commit
    fn commit(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }

    /// reject unused commit disposal
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        Err("unexpected commit disposal")
    }

    /// reject unused rollback
    fn rollback(&mut self, _: AdminOperationStatement) -> Result<(), Self::Error> {
        Err("unexpected rollback")
    }

    /// reject unused rollback disposal
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        Err("unexpected rollback disposal")
    }
}

impl AdminOperationRunDatabase for LeaseDatabase {
    type Error = &'static str;

    /// renew only the exact running token
    fn renew_lease(
        &mut self,
        _: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // replacement rows reject stale heartbeats
        if row.status != OperationStatus::Running
            || row.lease_token.as_deref() != Some(mutation.lease_token)
        {
            return Ok(0);
        }
        row.lease_expires_at_ms = Some(mutation.lease_expires_at_ms);
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }

    /// finish only the exact running token
    fn finish_operation(
        &mut self,
        _: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // replacement rows reject stale terminal mutations
        if row.status != OperationStatus::Running
            || row.lease_token.as_deref() != Some(mutation.lease_token)
        {
            return Ok(0);
        }
        row.ended_at_ms = Some(mutation.ended_at_ms);
        row.error = mutation.error.map(str::to_owned);
        row.lease_expires_at_ms = None;
        row.lease_token = None;
        row.result = mutation.result.map(str::to_owned);
        row.status = mutation.status;
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }

    /// return the authoritative terminal row
    fn read_state(
        &mut self,
        _: AdminOperationStatement,
        _: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(self.row.clone().into_iter().collect())
    }
}

struct Effects {
    fetches: Vec<TideForecastStationToken>,
    terminals: Vec<String>,
    writes: Vec<TideForecastWriteToken>,
}

impl Effects {
    /// construct inert grouped terminal effects
    fn new(terminals: &[&str]) -> Self {
        Self {
            fetches: Vec::new(),
            terminals: terminals.iter().map(|id| (*id).to_owned()).collect(),
            writes: Vec::new(),
        }
    }
}

impl TideForecastRefreshEffects for Effects {
    type Error = &'static str;

    /// return one fixed Pacific instant
    fn now_epoch_seconds(&mut self) -> f64 {
        1_800_000_000.0
    }

    /// return one fixed inclusive provider range
    fn forecast_date_range(&mut self, _: f64, forecast_days: u8) -> TideForecastDateRange {
        assert_eq!(forecast_days, 16);
        TideForecastDateRange {
            end_date: "2027-01-29".to_owned(),
            start_date: "2027-01-14".to_owned(),
        }
    }

    /// return current terminal cache order
    fn terminal_ids(&mut self) -> Vec<String> {
        self.terminals.clone()
    }

    /// retain one station fetch token
    fn start_station_fetch(
        &mut self,
        _: &str,
        _: &TideForecastDateRange,
        token: TideForecastStationToken,
    ) {
        self.fetches.push(token);
    }

    /// retain one target write token
    fn start_terminal_write(
        &mut self,
        _: &str,
        records: Vec<TideForecastWrite>,
        _: TideForecastUpsertPolicy,
        token: TideForecastWriteToken,
    ) {
        assert_eq!(records.len(), 1);
        self.writes.push(token);
    }

    /// accept inert success telemetry
    fn report_station_success(&mut self, _: &str, _: &[String], _: usize) {}

    /// accept inert failure telemetry
    fn report_station_failure(&mut self, _: &str, _: &[String], _: TideForecastFailureReason) {}
}

/// prove grouped force, separate-state fencing and sibling-write quarantine
#[test]
fn forced_grouped_refresh_quarantines_rejected_sibling_write() {
    let scheduler = active_scheduler(701);
    let (run, mut inputs, mut database) = manual_run(&scheduler, 701_000, 0x71);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut body) =
        select_admitted_manual_tide_forecast_refresh(run)
    else {
        panic!("dedicated manual tide run must select");
    };
    let mut core = TideForecastRefreshState::new();
    let mut effects = Effects::new(&["7", "9"]);
    assert_eq!(
        body.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Running
    );
    assert_eq!(effects.fetches.len(), 1);
    let station = effects.fetches[0];
    let mut foreign_core = TideForecastRefreshState::new();
    assert!(matches!(
        body.complete_station(
            &scheduler,
            station,
            Ok(vec![record()]),
            &mut foreign_core,
            &mut effects,
        ),
        AdmittedTideStationCallback::Accepted(AdmittedTideStep::Ignored)
    ));
    assert!(effects.writes.is_empty());
    assert!(matches!(
        body.complete_station(
            &scheduler,
            station,
            Ok(vec![record()]),
            &mut core,
            &mut effects,
        ),
        AdmittedTideStationCallback::Accepted(AdmittedTideStep::Running)
    ));
    assert_eq!(effects.writes.len(), 2);
    let writes = effects.writes.clone();
    assert!(matches!(
        body.complete_write(
            &scheduler,
            writes[0],
            Err("store rejected"),
            &mut core,
            &mut effects,
        ),
        AdmittedTideWriteCallback::Accepted(AdmittedTideStep::Completed(
            TideForecastRefreshReport {
                records_written: 0,
                skipped: false
            }
        ))
    ));
    assert_eq!(core.last_refresh_at(), None);
    let AdmittedTideTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("outer rejection must resolve the admitted body");
    };
    assert!(completed.receipt().is_some());
    assert!(completed.finish(&mut inputs, &mut database).is_ok());
    let mut quarantine = completed
        .take_quarantine()
        .expect("pending sibling write must retain observation custody");
    assert!(matches!(
        quarantine.observe_write::<&'static str>(writes[1], Ok(())),
        TideForecastQuarantineObservation::Observed
    ));
    assert!(!quarantine.has_unresolved());
    assert_eq!(core.last_refresh_at(), None);
}

/// prove owner loss preserves the denied station callback for observation-only retirement
#[test]
fn owner_loss_preserves_denied_station_callback_without_starting_writes() {
    let mut scheduler = active_scheduler(702);
    let (run, mut inputs, mut database) = manual_run(&scheduler, 702_000, 0x72);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut body) =
        select_admitted_manual_tide_forecast_refresh(run)
    else {
        panic!("dedicated manual tide run must select");
    };
    let mut core = TideForecastRefreshState::new();
    let mut effects = Effects::new(&["7", "9"]);
    assert_eq!(
        body.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Running
    );
    let station = effects.fetches[0];
    scheduler.lose_owner(OwnerEpoch::new(702)).unwrap();
    let mut foreign_core = TideForecastRefreshState::new();
    let AdmittedTideStationCallback::AuthorityLost { outcome, token, .. } = body.complete_station(
        &scheduler,
        station,
        Ok(vec![record()]),
        &mut foreign_core,
        &mut effects,
    ) else {
        panic!("closed owner gate must preserve the station callback");
    };
    assert_eq!(token, station);
    assert!(effects.writes.is_empty());
    assert!(core.is_in_flight());
    assert_eq!(body.phase(), AdmittedTideForecastPhase::Running);
    let AdmittedTideStationCallback::AuthorityLost { outcome, token, .. } =
        body.complete_station(&scheduler, token, outcome, &mut core, &mut effects)
    else {
        panic!("closed run must release only through the matching core state");
    };
    assert!(!core.is_in_flight());
    let AdmittedTideTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("owner loss must stop the body");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    assert!(matches!(
        completed.finish(&mut inputs, &mut database),
        Err(AdmittedTideFinishError::PendingQuarantine)
    ));
    let AdmittedTideQuarantineTransition::Quarantined(mut quarantine) =
        completed.into_unresolved_quarantine()
    else {
        panic!("denied station must retain its stopped run in quarantine");
    };
    assert!(matches!(
        quarantine.observe_station(token, outcome),
        TideForecastQuarantineObservation::Observed
    ));
    assert!(quarantine.callbacks_settled());
}

/// prove owner loss after write admission preserves that exact store settlement
#[test]
fn owner_loss_preserves_denied_write_callback_without_ttl_publication() {
    let mut scheduler = active_scheduler(703);
    let (run, _, _) = manual_run(&scheduler, 703_000, 0x73);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut body) =
        select_admitted_manual_tide_forecast_refresh(run)
    else {
        panic!("dedicated manual tide run must select");
    };
    let mut core = TideForecastRefreshState::new();
    let mut effects = Effects::new(&["7", "9"]);
    assert_eq!(
        body.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Running
    );
    let station = effects.fetches[0];
    assert!(matches!(
        body.complete_station(
            &scheduler,
            station,
            Ok(vec![record()]),
            &mut core,
            &mut effects,
        ),
        AdmittedTideStationCallback::Accepted(AdmittedTideStep::Running)
    ));
    let writes = effects.writes.clone();
    scheduler.lose_owner(OwnerEpoch::new(703)).unwrap();
    let AdmittedTideWriteCallback::AuthorityLost { outcome, token, .. } =
        body.complete_write(&scheduler, writes[0], Ok(()), &mut core, &mut effects)
    else {
        panic!("closed owner gate must preserve the write callback");
    };
    assert_eq!(token, writes[0]);
    assert_eq!(core.last_refresh_at(), None);
    let AdmittedTideTerminalTransition::Ready(completed) = body.into_terminal() else {
        panic!("owner loss must stop the body");
    };
    let AdmittedTideQuarantineTransition::Quarantined(mut quarantine) =
        completed.into_unresolved_quarantine()
    else {
        panic!("both already-handed writes must retain their stopped run");
    };
    assert!(matches!(
        quarantine.observe_write(token, outcome),
        TideForecastQuarantineObservation::Observed
    ));
    assert!(matches!(
        quarantine.observe_write::<&'static str>(writes[1], Ok(())),
        TideForecastQuarantineObservation::Observed
    ));
    assert!(quarantine.callbacks_settled());
    assert_eq!(core.last_refresh_at(), None);
}

/// prove a late heartbeat loss keeps completed sibling custody tied to the stopped run
#[test]
fn late_renewal_loss_converts_exact_completed_receipt_to_quarantine() {
    let scheduler = active_scheduler(706);
    let (run, mut inputs, mut database) = manual_run(&scheduler, 706_000, 0x76);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut body) =
        select_admitted_manual_tide_forecast_refresh(run)
    else {
        panic!("dedicated manual tide run must select");
    };
    let mut core = TideForecastRefreshState::new();
    let mut effects = Effects::new(&["7", "9"]);
    assert_eq!(
        body.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Running
    );
    let renewal = body.begin_renewal().unwrap();
    let station = effects.fetches[0];
    assert!(matches!(
        body.complete_station(
            &scheduler,
            station,
            Ok(vec![record()]),
            &mut core,
            &mut effects,
        ),
        AdmittedTideStationCallback::Accepted(AdmittedTideStep::Running)
    ));
    let writes = effects.writes.clone();
    assert!(matches!(
        body.complete_write(
            &scheduler,
            writes[0],
            Err("store rejected"),
            &mut core,
            &mut effects,
        ),
        AdmittedTideWriteCallback::Accepted(AdmittedTideStep::Completed(_))
    ));
    let AdmittedTideTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("store rejection must resolve the outer refresh");
    };
    assert!(completed.take_quarantine().is_none());
    database.row.as_mut().unwrap().lease_token = Some("replacement".to_owned());
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    assert!(matches!(
        completed.finish(&mut inputs, &mut database),
        Err(AdmittedTideFinishError::PendingQuarantine)
    ));
    let AdmittedTideQuarantineTransition::Quarantined(mut quarantine) =
        completed.into_unresolved_quarantine()
    else {
        panic!("exact completed receipt must retain late-lost sibling custody");
    };
    assert!(matches!(
        quarantine.observe_write::<&'static str>(writes[1], Ok(())),
        TideForecastQuarantineObservation::Observed
    ));
    assert!(quarantine.callbacks_settled());
}

/// prove an observed heartbeat fence loss stops the exact local generation
#[test]
fn renewal_loss_abandons_exact_generation_before_more_callbacks() {
    let scheduler = active_scheduler(704);
    let (run, mut inputs, mut database) = manual_run(&scheduler, 704_000, 0x74);
    let (follower_run, _, _) = manual_run(&scheduler, 704_100, 0x84);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut body) =
        select_admitted_manual_tide_forecast_refresh(run)
    else {
        panic!("dedicated manual tide run must select");
    };
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut follower) =
        select_admitted_manual_tide_forecast_refresh(follower_run)
    else {
        panic!("dedicated follower tide run must select");
    };
    let mut core = TideForecastRefreshState::new();
    let mut effects = Effects::new(&["7"]);
    assert_eq!(
        body.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Running
    );
    assert_eq!(
        follower.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Joined
    );
    let renewal = body.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("replacement".to_owned());
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt, &mut core).unwrap(),
        AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(body.phase(), AdmittedTideForecastPhase::Terminal);
    assert!(!core.is_in_flight());
    assert!(effects.writes.is_empty());
    let AdmittedTideTerminalTransition::Ready(body) = body.into_terminal() else {
        panic!("renewal loss must expose exact abandonment proof");
    };
    let receipt = body
        .receipt()
        .expect("exact released generation must mint abandonment proof");
    assert!(matches!(
        follower.observe_join(&scheduler, receipt),
        AdmittedTideJoinObservation::Abandoned
    ));
}

/// prove a genuine joined receipt still cannot publish after owner loss
#[test]
fn joined_receipt_revalidates_original_run_before_success() {
    let mut scheduler = active_scheduler(705);
    let (owner_run, _, _) = manual_run(&scheduler, 705_000, 0x75);
    let (follower_run, _, _) = manual_run(&scheduler, 705_100, 0x76);
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut owner) =
        select_admitted_manual_tide_forecast_refresh(owner_run)
    else {
        panic!("owner tide run must select");
    };
    let AdmittedManualTideForecastRefreshSelection::Accepted(mut follower) =
        select_admitted_manual_tide_forecast_refresh(follower_run)
    else {
        panic!("follower tide run must select");
    };
    let mut core = TideForecastRefreshState::new();
    let mut effects = Effects::new(&["7"]);
    assert_eq!(
        owner.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Running
    );
    assert_eq!(
        follower.start(&scheduler, &mut core, &mut effects),
        AdmittedTideStep::Joined
    );
    let station = effects.fetches[0];
    assert!(matches!(
        owner.complete_station(
            &scheduler,
            station,
            Ok(vec![record()]),
            &mut core,
            &mut effects,
        ),
        AdmittedTideStationCallback::Accepted(AdmittedTideStep::Running)
    ));
    let write = effects.writes[0];
    assert!(matches!(
        owner.complete_write(&scheduler, write, Ok(()), &mut core, &mut effects),
        AdmittedTideWriteCallback::Accepted(AdmittedTideStep::Completed(_))
    ));
    let AdmittedTideTerminalTransition::Ready(owner) = owner.into_terminal() else {
        panic!("owner must expose its core receipt");
    };
    let receipt = owner
        .receipt()
        .expect("owner completion must mint a receipt");
    scheduler.lose_owner(OwnerEpoch::new(705)).unwrap();
    assert!(matches!(
        follower.observe_join(&scheduler, receipt),
        AdmittedTideJoinObservation::AuthorityLost { receipt: denied, .. }
            if denied == receipt
    ));
    assert_eq!(follower.phase(), AdmittedTideForecastPhase::Terminal);
    let AdmittedTideTerminalTransition::Ready(follower) = follower.into_terminal() else {
        panic!("denied joined receipt must stop the follower");
    };
    assert_eq!(follower.report(), None);
}

/// construct one normalized NOAA record
fn record() -> TideForecastRecord {
    TideForecastRecord {
        datum: "MLLW".to_owned(),
        provider: "noaa-coops".to_owned(),
        station_id: "9447130".to_owned(),
        time: 1_800_000_000,
        timezone: "America/Los_Angeles".to_owned(),
        water_level_m: Some(1.25),
    }
}

/// construct one active scheduler owner
fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
    scheduler
}

/// acquire one original committed dedicated manual run
fn manual_run(
    scheduler: &SchedulerOwnership,
    now_ms: i64,
    token_byte: u8,
) -> (AdminOperationRun, Inputs, LeaseDatabase) {
    let mut inputs = Inputs {
        acquisition_now_ms: now_ms,
        lease_times: [now_ms + 3, now_ms + 5].into(),
        model_times: [now_ms + 1, now_ms + 2, now_ms + 4, now_ms + 6].into(),
        tokens: [LeaseToken([token_byte; 16])].into(),
    };
    let mut database = LeaseDatabase::default();
    let acquisition = acquire_admin_operation_lease(
        scheduler,
        AdminOperationName::TideForecastRefresh,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("manual tide fixture must acquire its row");
    };
    let run = committed
        .start(scheduler, AdminOperationRun::from_permit)
        .unwrap();
    (run, inputs, database)
}
