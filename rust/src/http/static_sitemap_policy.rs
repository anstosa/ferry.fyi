//! Live sitemap response, audited against the canonical generated SEO policy.

use super::static_policy_documents::join_policy_reads;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
};

#[path = "generated_sitemap_contract.rs"]
mod contract;

/// Minimal projection of a canonical terminal or mate used by shared SEO.
#[derive(Clone, Debug)]
pub struct SeoPlace {
    pub id: String,
    pub name: String,
    pub slug: String,
}

/// Keep the terminal's current mates in source order.
#[derive(Clone, Debug)]
pub struct SitemapTerminal {
    pub place: SeoPlace,
    pub mates: Vec<SeoPlace>,
}

/// The only public vessel fields referenced by the shared SEO description.
#[derive(Clone, Debug)]
pub struct SitemapVessel {
    pub id: String,
    pub name: String,
}

/// A stored canonical path paired with its release-owned description.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SitemapSeoEntry {
    pub canonical_path: String,
    pub description: String,
}

/// Typed private failure from the live sitemap construction.
#[derive(Debug, Eq, PartialEq)]
pub enum SitemapError<E> {
    Effect(E),
    NoTerminals,
    UnclassifiedPath,
    DescriptionAudit(String),
}

/// Effects must come from the same live stores as the canonical Node response.
///
/// The adapter must not cancel a started feature or content read when its
/// result is dropped after the sibling fails, as with Promise.all.
pub trait StaticSitemapEffects {
    type Error;

    /// Return the currently cached terminal entries in JavaScript object-entry order.
    fn read_terminals(
        &self,
    ) -> impl Future<Output = Result<Vec<SitemapTerminal>, Self::Error>> + Send;

    /// Return the current vessel entries in JavaScript object-entry order.
    fn read_vessels(&self) -> Result<Vec<SitemapVessel>, Self::Error>;

    /// Preserve the source log at the start of generation after nonempty admission.
    fn note_generation(&self);

    /// Start the usual public feature read; issued effects must survive consumer exit.
    fn read_leaderboard_feature(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;

    /// Start the current public content read, including its ordinary dependencies.
    fn read_leaderboard_indexing(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send;
}

/// Generate the full document from the live ordered inputs, never a frozen route snapshot.
pub async fn generate_sitemap<F: StaticSitemapEffects>(
    effects: &F,
) -> Result<String, SitemapError<F::Error>> {
    let terminals = effects
        .read_terminals()
        .await
        .map_err(SitemapError::Effect)?;
    let vessels = effects.read_vessels().map_err(SitemapError::Effect)?;
    if terminals.is_empty() {
        return Err(SitemapError::NoTerminals);
    }
    effects.note_generation();
    let include_leaderboards = read_gates(effects).await.map_err(SitemapError::Effect)?;
    let entries = sitemap_entries(&terminals, &vessels, include_leaderboards)
        .ok_or(SitemapError::UnclassifiedPath)?;
    audit_sitemap_descriptions(&entries).map_err(SitemapError::DescriptionAudit)?;
    Ok(write_xml(&entries))
}

/// Poll both independent reads even when the first settles with an error.
async fn read_gates<F: StaticSitemapEffects>(effects: &F) -> Result<bool, F::Error> {
    let (enabled, indexable) = join_policy_reads(
        effects.read_leaderboard_feature(),
        effects.read_leaderboard_indexing(),
    )
    .await?;
    Ok(enabled && indexable)
}

/// Substitutions are generated from the shared TS functions, not a copied description table.
#[derive(Clone, Copy)]
enum Part {
    Text(&'static str),
    Departure,
    Arrival,
}

/// Render each template once without reinterpreting a value as a template.
fn description(parts: &[Part], departure: &str, arrival: &str) -> String {
    let mut description = String::new();
    for part in parts {
        description.push_str(match part {
            Part::Text(text) => text,
            Part::Departure => departure,
            Part::Arrival => arrival,
        });
    }
    description
}

/// Keep fixed paths, terminal mates, route views, terminal pages and boards in source order.
pub fn sitemap_entries(
    terminals: &[SitemapTerminal],
    vessels: &[SitemapVessel],
    include_leaderboards: bool,
) -> Option<Vec<SitemapSeoEntry>> {
    let mut entries: Vec<_> = contract::FIXED
        .iter()
        .map(|(path, desc)| SitemapSeoEntry {
            canonical_path: (*path).into(),
            description: (*desc).into(),
        })
        .collect();
    let [("schedule", schedule), views @ ..] = contract::ROUTES else {
        return None;
    };
    for terminal in terminals {
        // slugs are projected separately from checked-in terminal routing facts
        if !terminal.mates.is_empty() {
            validate_slug(&terminal.place.slug)?;
        }
        let mut routes = Vec::with_capacity(terminal.mates.len());
        for mate in &terminal.mates {
            validate_slug(&mate.slug)?;
            let base = if terminal.mates.len() == 1 {
                format!("/{}", terminal.place.slug)
            } else {
                format!("/{}/{}", terminal.place.slug, mate.slug)
            };
            entries.push(SitemapSeoEntry {
                canonical_path: base.clone(),
                description: description(schedule, &terminal.place.name, &mate.name),
            });
            routes.push((base, mate));
        }
        // write all schedule pages for this terminal before its first tab
        for (base, mate) in routes {
            for (view, words) in views {
                entries.push(SitemapSeoEntry {
                    canonical_path: format!("{base}/{view}"),
                    description: description(words, &terminal.place.name, &mate.name),
                });
            }
        }
        if !terminal.mates.is_empty() {
            entries.push(SitemapSeoEntry {
                canonical_path: format!("/{}/terminal", terminal.place.slug),
                description: description(contract::TERMINAL, &terminal.place.name, ""),
            });
        }
    }
    if include_leaderboards {
        entries.push(SitemapSeoEntry {
            canonical_path: "/leaderboards".into(),
            description: contract::BOARD_DESCRIPTION.into(),
        });
        for terminal in terminals {
            entries.push(board_entry(
                "terminals",
                &terminal.place.id,
                &terminal.place.name,
                contract::TERMINAL_BOARD,
            ));
        }
        for vessel in vessels {
            entries.push(board_entry(
                "vessels",
                &vessel.id,
                &vessel.name,
                contract::VESSEL_BOARD,
            ));
        }
    }
    Some(entries)
}

/// Reject noncanonical route segments without ever constructing a different origin.
fn validate_slug(slug: &str) -> Option<()> {
    (!slug.is_empty()
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'))
    .then_some(())
}

/// Render a trusted public identifier using the exact encodeURIComponent set.
fn board_entry(category: &str, id: &str, name: &str, template: &[Part]) -> SitemapSeoEntry {
    let mut canonical_path = format!("/leaderboards/{category}/");
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            canonical_path.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            canonical_path.push('%');
            canonical_path.push(char::from(HEX[usize::from(byte >> 4)]));
            canonical_path.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    SitemapSeoEntry {
        canonical_path,
        description: description(template, name, ""),
    }
}

/// Keep the exact checked-in review failures before publishing any generated URL.
pub fn audit_sitemap_descriptions(entries: &[SitemapSeoEntry]) -> Result<(), String> {
    let mut failures = Vec::new();
    let mut owners = HashMap::<String, &str>::new();
    let paths: HashSet<_> = entries
        .iter()
        .map(|entry| entry.canonical_path.as_str())
        .collect();
    for (reviews, reason) in [
        (contract::SHORT, "stale short-description rationale"),
        (contract::LONG, "stale long-description review"),
    ] {
        for (path, _) in reviews {
            if !paths.contains(path) {
                failures.push(format!("{path}: {reason}"));
            }
        }
    }
    for entry in entries {
        let path = entry.canonical_path.as_str();
        let trimmed = entry.description.trim_matches(js_space);
        if trimmed.is_empty() {
            failures.push(format!("{path}: empty description"));
            continue;
        }
        let normalized = normalize_description(trimmed);
        if let Some(owner) = owners
            .get(&normalized)
            .copied()
            .filter(|owner| !owner.is_empty())
        {
            failures.push(format!("{path}: normalized description duplicates {owner}"));
        } else {
            owners.insert(normalized, path);
        }
        let length = trimmed.encode_utf16().count();
        if length < contract::MIN_ABSOLUTE {
            failures.push(format!("{path}: description is {length} characters"));
        } else if length < contract::MIN_TARGET {
            if !has_review(contract::SHORT, path) {
                failures.push(format!(
                    "{path}: {length}-character description needs a checked-in rationale"
                ));
            }
        } else if length > contract::MAX_UNREVIEWED && !has_review(contract::LONG, path) {
            failures.push(format!(
                "{path}: {length}-character description needs editorial review"
            ));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "SEO description audit failed:\n{}",
            failures.join("\n")
        ))
    }
}

/// Collapse ECMAScript whitespace before applying default Unicode lowercase.
fn normalize_description(trimmed: &str) -> String {
    let mut collapsed = String::with_capacity(trimmed.len());
    for word in trimmed.split(js_space).filter(|word| !word.is_empty()) {
        if !collapsed.is_empty() {
            collapsed.push(' ');
        }
        collapsed.push_str(word);
    }
    collapsed.to_lowercase()
}

/// Treat a note as a review only when its trimmed editorial content is nonempty.
fn has_review(reviews: &[(&str, &str)], path: &str) -> bool {
    reviews
        .iter()
        .any(|(reviewed, note)| *reviewed == path && !note.trim_matches(js_space).is_empty())
}

/// Match the exact JavaScript whitespace used by description audit and review notes.
fn js_space(character: char) -> bool {
    matches!(
        character, '\t'..='\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// Serialize only admitted canonical same-origin paths in SitemapStream's exact framing.
fn write_xml(entries: &[SitemapSeoEntry]) -> String {
    let mut xml = String::with_capacity(contract::XML_PREFIX.len() + entries.len() * 110);
    xml.push_str(contract::XML_PREFIX);
    for entry in entries {
        xml.push_str("<url><loc>");
        xml.push_str(contract::ORIGIN);
        let path = &entry.canonical_path;
        // encodeURIComponent leaves dot segments; WHATWG URL resolves them before XML.
        if let Some(parent) = path.strip_suffix("/..") {
            xml.push_str(parent.rsplit_once('/').map_or("", |(base, _)| base));
            xml.push('/');
        } else if let Some(parent) = path.strip_suffix("/.") {
            xml.push_str(parent);
            xml.push('/');
        } else {
            // generated paths and the component encoder admit no XML metacharacters
            xml.push_str(path);
        }
        xml.push_str("</loc><lastmod>");
        xml.push_str(contract::UTC_DATE);
        xml.push_str("</lastmod></url>");
    }
    xml.push_str("</urlset>");
    xml
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::{poll_fn, ready},
        pin::pin,
        sync::atomic::{AtomicU8, Ordering::Relaxed},
        task::{Context, Poll, Waker},
    };

    struct DeferredGates {
        polled: AtomicU8,
    }

    impl StaticSitemapEffects for DeferredGates {
        type Error = &'static str;

        /// Leave the unrelated terminal store unimplemented in this fixture.
        fn read_terminals(
            &self,
        ) -> impl Future<Output = Result<Vec<SitemapTerminal>, Self::Error>> + Send {
            ready(Err("gate fixture excludes terminals"))
        }

        /// Leave the unrelated vessel store unimplemented in this fixture.
        fn read_vessels(&self) -> Result<Vec<SitemapVessel>, Self::Error> {
            Err("gate fixture excludes vessels")
        }

        /// This narrower test should not initiate a generation log.
        fn note_generation(&self) {
            panic!("gate fixture excludes generation")
        }

        /// Fail the first future exactly when it is actually polled.
        fn read_leaderboard_feature(
            &self,
        ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
            poll_fn(|_| {
                self.polled.fetch_or(1, Relaxed);
                Poll::Ready(Err("feature"))
            })
        }

        /// Start the sibling read lazily so a missing poll is detectable.
        fn read_leaderboard_indexing(
            &self,
        ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
            poll_fn(|_| {
                self.polled.fetch_or(2, Relaxed);
                Poll::Pending
            })
        }
    }

    /// Preserve both start attempts without waiting for the sibling on failure.
    #[test]
    fn first_rejection_does_not_prevent_polling_the_sibling() {
        let fixture = DeferredGates {
            polled: AtomicU8::new(0),
        };
        let mut gates = pin!(read_gates(&fixture));
        assert_eq!(
            gates.as_mut().poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Err("feature"))
        );
        assert_eq!(fixture.polled.load(Relaxed), 3);
    }
}
