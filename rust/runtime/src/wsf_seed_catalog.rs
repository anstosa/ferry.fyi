//! Exact build-time normalization for only the bundled WSF seed vocabulary.

use ferry_application::{
    jobs::{
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_camera_model_cache::WsfCameraTitleComparator,
        wsf_terminal_static_authority::WsfTerminalStaticAuthority,
    },
    ssr::route_match::get_public_ssr_host_profile,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fmt::Write,
};

const HOME_ORIGIN: &str = "https://ferry.fyi";

#[derive(Debug, Eq, PartialEq)]
pub(super) struct SeedCatalogError;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct SeedCatalog {
    source_sha256: String,
    terminal_override_sha256: String,
    camera_override_sha256: String,
    html: HashMap<String, String>,
    landing_urls: HashSet<String>,
    terminal_names: HashMap<String, usize>,
    camera_titles: HashMap<String, usize>,
    aliases: HashMap<String, String>,
    #[serde(skip)]
    live_html: bool,
}

impl SeedCatalog {
    /// Require the artifact to match the three current canonical data inputs.
    pub(super) fn bundled() -> Result<Self, SeedCatalogError> {
        let catalog: Self = serde_json::from_slice(include_bytes!("../data/wsf-seed-catalog.json"))
            .map_err(|_| SeedCatalogError)?;
        // changed seed and overrides need the supported build-time generator
        if catalog.source_sha256 != hash(include_bytes!("../../../shared/data/wsf-core.json"))
            || catalog.terminal_override_sha256
                != hash(include_bytes!("../../../shared/data/terminals.json"))
            || catalog.camera_override_sha256
                != hash(include_bytes!("../../../shared/data/cameras.json"))
            || catalog.html.is_empty()
            || catalog.landing_urls.is_empty()
        {
            return Err(SeedCatalogError);
        }
        Ok(catalog)
    }

    /// Compare only effective names from the current generated seed order.
    pub(super) fn compare_terminal_names(
        &self,
        left: &str,
        right: &str,
    ) -> Result<Ordering, SeedCatalogError> {
        compare(&self.terminal_names, left, right)
    }

    /// Permit dynamic provider content only after the signed seed has been hydrated.
    pub(super) fn enable_live_html(&mut self) {
        self.live_html = true;
    }
}

/// Resolve one checked-in localeCompare rank without inventing unknown ranks.
fn compare(
    ranks: &HashMap<String, usize>,
    left: &str,
    right: &str,
) -> Result<Ordering, SeedCatalogError> {
    Ok(ranks
        .get(left)
        .ok_or(SeedCatalogError)?
        .cmp(ranks.get(right).ok_or(SeedCatalogError)?))
}

/// Use the same byte hash as the source generation emitter.
fn hash(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(64);
    // hash output formatting cannot fail for a String
    for byte in Sha256::digest(bytes) {
        write!(&mut output, "{byte:02x}").expect("format SHA256");
    }
    output
}

impl WsfCameraTitleComparator for SeedCatalog {
    type Error = SeedCatalogError;

    /// Preserve relative title order and exact ties from the installed JS runtime.
    fn compare_camera_titles(
        &mut self,
        left: &str,
        right: &str,
    ) -> Result<Ordering, SeedCatalogError> {
        compare(&self.camera_titles, left, right)
    }
}

impl WsfBulletinNormalizationAuthority for SeedCatalog {
    type HtmlError = SeedCatalogError;
    type ParsedUrl = String;

    /// Reuse reviewed seed text and apply the pinned native formatter to new live HTML.
    fn html_to_text(&mut self, html: &str) -> Result<String, SeedCatalogError> {
        if let Some(text) = self.html.get(&hash(html.as_bytes())) {
            return Ok(text.clone());
        }
        if self.live_html {
            return ferry_application::format_public_wsf_html(html, false)
                .map_err(|_| SeedCatalogError);
        }
        Err(SeedCatalogError)
    }

    /// Preserve the first effective alias match in source terminal order.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        self.aliases.get(&alias.to_lowercase()).cloned()
    }

    /// Reuse the already generated canonical terminal slug authority.
    fn static_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        WsfTerminalStaticAuthority
            .public_terminal_slug(terminal_id)
            .map(str::to_owned)
    }

    /// Admit only exact reviewed seed root-relative paths for the canonical origin.
    fn parse_whatwg_url(&mut self, url: &str, base: &str) -> Option<String> {
        (base == HOME_ORIGIN && self.landing_urls.contains(url)).then(|| url.to_owned())
    }

    /// A root-relative seed path cannot introduce a different hostname.
    fn whatwg_hostname(&self, _: &String) -> String {
        "ferry.fyi".to_owned()
    }

    /// The closed seed URL set consists only of pathnames.
    fn whatwg_pathname(&self, path: &String) -> String {
        path.clone()
    }

    /// Reviewed seed landings have no search component.
    fn whatwg_search(&self, _: &String) -> String {
        String::new()
    }

    /// Reviewed seed landings have no fragment.
    fn whatwg_hash(&self, _: &String) -> String {
        String::new()
    }

    /// Install the normalized slug from the canonical typed bulletin owner.
    fn set_whatwg_pathname(&mut self, parsed: &mut String, pathname: &str) {
        *parsed = pathname.to_owned();
    }

    /// Serialize the admitted pathname at the same pinned origin.
    fn whatwg_href(&self, pathname: &String) -> String {
        format!("{HOME_ORIGIN}{pathname}")
    }

    /// Keep the normalizer's existing public-host selection semantics.
    fn is_ferry_fyi_public_host(&mut self, hostname: &str) -> bool {
        matches!(
            get_public_ssr_host_profile(Some(hostname)),
            Some(ferry_application::ssr::document_cache::HostProfile::FerryFyi)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wsf_seed_input::WsfSeedInput;

    /// Admit exactly the bundled raw notices and fail closed on unknown dynamic input.
    #[test]
    fn covers_the_bundled_seed_without_a_general_html_or_url_adapter() {
        let mut catalog = SeedCatalog::bundled().unwrap();
        let seed = WsfSeedInput::bundled().unwrap();
        let records = seed.terminal_records();
        let bulletins = records
            .iter()
            .flat_map(|terminal| terminal.data.raw_bulletins());
        let mut count = 0;
        // every bundled notice has a previously approved HTML and URL conversion
        for bulletin in bulletins {
            assert!(
                !catalog
                    .html_to_text(&bulletin.body_html)
                    .unwrap()
                    .is_empty()
            );
            let path = bulletin.url.as_str();
            let parsed = catalog.parse_whatwg_url(path, HOME_ORIGIN).unwrap();
            assert_eq!(catalog.whatwg_pathname(&parsed), path);
            count += 1;
        }
        assert_eq!(count, 47);
        assert_eq!(
            catalog.html_to_text("<p>not in the bundled seed</p>"),
            Err(SeedCatalogError)
        );
        assert_eq!(
            catalog.parse_whatwg_url("https://ferry.fyi/1/alerts", HOME_ORIGIN),
            None
        );
        assert_eq!(
            catalog.compare_terminal_names("Bainbridge", "unknown"),
            Err(SeedCatalogError)
        );
        // live updates retain converter parity without expanding seed authority
        catalog.enable_live_html();
        assert_eq!(
            catalog.html_to_text("<p>Detour &amp; delays</p>").unwrap(),
            "Detour & delays"
        );
    }
}
