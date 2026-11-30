use super::*;
use std::{
    future::ready,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};
const CAMPAIGN: &str = "00000000-0000-4000-8000-000000000007";
const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Poll the inert fixture future.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture suspended"),
    }
}

/// Construct one canonical locked exposure.
fn exposure(served: bool, servable: bool) -> ClaimExposure {
    ClaimExposure {
        business_date: "2026-11-25".into(),
        business_hour: 4,
        campaign_id: Some(CAMPAIGN.into()),
        click_claimed: false,
        opportunity_claimed: false,
        placement_key: "fixture-slot".into(),
        servable,
        served_claimed: served,
        token_hash: HASH.into(),
        viewable_claimed: false,
    }
}

#[derive(Default)]
struct State {
    trace: Vec<&'static str>,
    exposure: Option<ClaimExposure>,
    enabled: Option<String>,
    destination: Option<String>,
    increments: Vec<CampaignIncrement>,
    updates: Vec<ClaimUpdate>,
    fail_campaign: bool,
    fail_commit: bool,
    fail_rollback: bool,
}
type Shared = Arc<Mutex<State>>;
#[derive(Clone, Default)]
struct Port(Shared);
struct Tx(Shared);

impl AdClaimTransaction for Tx {
    type Error = &'static str;
    // use an inert digest and record source timing
    fn token_hash(&mut self, token: &str) -> Result<String, Self::Error> {
        assert_eq!(token, "adx_fixture");
        self.0.lock().unwrap().trace.push("hash");
        Ok(HASH.into())
    }
    // source locks the matching unexpired row
    fn lock_exposure<'a>(
        &'a mut self,
        sql: &'static str,
        now: i64,
        hash: &'a str,
    ) -> impl Future<Output = Result<Option<ClaimExposure>, Self::Error>> + Send {
        assert_eq!(sql, CLAIM_EXPOSURE_SQL);
        assert_eq!(now, 0);
        assert_eq!(hash, HASH);
        let mut state = self.0.lock().unwrap();
        state.trace.push("lock");
        ready(Ok(state.exposure.take()))
    }
    // report placement opportunity using locked row facts
    fn increment_placement<'a>(
        &'a mut self,
        sql: &'static str,
        date: &'a str,
        hour: i16,
        placement: &'a str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, INCREMENT_PLACEMENT_SQL);
        assert_eq!((date, hour, placement), ("2026-11-25", 4, "fixture-slot"));
        self.0.lock().unwrap().trace.push("placement");
        ready(Ok(()))
    }
    // record the exact campaign delta
    fn increment_campaign(
        &mut self,
        sql: &'static str,
        increment: CampaignIncrement,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, INCREMENT_CAMPAIGN_SQL);
        let mut state = self.0.lock().unwrap();
        state.trace.push("campaign");
        state.increments.push(increment);
        ready(if state.fail_campaign {
            Err("campaign")
        } else {
            Ok(())
        })
    }
    // sample the dirty model time
    fn model_timestamp_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("model-time");
        123
    }
    // record source dirty SQL and binds
    fn update_claim(
        &mut self,
        update: ClaimUpdate,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("update");
        state.updates.push(update);
        ready(Ok(()))
    }
    // settle one commit only
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("commit");
        ready(if state.fail_commit {
            Err("commit")
        } else {
            Ok(())
        })
    }
    // retire ambiguous commit
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("retire-commit");
        ready(Ok(()))
    }
    // rollback callback failure
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let mut state = self.0.lock().unwrap();
        state.trace.push("rollback");
        ready(if state.fail_rollback {
            Err("rollback")
        } else {
            Ok(())
        })
    }
    // retain failed rollback terminal
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("retire-rollback");
        ready(Ok(()))
    }
}

impl AdClaimTransport for Port {
    type Error = &'static str;
    type Transaction = Tx;
    // sample the default source Date even for early gates
    fn source_now_millis(&mut self) -> i64 {
        self.0.lock().unwrap().trace.push("clock");
        0
    }
    // retain literal kill switch semantics
    fn measurement_enabled_value(&mut self) -> Option<String> {
        let mut state = self.0.lock().unwrap();
        state.trace.push("switch");
        state.enabled.clone()
    }
    // admit one source transaction
    fn begin(&mut self) -> impl Future<Output = Result<Tx, Self::Error>> + Send {
        self.0.lock().unwrap().trace.push("begin");
        ready(Ok(Tx(self.0.clone())))
    }
}
impl AdClickTransport for Port {
    // read persisted destination rather than caller text
    fn destination<'a>(
        &'a mut self,
        sql: &'static str,
        campaign: &'a str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send {
        assert_eq!(sql, CLICK_DESTINATION_SQL);
        assert_eq!(campaign, CAMPAIGN);
        let mut state = self.0.lock().unwrap();
        state.trace.push("destination");
        ready(Ok(state.destination.clone()))
    }
    // retain informational failure without token
    fn warn_measurement_failure(&mut self, _: &AdClaimError<Self::Error>) {
        self.0.lock().unwrap().trace.push("warn");
    }
}

#[test]
fn disabled_and_bad_prefix_do_not_begin() {
    let mut port = Port::default();
    port.0.lock().unwrap().enabled = Some("false".into());
    run(claim_ad_exposure(
        &mut port,
        "adx_fixture",
        ClaimEvent::Served,
        None,
    ))
    .unwrap();
    assert_eq!(port.0.lock().unwrap().trace, ["clock", "switch"]);
    let mut port = Port::default();
    run(claim_ad_exposure(
        &mut port,
        "other",
        ClaimEvent::Served,
        None,
    ))
    .unwrap();
    assert_eq!(port.0.lock().unwrap().trace, ["clock", "switch"]);
}

#[test]
fn opportunity_counts_even_unservable_and_duplicate_is_noop() {
    let mut port = Port::default();
    port.0.lock().unwrap().exposure = Some(exposure(false, false));
    run(claim_ad_exposure(
        &mut port,
        "adx_fixture",
        ClaimEvent::Opportunity,
        None,
    ))
    .unwrap();
    let state = port.0.lock().unwrap();
    assert_eq!(
        state.trace,
        [
            "clock",
            "switch",
            "begin",
            "hash",
            "lock",
            "placement",
            "campaign",
            "model-time",
            "update",
            "commit"
        ]
    );
    assert_eq!(state.increments[0].opportunity, 1);
    assert_eq!(
        state.updates[0].sql,
        r#"UPDATE "AdMeasurementExposures" SET "opportunityClaimed"=$1,"updatedAt"=$2 WHERE "tokenHash" = $3"#
    );
    drop(state);
    let mut port = Port::default();
    let mut row = exposure(false, false);
    row.opportunity_claimed = true;
    port.0.lock().unwrap().exposure = Some(row);
    run(claim_ad_exposure(
        &mut port,
        "adx_fixture",
        ClaimEvent::Opportunity,
        None,
    ))
    .unwrap();
    assert_eq!(
        port.0.lock().unwrap().trace,
        ["clock", "switch", "begin", "hash", "lock", "commit"]
    );
}

#[test]
fn click_viewable_and_other_keep_strict_source_order_and_dirty_flags() {
    for (event, served, expected, delta) in [
        (
            ClaimEvent::Click,
            false,
            vec![ClaimField::Click, ClaimField::Served],
            (1, 0, 1),
        ),
        (
            ClaimEvent::Viewable,
            false,
            vec![ClaimField::Served, ClaimField::Viewable],
            (1, 1, 0),
        ),
        (ClaimEvent::Click, true, vec![ClaimField::Click], (0, 0, 1)),
        (
            ClaimEvent::Other,
            false,
            vec![ClaimField::Served],
            (1, 0, 0),
        ),
        (ClaimEvent::Other, true, vec![], (0, 0, 0)),
    ] {
        let mut port = Port::default();
        port.0.lock().unwrap().exposure = Some(exposure(served, true));
        run(claim_ad_exposure(&mut port, "adx_fixture", event, None)).unwrap();
        let state = port.0.lock().unwrap();
        let inc = &state.increments[0];
        assert_eq!((inc.served, inc.viewable, inc.click), delta);
        if expected.is_empty() {
            assert!(state.updates.is_empty());
            assert!(state.trace.contains(&"model-time"));
        } else {
            assert_eq!(state.updates[0], update_sql(&expected, 123, HASH.into()));
        }
    }
}

#[test]
fn mismatched_or_missing_campaign_and_unservable_events_skip_aggregates() {
    let mut port = Port::default();
    port.0.lock().unwrap().exposure = Some(exposure(false, true));
    run(claim_ad_exposure(
        &mut port,
        "adx_fixture",
        ClaimEvent::Click,
        Some("different"),
    ))
    .unwrap();
    assert!(port.0.lock().unwrap().increments.is_empty());
    let mut port = Port::default();
    port.0.lock().unwrap().exposure = Some(exposure(false, false));
    run(claim_ad_exposure(
        &mut port,
        "adx_fixture",
        ClaimEvent::Viewable,
        None,
    ))
    .unwrap();
    assert!(port.0.lock().unwrap().increments.is_empty());
}

#[test]
fn transaction_failures_retire_ambiguity_without_replay() {
    let mut port = Port::default();
    {
        let mut state = port.0.lock().unwrap();
        state.exposure = Some(exposure(false, true));
        state.fail_campaign = true;
        state.fail_rollback = true;
    }
    assert_eq!(
        run(claim_ad_exposure(
            &mut port,
            "adx_fixture",
            ClaimEvent::Served,
            None
        )),
        Err(AdClaimError::Callback {
            cause: ClaimCallbackFailure::Campaign("campaign"),
            rollback: ClaimRollback::Failed {
                error: "rollback",
                retirement: Ok(())
            }
        })
    );
    assert_eq!(
        &port.0.lock().unwrap().trace[5..],
        ["campaign", "rollback", "retire-rollback"]
    );
    let mut port = Port::default();
    port.0.lock().unwrap().fail_commit = true;
    assert_eq!(
        run(claim_ad_exposure(
            &mut port,
            "adx_fixture",
            ClaimEvent::Served,
            None
        )),
        Err(AdClaimError::Commit {
            error: "commit",
            retirement: Ok(())
        })
    );
    assert_eq!(
        &port.0.lock().unwrap().trace[5..],
        ["commit", "retire-commit"]
    );
}

#[test]
fn click_uses_persisted_https_destination_and_warns_after_measurement_failure() {
    let mut port = Port::default();
    assert_eq!(
        run(resolve_ad_click(&mut port, "invalid", "adx_fixture")).unwrap(),
        None
    );
    assert!(port.0.lock().unwrap().trace.is_empty());
    {
        let mut state = port.0.lock().unwrap();
        state.destination = Some("HTTPS://example.invalid".into());
    }
    assert_eq!(
        run(resolve_ad_click(&mut port, CAMPAIGN, "adx_fixture")).unwrap(),
        None
    );
    {
        let mut state = port.0.lock().unwrap();
        state.trace.clear();
        state.destination = Some("https://example.invalid".into());
        state.fail_commit = true;
    }
    assert_eq!(
        run(resolve_ad_click(&mut port, CAMPAIGN, "adx_fixture")).unwrap(),
        Some("https://example.invalid".into())
    );
    assert_eq!(
        port.0.lock().unwrap().trace,
        [
            "destination",
            "clock",
            "switch",
            "begin",
            "hash",
            "lock",
            "commit",
            "retire-commit",
            "warn"
        ]
    );
}

type Outcome = AdAccountingOutcome<&'static str>;
type Held = std::pin::Pin<Box<dyn Future<Output = Outcome> + Send>>;
struct Sink(Shared);
impl AdAccountingTerminal<&'static str> for Sink {
    // retain the actual terminal even without response receipt
    fn retain_terminal(&mut self, result: &Outcome) {
        assert_eq!(result, &AdAccountingOutcome::Claim(Ok(())));
        self.0.lock().unwrap().trace.push("terminal");
    }
}
#[derive(Default)]
struct Owner {
    port: Port,
    held: Mutex<Option<Held>>,
}
impl AdAccountingTaskOwner for Owner {
    type Transport = Port;
    type Terminal = Sink;
    type Receipt = std::future::Pending<Outcome>;
    // create held driver
    fn transport(&self) -> Port {
        self.port.clone()
    }
    // reserve terminal owner separately
    fn terminal(&self) -> Sink {
        Sink(self.port.0.clone())
    }
    // retain task independently of observer
    fn issue(&self, operation: impl Future<Output = Outcome> + Send + 'static) -> Self::Receipt {
        assert!(
            self.held
                .lock()
                .unwrap()
                .replace(Box::pin(operation))
                .is_none()
        );
        std::future::pending()
    }
}

#[test]
fn dropped_claim_observer_keeps_transaction_and_terminal() {
    let owner = Owner::default();
    owner.port.0.lock().unwrap().exposure = Some(exposure(false, true));
    {
        let _receipt = start_ad_accounting(
            &owner,
            AdAccountingOperation::Claim {
                token: "adx_fixture".into(),
                event: ClaimEvent::Viewable,
            },
        );
    }
    assert!(owner.port.0.lock().unwrap().trace.is_empty());
    let task = owner.held.lock().unwrap().take().unwrap();
    assert_eq!(run(task), AdAccountingOutcome::Claim(Ok(())));
    let state = owner.port.0.lock().unwrap();
    assert_eq!(
        &state.trace[state.trace.len() - 2..],
        ["commit", "terminal"]
    );
}

/// Emit actual candidate statement and typed binds in the captured source order.
fn emit(label: &str, name: &str, sql: &str, binds: &str) {
    println!("AD_CLAIM_SQL\t{label}:{name}\t{sql:?}\t{binds}");
}

#[test]
fn installed_claim_statements() {
    for (label, event, served, servable) in [
        ("opportunity", ClaimEvent::Opportunity, false, false),
        ("click", ClaimEvent::Click, false, true),
        ("viewable", ClaimEvent::Viewable, false, true),
        ("click-existing", ClaimEvent::Click, true, true),
        ("array", ClaimEvent::Other, false, true),
        ("array-existing", ClaimEvent::Other, true, true),
    ] {
        let mut port = Port::default();
        port.0.lock().unwrap().exposure = Some(exposure(served, servable));
        run(claim_ad_exposure(&mut port, "adx_fixture", event, None)).unwrap();
        let state = port.0.lock().unwrap();
        emit(label, "lock", CLAIM_EXPOSURE_SQL, &format!("[0,{HASH:?}]"));
        if state.trace.contains(&"placement") {
            emit(
                label,
                "placement",
                INCREMENT_PLACEMENT_SQL,
                r#"["2026-11-25",4,"fixture-slot"]"#,
            );
        }
        let increment = &state.increments[0];
        emit(
            label,
            "campaign",
            INCREMENT_CAMPAIGN_SQL,
            &format!(
                "[{:?},{:?},{},{},{},{}]",
                increment.business_date,
                increment.campaign_id,
                increment.opportunity,
                increment.served,
                increment.viewable,
                increment.click
            ),
        );
        if let Some(update) = state.updates.first() {
            let flags = vec!["true"; update.true_values].join(",");
            emit(
                label,
                "update",
                &update.sql,
                &format!(
                    "[{flags},{},{:?}]",
                    update.model_time_millis, update.token_hash
                ),
            );
        }
    }
    let mut port = Port::default();
    {
        let mut state = port.0.lock().unwrap();
        state.destination = Some("https://example.invalid".into());
        state.fail_commit = true;
    }
    run(resolve_ad_click(&mut port, CAMPAIGN, "adx_fixture")).unwrap();
    emit(
        "resolve",
        "destination",
        CLICK_DESTINATION_SQL,
        &format!("[{CAMPAIGN:?}]"),
    );
    emit(
        "resolve",
        "lock",
        CLAIM_EXPOSURE_SQL,
        &format!("[0,{HASH:?}]"),
    );
}
