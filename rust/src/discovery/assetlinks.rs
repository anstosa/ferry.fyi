//! Static Android App Links JSON emitted by the current dynamic policy route.

#[path = "assetlinks_contract.rs"]
mod contract;
use super::selection;

const PATH: &str = "/.well-known/assetlinks.json";

/// The source-generated immutable bytes and exact strong tag used by HTTP.
pub const fn assetlinks_representation() -> (&'static str, &'static str) {
    (contract::BODY, contract::ETAG)
}

#[derive(Debug, Eq, PartialEq)]
pub struct AssetLinksResponse {
    pub content_type: &'static str,
    pub cache_control: Option<&'static str>,
    pub etag: &'static str,
    pub content_length: usize,
    pub body: &'static str,
}

/// Select the fixed representation from parsed origin-form request metadata.
pub fn get_assetlinks(method: &str, target: &str) -> Option<AssetLinksResponse> {
    let selection = selection::recognize(method, target, PATH)?;
    let (body, etag) = assetlinks_representation();
    Some(AssetLinksResponse {
        content_type: "application/json; charset=utf-8",
        cache_control: selection.cache_control,
        etag,
        content_length: body.len(),
        body: match selection.head {
            true => "",
            false => body,
        },
    })
}
