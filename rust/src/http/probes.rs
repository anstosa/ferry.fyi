//! Application response fields for the two named web probes.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProbeResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub cache_control: Option<&'static str>,
    pub etag: Option<&'static str>,
    pub allow: Option<&'static str>,
    pub content_type_options: Option<&'static str>,
    pub retry_after: Option<&'static str>,
    pub content_length: usize,
    pub body: &'static [u8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProbeRoute {
    Health,
    Ready,
    Options,
}

/// Select the probe route or its automatic OPTIONS before HTTPS policy.
pub fn recognize_probe(method: &str, path: &str) -> Option<ProbeRoute> {
    // leave other methods to the surrounding application
    if !matches!(method, "GET" | "HEAD" | "OPTIONS") {
        return None;
    }
    let normalized = path.strip_suffix('/').unwrap_or(path);
    // the two named probe paths use the same case matching as express
    if method == "OPTIONS"
        && (normalized.eq_ignore_ascii_case("/healthz")
            || normalized.eq_ignore_ascii_case("/readyz"))
    {
        Some(ProbeRoute::Options)
    } else if normalized.eq_ignore_ascii_case("/healthz") {
        Some(ProbeRoute::Health)
    } else if normalized.eq_ignore_ascii_case("/readyz") {
        Some(ProbeRoute::Ready)
    } else {
        None
    }
}

/// Match the canonical probe routes and their implicit methods.
pub fn handle_probe(method: &str, target: &str, ready: bool) -> Option<ProbeResponse> {
    // express matches the path without its query
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    let route = recognize_probe(method, path)?;
    Some(response_for_probe(route, method, ready))
}

/// Builds a probe response after the request and readiness have been selected.
pub fn response_for_probe(route: ProbeRoute, method: &str, ready: bool) -> ProbeResponse {
    // bind express strong tags to the three fixed bodies without per-request hashing
    let (status, retry_after, body, etag): (u16, _, &[u8], _) = match (route, ready) {
        (ProbeRoute::Health, _) => (200, None, b"ok", "\"2-eoX0dku9ba8cNUXvu/DyeabcC+s\""),
        (ProbeRoute::Ready, true) => (200, None, b"ready", "\"5-dcBTNzDK8feFYcCIP7h7yNmO8Es\""),
        (ProbeRoute::Ready, false) => (
            503,
            Some("5"),
            b"not ready",
            "\"9-lwJY32wfPxstoe0hXIhqNeTxIQE\"",
        ),
        (ProbeRoute::Options, _) => {
            // reproduce the router's raw options response without a probe
            let allow = "GET, HEAD";
            return ProbeResponse {
                status: 200,
                content_type: "text/plain",
                cache_control: None,
                etag: None,
                allow: Some(allow),
                content_type_options: Some("nosniff"),
                retry_after: None,
                content_length: allow.len(),
                body: allow.as_bytes(),
            };
        }
    };
    ProbeResponse {
        status,
        content_type: "text/plain; charset=utf-8",
        cache_control: Some("no-store"),
        etag: Some(etag),
        allow: None,
        content_type_options: None,
        retry_after,
        content_length: body.len(),
        body: match method {
            "HEAD" => b"",
            _ => body,
        },
    }
}
