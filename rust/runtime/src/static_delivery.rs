//! Connect published public documents to their existing application owner.

use super::{InvalidOutput, Output, State, header_text, utc_header};
use ferry_application::api::{
    public_content_read::{
        PUBLIC_ANNOUNCEMENT_READ, PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicContentReadEffects,
        StartedPublicContentRead, read_public_content,
    },
    public_feature_read::PublicFeatureReadEffects,
    public_features::PUBLIC_FEATURE_READS,
};
use ferry_application::http::{
    probe_web_ingress::{BoundWebStatic, WebStaticDispatch},
    rate_limit::{IpPartition, MemoryLimiter},
    static_asset::{StaticAssetRequest, StaticConditions},
    static_asset_lookup::OriginalAssetTarget,
    static_discovery_endpoints::{StaticDiscoveryEffects, StoredCrawlerPolicy},
    static_dispatch::{BROWSER_STATIC, BrowserStaticLimiter, StaticRequest, browser_quota},
    static_llms_policy::{LlmsLocation, StaticLlmsEffects},
    static_policy_documents::{
        PublishedPolicyFile, STATIC_POLICY, StaticPolicyFailure, StaticPolicyFiles,
        StaticPolicyQuota,
    },
    static_policy_router::StaticPolicyEffects,
    static_sitemap_policy::{SitemapError, SitemapTerminal, SitemapVessel, StaticSitemapEffects},
};
use std::sync::{Mutex, atomic::Ordering};

const OPENAPI: &[u8] = include_bytes!("../../../client/static/openapi.json");
const SECURITY: &[u8] = include_bytes!("../../../client/static/security.txt");

pub struct StaticLimits {
    policy: Mutex<MemoryLimiter<IpPartition>>,
    browser: Mutex<MemoryLimiter<IpPartition>>,
}

impl StaticLimits {
    /// Keep the installed policy and browser buckets independent.
    pub fn new() -> Self {
        Self {
            policy: Mutex::new(MemoryLimiter::new(STATIC_POLICY, None)),
            browser: Mutex::new(MemoryLimiter::new(BROWSER_STATIC, None)),
        }
    }
}

#[derive(Clone, Copy)]
pub struct RequestRate {
    pub partition: IpPartition,
    pub now_ms: u64,
    pub digest: [u8; 6],
}

struct Policy<'a> {
    state: &'a State,
    rate: RequestRate,
    sitemap_vessels: Mutex<Option<Vec<SitemapVessel>>>,
}

#[derive(Debug)]
enum PolicyError {
    NotConfigured,
    Operation,
}

impl Policy<'_> {
    /// Allocate request-local custody for the two published sitemap inputs.
    fn new(state: &State, rate: RequestRate) -> Policy<'_> {
        Policy {
            state,
            rate,
            sitemap_vessels: Mutex::new(None),
        }
    }

    /// Reject new database operations once draining or when content was not configured.
    fn content(&self) -> Result<super::content_sql::Effects, PolicyError> {
        self.state
            .content
            .as_ref()
            .filter(|_| self.state.accepting_effects.load(Ordering::Acquire))
            .map(|database| database.effects())
            .ok_or(PolicyError::NotConfigured)
    }

    /// Finish the actual content reads before projecting the indexing control.
    async fn indexing(&self) -> Result<bool, PolicyError> {
        let mut effects = self.content()?;
        read_public_content(&mut effects)
            .await
            .map(|content| content.leaderboard_indexing_enabled)
            .map_err(|_| PolicyError::Operation)
    }

    /// Read the single persisted leaderboard feature and honor its kill switch.
    async fn leaderboard(&self) -> Result<bool, PolicyError> {
        let mut effects = self
            .state
            .features
            .as_ref()
            .filter(|_| self.state.accepting_effects.load(Ordering::Acquire))
            .ok_or(PolicyError::NotConfigured)?
            .effects();
        effects
            .start_public_flag(PUBLIC_FEATURE_READS[0])
            .settle()
            .await
            .map(|row| row.publicly_enabled())
            .map_err(|_| PolicyError::Operation)
    }
}

impl StaticPolicyFiles for Policy<'_> {
    type Error = PolicyError;

    /// Use release documents if a distribution was configured.
    fn exists(&mut self, file: PublishedPolicyFile) -> bool {
        if let Some(assets) = &self.state.assets {
            return assets.has_policy(file.relative_path());
        }
        matches!(
            file,
            PublishedPolicyFile::OpenApiStatic | PublishedPolicyFile::SecurityStatic
        )
    }

    /// Read the selected known release document without accepting client paths.
    fn read(&mut self, file: PublishedPolicyFile) -> Result<Vec<u8>, Self::Error> {
        if let Some(assets) = &self.state.assets {
            return assets
                .read_policy(file.relative_path())
                .map_err(|_| PolicyError::Operation);
        }
        match file {
            PublishedPolicyFile::OpenApiStatic => Ok(OPENAPI.to_vec()),
            PublishedPolicyFile::SecurityStatic => Ok(SECURITY.to_vec()),
            _ => Err(PolicyError::NotConfigured),
        }
    }
}

impl StaticDiscoveryEffects for Policy<'_> {
    type Error = PolicyError;

    /// Read the singleton under independently owned database task custody.
    async fn read_crawler_policy(&self) -> Result<StoredCrawlerPolicy, PolicyError> {
        let mut effects = self.content()?;
        let row = effects
            .start_site_control_read_or_create(PUBLIC_SITE_CONTROL_READ_OR_CREATE)
            .settle()
            .await
            .map_err(|_| PolicyError::Operation)?;
        Ok(StoredCrawlerPolicy {
            ai_crawlers: row.crawler_policy.ai_crawlers,
            disallow_paths: row.crawler_policy.disallow_paths,
        })
    }

    /// Preserve the sibling announcement read even though robots does not use its rows.
    async fn read_public_announcements(&self) -> Result<(), PolicyError> {
        let mut effects = self.content()?;
        effects
            .start_published_announcements(PUBLIC_ANNOUNCEMENT_READ)
            .settle()
            .await
            .map(|_| ())
            .map_err(|_| PolicyError::Operation)
    }
}

impl StaticLlmsEffects for Policy<'_> {
    type Error = PolicyError;

    /// Read only the configured release's known llms source.
    fn read_llms(&mut self, location: LlmsLocation<'_>) -> Result<Vec<u8>, PolicyError> {
        match location {
            LlmsLocation::DistributionLlms => self
                .state
                .assets
                .as_ref()
                .ok_or(PolicyError::NotConfigured)?
                .read_policy("llms.txt")
                .map_err(|_| PolicyError::Operation),
            LlmsLocation::ConfiguredOverride(_) => Err(PolicyError::NotConfigured),
        }
    }

    /// Finish the actual content reads before projecting the indexing control.
    async fn read_leaderboard_indexing(&mut self) -> Result<bool, PolicyError> {
        self.indexing().await
    }

    /// Read just the single persisted leaderboard feature and honor its kill switch.
    async fn read_leaderboard_feature(&mut self) -> Result<bool, PolicyError> {
        self.leaderboard().await
    }
}

impl StaticSitemapEffects for Policy<'_> {
    type Error = PolicyError;

    /// Capture the cache actor's two live ordered projections before any policy reads.
    async fn read_terminals(&self) -> Result<Vec<SitemapTerminal>, PolicyError> {
        let snapshot = self
            .state
            .terminals
            .as_ref()
            .filter(|_| self.state.accepting_effects.load(Ordering::Acquire))
            .ok_or(PolicyError::NotConfigured)?
            .sitemap()
            .await
            .ok_or(PolicyError::Operation)?;
        *self
            .sitemap_vessels
            .lock()
            .map_err(|_| PolicyError::Operation)? = Some(snapshot.vessels);
        Ok(snapshot.terminals)
    }

    /// Consume exactly the vessel view sampled with the terminal entries.
    fn read_vessels(&self) -> Result<Vec<SitemapVessel>, PolicyError> {
        self.sitemap_vessels
            .lock()
            .map_err(|_| PolicyError::Operation)?
            .take()
            .ok_or(PolicyError::Operation)
    }

    /// Preserve the fixed generation observation after the nonempty guard.
    fn note_generation(&self) {
        eprintln!("Generating sitemap...");
    }

    /// Use the same feature gate as ordinary public discovery.
    async fn read_leaderboard_feature(&self) -> Result<bool, PolicyError> {
        self.leaderboard().await
    }

    /// Read and project the persisted indexing control through the content owner.
    async fn read_leaderboard_indexing(&self) -> Result<bool, PolicyError> {
        self.indexing().await
    }
}

impl StaticPolicyEffects<PolicyError> for Policy<'_> {
    /// Apply the installed limiter before any physical document output.
    fn take_policy_slot(&mut self) -> StaticPolicyQuota {
        let rate = self.rate;
        let hit = self
            .state
            .static_limits
            .policy
            .lock()
            .expect("policy limiter")
            .hit(rate.partition, rate.now_ms);
        StaticPolicyQuota::from_hit(hit, rate.now_ms, rate.digest)
    }
}

impl BrowserStaticLimiter for Policy<'_> {
    /// Retain the separate limiter on fallthrough into the browser router.
    fn take_browser_slot(&mut self) -> StaticPolicyQuota {
        let rate = self.rate;
        let hit = self
            .state
            .static_limits
            .browser
            .lock()
            .expect("browser limiter")
            .hit(rate.partition, rate.now_ms);
        browser_quota(hit, rate.now_ms, rate.digest)
    }
}

/// Serve static terminals through the selected owner's normal order.
pub(super) async fn write(
    selected: BoundWebStatic<'_>,
    method: &'_ str,
    target: &'_ str,
    headers: &hyper::HeaderMap,
    state: &State,
    rate: RequestRate,
    output: &mut Output,
) -> Result<bool, InvalidOutput> {
    let (pathname, search) = target.split_once('?').map_or((target, None), |(path, _)| {
        (path, Some(&target[path.len()..]))
    });
    let if_range = header_text(headers, "if-range");
    let request = StaticRequest {
        pathname,
        original: OriginalAssetTarget {
            pathname,
            search,
            fragment: None,
        },
        accept: None,
        asset: StaticAssetRequest {
            method,
            range: header_text(headers, "range"),
            if_range,
            if_range_date_ms: utc_header(if_range),
            conditions: StaticConditions {
                if_match: header_text(headers, "if-match"),
                if_unmodified_since_ms: utc_header(header_text(headers, "if-unmodified-since")),
                ..StaticConditions::default()
            },
        },
    };
    let mut policy = Policy::new(state, rate);
    let mut browser = Policy::new(state, rate);
    let mut assets = state.assets.as_ref();
    let reply = selected
        .dispatch(request, None, &mut policy, assets.as_mut(), &mut browser)
        .await;
    let compression = reply.compression_route();
    // leave non-sender failures and renderer handoffs with their existing owners
    let written = if let WebStaticDispatch::Browser(navigation) = reply {
        // the retained fixed-route owner starts only after all static precedence has settled
        match &state.browser {
            Some(documents) => documents.write(navigation, output).await?,
            None => false,
        }
    } else {
        match reply.write_terminal(output).map_err(|_| InvalidOutput)? {
            None => true,
            Some(pending) => {
                pending
                    .write_forwarded_asset_error(output)
                    .map_err(|_| InvalidOutput)?
                    || pending.write_forwarded_policy_error(
                        |failure| {
                            matches!(
                                failure,
                                StaticPolicyFailure::Read(PolicyError::Operation)
                                    | StaticPolicyFailure::Missing(_)
                                    | StaticPolicyFailure::Sitemap(
                                        SitemapError::Effect(PolicyError::Operation)
                                            | SitemapError::NoTerminals
                                            | SitemapError::UnclassifiedPath
                                            | SitemapError::DescriptionAudit(_)
                                    )
                            )
                        },
                        output,
                    )?
            }
        }
    };
    // static middleware applies only after the selected response owner settled
    if written {
        super::response_codec::apply(
            output,
            method,
            compression,
            header_text(headers, "accept-encoding"),
        )?;
    }
    Ok(written)
}
