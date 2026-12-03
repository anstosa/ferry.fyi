//! Actual robot rules from the current public content inputs.

use super::static_policy_documents::join_policy_reads;
use crate::discovery::robots::{PolicyFields, render_robots_text};

/// Only crawler policy fields cross the live site-control projection.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct StoredCrawlerPolicy {
    pub ai_crawlers: Option<String>,
    pub disallow_paths: Option<Vec<Option<String>>>,
}

/// Reuse the two ordinary public content operations.
///
/// Issued reads must survive consumer exit if the sibling rejects, following
/// the source Promise.all contract. Neither hook may invoke admin-only reads.
pub trait StaticDiscoveryEffects {
    type Error;

    /// Use the existing public singleton read-or-create and project its crawler JSON.
    fn read_crawler_policy(
        &self,
    ) -> impl Future<Output = Result<StoredCrawlerPolicy, Self::Error>> + Send;

    /// Read the same published announcement projection even when the body is unused.
    fn read_public_announcements(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Read both ordinary public effects before composing the public rules.
pub(super) async fn prepare_robots<F: StaticDiscoveryEffects>(
    effects: &F,
) -> Result<Vec<u8>, F::Error> {
    let (policy, ()) = join_policy_reads(
        effects.read_crawler_policy(),
        effects.read_public_announcements(),
    )
    .await?;
    let paths = policy
        .disallow_paths
        .as_ref()
        .map(|items| items.iter().map(Option::as_deref).collect::<Vec<_>>());
    let body = render_robots_text(PolicyFields {
        ai_crawlers: policy.ai_crawlers.as_deref(),
        disallow_paths: paths.as_deref(),
    });
    Ok(body.into_bytes())
}
