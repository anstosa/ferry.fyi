use super::*;
use crate::contract::generated_ads::AdSlotId;
use crate::persistence::ad_exposure_issue::AdExposurePlacementDefaults;
use std::{
    future::ready,
    task::{Context, Poll, Waker},
};
const PLACEMENT: &str = "schedule--3--7";

/// poll only the closed fixture transport.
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

/// Construct exactly the parsed source defaults.
fn placement() -> AdExposurePlacementRead {
    AdExposurePlacementRead {
        select_sql: AD_EXPOSURE_PLACEMENT_SELECT_SQL,
        defaults: AdExposurePlacementDefaults {
            advertiser_name: String::new(),
            arrival_terminal_id: Some("7".into()),
            body: String::new(),
            departure_terminal_id: Some("3".into()),
            enabled: false,
            headline: String::new(),
            key: PLACEMENT.into(),
            slot: AdSlotId::Schedule,
            target_url: String::new(),
        },
    }
}

/// Construct the ad-specific empty crawler policy singleton.
fn site() -> AdExposureSiteControlRead {
    AdExposureSiteControlRead {
        select_sql: AD_EXPOSURE_SITE_CONTROL_SELECT_SQL,
        key: "public",
        ads_enabled: false,
        crawler_policy_empty: true,
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: true,
        maintenance_enabled: false,
        maintenance_message: "",
    }
}

#[derive(Default)]
struct Driver {
    trace: Vec<&'static str>,
    existing: bool,
    conflict: bool,
    missing: bool,
    create_failure: bool,
    commit_failure: bool,
    placement_values: Option<(AdExposurePlacementRead, i64)>,
    site_values: Option<AdSiteControlCreateBind>,
}
impl AdServingSqlTransport for Driver {
    type Error = &'static str;
    type Transaction = AdServingFindKind;
    // begin independently for either branch
    fn begin(
        &mut self,
        kind: AdServingFindKind,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.trace.push("begin");
        ready(Ok(kind))
    }
    // record exact initial and conflict scopes
    fn select_placement<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<AdExposurePlacement>, Self::Error>> + Send {
        assert_eq!(sql, AD_EXPOSURE_PLACEMENT_SELECT_SQL);
        assert_eq!(key, PLACEMENT);
        let present = match scope {
            KeyedReadScope::Inside(tx) => {
                assert_eq!(*tx, AdServingFindKind::Placement);
                self.trace.push("inside");
                self.existing
            }
            KeyedReadScope::Outside => {
                self.trace.push("outside");
                !self.missing
            }
        };
        ready(Ok(present.then_some(AdExposurePlacement { enabled: true })))
    }
    // independently scoped singleton lookup
    fn select_site_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<AdExposureSiteControl>, Self::Error>> + Send {
        assert_eq!(sql, AD_EXPOSURE_SITE_CONTROL_SELECT_SQL);
        assert_eq!(key, "public");
        let present = match scope {
            KeyedReadScope::Inside(tx) => {
                assert_eq!(*tx, AdServingFindKind::SiteControl);
                self.trace.push("inside");
                self.existing
            }
            KeyedReadScope::Outside => {
                self.trace.push("outside");
                !self.missing
            }
        };
        ready(Ok(
            present.then_some(AdExposureSiteControl { ads_enabled: true })
        ))
    }
    // sample after absence only
    fn sample_model_timestamp(&mut self) -> i64 {
        self.trace.push("clock");
        123
    }
    // capture exact model defaults including ctaLabel
    fn create_placement<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdPlacementCreateBind<'a>,
    ) -> impl Future<Output = Result<Option<AdExposurePlacement>, Self::Error>> + Send {
        assert_eq!(*tx, AdServingFindKind::Placement);
        assert_eq!(sql, CREATE_PLACEMENT_SQL);
        assert_eq!(bind.cta_label, "");
        self.trace.push("insert");
        self.placement_values = Some((bind.request.clone(), bind.created_updated_at_ms));
        ready(if self.create_failure {
            Err("insert")
        } else {
            Ok((!self.conflict).then_some(AdExposurePlacement { enabled: false }))
        })
    }
    // preserve source empty crawler JSON
    fn create_site_control<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<AdExposureSiteControl>, Self::Error>> + Send {
        assert_eq!(*tx, AdServingFindKind::SiteControl);
        assert_eq!(sql, CREATE_AD_SITE_CONTROL_SQL);
        assert_eq!(bind.crawler_policy_json, "{}");
        self.trace.push("insert");
        self.site_values = Some(bind);
        ready(if self.create_failure {
            Err("insert")
        } else {
            Ok((!self.conflict).then_some(AdExposureSiteControl { ads_enabled: false }))
        })
    }
    // preserve finally precedence through settlement
    fn commit(
        &mut self,
        _: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.trace.push("commit");
        ready(if self.commit_failure {
            Err("commit")
        } else {
            Ok(())
        })
    }
    // read the source schedule without adding a second query
    fn select_campaign(
        &mut self,
        request: AdExposureCampaignRead,
    ) -> impl Future<Output = Result<Option<AdExposureCampaign>, Self::Error>> + Send {
        assert_eq!(request.sql, AD_EXPOSURE_CAMPAIGN_SELECT_SQL);
        assert_eq!(request.placement_key, PLACEMENT);
        assert_eq!(
            [
                request.ended_early_after_millis,
                request.ends_after_millis,
                request.starts_at_or_before_millis
            ],
            [100; 3]
        );
        self.trace.push("campaign");
        ready(Ok(None))
    }
}

#[test]
fn existing_rows_never_sample_creation_time() {
    let mut driver = Driver {
        existing: true,
        ..Default::default()
    };
    assert!(
        run(load_ad_placement(&mut driver, &placement()))
            .unwrap()
            .enabled
    );
    assert_eq!(driver.trace, ["begin", "inside", "commit"]);
    driver.trace.clear();
    assert!(
        run(load_ad_site_control(&mut driver, site()))
            .unwrap()
            .ads_enabled
    );
    assert_eq!(driver.trace, ["begin", "inside", "commit"]);
}

#[test]
fn created_defaults_keep_model_time_and_source_empty_crawler_json() {
    let mut driver = Driver::default();
    assert!(
        !run(load_ad_placement(&mut driver, &placement()))
            .unwrap()
            .enabled
    );
    assert_eq!(
        driver.trace,
        ["begin", "inside", "clock", "insert", "commit"]
    );
    assert_eq!(driver.placement_values, Some((placement(), 123)));
    driver.trace.clear();
    assert!(
        !run(load_ad_site_control(&mut driver, site()))
            .unwrap()
            .ads_enabled
    );
    assert_eq!(
        driver.trace,
        ["begin", "inside", "clock", "insert", "commit"]
    );
    assert_eq!(
        driver.site_values,
        Some(AdSiteControlCreateBind {
            request: site(),
            crawler_policy_json: "{}",
            created_updated_at_ms: 123
        })
    );
}

#[test]
fn conflict_rereads_outside_and_missing_is_not_an_inserted_default() {
    let mut driver = Driver {
        conflict: true,
        ..Default::default()
    };
    assert!(
        run(load_ad_placement(&mut driver, &placement()))
            .unwrap()
            .enabled
    );
    assert_eq!(
        driver.trace,
        ["begin", "inside", "clock", "insert", "outside", "commit"]
    );
    driver.trace.clear();
    driver.missing = true;
    assert_eq!(
        run(load_ad_site_control(&mut driver, site())),
        Err(AdServingSqlError::FindOrCreate(
            KeyedFindOrCreateError::ConflictMissing
        ))
    );
    assert_eq!(
        driver.trace,
        ["begin", "inside", "clock", "insert", "outside", "commit"]
    );
}

#[test]
fn source_commit_failure_has_finally_precedence() {
    let mut driver = Driver {
        create_failure: true,
        commit_failure: true,
        ..Default::default()
    };
    assert_eq!(
        run(load_ad_placement(&mut driver, &placement())),
        Err(AdServingSqlError::FindOrCreate(
            KeyedFindOrCreateError::Commit("commit")
        ))
    );
    assert_eq!(
        driver.trace,
        ["begin", "inside", "clock", "insert", "commit"]
    );
}

#[test]
fn invalid_defaults_and_campaign_clock_do_not_touch_driver() {
    let mut driver = Driver::default();
    let mut invalid = placement();
    invalid.defaults.enabled = true;
    assert_eq!(
        run(load_ad_placement(&mut driver, &invalid)),
        Err(AdServingSqlError::NoncanonicalRequest)
    );
    let mut request = AdExposureCampaignRead {
        sql: AD_EXPOSURE_CAMPAIGN_SELECT_SQL,
        ended_early_after_millis: 100,
        ends_after_millis: 100,
        starts_at_or_before_millis: 99,
        placement_key: PLACEMENT.into(),
    };
    assert_eq!(
        run(load_ad_campaign(&mut driver, request.clone())),
        Err(AdServingSqlError::NoncanonicalRequest)
    );
    assert!(driver.trace.is_empty());
    request.starts_at_or_before_millis = 100;
    assert_eq!(run(load_ad_campaign(&mut driver, request)).unwrap(), None);
    assert_eq!(driver.trace, ["campaign"]);
}

/// Emit actual prepared create text and logical binds from the executed owner.
#[test]
fn installed_create_statements() {
    let mut driver = Driver::default();
    run(load_ad_placement(&mut driver, &placement())).unwrap();
    let (value, time) = driver.placement_values.unwrap();
    let d = value.defaults;
    println!(
        "AD_SERVING_CREATE_SQL\tplacement\t{CREATE_PLACEMENT_SQL:?}\t[{:?},{:?},{:?},\"\",{:?},{},{:?},{:?},{:?},{:?},{time},{time}]",
        d.advertiser_name,
        d.arrival_terminal_id.unwrap(),
        d.body,
        d.departure_terminal_id.unwrap(),
        d.enabled,
        d.headline,
        d.key,
        d.slot.as_str(),
        d.target_url
    );
    let mut driver = Driver::default();
    run(load_ad_site_control(&mut driver, site())).unwrap();
    let bind = driver.site_values.unwrap();
    let d = bind.request;
    let time = bind.created_updated_at_ms;
    println!(
        "AD_SERVING_CREATE_SQL\tsite\t{CREATE_AD_SITE_CONTROL_SQL:?}\t[{},{:?},{:?},{},{},{},{:?},{time},{time}]",
        d.ads_enabled,
        bind.crawler_policy_json,
        d.key,
        d.leaderboard_indexing_enabled,
        d.leaderboard_sharing_enabled,
        d.maintenance_enabled,
        d.maintenance_message
    );
    println!(
        "AD_SERVING_CREATE_SQL\tplacement-select\t{AD_EXPOSURE_PLACEMENT_SELECT_SQL:?}\t[{PLACEMENT:?}]"
    );
    println!(
        "AD_SERVING_CREATE_SQL\tsite-select\t{AD_EXPOSURE_SITE_CONTROL_SELECT_SQL:?}\t[\"public\"]"
    );
}
