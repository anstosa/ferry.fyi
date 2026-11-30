//! Isolated production static middleware ordering, before browser rendering.

use super::{
    cache::{self, CacheHeaders, CachePolicy},
    rate_limit::{LimitHit, LimitPolicy},
    static_asset::StaticAssetRequest,
    static_asset_lookup::{
        AssetLookup, OriginalAssetTarget, PublishedAssetStore, lookup_published_asset,
    },
    static_compression_policy::CompressionRoute,
    static_index_redirect::{IndexRedirect, plan_index_redirect},
    static_policy_documents::{
        StaticOptions, StaticPolicyOutcome, StaticPolicyQuota, policy_refusal,
    },
    static_policy_router::{StaticPolicyEffects, serve_static_policy},
};
use std::convert::Infallible;

pub const BROWSER_STATIC: LimitPolicy = LimitPolicy {
    identifier: "browser-static",
    environment_variable: "",
    default_limit: 300,
    window_ms: 60_000,
};

/// Make the same draft-8 response for the separate browser bucket.
pub fn browser_quota(
    hit: LimitHit,
    now_ms: u64,
    trusted_partition_sha_prefix: [u8; 6],
) -> StaticPolicyQuota {
    StaticPolicyQuota::from_limit_hit(BROWSER_STATIC, hit, now_ms, trusted_partition_sha_prefix)
}

/// The route writer reads the browser bucket only after asset fallthrough.
pub trait BrowserStaticLimiter {
    /// Consume one browser slot for any method, even if navigation cannot handle it.
    fn take_browser_slot(&mut self) -> StaticPolicyQuota;
}

/// Preserve both original target and the current router pathname.
#[derive(Clone, Copy, Debug)]
pub struct StaticRequest<'a> {
    pub pathname: &'a str,
    pub original: OriginalAssetTarget<'a>,
    pub accept: Option<&'a str>,
    pub asset: StaticAssetRequest<'a>,
}

/// The selected terminal response or the remaining browser/outer handler boundary.
#[derive(Debug, Eq, PartialEq)]
pub enum StaticDispatch<F, A, P> {
    Index(IndexRedirect),
    Policy(StaticPolicyOutcome<P>),
    Asset(AssetLookup<F, A>),
    BrowserRefusal(StaticPolicyOutcome<Infallible>),
    BrowserOptions {
        reply: StaticOptions,
        quota: StaticPolicyQuota,
    },
    BrowserNavigation {
        quota: StaticPolicyQuota,
        cache: CacheHeaders,
        vary: &'static str,
    },
    Continue {
        quota: StaticPolicyQuota,
        cache: CacheHeaders,
    },
}

impl<F, A, P> StaticDispatch<F, A, P> {
    /// The index route answers before the output compression middleware.
    pub const fn compression_route(&self) -> CompressionRoute {
        match self {
            Self::Index(_) => CompressionRoute::IndexRedirect,
            _ => CompressionRoute::Middleware,
        }
    }
}

/// Execute redirect, policy and file precedence using only typed effect ports.
pub async fn dispatch_static<F, P, B, E>(
    request: StaticRequest<'_>,
    llms_override_path: Option<&str>,
    policy: &mut P,
    assets: Option<&mut F>,
    browser: &mut B,
) -> StaticDispatch<F::File, F::Error, E>
where
    F: PublishedAssetStore,
    P: StaticPolicyEffects<E>,
    B: BrowserStaticLimiter,
{
    let method = request.asset.method;
    let freshness = request.asset.conditions.freshness;
    // a top-level index redirect stops before all I/O and compression
    if let Some(response) = plan_index_redirect(method, request.pathname, request.accept) {
        return StaticDispatch::Index(response);
    }
    let document = serve_static_policy(
        method,
        request.pathname,
        llms_override_path,
        freshness,
        policy,
    )
    .await;
    // policy errors and automatic OPTIONS both stop before assets and browser quota
    if !matches!(document, StaticPolicyOutcome::Continue) {
        return StaticDispatch::Policy(document);
    }
    // development may leave asset delivery to its already earlier web middleware
    if let Some(assets) = assets {
        let asset =
            lookup_published_asset(request.pathname, request.original, request.asset, assets);
        if !matches!(asset, AssetLookup::Continue) {
            return StaticDispatch::Asset(asset);
        }
    }
    let quota = browser.take_browser_slot();
    let cache = cache::classify(request.pathname).headers();
    // the limiter refuses before the browser writes navigation-specific private caching
    if quota.blocked {
        return StaticDispatch::BrowserRefusal(policy_refusal(method, freshness, cache, quota));
    }
    // the catch-all browser GET route has the installed router's implicit OPTIONS response
    if method == "OPTIONS" {
        return StaticDispatch::BrowserOptions {
            reply: StaticOptions { cache },
            quota,
        };
    }
    // the case-insensitive GET and implicit HEAD route owns the renderer handoff
    if method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD") {
        return StaticDispatch::BrowserNavigation {
            quota,
            cache: CachePolicy::Live.headers(),
            vary: "Host",
        };
    }
    StaticDispatch::Continue { quota, cache }
}
