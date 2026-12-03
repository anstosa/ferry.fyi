use std::{
    future::Future,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::api::{
    admin_ad_campaign_routes::AdminAdCampaignObject,
    admin_ad_campaign_schedule::{AdminAdCampaignScheduleError, schedule_admin_ad_campaign},
    admin_ad_campaign_service::end_admin_ad_campaign,
};
use crate::contract::generated_ads::{AdCampaign, AdSlotId};
use crate::http::admin_typed_confirmation::AdminConfirmationJsonValue;

#[derive(Clone, Debug, PartialEq)]
enum Event {
    Begin,
    Placement(String),
    Overlap(AdminAdCampaignOverlapBind),
    Insert(Box<AdminAdCampaignInsertBind>),
    Campaign(String),
    Reload(String),
    DatabaseNow,
    Update(AdminAdCampaignEndUpdateBind),
    Commit,
}

struct FixtureTransaction {
    events: Arc<Mutex<Vec<Event>>>,
    placement: Option<StoredAdminAdCampaignPlacement>,
    campaign: Option<StoredAdminAdCampaign>,
    reloaded: Option<StoredAdminAdCampaign>,
    overlap: bool,
    database_now: Option<i64>,
    model_timestamp: i64,
}

impl AdminAdCampaignSqlTransaction for FixtureTransaction {
    type Error = &'static str;

    /// capture one placement lock with its exact prepared statement.
    async fn select_placement_for_update<'a>(
        &'a mut self,
        sql: &'static str,
        placement_key: &'a str,
    ) -> Result<Option<StoredAdminAdCampaignPlacement>, Self::Error> {
        assert_eq!(sql, ADMIN_AD_CAMPAIGN_PLACEMENT_FOR_UPDATE_SQL);
        self.events
            .lock()
            .unwrap()
            .push(Event::Placement(placement_key.to_owned()));
        Ok(self.placement.clone())
    }

    /// capture one strict overlap query and its ordered logical binds.
    async fn select_schedule_overlap(
        &mut self,
        sql: &'static str,
        bind: AdminAdCampaignOverlapBind,
    ) -> Result<bool, Self::Error> {
        assert_eq!(sql, ADMIN_AD_CAMPAIGN_OVERLAP_SQL);
        self.events.lock().unwrap().push(Event::Overlap(bind));
        Ok(self.overlap)
    }

    /// return one deterministic Sequelize model clock.
    fn sample_model_timestamp_epoch_millis(&mut self) -> i64 {
        self.model_timestamp
    }

    /// capture the immutable insert and its shared managed timestamp.
    async fn insert_campaign(
        &mut self,
        sql: &'static str,
        bind: AdminAdCampaignInsertBind,
    ) -> Result<(), Self::Error> {
        assert_eq!(sql, ADMIN_AD_CAMPAIGN_INSERT_SQL);
        self.events
            .lock()
            .unwrap()
            .push(Event::Insert(Box::new(bind)));
        Ok(())
    }

    /// capture the source's initial unlocked campaign read.
    async fn select_campaign<'a>(
        &'a mut self,
        sql: &'static str,
        campaign_id: &'a str,
    ) -> Result<Option<StoredAdminAdCampaign>, Self::Error> {
        assert_eq!(sql, ADMIN_AD_CAMPAIGN_SELECT_BY_ID_SQL);
        self.events
            .lock()
            .unwrap()
            .push(Event::Campaign(campaign_id.to_owned()));
        Ok(self.campaign.clone())
    }

    /// capture the campaign reload after the placement lock.
    async fn select_campaign_for_update<'a>(
        &'a mut self,
        sql: &'static str,
        campaign_id: &'a str,
    ) -> Result<StoredAdminAdCampaign, Self::Error> {
        assert_eq!(sql, ADMIN_AD_CAMPAIGN_RELOAD_FOR_UPDATE_SQL);
        self.events
            .lock()
            .unwrap()
            .push(Event::Reload(campaign_id.to_owned()));
        self.reloaded.clone().ok_or("missing reload fixture")
    }

    /// capture the optional transaction database clock query.
    async fn select_database_now_epoch_millis(
        &mut self,
        sql: &'static str,
    ) -> Result<Option<i64>, Self::Error> {
        assert_eq!(sql, ADMIN_AD_CAMPAIGN_DATABASE_NOW_SQL);
        self.events.lock().unwrap().push(Event::DatabaseNow);
        Ok(self.database_now)
    }

    /// capture the bounded early-end update and return its decoded ISO value.
    async fn update_campaign_end(
        &mut self,
        sql: &'static str,
        bind: AdminAdCampaignEndUpdateBind,
    ) -> Result<String, Self::Error> {
        assert_eq!(sql, ADMIN_AD_CAMPAIGN_END_UPDATE_SQL);
        self.events.lock().unwrap().push(Event::Update(bind));
        Ok("2026-12-01T12:00:00.000Z".to_owned())
    }
}

struct FixtureOwner {
    events: Arc<Mutex<Vec<Event>>>,
    transaction: Option<FixtureTransaction>,
}

impl AdminAdCampaignSqlOwner for FixtureOwner {
    type Error = &'static str;
    type Transaction = FixtureTransaction;

    /// parse only the two deterministic schedule fixture instants.
    fn normalize_schedule_instant(&self, value: &str) -> Option<NormalizedAdminAdCampaignInstant> {
        // accept exact fixture instants
        match value {
            "2026-12-03T00:00:00.000Z" => Some(NormalizedAdminAdCampaignInstant {
                epoch_millis: 1_796_256_000_000,
                iso: value.to_owned(),
            }),
            "2026-12-04T00:00:00.000Z" => Some(NormalizedAdminAdCampaignInstant {
                epoch_millis: 1_796_342_400_000,
                iso: value.to_owned(),
            }),
            _ => None,
        }
    }

    /// return one deterministic server-owned campaign identifier.
    fn new_campaign_id(&mut self) -> String {
        "22222222-2222-4222-8222-222222222222".to_owned()
    }

    /// move the configured transaction into the adapter exactly once.
    async fn begin_transaction(&mut self) -> Result<Self::Transaction, Self::Error> {
        self.events.lock().unwrap().push(Event::Begin);
        self.transaction.take().ok_or("transaction already used")
    }

    /// record commit after the transaction's last successful statement.
    async fn commit_transaction(
        &mut self,
        _transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        self.events.lock().unwrap().push(Event::Commit);
        Ok(())
    }
}

/// poll an entirely inert fixture future whose effects never yield.
fn run<F: Future>(future: F) -> F::Output {
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    let mut future = std::pin::pin!(future);
    // require immediate completion
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("inert fixture unexpectedly yielded"),
    }
}

/// build the exact configured placement snapshot used by both mutation paths.
fn placement() -> StoredAdminAdCampaignPlacement {
    StoredAdminAdCampaignPlacement {
        advertiser_name: "Advertiser".to_owned(),
        arrival_terminal_id: None,
        body: "Body".to_owned(),
        cta_label: "Learn".to_owned(),
        departure_terminal_id: Some("7".to_owned()),
        headline: "Headline".to_owned(),
        key: "homepage".to_owned(),
        slot: AdSlotId::Home,
        target_url: "https://example.test".to_owned(),
    }
}

/// build one stored campaign with the typed service's complete response projection.
fn campaign() -> StoredAdminAdCampaign {
    StoredAdminAdCampaign {
        campaign: AdCampaign {
            advertiser_name: "Advertiser".to_owned(),
            arrival_terminal_id: None,
            body: "Body".to_owned(),
            departure_terminal_id: Some("7".to_owned()),
            ended_early_at: None,
            ends_at: "2026-12-02T00:00:00.000Z".to_owned(),
            headline: "Headline".to_owned(),
            id: "11111111-1111-4111-8111-111111111111".to_owned(),
            placement_key: "homepage".to_owned(),
            report_name: "Report".to_owned(),
            slot: AdSlotId::Home,
            starts_at: "2026-12-01T00:00:00.000Z".to_owned(),
            target_url: "https://example.test".to_owned(),
        },
        ended_early_at_epoch_millis: None,
        ends_at_epoch_millis: 1_796_169_600_000,
    }
}

/// build one transaction fixture without performing database or network I/O.
fn fixture_transaction(events: Arc<Mutex<Vec<Event>>>) -> FixtureTransaction {
    FixtureTransaction {
        events,
        placement: Some(placement()),
        campaign: Some(campaign()),
        reloaded: Some(campaign()),
        overlap: false,
        database_now: Some(1_796_126_400_000),
        model_timestamp: 1_796_126_401_000,
    }
}

/// verify scheduling preserves lock, overlap, insert, and commit order with exact binds.
#[test]
fn schedule_adapter_preserves_source_statement_order_and_snapshot() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let owner = FixtureOwner {
        events: Arc::clone(&events),
        transaction: Some(fixture_transaction(Arc::clone(&events))),
    };
    let mut effects = AdminAdCampaignSqlEffects::new(owner);
    let body: AdminAdCampaignObject = vec![
        (
            "placementKey".to_owned(),
            AdminConfirmationJsonValue::String("homepage".to_owned()),
        ),
        (
            "reportName".to_owned(),
            AdminConfirmationJsonValue::String(" Report ".to_owned()),
        ),
        (
            "startsAt".to_owned(),
            AdminConfirmationJsonValue::String("2026-12-03T00:00:00.000Z".to_owned()),
        ),
        (
            "endsAt".to_owned(),
            AdminConfirmationJsonValue::String("2026-12-04T00:00:00.000Z".to_owned()),
        ),
    ];

    let result = run(schedule_admin_ad_campaign(&body, &mut effects)).unwrap();

    assert_eq!(result.report_name, "Report");
    assert_eq!(result.id, "22222222-2222-4222-8222-222222222222");
    let observed = events.lock().unwrap().clone();
    assert_eq!(
        observed
            .iter()
            .map(std::mem::discriminant)
            .collect::<Vec<_>>(),
        vec![
            std::mem::discriminant(&Event::Begin),
            std::mem::discriminant(&Event::Placement(String::new())),
            std::mem::discriminant(&Event::Overlap(AdminAdCampaignOverlapBind {
                placement_key: String::new(),
                ends_at_epoch_millis: 0,
                starts_at_epoch_millis: 0,
            })),
            std::mem::discriminant(&Event::Insert(Box::new(AdminAdCampaignInsertBind {
                // reuse the observed campaign shape
                campaign: match &observed[3] {
                    Event::Insert(bind) => bind.campaign.clone(),
                    _ => unreachable!(),
                },
                created_updated_at_epoch_millis: 0,
            }))),
            std::mem::discriminant(&Event::Commit),
        ]
    );
    // require the overlap bind event
    let Event::Overlap(overlap) = &observed[2] else {
        panic!("expected overlap event");
    };
    assert_eq!(overlap.placement_key, "homepage");
    assert_eq!(overlap.ends_at_epoch_millis, 1_796_342_400_000);
    assert_eq!(overlap.starts_at_epoch_millis, 1_796_256_000_000);
    // require the insert bind event
    let Event::Insert(insert) = &observed[3] else {
        panic!("expected insert event");
    };
    assert_eq!(insert.created_updated_at_epoch_millis, 1_796_126_401_000);
    assert_eq!(insert.campaign.cta_label, "Learn");
    assert_eq!(insert.campaign.report_name, "Report");
}

/// verify ending locks placement before reload and samples each clock at its source boundary.
#[test]
fn end_adapter_preserves_lock_order_and_managed_update_clock() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let owner = FixtureOwner {
        events: Arc::clone(&events),
        transaction: Some(fixture_transaction(Arc::clone(&events))),
    };
    let mut effects = AdminAdCampaignSqlEffects::new(owner);

    let result = run(end_admin_ad_campaign(
        "11111111-1111-4111-8111-111111111111",
        None,
        &mut effects,
    ))
    .unwrap();

    assert_eq!(
        result.ended_early_at.as_deref(),
        Some("2026-12-01T12:00:00.000Z")
    );
    let observed = events.lock().unwrap().clone();
    assert!(matches!(observed[0], Event::Begin));
    assert!(matches!(observed[1], Event::Campaign(_)));
    assert!(matches!(observed[2], Event::Placement(_)));
    assert!(matches!(observed[3], Event::Reload(_)));
    assert!(matches!(observed[4], Event::DatabaseNow));
    // require the update bind event
    let Event::Update(update) = &observed[5] else {
        panic!("expected update event");
    };
    assert_eq!(update.ended_early_at_epoch_millis, 1_796_126_400_000);
    assert_eq!(update.updated_at_epoch_millis, 1_796_126_401_000);
    assert!(matches!(observed[6], Event::Commit));
}

/// verify overlap rejection drops the uncommitted transaction before ID generation and insert.
#[test]
fn overlap_rejection_stops_before_insert_and_commit() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let mut transaction = fixture_transaction(Arc::clone(&events));
    transaction.overlap = true;
    let owner = FixtureOwner {
        events: Arc::clone(&events),
        transaction: Some(transaction),
    };
    let mut effects = AdminAdCampaignSqlEffects::new(owner);
    let body: AdminAdCampaignObject = vec![
        (
            "placementKey".to_owned(),
            AdminConfirmationJsonValue::String("homepage".to_owned()),
        ),
        (
            "reportName".to_owned(),
            AdminConfirmationJsonValue::String("Report".to_owned()),
        ),
        (
            "startsAt".to_owned(),
            AdminConfirmationJsonValue::String("2026-12-03T00:00:00.000Z".to_owned()),
        ),
        (
            "endsAt".to_owned(),
            AdminConfirmationJsonValue::String("2026-12-04T00:00:00.000Z".to_owned()),
        ),
    ];

    let error = run(schedule_admin_ad_campaign(&body, &mut effects)).unwrap_err();

    assert_eq!(error, AdminAdCampaignScheduleError::ScheduleOverlap);
    assert_eq!(
        events.lock().unwrap().as_slice(),
        &[
            Event::Begin,
            Event::Placement("homepage".to_owned()),
            Event::Overlap(AdminAdCampaignOverlapBind {
                placement_key: "homepage".to_owned(),
                ends_at_epoch_millis: 1_796_342_400_000,
                starts_at_epoch_millis: 1_796_256_000_000,
            }),
        ]
    );
}

/// emit the complete prepared inventory and logical bind order for the closed oracle checker.
#[test]
fn candidate_sql_inventory() {
    let rows = [
        (
            "placement_schedule",
            ADMIN_AD_CAMPAIGN_PLACEMENT_FOR_UPDATE_SQL,
            r#"["TEXT:homepage"]"#,
        ),
        (
            "overlap",
            ADMIN_AD_CAMPAIGN_OVERLAP_SQL,
            r#"["TEXT:homepage","DATE:2026-12-04T00:00:00.000Z","DATE:2026-12-03T00:00:00.000Z"]"#,
        ),
        (
            "insert",
            ADMIN_AD_CAMPAIGN_INSERT_SQL,
            r#"["TEXT:Advertiser",null,"TEXT:Body","TEXT:Learn","TEXT:7","DATE:2026-12-04T00:00:00.000Z","TEXT:Headline","UUID:22222222-2222-4222-8222-222222222222","TEXT:homepage","TEXT:Report","TEXT:home","DATE:2026-12-03T00:00:00.000Z","TEXT:https://example.test","MODEL_NOW","MODEL_NOW"]"#,
        ),
        (
            "campaign_find",
            ADMIN_AD_CAMPAIGN_SELECT_BY_ID_SQL,
            r#"["UUID:11111111-1111-4111-8111-111111111111"]"#,
        ),
        (
            "placement_end",
            ADMIN_AD_CAMPAIGN_PLACEMENT_FOR_UPDATE_SQL,
            r#"["TEXT:homepage"]"#,
        ),
        (
            "campaign_reload",
            ADMIN_AD_CAMPAIGN_RELOAD_FOR_UPDATE_SQL,
            r#"["UUID:11111111-1111-4111-8111-111111111111"]"#,
        ),
        ("database_now", ADMIN_AD_CAMPAIGN_DATABASE_NOW_SQL, "[]"),
        (
            "campaign_update",
            ADMIN_AD_CAMPAIGN_END_UPDATE_SQL,
            r#"["DATE:2026-12-01T12:00:00.000Z","MODEL_NOW","UUID:11111111-1111-4111-8111-111111111111"]"#,
        ),
    ];
    // retain source statement order in the machine-readable proof protocol
    for (label, sql, binds) in rows {
        println!("ADMIN_AD_CAMPAIGN_CANDIDATE_SQL\t{label}\t{sql:?}\t{binds}");
    }
}
