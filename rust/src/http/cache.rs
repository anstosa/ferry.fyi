//! Classify the unchanged parsed path before route alias matching.

#[path = "../discovery/cache_contract.rs"]
mod contract;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CachePolicy {
    Discovery,
    Live,
    RouteOwned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CacheHeaders {
    pub cache_control: Option<&'static str>,
    pub cdn_cache_control: Option<&'static str>,
    pub surrogate_control: Option<&'static str>,
}

impl CachePolicy {
    /// Give the three downstream cache headers one consistent value when set.
    pub fn headers(self) -> CacheHeaders {
        let value = match self {
            Self::Discovery => Some(contract::DISCOVERY_CACHE_CONTROL),
            Self::Live => Some(contract::NO_STORE_CACHE_CONTROL),
            Self::RouteOwned => None,
        };
        CacheHeaders {
            cache_control: value,
            cdn_cache_control: value,
            surrogate_control: value,
        }
    }
}

/// Match the case-sensitive Node classifier over the parsed path only.
pub fn classify(path: &str) -> CachePolicy {
    // serve only the exact curated discovery paths from shared cache
    if contract::DISCOVERY_PATHS.contains(&path) {
        return CachePolicy::Discovery;
    }
    // ota owns its own headers, but similarly named unrelated api paths are live
    if path.starts_with("/api/") && path != "/api/ota" && !path.starts_with("/api/ota/") {
        return CachePolicy::Live;
    }
    CachePolicy::RouteOwned
}
