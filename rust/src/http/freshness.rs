//! The existing common freshness decision for buffered and file responses.

#[derive(Clone, Copy, Debug, Default)]
pub struct ResponseEntity<'a> {
    pub etag: Option<&'a str>,
    pub last_modified_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Freshness<'a> {
    pub if_none_match: Option<&'a str>,
    pub if_modified_since_ms: Option<i64>,
    pub cache_control: Option<&'a str>,
}

/// Request-local parsed response fields bound when ingress selects an owner.
#[derive(Clone, Copy, Debug, Default)]
pub struct HttpIngressResponseContext<'request> {
    pub accept: Option<&'request str>,
    pub freshness: Freshness<'request>,
}

impl Freshness<'_> {
    /// Compares emitted validators with request freshness in the existing order.
    pub fn matches(self, entity: ResponseEntity<'_>) -> bool {
        let none_match = nonempty(self.if_none_match);
        // ordinary requests have no freshness work even when they send cache-control
        if none_match.is_none() && self.if_modified_since_ms.is_none() {
            return false;
        }
        // no-cache is recognized only as the existing complete case-sensitive directive
        if self.cache_control.is_some_and(|directives| {
            directives
                .split(',')
                .any(|directive| directive.trim_matches(js_space) == "no-cache")
        }) {
            return false;
        }
        // a non-empty none-match suppresses modified-since even if no tags match
        if let Some(none_match) = none_match {
            return none_match == "*"
                || nonempty(entity.etag)
                    .is_some_and(|etag| contains_matching_token(none_match, etag));
        }
        entity
            .last_modified_ms
            .zip(self.if_modified_since_ms)
            .is_some_and(|(emitted, client)| emitted <= client)
    }
}

/// Matches the response status ranges permitted to revalidate as 304.
pub fn is_cacheable_status(status: u16) -> bool {
    (200..300).contains(&status) || status == 304
}

/// Treats empty header values as absent without changing literal comparison.
pub fn nonempty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

/// Reproduces the installed sender's weak-tag compatibility and ASCII-space trimming.
pub fn contains_matching_token(list: &str, etag: &str) -> bool {
    list.split(',').any(|token| {
        let token = token.trim_matches(' ');
        token == etag
            || token.strip_prefix("W/") == Some(etag)
            || etag.strip_prefix("W/") == Some(token)
    })
}

/// Matches JavaScript's whitespace class around Cache-Control directives.
fn js_space(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{0085}') || ch == '\u{feff}'
}
