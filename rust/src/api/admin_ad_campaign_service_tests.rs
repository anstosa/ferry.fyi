//! direct end-campaign service tests with inert transaction ports

#![forbid(unsafe_code)]

#[path = "../contract/generated_ads.rs"]
pub mod generated_ads;

pub mod contract {
    pub use crate::generated_ads;
}

#[path = "admin_ad_campaign_service.rs"]
pub mod admin_ad_campaign_service;

use admin_ad_campaign_service::{
    AdminAdCampaignEndTransaction, AdminAdCampaignServiceEffects, AdminAdCampaignServiceError,
    StoredAdminAdCampaign, end_admin_ad_campaign,
};
use generated_ads::{AdCampaign, AdSlotId};
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000001";
const PLACEMENT_KEY: &str = "schedule--3--7";
const ENDS_AT: i64 = 1_788_224_400_000;
const BEFORE_END: i64 = 1_787_101_200_000;

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

/// build the generated campaign returned by the service boundary
fn campaign(ended_early_at: Option<&str>) -> AdCampaign {
    AdCampaign {
        advertiser_name: "Island Coffee".into(),
        arrival_terminal_id: Some("7".into()),
        body: "Open early".into(),
        departure_terminal_id: Some("3".into()),
        ended_early_at: ended_early_at.map(String::from),
        ends_at: "2026-09-01T07:00:00.000Z".into(),
        headline: "Coffee near the terminal".into(),
        id: CAMPAIGN_ID.into(),
        placement_key: PLACEMENT_KEY.into(),
        report_name: "September sponsor".into(),
        slot: AdSlotId::Schedule,
        starts_at: "2026-08-05T07:00:00.000Z".into(),
        target_url: "https://example.invalid/menu".into(),
    }
}

/// build one transaction row with explicit comparison timestamps
fn stored(ended: Option<(i64, &str)>) -> StoredAdminAdCampaign {
    StoredAdminAdCampaign {
        campaign: campaign(ended.map(|(_, iso)| iso)),
        ended_early_at_epoch_millis: ended.map(|(millis, _)| millis),
        ends_at_epoch_millis: ENDS_AT,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Begin,
    Find(String),
    Lock(String),
    Reload(String),
    Clock,
    Update(String, i64),
    Commit,
    Rollback,
}

struct FixtureTransaction {
    calls: Arc<Mutex<Vec<Call>>>,
    clock: Result<Option<i64>, &'static str>,
    committed: bool,
    initial: Result<Option<StoredAdminAdCampaign>, &'static str>,
    reloaded: Result<StoredAdminAdCampaign, &'static str>,
}

impl Drop for FixtureTransaction {
    /// record the adapter's rollback path without performing external effects
    fn drop(&mut self) {
        // only an uncommitted transaction rolls back
        if !self.committed {
            self.calls.lock().unwrap().push(Call::Rollback);
        }
    }
}

impl AdminAdCampaignEndTransaction for FixtureTransaction {
    type Error = &'static str;

    /// return the configured initial row
    fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaign>, Self::Error>> + Send + 'effect
    {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Find(campaign_id.into()));
        ready(self.initial.clone())
    }

    /// observe the exact placement lock key
    fn lock_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Lock(placement_key.into()));
        ready(Ok(()))
    }

    /// return the configured update-locked campaign row
    fn reload_campaign_for_update<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<StoredAdminAdCampaign, Self::Error>> + Send + 'effect {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Reload(campaign_id.into()));
        ready(self.reloaded.clone())
    }

    /// return the configured database clock row
    fn database_now_epoch_millis(
        &mut self,
    ) -> impl Future<Output = Result<Option<i64>, Self::Error>> + Send {
        self.calls.lock().unwrap().push(Call::Clock);
        ready(self.clock)
    }

    /// retain the exact bounded timestamp and serialize the known fixture values
    fn update_ended_early_at<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
        ended_early_at_epoch_millis: i64,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send + 'effect {
        self.calls.lock().unwrap().push(Call::Update(
            campaign_id.into(),
            ended_early_at_epoch_millis,
        ));
        let iso = match ended_early_at_epoch_millis {
            BEFORE_END => "2026-08-18T07:00:00.000Z",
            ENDS_AT => "2026-09-01T07:00:00.000Z",
            _ => panic!("unexpected fixture update timestamp"),
        };
        ready(Ok(iso.into()))
    }
}

struct FixtureEffects {
    calls: Arc<Mutex<Vec<Call>>>,
    transaction: Option<FixtureTransaction>,
}

impl FixtureEffects {
    /// configure one successful transaction around the supplied rows
    fn new(
        initial: Option<StoredAdminAdCampaign>,
        reloaded: StoredAdminAdCampaign,
        clock: Option<i64>,
    ) -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        Self {
            transaction: Some(FixtureTransaction {
                calls: Arc::clone(&calls),
                clock: Ok(clock),
                committed: false,
                initial: Ok(initial),
                reloaded: Ok(reloaded),
            }),
            calls,
        }
    }

    /// snapshot the exact completed effect order
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

impl AdminAdCampaignServiceEffects for FixtureEffects {
    type Error = &'static str;
    type Transaction = FixtureTransaction;

    /// move the sole inert transaction into service custody
    fn begin_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.calls.lock().unwrap().push(Call::Begin);
        ready(Ok(self.transaction.take().expect("one transaction")))
    }

    /// mark the transaction committed before its drop path runs
    fn commit_transaction(
        &mut self,
        mut transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        transaction.committed = true;
        self.calls.lock().unwrap().push(Call::Commit);
        ready(Ok(()))
    }
}

/// missing campaigns fail before either lock and roll back
#[test]
fn missing_campaign_stops_before_locking() {
    let mut effects = FixtureEffects::new(None, stored(None), Some(BEFORE_END));
    let result = settle(end_admin_ad_campaign(CAMPAIGN_ID, None, &mut effects));
    assert_eq!(result, Err(AdminAdCampaignServiceError::CampaignNotFound));
    assert_eq!(
        effects.calls(),
        [Call::Begin, Call::Find(CAMPAIGN_ID.into()), Call::Rollback]
    );
}

/// adapter failures remain opaque and still roll back the active transaction
#[test]
fn read_failure_is_not_reclassified_as_a_domain_error() {
    let mut effects = FixtureEffects::new(Some(stored(None)), stored(None), Some(BEFORE_END));
    effects.transaction.as_mut().unwrap().initial = Err("private database detail");
    let result = settle(end_admin_ad_campaign(CAMPAIGN_ID, None, &mut effects));
    assert_eq!(
        result,
        Err(AdminAdCampaignServiceError::Effect(
            "private database detail"
        ))
    );
    assert_eq!(result.unwrap_err().message(), None);
    assert_eq!(
        effects.calls(),
        [Call::Begin, Call::Find(CAMPAIGN_ID.into()), Call::Rollback]
    );
}

/// repeated ending returns the first timestamp without another clock or write
#[test]
fn already_ended_campaign_is_idempotent_after_locking() {
    let ended = Some((BEFORE_END, "2026-08-18T07:00:00.000Z"));
    let mut effects = FixtureEffects::new(Some(stored(None)), stored(ended), None);
    let result = settle(end_admin_ad_campaign(CAMPAIGN_ID, None, &mut effects)).unwrap();
    assert_eq!(
        result.ended_early_at.as_deref(),
        Some("2026-08-18T07:00:00.000Z")
    );
    assert_eq!(
        effects.calls(),
        [
            Call::Begin,
            Call::Find(CAMPAIGN_ID.into()),
            Call::Lock(PLACEMENT_KEY.into()),
            Call::Reload(CAMPAIGN_ID.into()),
            Call::Commit,
        ]
    );
}

/// an explicit clock override bypasses the database clock and preserves an earlier end
#[test]
fn explicit_end_time_is_persisted_without_clock_read() {
    let mut effects = FixtureEffects::new(Some(stored(None)), stored(None), None);
    let result = settle(end_admin_ad_campaign(
        CAMPAIGN_ID,
        Some(BEFORE_END),
        &mut effects,
    ))
    .unwrap();
    assert_eq!(
        result.ended_early_at.as_deref(),
        Some("2026-08-18T07:00:00.000Z")
    );
    assert_eq!(
        effects.calls(),
        [
            Call::Begin,
            Call::Find(CAMPAIGN_ID.into()),
            Call::Lock(PLACEMENT_KEY.into()),
            Call::Reload(CAMPAIGN_ID.into()),
            Call::Update(CAMPAIGN_ID.into(), BEFORE_END),
            Call::Commit,
        ]
    );
}

/// a late database clock is clamped to the scheduled campaign end
#[test]
fn database_end_time_cannot_extend_the_campaign() {
    let mut effects = FixtureEffects::new(Some(stored(None)), stored(None), Some(ENDS_AT + 1));
    let result = settle(end_admin_ad_campaign(CAMPAIGN_ID, None, &mut effects)).unwrap();
    assert_eq!(
        result.ended_early_at,
        Some("2026-09-01T07:00:00.000Z".into())
    );
    assert!(effects.calls().contains(&Call::Clock));
    assert!(
        effects
            .calls()
            .contains(&Call::Update(CAMPAIGN_ID.into(), ENDS_AT))
    );
}

/// an absent database clock preserves the source error and rolls back
#[test]
fn absent_database_clock_fails_without_updating_or_committing() {
    let mut effects = FixtureEffects::new(Some(stored(None)), stored(None), None);
    let result = settle(end_admin_ad_campaign(CAMPAIGN_ID, None, &mut effects));
    assert_eq!(
        result,
        Err(AdminAdCampaignServiceError::CouldNotEndCampaign)
    );
    assert_eq!(
        result.unwrap_err().message(),
        Some("Could not end ad campaign")
    );
    assert_eq!(effects.calls().last(), Some(&Call::Rollback));
    assert!(!effects.calls().contains(&Call::Commit));
}

/// source order remains pinned to the current transaction and lock sequence
#[test]
fn current_typescript_retains_the_same_end_campaign_order() {
    let source = include_str!("../../../server/lib/admin/adCampaigns.ts");
    let find = source
        .find("AdCampaign.findByPk(campaignId, { transaction })")
        .unwrap();
    let placement = source
        .find("AdPlacement.findByPk(campaign.placementKey")
        .unwrap();
    let reload = source
        .find("campaign.reload({ lock: transaction.LOCK.UPDATE, transaction })")
        .unwrap();
    let ended = source.find("if (!campaign.endedEarlyAt)").unwrap();
    let clock = source.find("SELECT NOW() AS \"now\"").unwrap();
    let update = source.find("await campaign.update(").unwrap();
    assert!(find < placement);
    assert!(placement < reload);
    assert!(reload < ended);
    assert!(ended < clock);
    assert!(clock < update);
}
