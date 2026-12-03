//! Current request selection shared by discovery policy documents.

use super::cache;

pub struct Selection {
    pub head: bool,
    pub cache_control: Option<&'static str>,
}

// match express route aliases but give cache policy the original parsed path
pub fn recognize(method: &str, target: &str, canonical: &str) -> Option<Selection> {
    let head = match method {
        "GET" => false,
        "HEAD" => true,
        _ => return None,
    };
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    let normalized = path.strip_suffix('/').unwrap_or(path);
    // dynamic route matching and cache classification are distinct
    if !normalized.eq_ignore_ascii_case(canonical) {
        return None;
    }
    Some(Selection {
        head,
        cache_control: cache::classify(path).headers().cache_control,
    })
}
