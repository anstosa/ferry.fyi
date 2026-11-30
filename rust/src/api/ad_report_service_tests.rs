//! direct private ad report service tests with inert hash and database ports

#![forbid(unsafe_code)]

#[path = "../contract/generated_ads.rs"]
pub mod generated_ads;

pub mod contract {
    pub use crate::generated_ads;
}

#[path = "ad_report_service.rs"]
pub mod ad_report_service;

use ad_report_service::{
    AD_REPORT_METHODOLOGY, AdReportServiceEffects, AdReportServiceError, AdReportServiceToken,
    AdReportTokenHash, StoredAdCampaign, StoredAdDailyMetrics, campaign_report_csv,
    get_ad_campaign_report, get_shared_ad_campaign_report,
};
use generated_ads::{
    AdCampaign, AdCampaignReport, AdCampaignReportTotals, AdDailyMetrics, AdSlotId,
};
use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};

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

#[derive(Clone, Debug, Eq, PartialEq)]
enum Call {
    Hash,
    ActiveShare,
    Campaign(String),
    Daily(String),
}

struct FixtureEffects {
    active_campaign_id: Result<Option<String>, &'static str>,
    calls: Vec<Call>,
    campaign: Result<Option<StoredAdCampaign>, &'static str>,
    daily: Result<Vec<StoredAdDailyMetrics>, &'static str>,
}

impl FixtureEffects {
    /// build one complete inert report fixture
    fn new() -> Self {
        Self {
            active_campaign_id: Ok(Some(String::from("campaign-fixture"))),
            calls: Vec::new(),
            campaign: Ok(Some(stored_campaign())),
            daily: Ok(vec![StoredAdDailyMetrics {
                business_date: String::from("2026-08-05"),
                click_count: Some(String::from("7")),
                opportunity_count: Some(String::from("123")),
                served_count: Some(String::from("229")),
                viewable_count: Some(String::from("183")),
            }]),
        }
    }
}

impl AdReportServiceEffects for FixtureEffects {
    type Error = &'static str;

    /// hash without retaining or recording the opaque fixture token
    fn hash_report_token(&mut self, token: &str) -> AdReportTokenHash {
        assert!(token.starts_with("adr_"));
        self.calls.push(Call::Hash);
        AdReportTokenHash::from_sha256([7; 32])
    }

    /// query only the active-share projection
    fn find_active_share_campaign_id<'effect>(
        &'effect mut self,
        token_hash: AdReportTokenHash,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        assert_eq!(token_hash.as_bytes(), &[7; 32]);
        self.calls.push(Call::ActiveShare);
        ready(self.active_campaign_id.clone())
    }

    /// query only one immutable campaign snapshot
    fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdCampaign>, Self::Error>> + Send + 'effect {
        self.calls.push(Call::Campaign(String::from(campaign_id)));
        ready(self.campaign.clone())
    }

    /// query only ascending daily aggregate rows
    fn list_campaign_daily_metrics_ascending<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Vec<StoredAdDailyMetrics>, Self::Error>> + Send + 'effect {
        self.calls.push(Call::Daily(String::from(campaign_id)));
        ready(self.daily.clone())
    }
}

/// build one immutable synthetic campaign row
fn stored_campaign() -> StoredAdCampaign {
    StoredAdCampaign {
        advertiser_name: String::from("Island Coffee"),
        arrival_terminal_id: Some(String::from("7")),
        body: String::from("Open early"),
        departure_terminal_id: Some(String::from("3")),
        ended_early_at_iso: None,
        ends_at_iso: String::from("2026-09-01T07:00:00.000Z"),
        headline: String::from("Coffee near the terminal"),
        id: String::from("campaign-fixture"),
        placement_key: String::from("schedule--3--7"),
        report_name: String::from("September sponsor"),
        slot: AdSlotId::Schedule,
        starts_at_iso: String::from("2026-08-05T07:00:00.000Z"),
        target_url: String::from("https://example.invalid/menu"),
    }
}

#[test]
/// rejects nonstring and wrong-prefix inputs without hashing or database access
fn invalid_tokens_fail_closed_before_every_effect() {
    let mut effects = FixtureEffects::new();
    assert_eq!(
        settle(get_shared_ad_campaign_report(
            AdReportServiceToken::Other,
            &mut effects
        )),
        Ok(None)
    );
    assert_eq!(
        settle(get_shared_ad_campaign_report(
            AdReportServiceToken::String("not-a-report-token"),
            &mut effects
        )),
        Ok(None)
    );
    assert!(effects.calls.is_empty());
}

#[test]
/// keeps missing and revoked shares indistinguishable from invalid shares
fn inactive_share_stops_before_campaign_lookup() {
    let mut effects = FixtureEffects::new();
    effects.active_campaign_id = Ok(None);
    let report = settle(get_shared_ad_campaign_report(
        AdReportServiceToken::String("adr_synthetic-fixture"),
        &mut effects,
    ));

    assert_eq!(report, Ok(None));
    assert_eq!(effects.calls, [Call::Hash, Call::ActiveShare]);
}

#[test]
/// resolves active shares and projects exact aggregate totals and rates
fn active_share_projects_report_in_source_order() {
    let mut effects = FixtureEffects::new();
    effects
        .daily
        .as_mut()
        .expect("daily fixture")
        .push(StoredAdDailyMetrics {
            business_date: String::from("2026-08-06"),
            click_count: None,
            opportunity_count: None,
            served_count: None,
            viewable_count: None,
        });
    let report = settle(get_shared_ad_campaign_report(
        AdReportServiceToken::String("adr_synthetic-fixture"),
        &mut effects,
    ))
    .expect("fixture effects")
    .expect("active share");

    assert_eq!(report.campaign.id, "campaign-fixture");
    assert_eq!(report.campaign.slot, AdSlotId::Schedule);
    assert_eq!(report.methodology, AD_REPORT_METHODOLOGY);
    assert_eq!(report.daily[1].business_date, "2026-08-06");
    assert_eq!(report.daily[1].click_count, "0");
    assert_eq!(
        report.totals,
        AdCampaignReportTotals {
            click_count: String::from("7"),
            opportunity_count: String::from("123"),
            served_count: String::from("229"),
            viewable_count: String::from("183"),
            click_through_rate: Some(String::from("3.06%")),
            viewable_click_through_rate: Some(String::from("3.83%")),
            viewability_rate: Some(String::from("79.91%")),
        }
    );
    assert_eq!(
        effects.calls,
        [
            Call::Hash,
            Call::ActiveShare,
            Call::Campaign(String::from("campaign-fixture")),
            Call::Daily(String::from("campaign-fixture")),
        ]
    );
}

#[test]
/// omits every undefined rate when stored denominators total zero
fn zero_denominators_produce_null_rates() {
    let mut effects = FixtureEffects::new();
    effects.daily = Ok(vec![StoredAdDailyMetrics {
        business_date: String::from("2026-08-05"),
        click_count: Some(String::from("1")),
        opportunity_count: Some(String::from("0")),
        served_count: Some(String::from("0")),
        viewable_count: Some(String::from("0")),
    }]);
    let report =
        settle(get_ad_campaign_report("campaign-fixture", &mut effects)).expect("fixture report");

    assert_eq!(report.totals.click_through_rate, None);
    assert_eq!(report.totals.viewable_click_through_rate, None);
    assert_eq!(report.totals.viewability_rate, None);
}

#[test]
/// sums values beyond machine integers without changing displayed daily strings
fn arbitrary_precision_totals_preserve_bigint_semantics() {
    let mut effects = FixtureEffects::new();
    effects.daily = Ok(vec![
        StoredAdDailyMetrics {
            business_date: String::from("2026-08-05"),
            click_count: Some(String::from("9223372036854775807")),
            opportunity_count: Some(String::from("9223372036854775807")),
            served_count: Some(String::from("9223372036854775807")),
            viewable_count: Some(String::from("9223372036854775807")),
        },
        StoredAdDailyMetrics {
            business_date: String::from("2026-08-06"),
            click_count: Some(String::from("9223372036854775807")),
            opportunity_count: Some(String::from("9223372036854775807")),
            served_count: Some(String::from("9223372036854775807")),
            viewable_count: Some(String::from("9223372036854775807")),
        },
    ]);
    let report =
        settle(get_ad_campaign_report("campaign-fixture", &mut effects)).expect("fixture report");

    assert_eq!(report.totals.click_count, "18446744073709551614");
    assert_eq!(report.totals.click_through_rate.as_deref(), Some("100.00%"));
}

#[test]
/// returns the exact source-defined campaign 404 before daily lookup
fn absent_campaign_returns_404_without_metrics_query() {
    let mut effects = FixtureEffects::new();
    effects.campaign = Ok(None);
    let result = settle(get_ad_campaign_report("missing-fixture", &mut effects));

    assert_eq!(result, Err(AdReportServiceError::CampaignNotFound));
    assert_eq!(result.unwrap_err().status(), Some(404));
    assert_eq!(
        AdReportServiceError::<&'static str>::CampaignNotFound.message(),
        Some("Ad campaign not found")
    );
    assert_eq!(
        effects.calls,
        [Call::Campaign(String::from("missing-fixture"))]
    );
}

#[test]
/// forwards storage failures without adding token or campaign details
fn active_share_storage_failure_is_opaque() {
    let mut effects = FixtureEffects::new();
    effects.active_campaign_id = Err("storage unavailable");
    let result = settle(get_shared_ad_campaign_report(
        AdReportServiceToken::String("adr_synthetic-fixture"),
        &mut effects,
    ));

    assert_eq!(
        result,
        Err(AdReportServiceError::Effect("storage unavailable"))
    );
    assert_eq!(effects.calls, [Call::Hash, Call::ActiveShare]);
}

#[test]
/// fails closed on a stored counter shape PostgreSQL BIGINT cannot emit
fn malformed_stored_count_never_reaches_a_public_report() {
    let mut effects = FixtureEffects::new();
    effects.daily.as_mut().expect("daily fixture")[0].click_count = Some(String::from("7.5"));
    let result = settle(get_ad_campaign_report("campaign-fixture", &mut effects));

    assert_eq!(result, Err(AdReportServiceError::InvalidStoredCount));
}

#[test]
/// emits exact columns while quoting and neutralizing every formula-leading cell
fn csv_projection_matches_source_quote_and_formula_safety() {
    let report = AdCampaignReport {
        campaign: AdCampaign {
            advertiser_name: String::new(),
            arrival_terminal_id: None,
            body: String::new(),
            departure_terminal_id: None,
            ended_early_at: None,
            ends_at: String::new(),
            headline: String::new(),
            id: String::new(),
            placement_key: String::from("=schedule,\"quoted\""),
            report_name: String::new(),
            slot: AdSlotId::Schedule,
            starts_at: String::new(),
            target_url: String::new(),
        },
        daily: vec![AdDailyMetrics {
            business_date: String::from("+2026-08-05"),
            click_count: String::from("=5"),
            opportunity_count: String::from("@2"),
            served_count: String::from("-3"),
            viewable_count: String::from("+4"),
        }],
        methodology: String::new(),
        totals: AdCampaignReportTotals {
            click_count: String::new(),
            opportunity_count: String::new(),
            served_count: String::new(),
            viewable_count: String::new(),
            click_through_rate: None,
            viewable_click_through_rate: None,
            viewability_rate: None,
        },
    };

    assert_eq!(
        campaign_report_csv(&report),
        "\"date\",\"placement\",\"opportunities\",\"served\",\"viewable\",\"clicks\"\n\"'+2026-08-05\",\"'=schedule,\"\"quoted\"\"\",\"'@2\",\"'-3\",\"'+4\",\"'=5\""
    );
}
