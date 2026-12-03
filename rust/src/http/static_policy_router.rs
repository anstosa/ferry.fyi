//! Isolated admission and composition for the six production policy documents.

use super::{
    cache,
    freshness::Freshness,
    static_discovery_endpoints::{StaticDiscoveryEffects, prepare_robots},
    static_llms_policy::{StaticLlmsEffects, prepare_llms},
    static_policy_documents::{
        PolicyDocument, StaticOptions, StaticPolicyFailure, StaticPolicyFiles, StaticPolicyOutcome,
        StaticPolicyQuota, frozen_response, policy_refusal, read_static_policy_file, response,
    },
    static_sitemap_policy::{StaticSitemapEffects, generate_sitemap},
};
use crate::discovery::assetlinks::assetlinks_representation;

const PLAIN_TEXT: &str = "text/plain; charset=utf-8";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Route {
    Robots,
    Sitemap,
    Llms,
    File(PolicyDocument),
    AssetLinks,
}

const ROUTES: [(&str, Route); 6] = [
    ("/robots.txt", Route::Robots),
    ("/sitemap.xml", Route::Sitemap),
    ("/llms.txt", Route::Llms),
    ("/openapi.json", Route::File(PolicyDocument::OpenApi)),
    (
        "/.well-known/security.txt",
        Route::File(PolicyDocument::Security),
    ),
    ("/.well-known/assetlinks.json", Route::AssetLinks),
];

/// A single counter is shared by every route, with no counter in leaf effects.
pub trait StaticPolicyEffects<E>:
    StaticPolicyFiles<Error = E>
    + StaticDiscoveryEffects<Error = E>
    + StaticLlmsEffects<Error = E>
    + StaticSitemapEffects<Error = E>
{
    /// Consume one slot from the dedicated static-policy bucket.
    fn take_policy_slot(&mut self) -> StaticPolicyQuota;
}

/// Match the registered path separately from Express's method handling.
fn admit(pathname: &str) -> Option<Route> {
    let candidate = pathname.strip_suffix('/').unwrap_or(pathname);
    ROUTES
        .iter()
        .find(|(path, _)| candidate.eq_ignore_ascii_case(path))
        .map(|(_, route)| *route)
}

/// Route an already parsed pathname before assets or browser navigation.
pub async fn serve_static_policy<E, F: StaticPolicyEffects<E>>(
    method: &str,
    pathname: &str,
    llms_override_path: Option<&str>,
    freshness: Freshness<'_>,
    effects: &mut F,
) -> StaticPolicyOutcome<E> {
    // unrelated methods and paths do not touch the policy quota or stores
    let regular = method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD");
    if !regular && method != "OPTIONS" {
        return StaticPolicyOutcome::Continue;
    }
    let Some(route) = admit(pathname) else {
        return StaticPolicyOutcome::Continue;
    };
    // cache classification uses the original path, not the route alias
    let cache = cache::classify(pathname).headers();
    // automatic OPTIONS answers without invoking either the limiter or route handlers
    if !regular {
        return StaticPolicyOutcome::Options(StaticOptions { cache });
    }
    let quota = effects.take_policy_slot();
    // all six leaves stop before any data access on quota refusal
    if quota.blocked {
        return policy_refusal(method, freshness, cache, quota);
    }
    let representation = match route {
        Route::Robots => prepare_robots(effects)
            .await
            .map(|body| (PLAIN_TEXT, body))
            .map_err(StaticPolicyFailure::Read),
        Route::Sitemap => generate_sitemap(effects)
            .await
            .map(|xml| ("text/xml; charset=utf-8", xml.into_bytes()))
            .map_err(StaticPolicyFailure::Sitemap),
        Route::Llms => prepare_llms(llms_override_path, effects)
            .await
            .map(|body| (PLAIN_TEXT, body))
            .map_err(StaticPolicyFailure::Read),
        Route::File(document) => read_static_policy_file(document, effects),
        Route::AssetLinks => {
            // this representation is constant and never touches public content
            let (body, tag) = assetlinks_representation();
            return frozen_response(
                method,
                "application/json; charset=utf-8",
                body.as_bytes(),
                tag,
                freshness,
                cache,
                quota,
            );
        }
    };
    match representation {
        Ok((media, body)) => response(method, 200, media, body, freshness, cache, quota),
        Err(failure) => StaticPolicyOutcome::Forward {
            failure,
            cache,
            quota,
        },
    }
}
