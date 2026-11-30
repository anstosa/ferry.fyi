//! Observe production-shaped dispatch without an actual store, listener or renderer.

use super::{
    Fixture,
    freshness::Freshness,
    rate_limit::LimitHit,
    settle,
    static_asset::{StaticAssetRequest, StaticConditions},
    static_asset_lookup::{AssetLookup, AssetStat, OriginalAssetTarget, PublishedAssetStore},
    static_compression_policy::CompressionRoute,
    static_discovery_endpoints::StoredCrawlerPolicy,
    static_dispatch::{
        BROWSER_STATIC, BrowserStaticLimiter, StaticDispatch, StaticRequest, browser_quota,
        dispatch_static,
    },
    static_file_response::StaticFileDelivery,
    static_policy_documents::{StaticOptions, StaticPolicyOutcome, StaticPolicyQuota},
};
use std::{cell::RefCell, rc::Rc};

struct Assets(Rc<RefCell<Vec<String>>>);

impl PublishedAssetStore for Assets {
    type File = ();
    type Error = ();

    /// Simulate concrete files and hard stat errors without opening any file.
    fn stat_published(&mut self, relative: &str) -> Result<AssetStat<()>, ()> {
        self.0.borrow_mut().push(format!("asset:{relative}"));
        match relative {
            "asset.txt" | ".well-known/assetlinks.json" => Ok(AssetStat::File {
                byte_count: 2048,
                modified_ms: 1_750_000_000_000,
                source: (),
            }),
            "asset-error" => Err(()),
            _ => Ok(AssetStat::Missing),
        }
    }
}

struct Browser {
    trace: Rc<RefCell<Vec<String>>>,
    used: u64,
}

impl BrowserStaticLimiter for Browser {
    /// Keep browser charges visible without mutating the policy bucket.
    fn take_browser_slot(&mut self) -> StaticPolicyQuota {
        self.trace.borrow_mut().push("browser-quota".into());
        let now = 1_750_000_000_000;
        browser_quota(
            LimitHit {
                limit: BROWSER_STATIC.default_limit,
                used: self.used,
                reset_at_ms: now + BROWSER_STATIC.window_ms,
            },
            now,
            [0x37, 0xda, 0xd6, 0x77, 0xcf, 0x0b],
        )
    }
}

/// Project the same route stage, status and middleware trace as the source fixture.
pub(super) fn observe(line: &str) -> String {
    let values: Vec<_> = line.split('\t').collect();
    let &[
        id,
        method,
        pathname,
        assets_enabled,
        policy_hits,
        browser_hits,
        accept,
    ] = values.as_slice()
    else {
        panic!("bad dispatch input");
    };
    let trace: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut assets = Assets(Rc::clone(&trace));
    let mut browser = Browser {
        trace: Rc::clone(&trace),
        used: browser_hits.parse().unwrap(),
    };
    let mut policy = Fixture {
        primary: None,
        fallback: None,
        read_failure: false,
        hits: policy_hits.parse().unwrap(),
        trace: Rc::clone(&trace),
        indexing: false,
        feature: false,
        failure_stage: "-",
        crawler_policy: StoredCrawlerPolicy::default(),
    };
    let result = settle(dispatch_static(
        StaticRequest {
            pathname,
            original: OriginalAssetTarget {
                pathname,
                search: None,
                fragment: None,
            },
            accept: (accept != "-").then_some(accept),
            asset: StaticAssetRequest {
                method,
                range: None,
                if_range: None,
                if_range_date_ms: None,
                conditions: StaticConditions {
                    freshness: Freshness::default(),
                    ..Default::default()
                },
            },
        },
        None,
        &mut policy,
        (assets_enabled == "1").then_some(&mut assets),
        &mut browser,
    ));
    let mut marks = trace.borrow_mut();
    // actual compression is tested separately; here only its middleware position matters
    if result.compression_route() == CompressionRoute::Middleware {
        marks.insert(0, "compression".into());
    }
    let (stage, status, cache, vary, allow, limit) = match result {
        StaticDispatch::Index(plan) => (
            "index",
            plan.status,
            Some(plan.cache_control),
            Some(plan.vary),
            None,
            None,
        ),
        StaticDispatch::Policy(StaticPolicyOutcome::Options(options)) => (
            "options",
            StaticOptions::STATUS,
            options.cache.cache_control,
            None,
            Some(StaticOptions::ALLOW),
            None,
        ),
        StaticDispatch::Policy(StaticPolicyOutcome::Send {
            status,
            cache,
            quota,
            ..
        }) => (
            "policy",
            status,
            cache.cache_control,
            None,
            None,
            quota.rate_limit_policy,
        ),
        StaticDispatch::Policy(StaticPolicyOutcome::Forward { cache, quota, .. }) => (
            "forward",
            500,
            cache.cache_control,
            None,
            None,
            quota.rate_limit_policy,
        ),
        StaticDispatch::Asset(AssetLookup::File {
            delivery: StaticFileDelivery::Send {
                status, headers, ..
            },
            ..
        }) => (
            "asset",
            status,
            Some(headers.cache.cache_control),
            headers.cache.vary,
            None,
            None,
        ),
        StaticDispatch::Asset(AssetLookup::Failed(_)) => ("forward", 500, None, None, None, None),
        StaticDispatch::BrowserRefusal(StaticPolicyOutcome::Send {
            status,
            cache,
            quota,
            ..
        }) => (
            "browser-refusal",
            status,
            cache.cache_control,
            None,
            None,
            quota.rate_limit_policy,
        ),
        StaticDispatch::BrowserOptions { reply, quota } => (
            "options",
            StaticOptions::STATUS,
            reply.cache.cache_control,
            None,
            Some(StaticOptions::ALLOW),
            quota.rate_limit_policy,
        ),
        StaticDispatch::BrowserNavigation { quota, cache, vary } => {
            marks.push("browser".into());
            (
                "browser",
                200,
                cache.cache_control,
                Some(vary),
                None,
                quota.rate_limit_policy,
            )
        }
        StaticDispatch::Continue { quota, cache } => (
            "continue",
            0,
            cache.cache_control,
            None,
            None,
            quota.rate_limit_policy,
        ),
        other => panic!("unexpected dispatch projection: {other:?}"),
    };
    format!(
        "{id}\t{stage}\t{status}\t{}\t{}\t{}\t{}\t{}",
        cache.unwrap_or("-"),
        vary.unwrap_or("-"),
        allow.unwrap_or("-"),
        limit.as_deref().unwrap_or("-"),
        marks.join(","),
    )
}
