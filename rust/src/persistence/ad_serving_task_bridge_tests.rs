use super::*;
use crate::contract::generated_ads::{AdSlotId, ParsedAdPlacementKey};
use crate::persistence::ad_exposure_issue::{
    AD_EXPOSURE_CAMPAIGN_SELECT_SQL, AD_EXPOSURE_INSERT_SQL, AD_EXPOSURE_PLACEMENT_SELECT_SQL,
    AD_EXPOSURE_SITE_CONTROL_SELECT_SQL, AD_SITE_CONTROL_KEY, AdExposureInsertBind,
    AdExposurePlacementDefaults, issue_ad_exposure, serving_decision,
};
use crate::persistence::ad_serving_sql::{
    AdPlacementCreateBind, AdServingFindKind, AdSiteControlCreateBind, CREATE_AD_SITE_CONTROL_SQL,
    CREATE_PLACEMENT_SQL,
};
use crate::persistence::keyed_find_or_create::KeyedReadScope;
use std::collections::VecDeque;
use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

const PLACEMENT_KEY: &str = "schedule--3--7";
const CAMPAIGN_ID: &str = "00000000-0000-4000-8000-000000000007";
const NOW: i64 = 1_785_913_140_000;
const MODEL_NOW: i64 = 1_785_913_140_123;

type Task = Pin<Box<dyn Future<Output = ()> + Send>>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Branch {
    Placement,
    SiteControl,
    Campaign,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct SqlRecord {
    label: &'static str,
    sql: &'static str,
    binds: String,
}

#[derive(Default)]
struct State {
    tasks: VecDeque<Task>,
    events: Vec<String>,
    sql: Vec<SqlRecord>,
    insert: Option<AdExposureInsertBind>,
    invalid_placement: bool,
    failing_branch: Option<Branch>,
}

#[derive(Clone)]
struct Driver {
    branch: Branch,
    state: Arc<Mutex<State>>,
}

impl Driver {
    /// Record one branch event without holding state across a future.
    fn event(&self, value: &str) {
        self.state
            .lock()
            .expect("state poisoned")
            .events
            .push(format!("{:?}:{value}", self.branch));
    }

    /// Return the configured physical failure for only this branch.
    fn result<T>(&self, value: T) -> Result<T, &'static str> {
        // fail only the selected independently owned driver
        if self.state.lock().expect("state poisoned").failing_branch == Some(self.branch) {
            Err(match self.branch {
                Branch::Placement => "placement",
                Branch::SiteControl => "site-control",
                Branch::Campaign => "campaign",
            })
        } else {
            Ok(value)
        }
    }

    /// Append one complete prepared SQL request.
    fn sql(&self, label: &'static str, sql: &'static str, binds: String) {
        self.state
            .lock()
            .expect("state poisoned")
            .sql
            .push(SqlRecord { label, sql, binds });
    }
}

impl AdServingSqlTransport for Driver {
    type Error = &'static str;
    type Transaction = Branch;

    /// Start only the branch represented by this driver instance.
    fn begin(
        &mut self,
        kind: AdServingFindKind,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let expected = match kind {
            AdServingFindKind::Placement => Branch::Placement,
            AdServingFindKind::SiteControl => Branch::SiteControl,
        };
        assert_eq!(self.branch, expected);
        self.event("begin");
        ready(Ok(self.branch))
    }

    /// Capture the actual placement select and its primary-key bind.
    fn select_placement<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<AdExposurePlacement>, Self::Error>> + Send + 'a {
        assert_eq!(self.branch, Branch::Placement);
        assert!(matches!(scope, KeyedReadScope::Inside(Branch::Placement)));
        self.sql("placement-select", sql, json_array(&[key]));
        self.event("select");
        ready(self.result(Some(AdExposurePlacement { enabled: true })))
    }

    /// Capture the actual singleton select and its fixed key.
    fn select_site_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<AdExposureSiteControl>, Self::Error>> + Send + 'a {
        assert_eq!(self.branch, Branch::SiteControl);
        assert!(matches!(scope, KeyedReadScope::Inside(Branch::SiteControl)));
        self.sql("site-select", sql, json_array(&[key]));
        self.event("select");
        ready(self.result(Some(AdExposureSiteControl { ads_enabled: true })))
    }

    /// Mark any unexpected create-only clock sampling.
    fn sample_model_timestamp(&mut self) -> i64 {
        self.event("model-clock");
        MODEL_NOW
    }

    /// Preserve the complete placement create contract for absent-row coverage.
    fn create_placement<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdPlacementCreateBind<'a>,
    ) -> impl Future<Output = Result<Option<AdExposurePlacement>, Self::Error>> + Send + 'a {
        assert_eq!(*tx, Branch::Placement);
        assert_eq!(sql, CREATE_PLACEMENT_SQL);
        assert_eq!(bind.cta_label, "");
        self.event("create");
        ready(Ok(Some(AdExposurePlacement { enabled: false })))
    }

    /// Preserve the complete singleton create contract for absent-row coverage.
    fn create_site_control<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<AdExposureSiteControl>, Self::Error>> + Send + 'a {
        assert_eq!(*tx, Branch::SiteControl);
        assert_eq!(sql, CREATE_AD_SITE_CONTROL_SQL);
        assert_eq!(bind.crawler_policy_json, "{}");
        self.event("create");
        ready(Ok(Some(AdExposureSiteControl { ads_enabled: false })))
    }

    /// Retire the exact independently owned transaction.
    fn commit(
        &mut self,
        tx: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(self.branch, tx);
        self.event("commit");
        ready(Ok(()))
    }

    /// Capture all four actual scheduled-campaign operands.
    fn select_campaign(
        &mut self,
        request: AdExposureCampaignRead,
    ) -> impl Future<Output = Result<Option<AdExposureCampaign>, Self::Error>> + Send {
        assert_eq!(self.branch, Branch::Campaign);
        self.sql(
            "campaign",
            request.sql,
            format!(
                "[{},{},{},{}]",
                request.ended_early_after_millis,
                request.ends_after_millis,
                json_string(&request.placement_key),
                request.starts_at_or_before_millis
            ),
        );
        self.event("select");
        ready(self.result(Some(campaign())))
    }
}

#[derive(Clone)]
struct InsertDriver(Arc<Mutex<State>>);

impl AdExposureInsertTransport for InsertDriver {
    type Error = &'static str;

    /// Capture the actual insert statement and every model field.
    fn insert(
        &mut self,
        sql: &'static str,
        bind: AdExposureInsertBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        assert_eq!(sql, AD_EXPOSURE_INSERT_SQL);
        let binds = insert_binds(&bind);
        let mut state = self.0.lock().expect("state poisoned");
        state.events.push("Insert:insert".into());
        state.sql.push(SqlRecord {
            label: "exposure",
            sql,
            binds,
        });
        state.insert = Some(bind);
        ready(Ok(()))
    }
}

struct Runtime {
    state: Arc<Mutex<State>>,
}

impl Runtime {
    /// Build one closed runtime and its external evidence handle.
    fn new() -> (Self, Arc<Mutex<State>>) {
        let state = Arc::new(Mutex::new(State::default()));
        (
            Self {
                state: Arc::clone(&state),
            },
            state,
        )
    }

    /// Construct a fresh driver proving per-branch physical ownership.
    fn driver(&self, branch: Branch) -> Driver {
        Driver {
            branch,
            state: Arc::clone(&self.state),
        }
    }
}

impl AdServingTaskRuntime for Runtime {
    type Error = &'static str;
    type Placement = Driver;
    type SiteControl = Driver;
    type Campaign = Driver;
    type Insert = InsertDriver;

    /// Return the fixed actual-source observation instant.
    fn sample_default_now_millis(&mut self) -> i64 {
        NOW
    }

    /// Leave measurement enabled as the source default.
    fn measurement_enabled_value(&mut self) -> Option<String> {
        None
    }

    /// Return the canonical fixture key unless rejection is selected.
    fn parse_placement_key(&mut self, value: &str) -> Option<ParsedAdPlacementKey> {
        assert_eq!(value, PLACEMENT_KEY);
        // reject only when the fixture explicitly selects local parsing failure
        if self.state.lock().expect("state poisoned").invalid_placement {
            None
        } else {
            Some(ParsedAdPlacementKey {
                arrival_terminal_id: Some("7".into()),
                departure_terminal_id: Some("3".into()),
                slot: AdSlotId::Schedule,
            })
        }
    }

    /// Supply a new placement driver after admission.
    fn placement_transport(&mut self) -> Self::Placement {
        self.driver(Branch::Placement)
    }

    /// Supply a new singleton driver after admission.
    fn site_control_transport(&mut self) -> Self::SiteControl {
        self.driver(Branch::SiteControl)
    }

    /// Supply a new campaign driver after admission.
    fn campaign_transport(&mut self) -> Self::Campaign {
        self.driver(Branch::Campaign)
    }

    /// Return deterministic native random bytes.
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Self::Error> {
        Ok(std::array::from_fn(|index| index as u8))
    }

    /// Return the deterministic native digest fixture.
    fn sha256(&mut self, _: &str) -> Result<[u8; 32], Self::Error> {
        Ok([0xab; 32])
    }

    /// Return the observed Pacific bucket.
    fn pacific_bucket(
        &mut self,
        now_millis: i64,
    ) -> Result<Option<AdExposurePacificBucket>, Self::Error> {
        assert_eq!(now_millis, NOW);
        Ok(Some(AdExposurePacificBucket {
            business_date: "2026-08-04".into(),
            business_hour: 23,
        }))
    }

    /// Return the observed managed model timestamp.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        MODEL_NOW
    }

    /// Supply a fresh independently owned insert driver.
    fn insert_transport(&mut self) -> Self::Insert {
        InsertDriver(Arc::clone(&self.state))
    }

    /// Retain the admitted future after every observer is dropped.
    fn spawn(&mut self, task: impl Future<Output = ()> + Send + 'static) {
        self.state
            .lock()
            .expect("state poisoned")
            .tasks
            .push_back(Box::pin(task));
    }
}

/// Construct the canonical placement request used by the actual source.
fn placement_read() -> AdExposurePlacementRead {
    AdExposurePlacementRead {
        select_sql: AD_EXPOSURE_PLACEMENT_SELECT_SQL,
        defaults: AdExposurePlacementDefaults {
            advertiser_name: String::new(),
            arrival_terminal_id: Some("7".into()),
            body: String::new(),
            departure_terminal_id: Some("3".into()),
            enabled: false,
            headline: String::new(),
            key: PLACEMENT_KEY.into(),
            slot: AdSlotId::Schedule,
            target_url: String::new(),
        },
    }
}

/// Construct the canonical singleton request used by the actual source.
fn site_read() -> AdExposureSiteControlRead {
    AdExposureSiteControlRead {
        select_sql: AD_EXPOSURE_SITE_CONTROL_SELECT_SQL,
        key: AD_SITE_CONTROL_KEY,
        ads_enabled: false,
        crawler_policy_empty: true,
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: true,
        maintenance_enabled: false,
        maintenance_message: "",
    }
}

/// Construct the canonical campaign request with one repeated clock sample.
fn campaign_read() -> AdExposureCampaignRead {
    AdExposureCampaignRead {
        sql: AD_EXPOSURE_CAMPAIGN_SELECT_SQL,
        ended_early_after_millis: NOW,
        ends_after_millis: NOW,
        placement_key: PLACEMENT_KEY.into(),
        starts_at_or_before_millis: NOW,
    }
}

/// Construct the complete actual-source campaign projection.
fn campaign() -> AdExposureCampaign {
    AdExposureCampaign {
        advertiser_name: "Island Coffee".into(),
        body: "Coffee near the dock.".into(),
        headline: "Fuel up".into(),
        id: CAMPAIGN_ID.into(),
        placement_key: PLACEMENT_KEY.into(),
        target_url: "https://example.invalid/menu".into(),
    }
}

/// Escape one fixture string as a JSON string without another dependency.
fn json_string(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    // escape every JSON-significant fixture byte
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value => output.push(value),
        }
    }
    output.push('"');
    output
}

/// Encode one all-string JSON bind vector.
fn json_array(values: &[&str]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| json_string(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// Encode every actual exposure insert bind in source field order.
fn insert_binds(bind: &AdExposureInsertBind) -> String {
    format!(
        "[{},{},{},false,{},false,{}, {},false,{},false,{},{}]",
        json_string(&bind.business_date),
        bind.business_hour,
        bind.campaign_id
            .as_deref()
            .map(json_string)
            .unwrap_or_else(|| "null".into()),
        bind.expires_at_millis,
        json_string(&bind.placement_key),
        bind.servable,
        json_string(&bind.token_hash),
        bind.created_updated_at_millis,
        bind.created_updated_at_millis
    )
    .replace(" true", "true")
    .replace(" false", "false")
}

/// Poll one fixture future that is already published.
fn ready_output<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future suspended"),
    }
}

/// Poll one retained task outside the shared state lock.
fn drive_task(state: &Arc<Mutex<State>>, index: usize) {
    let mut task = state
        .lock()
        .expect("state poisoned")
        .tasks
        .remove(index)
        .expect("retained task");
    assert!(matches!(
        task.as_mut().poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(())
    ));
}

/// Drive all retained fixture tasks to their terminal publications.
fn drive_all(state: &Arc<Mutex<State>>) {
    // pop each owner-retained task only after its predecessor is terminal
    while !state.lock().expect("state poisoned").tasks.is_empty() {
        drive_task(state, 0);
    }
}

/// Interleave an observed source future with the retained task queue.
fn drive<F: Future>(future: F, state: &Arc<Mutex<State>>) -> F::Output {
    let mut future = std::pin::pin!(future);
    // alternate observer polling with one independently retained task
    loop {
        if let Poll::Ready(output) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return output;
        }
        drive_task(state, 0);
    }
}

#[test]
fn composed_issue_uses_all_actual_sql_and_settles_insert() {
    let (runtime, state) = Runtime::new();
    let mut bridge = AdServingTaskBridge::new(runtime);
    let exposure =
        drive(issue_ad_exposure(&mut bridge, PLACEMENT_KEY), &state).expect("complete exposure");
    assert_eq!(
        exposure.creative.expect("servable creative").campaign_id,
        CAMPAIGN_ID
    );
    assert_eq!(
        state
            .lock()
            .expect("state poisoned")
            .insert
            .as_ref()
            .expect("settled insert")
            .created_updated_at_millis,
        MODEL_NOW
    );
    let state = state.lock().expect("state poisoned");
    assert_eq!(state.sql.len(), 4);
    // emit the complete prepared requests for the actual-source oracle comparison
    for record in &state.sql {
        println!(
            "AD_SERVING_TASK_BRIDGE_SQL\t{}\t{}\t{}",
            record.label, record.sql, record.binds
        );
    }
}

#[test]
fn first_source_rejection_returns_while_survivors_reach_terminals() {
    let (runtime, state) = Runtime::new();
    state.lock().expect("state poisoned").failing_branch = Some(Branch::SiteControl);
    let mut bridge = AdServingTaskBridge::new(runtime);
    let error = {
        let mut serving = std::pin::pin!(serving_decision(&mut bridge, PLACEMENT_KEY, NOW));
        assert!(matches!(
            serving
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Pending
        ));
        drive_task(&state, 1);
        match serving
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            Poll::Ready(Err(error)) => error,
            _ => panic!("first source rejection not observed"),
        }
    };
    assert!(matches!(
        error,
        AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::SiteControl,
            source: AdServingTaskBridgeError::ServingSql(_)
        }
    ));
    assert_eq!(state.lock().expect("state poisoned").tasks.len(), 2);
    drive_all(&state);
    let events = &state.lock().expect("state poisoned").events;
    assert!(events.contains(&"Placement:commit".into()));
    assert!(events.contains(&"Campaign:select".into()));
}

#[test]
fn local_invalid_placement_is_first_and_later_branches_still_settle() {
    let (runtime, state) = Runtime::new();
    state.lock().expect("state poisoned").invalid_placement = true;
    let mut bridge = AdServingTaskBridge::new(runtime);
    let result = ready_output(serving_decision(&mut bridge, PLACEMENT_KEY, NOW));
    assert!(matches!(
        result,
        Err(AdExposureIssueError::InvalidPlacement)
    ));
    assert_eq!(state.lock().expect("state poisoned").tasks.len(), 2);
    drive_all(&state);
    let events = &state.lock().expect("state poisoned").events;
    assert!(events.contains(&"SiteControl:commit".into()));
    assert!(events.contains(&"Campaign:select".into()));
}

#[test]
fn read_sequence_follows_publication_and_dropped_insert_observer_cannot_cancel() {
    let (runtime, state) = Runtime::new();
    let mut bridge = AdServingTaskBridge::new(runtime);
    let placement = bridge.start_placement(Ok(placement_read()));
    let site = bridge.start_site_control(site_read());
    let campaign = bridge.start_campaign(campaign_read());
    drive_task(&state, 2);
    drive_task(&state, 0);
    drive_task(&state, 0);
    assert_eq!(ready_output(campaign.settle()).completion_sequence, 1);
    assert_eq!(ready_output(placement.settle()).completion_sequence, 2);
    assert_eq!(ready_output(site.settle()).completion_sequence, 3);

    let insert = bridge.start_exposure_insert(
        AD_EXPOSURE_INSERT_SQL,
        AdExposureInsertBind {
            business_date: "2026-08-04".into(),
            business_hour: 23,
            campaign_id: Some(CAMPAIGN_ID.into()),
            click_claimed: false,
            expires_at_millis: NOW + 7_200_000,
            opportunity_claimed: false,
            placement_key: PLACEMENT_KEY.into(),
            servable: true,
            served_claimed: false,
            token_hash: "ab".repeat(32),
            viewable_claimed: false,
            created_updated_at_millis: MODEL_NOW,
        },
    );
    drop(insert);
    drive_all(&state);
    assert!(state.lock().expect("state poisoned").insert.is_some());
}
