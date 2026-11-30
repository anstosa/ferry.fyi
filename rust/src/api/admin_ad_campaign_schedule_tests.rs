//! direct schedule-campaign service tests with inert transaction ports

#![forbid(unsafe_code)]

#[path = "../contract/generated_ads.rs"]
pub mod generated_ads;

pub mod admin_ad_campaign_routes {
    #[derive(PartialEq)]
    pub enum AdminConfirmationJsonValue {
        Null,
        Bool(bool),
        Number(f64),
        String(String),
        Array(Vec<AdminConfirmationJsonValue>),
        Object(Vec<(String, AdminConfirmationJsonValue)>),
    }

    pub type AdminAdCampaignObject = Vec<(String, AdminConfirmationJsonValue)>;
}

pub mod contract {
    pub use crate::generated_ads;
}

pub mod http {
    pub mod admin_typed_confirmation {
        pub use crate::admin_ad_campaign_routes::AdminConfirmationJsonValue;
    }
}

#[path = "admin_ad_campaign_schedule.rs"]
pub mod admin_ad_campaign_schedule;

use admin_ad_campaign_routes::AdminConfirmationJsonValue;
use admin_ad_campaign_schedule::{
    ADMIN_AD_CAMPAIGN_OVERLAP_SQL, AdminAdCampaignScheduleEffects, AdminAdCampaignScheduleError,
    AdminAdCampaignScheduleTransaction, NewStoredAdminAdCampaign, NormalizedAdminAdCampaignInstant,
    StoredAdminAdCampaignPlacement, schedule_admin_ad_campaign,
};
use generated_ads::AdSlotId;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000001";
const PLACEMENT_KEY: &str = "schedule--3--7";
const STARTS_AT: i64 = 1_775_000_000_000;
const ENDS_AT: i64 = 1_777_592_000_000;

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

/// build one exact schedule request after confirmation removal
fn body(report_name: &str) -> Vec<(String, AdminConfirmationJsonValue)> {
    vec![
        (
            "placementKey".into(),
            AdminConfirmationJsonValue::String(PLACEMENT_KEY.into()),
        ),
        (
            "reportName".into(),
            AdminConfirmationJsonValue::String(report_name.into()),
        ),
        (
            "startsAt".into(),
            AdminConfirmationJsonValue::String("start".into()),
        ),
        (
            "endsAt".into(),
            AdminConfirmationJsonValue::String("end".into()),
        ),
    ]
}

/// build one complete placement snapshot
fn placement() -> StoredAdminAdCampaignPlacement {
    StoredAdminAdCampaignPlacement {
        advertiser_name: "Island Coffee".into(),
        arrival_terminal_id: Some("7".into()),
        body: "Open early".into(),
        cta_label: "Visit the cafe".into(),
        departure_terminal_id: Some("3".into()),
        headline: "Coffee near the terminal".into(),
        key: PLACEMENT_KEY.into(),
        slot: AdSlotId::Schedule,
        target_url: "https://example.invalid/menu".into(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Date(String),
    Begin,
    Placement(String),
    Overlap(String, i64, i64),
    Identifier,
    Insert(String),
    Commit,
    Rollback,
}

struct FixtureTransaction {
    calls: Arc<Mutex<Vec<Call>>>,
    committed: bool,
    insert_error: bool,
    overlap: Result<bool, &'static str>,
    placement: Result<Option<StoredAdminAdCampaignPlacement>, &'static str>,
    stored: Arc<Mutex<Option<NewStoredAdminAdCampaign>>>,
}

impl Drop for FixtureTransaction {
    /// record rollback for every noncommitted transaction
    fn drop(&mut self) {
        // only incomplete transactions roll back
        if !self.committed {
            self.calls.lock().unwrap().push(Call::Rollback);
        }
    }
}

impl AdminAdCampaignScheduleTransaction for FixtureTransaction {
    type Error = &'static str;

    /// return the configured locked placement
    fn find_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaignPlacement>, Self::Error>> + Send + 'effect
    {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Placement(placement_key.into()));
        ready(self.placement.clone())
    }

    /// capture the exact strict-overlap bounds
    fn has_schedule_overlap<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
        starts_at_epoch_millis: i64,
        ends_at_epoch_millis: i64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        self.calls.lock().unwrap().push(Call::Overlap(
            placement_key.into(),
            starts_at_epoch_millis,
            ends_at_epoch_millis,
        ));
        ready(self.overlap)
    }

    /// retain the complete immutable insert projection
    fn insert_campaign(
        &mut self,
        campaign: NewStoredAdminAdCampaign,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.calls
            .lock()
            .unwrap()
            .push(Call::Insert(campaign.id.clone()));
        *self.stored.lock().unwrap() = Some(campaign);
        ready(if self.insert_error {
            Err("private insert detail")
        } else {
            Ok(())
        })
    }
}

struct FixtureEffects {
    calls: Arc<Mutex<Vec<Call>>>,
    dates_valid: bool,
    stored: Arc<Mutex<Option<NewStoredAdminAdCampaign>>>,
    transaction: Option<FixtureTransaction>,
}

impl FixtureEffects {
    /// configure one successful schedule transaction
    fn new() -> Self {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let stored = Arc::new(Mutex::new(None));
        Self {
            transaction: Some(FixtureTransaction {
                calls: Arc::clone(&calls),
                committed: false,
                insert_error: false,
                overlap: Ok(false),
                placement: Ok(Some(placement())),
                stored: Arc::clone(&stored),
            }),
            calls,
            dates_valid: true,
            stored,
        }
    }

    /// snapshot the exact completed call order
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

impl AdminAdCampaignScheduleEffects for FixtureEffects {
    type Error = &'static str;
    type Transaction = FixtureTransaction;

    /// model the eventual JavaScript-compatible date adapter
    fn normalize_schedule_instant(&self, value: &str) -> Option<NormalizedAdminAdCampaignInstant> {
        self.calls.lock().unwrap().push(Call::Date(value.into()));
        // reject configured invalid dates without beginning a transaction
        if !self.dates_valid {
            return None;
        }
        match value {
            "start" => Some(NormalizedAdminAdCampaignInstant {
                epoch_millis: STARTS_AT,
                iso: "2026-03-31T23:33:20.000Z".into(),
            }),
            "end" => Some(NormalizedAdminAdCampaignInstant {
                epoch_millis: ENDS_AT,
                iso: "2026-04-30T23:33:20.000Z".into(),
            }),
            _ => None,
        }
    }

    /// move the sole inert transaction into service custody
    fn begin_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.calls.lock().unwrap().push(Call::Begin);
        ready(Ok(self.transaction.take().expect("one transaction")))
    }

    /// return one stable non-secret UUID fixture
    fn new_campaign_id(&mut self) -> String {
        self.calls.lock().unwrap().push(Call::Identifier);
        CAMPAIGN_ID.into()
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

/// nonstring placement rejection performs no date or transaction effects
#[test]
fn invalid_placement_stops_before_date_normalization() {
    let mut request = body("Sponsor");
    request[0].1 = AdminConfirmationJsonValue::Bool(true);
    let mut effects = FixtureEffects::new();
    let result = settle(schedule_admin_ad_campaign(&request, &mut effects));
    assert_eq!(result, Err(AdminAdCampaignScheduleError::InvalidAdCampaign));
    assert!(effects.calls().is_empty());
}

/// source-eager date normalization runs before aggregate report-name validation
#[test]
fn invalid_report_name_still_normalizes_both_dates() {
    let mut effects = FixtureEffects::new();
    let result = settle(schedule_admin_ad_campaign(&body("   "), &mut effects));
    assert_eq!(result, Err(AdminAdCampaignScheduleError::InvalidAdCampaign));
    assert_eq!(
        effects.calls(),
        [Call::Date("start".into()), Call::Date("end".into())]
    );
}

/// invalid and nonpositive intervals fail after both source-ordered date reads
#[test]
fn invalid_dates_and_reversed_intervals_stop_before_transaction_work() {
    let mut invalid_effects = FixtureEffects::new();
    invalid_effects.dates_valid = false;
    let invalid = settle(schedule_admin_ad_campaign(
        &body("Sponsor"),
        &mut invalid_effects,
    ));
    assert_eq!(
        invalid,
        Err(AdminAdCampaignScheduleError::InvalidAdCampaign)
    );
    assert_eq!(
        invalid_effects.calls(),
        [Call::Date("start".into()), Call::Date("end".into())]
    );

    let mut reversed_body = body("Sponsor");
    reversed_body[2].1 = AdminConfirmationJsonValue::String("end".into());
    reversed_body[3].1 = AdminConfirmationJsonValue::String("start".into());
    let mut reversed_effects = FixtureEffects::new();
    let reversed = settle(schedule_admin_ad_campaign(
        &reversed_body,
        &mut reversed_effects,
    ));
    assert_eq!(
        reversed,
        Err(AdminAdCampaignScheduleError::InvalidAdCampaign)
    );
    assert!(!reversed_effects.calls().contains(&Call::Begin));
}

/// JavaScript trim characters and UTF-16 limits are applied before transaction work
#[test]
fn report_name_uses_ecmascript_trim_and_utf16_length() {
    let mut effects = FixtureEffects::new();
    let accepted = settle(schedule_admin_ad_campaign(
        &body("\u{FEFF} September sponsor \u{3000}"),
        &mut effects,
    ))
    .unwrap();
    assert_eq!(accepted.report_name, "September sponsor");

    let mut effects = FixtureEffects::new();
    let over_limit = "😀".repeat(81);
    let result = settle(schedule_admin_ad_campaign(&body(&over_limit), &mut effects));
    assert_eq!(result, Err(AdminAdCampaignScheduleError::InvalidAdCampaign));
    assert_eq!(effects.calls().len(), 2);
}

/// incomplete placement configuration rolls back before overlap lookup
#[test]
fn incomplete_placement_cannot_be_scheduled() {
    let mut effects = FixtureEffects::new();
    effects
        .transaction
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .as_mut()
        .unwrap()
        .target_url = "http://example.invalid/menu".into();
    let result = settle(schedule_admin_ad_campaign(&body("Sponsor"), &mut effects));
    assert_eq!(
        result,
        Err(AdminAdCampaignScheduleError::PlacementNotConfigured)
    );
    assert_eq!(effects.calls().last(), Some(&Call::Rollback));
    assert!(
        !effects
            .calls()
            .iter()
            .any(|call| matches!(call, Call::Overlap(..)))
    );
}

/// strict overlap rejects before identifier generation and insertion
#[test]
fn overlap_has_the_exact_query_bounds_and_no_write() {
    let mut effects = FixtureEffects::new();
    effects.transaction.as_mut().unwrap().overlap = Ok(true);
    let result = settle(schedule_admin_ad_campaign(&body("Sponsor"), &mut effects));
    assert_eq!(result, Err(AdminAdCampaignScheduleError::ScheduleOverlap));
    assert!(
        effects
            .calls()
            .contains(&Call::Overlap(PLACEMENT_KEY.into(), STARTS_AT, ENDS_AT))
    );
    assert!(!effects.calls().contains(&Call::Identifier));
    assert_eq!(effects.calls().last(), Some(&Call::Rollback));
}

/// successful scheduling snapshots every immutable placement field once
#[test]
fn successful_schedule_inserts_the_complete_placement_snapshot() {
    let mut effects = FixtureEffects::new();
    let campaign = settle(schedule_admin_ad_campaign(
        &body(" September sponsor "),
        &mut effects,
    ))
    .unwrap();
    assert_eq!(campaign.id, CAMPAIGN_ID);
    assert_eq!(campaign.report_name, "September sponsor");
    assert_eq!(campaign.ended_early_at, None);
    let inserted = effects.stored.lock().unwrap().clone().unwrap();
    assert_eq!(inserted.cta_label, "Visit the cafe");
    assert_eq!(inserted.placement_key, PLACEMENT_KEY);
    assert_eq!(inserted.starts_at.epoch_millis, STARTS_AT);
    assert_eq!(inserted.ends_at.epoch_millis, ENDS_AT);
    assert_eq!(
        effects.calls(),
        [
            Call::Date("start".into()),
            Call::Date("end".into()),
            Call::Begin,
            Call::Placement(PLACEMENT_KEY.into()),
            Call::Overlap(PLACEMENT_KEY.into(), STARTS_AT, ENDS_AT),
            Call::Identifier,
            Call::Insert(CAMPAIGN_ID.into()),
            Call::Commit,
        ]
    );
}

/// insert failures remain opaque and roll back the transaction
#[test]
fn insert_failure_is_not_reclassified_or_committed() {
    let mut effects = FixtureEffects::new();
    effects.transaction.as_mut().unwrap().insert_error = true;
    let result = settle(schedule_admin_ad_campaign(&body("Sponsor"), &mut effects));
    assert_eq!(
        result,
        Err(AdminAdCampaignScheduleError::Effect(
            "private insert detail"
        ))
    );
    assert_eq!(result.unwrap_err().message(), None);
    assert_eq!(effects.calls().last(), Some(&Call::Rollback));
    assert!(!effects.calls().contains(&Call::Commit));
}

/// SQL and source order remain pinned to the current TypeScript service
#[test]
fn current_typescript_retains_schedule_lock_and_overlap_order() {
    let source = include_str!("../../../server/lib/admin/adCampaigns.ts");
    let placement = source
        .find("AdPlacement.findByPk(value.placementKey")
        .unwrap();
    let overlap = source.find("SELECT \"id\" FROM \"AdCampaigns\"").unwrap();
    let identifier = source.find("id: randomUUID()").unwrap();
    let insert = source
        .find("const campaign = await AdCampaign.create(")
        .unwrap();
    assert!(placement < overlap);
    assert!(overlap < insert);
    assert!(insert < identifier);
    // compare the two overlap boundaries without depending on indentation
    for fragment in [
        "\"startsAt\" < :endsAt",
        "LEAST(\"endsAt\", COALESCE(\"endedEarlyAt\", \"endsAt\")) > :startsAt",
    ] {
        assert!(ADMIN_AD_CAMPAIGN_OVERLAP_SQL.contains(fragment));
        assert!(source.contains(fragment));
    }
}
