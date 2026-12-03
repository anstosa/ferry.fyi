//! The dynamic robots document, before surrounding discovery middleware.

#[path = "robots_contract.rs"]
mod contract;
use super::selection;

/// Fields projected from stored JSON; wrong JSON types are represented as absent.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PolicyFields<'a> {
    pub ai_crawlers: Option<&'a str>,
    pub disallow_paths: Option<&'a [Option<&'a str>]>,
}

/// One validated crawler policy backed by the generated finite path set.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NormalizedCrawlerPolicy {
    disallow_ai: bool,
    paths: u64,
}

/// The closed validated AI-crawler setting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CrawlerAccess {
    Allow,
    Disallow,
}

impl NormalizedCrawlerPolicy {
    /// Return the closed validated AI-crawler setting.
    pub const fn ai_crawlers(self) -> CrawlerAccess {
        // preserve the validated two-value source union
        if self.disallow_ai {
            CrawlerAccess::Disallow
        } else {
            CrawlerAccess::Allow
        }
    }

    /// Iterate selected paths once in the generated source allowlist order.
    pub fn disallow_paths(self) -> impl Iterator<Item = &'static str> {
        contract::PATHS
            .iter()
            .enumerate()
            .filter_map(move |(index, path)| {
                // expose only paths represented in the validated finite bitset
                (self.paths & (1 << index) != 0).then_some(*path)
            })
    }

    // append the same sorted and deduplicated general rule list for each group
    fn append_general(self, body: &mut String) {
        // apply the finite path bitset in the generated order
        for path in self.disallow_paths() {
            body.push_str("Disallow: ");
            body.push_str(path);
            body.push('\n');
        }
        body.push_str("Allow: /\n\n");
    }
}

/// Parse request fields through the one generated crawler path authority.
pub fn parse_crawler_policy(raw: PolicyFields<'_>) -> Option<NormalizedCrawlerPolicy> {
    let disallow_ai = match raw.ai_crawlers {
        Some("allow") => false,
        Some("disallow") => true,
        _ => return None,
    };
    let paths = raw.disallow_paths?;
    let mut selected = 0;
    // one invalid entry invalidates the whole policy, not just that entry
    for path in paths {
        let index = path.and_then(|path| contract::PATHS.binary_search(&path).ok())?;
        selected |= 1 << index;
    }
    Some(NormalizedCrawlerPolicy {
        disallow_ai,
        paths: selected,
    })
}

/// Normalize stored fields while defaulting malformed successful JSON.
pub fn normalize_crawler_policy(raw: PolicyFields<'_>) -> NormalizedCrawlerPolicy {
    parse_crawler_policy(raw).unwrap_or_default()
}

#[derive(Debug, Eq, PartialEq)]
pub struct RobotsResponse {
    pub content_type: &'static str,
    pub cache_control: Option<&'static str>,
    pub content_length: usize,
    pub body: String,
}

/// A request selected by the discovery router, with cache-policy case preserved.
#[derive(Clone, Copy, Debug)]
pub struct RobotsRequest {
    head: bool,
    cache_control: Option<&'static str>,
}

impl RobotsRequest {
    /// Match GET and implicit HEAD from already parsed origin-form input.
    pub fn recognize(method: &str, target: &str) -> Option<Self> {
        let selection = selection::recognize(method, target, "/robots.txt")?;
        Some(Self {
            head: selection.head,
            cache_control: selection.cache_control,
        })
    }

    /// Render only after both current public content reads have succeeded.
    pub fn respond<E>(
        self,
        persisted_policy: Result<PolicyFields<'_>, E>,
        announcements_read: Result<(), E>,
    ) -> Result<RobotsResponse, E> {
        let policy = persisted_policy?;
        // the existing service rejects on this otherwise unused read as well
        announcements_read?;
        let mut body = render_robots_text(policy);
        let content_length = body.len();
        // send head metadata for the same representation without a body
        if self.head {
            body.clear();
        }
        Ok(RobotsResponse {
            content_type: "text/plain; charset=utf-8",
            cache_control: self.cache_control,
            content_length,
            body,
        })
    }
}

/// Render the full representation once both public content reads succeeded.
pub fn render_robots_text(fields: PolicyFields<'_>) -> String {
    let policy = normalize_crawler_policy(fields);
    let mut body = String::with_capacity(2048);
    body.push_str(contract::INTRODUCTION);
    // preserve the existing general agent order
    for agent in contract::GENERAL_AGENTS {
        append_agent(&mut body, agent);
        policy.append_general(&mut body);
    }
    // apply the persisted ai toggle only to the named groups
    for agent in contract::AI_AGENTS {
        append_agent(&mut body, agent);
        // do not leak general rules through a disallowed ai group
        if policy.ai_crawlers() == CrawlerAccess::Disallow {
            body.push_str("Disallow: /\n\n");
        } else {
            policy.append_general(&mut body);
        }
    }
    body.push_str(contract::SITEMAP);
    body
}

// append a generated user-agent directive without formatting overhead
fn append_agent(body: &mut String, agent: &str) {
    body.push_str("User-agent: ");
    body.push_str(agent);
    body.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    // cached header matching and head semantics follow their distinct boundaries
    #[test]
    fn recognizes_dynamic_route_and_exact_cache_class() {
        let get = RobotsRequest::recognize("GET", "/robots.txt?sample=1").unwrap();
        let head = RobotsRequest::recognize("HEAD", "/ROBOTS.TXT/").unwrap();
        let fields = PolicyFields::default();
        let get = get.respond::<()>(Ok(fields), Ok(())).unwrap();
        let head = head.respond::<()>(Ok(fields), Ok(())).unwrap();
        assert!(get.cache_control.is_some());
        assert_eq!(get.content_length, head.content_length);
        assert_eq!(head.cache_control, None);
        assert!(head.body.is_empty());
        assert!(RobotsRequest::recognize("POST", "/robots.txt").is_none());
        assert!(RobotsRequest::recognize("GET", "/robots.txt//").is_none());
    }

    // losing either current content read must not publish a successful document
    #[test]
    fn preserves_failures_on_both_read_branches() {
        let request = RobotsRequest::recognize("GET", "/robots.txt").unwrap();
        assert_eq!(
            request.respond(Err("site control"), Ok(())),
            Err("site control")
        );
        assert_eq!(
            request.respond(Ok(PolicyFields::default()), Err("announcements")),
            Err("announcements")
        );
    }

    /// Strict request parsing and stored-value defaulting share one authority.
    #[test]
    fn strict_parse_distinguishes_invalid_fields_from_the_public_default() {
        let invalid = PolicyFields {
            ai_crawlers: Some("disallow"),
            disallow_paths: Some(&[Some("/private")]),
        };
        assert_eq!(parse_crawler_policy(invalid), None);
        assert_eq!(
            normalize_crawler_policy(invalid),
            NormalizedCrawlerPolicy::default()
        );
        let valid = PolicyFields {
            ai_crawlers: Some("disallow"),
            disallow_paths: Some(&[Some("/logout"), Some("/account")]),
        };
        let parsed = parse_crawler_policy(valid).expect("valid generated policy");
        assert_eq!(parsed.ai_crawlers(), CrawlerAccess::Disallow);
        assert_eq!(
            parsed.disallow_paths().collect::<Vec<_>>(),
            ["/account", "/logout"]
        );
    }
}
