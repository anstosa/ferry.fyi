//! Resolve the production asset middleware without opening a response stream.

use super::{
    response_location::{encode_location, push_escaped_html},
    static_asset::StaticAssetRequest,
    static_file_response::{
        PublishedFile, StaticFileDelivery, StaticFileMetadataError, plan_published_file,
    },
};
use std::borrow::Cow;

/// Parsed original target components retained separately from the mounted path.
#[derive(Clone, Copy, Debug)]
pub struct OriginalAssetTarget<'a> {
    pub pathname: &'a str,
    pub search: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

/// Stat result from the published distribution, not an arbitrary file root.
#[derive(Debug, Eq, PartialEq)]
pub enum AssetStat<F> {
    Missing,
    Directory,
    File {
        byte_count: u64,
        modified_ms: i64,
        source: F,
    },
}

/// Only normalized non-hidden relative names can enter the distribution store.
pub trait PublishedAssetStore {
    type File;
    type Error;

    /// Resolve a file-size/time pair and a source bound to that same identity.
    ///
    /// The store enforces distribution containment when opening the source.
    /// Missing, not-a-directory and name-too-long are normal missing results;
    /// other failures must be forwarded to the outer error handler.
    fn stat_published(&mut self, relative_path: &str)
    -> Result<AssetStat<Self::File>, Self::Error>;
}

/// Exact serve-static directory redirect fields before output compression.
#[derive(Debug, Eq, PartialEq)]
pub struct DirectoryRedirect {
    pub location: String,
    pub content_length: usize,
    pub body: Option<String>,
}

impl DirectoryRedirect {
    pub const STATUS: u16 = 301;
    pub const CONTENT_TYPE: &str = "text/html; charset=UTF-8";
    pub const CONTENT_SECURITY_POLICY: &str = "default-src 'none'";
    pub const CONTENT_TYPE_OPTIONS: &str = "nosniff";
}

/// A route may continue only until a concrete asset or a hard error is observed.
#[derive(Debug, Eq, PartialEq)]
pub enum AssetLookup<F, E> {
    Continue,
    Directory(DirectoryRedirect),
    File {
        delivery: StaticFileDelivery,
        source: Option<F>,
    },
    Failed(AssetLookupFailure<E>),
}

/// Preserve hard I/O failures separately from rejected or missing routes.
#[derive(Debug, Eq, PartialEq)]
pub enum AssetLookupFailure<E> {
    Store(E),
    Metadata(StaticFileMetadataError),
}

/// Select the exact file or directory response before browser navigation.
pub fn lookup_published_asset<S: PublishedAssetStore>(
    mounted_path: &str,
    original: OriginalAssetTarget<'_>,
    request: StaticAssetRequest<'_>,
    store: &mut S,
) -> AssetLookup<S::File, S::Error> {
    // serve-static never looks up an asset for a method other than GET or HEAD
    if !matches!(request.method, "GET" | "HEAD") {
        return AssetLookup::Continue;
    }
    let sender_path = if mounted_path == "/" && !original.pathname.ends_with('/') {
        ""
    } else {
        mounted_path
    };
    // malformed URI data and non-public path components fall through without a stat
    let Some(path) = public_path(sender_path) else {
        return AssetLookup::Continue;
    };
    let stat = match store.stat_published(&path.name) {
        Ok(stat) => stat,
        Err(error) => return AssetLookup::Failed(AssetLookupFailure::Store(error)),
    };
    match stat {
        AssetStat::Missing => AssetLookup::Continue,
        // the directory sender checks the original undecoded slash
        AssetStat::Directory if !sender_path.ends_with('/') => {
            AssetLookup::Directory(directory_redirect(original, request.method))
        }
        AssetStat::Directory => AssetLookup::Continue,
        AssetStat::File { .. } if path.trailing_slash => AssetLookup::Continue,
        AssetStat::File {
            byte_count,
            modified_ms,
            source,
        } => match plan_published_file(
            PublishedFile {
                relative_path: &path.name,
                byte_count,
                modified_ms,
            },
            request,
        ) {
            Ok(delivery) => AssetLookup::File {
                // HEAD and terminal condition/range responses may never open the source
                source: matches!(delivery, StaticFileDelivery::Send { read: Some(_), .. })
                    .then_some(source),
                delivery,
            },
            Err(error) => AssetLookup::Failed(AssetLookupFailure::Metadata(error)),
        },
    }
}

struct PublicPath<'a> {
    name: Cow<'a, str>,
    trailing_slash: bool,
}

/// Decode once and reject invalid UTF-8 or NUL instead of replacing input.
fn decode_path(path: &str) -> Option<Cow<'_, str>> {
    let Some(first) = path.bytes().position(|byte| byte == b'%') else {
        return (!path.as_bytes().contains(&0)).then_some(Cow::Borrowed(path));
    };
    let mut decoded = Vec::with_capacity(path.len());
    decoded.extend_from_slice(&path.as_bytes()[..first]);
    let mut source = path.as_bytes()[first..].iter().copied();
    // read exactly one pair of digits for every percent mark
    while let Some(byte) = source.next() {
        let original = if byte == b'%' {
            let high = (source.next()? as char).to_digit(16)? as u8;
            let low = (source.next()? as char).to_digit(16)? as u8;
            (high << 4) | low
        } else {
            byte
        };
        decoded.push(original);
    }
    if decoded.contains(&0) {
        return None;
    }
    String::from_utf8(decoded).ok().map(Cow::Owned)
}

/// Apply the sender's rooted POSIX path normalization without joining a disk path.
fn public_path(path: &str) -> Option<PublicPath<'_>> {
    let decoded = decode_path(path)?;
    let trailing_slash = decoded.ends_with('/');
    let raw = decoded.trim_matches('/');
    // the common already canonical path does not allocate
    let needs_normalization =
        raw.contains("//") || raw.split('/').any(|segment| matches!(segment, "." | ".."));
    let name = if needs_normalization {
        let mut clean = String::with_capacity(raw.len());
        // pop only complete segments and refuse any walk beyond the root
        for part in raw.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if clean.is_empty() {
                        return None;
                    }
                    clean.truncate(clean.rfind('/').unwrap_or(0));
                }
                _ => {
                    if !clean.is_empty() {
                        clean.push('/');
                    }
                    clean.push_str(part);
                }
            }
        }
        Cow::Owned(clean)
    } else {
        match decoded {
            Cow::Borrowed(path) => Cow::Borrowed(path.trim_matches('/')),
            Cow::Owned(mut path) => {
                path.truncate(path.trim_end_matches('/').len());
                path.drain(..path.len() - path.trim_start_matches('/').len());
                Cow::Owned(path)
            }
        }
    };
    // Linux treats backslash as a filename byte, but send checks both separators
    if name.split(['/', '\\']).any(|part| part == "..")
        || name
            .split('/')
            .any(|part| part.len() > 1 && part.starts_with('.'))
    {
        return None;
    }
    Some(PublicPath {
        name,
        trailing_slash,
    })
}

/// Direct an existing directory to its slash form without changing origins.
fn directory_redirect(original: OriginalAssetTarget<'_>, method: &str) -> DirectoryRedirect {
    let mut destination = String::with_capacity(original.pathname.len() + 1);
    // collapse the original leading slashes and retain the path's original spelling
    destination.push('/');
    for character in original.pathname.trim_start_matches('/').chars() {
        match character {
            '?' => destination.push_str("%3F"),
            '#' => destination.push_str("%23"),
            // unlike the legacy sender, never let a literal pathname separator
            // be reinterpreted as a network-path redirect by the browser
            '\\' => destination.push_str("%5C"),
            _ => destination.push(character),
        }
    }
    // a slash-only pathname already ended in the redirect slash after collapse
    if !original.pathname.trim_start_matches('/').is_empty() {
        destination.push('/');
    }
    if let Some(search) = original.search {
        for character in search.chars() {
            if character == '#' {
                destination.push_str("%23");
            } else {
                destination.push(character);
            }
        }
    }
    if let Some(fragment) = original.fragment {
        destination.push_str(fragment);
    }
    let location = encode_location(&destination);
    let mut body = String::with_capacity(143 + location.len());
    body.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Redirecting</title>\n</head>\n<body>\n<pre>Redirecting to ");
    push_escaped_html(&mut body, &location);
    body.push_str("</pre>\n</body>\n</html>\n");
    DirectoryRedirect {
        location,
        content_length: body.len(),
        body: (method != "HEAD").then_some(body),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Published POSIX names must not let URL parsing change the response origin.
    #[test]
    fn directory_locations_keep_escaped_literal_backslashes() {
        let redirect = directory_redirect(
            OriginalAssetTarget {
                pathname: r"//\fixture",
                search: Some("?source=fixture"),
                fragment: None,
            },
            "GET",
        );
        assert_eq!(redirect.location, "/%5Cfixture/?source=fixture");
        assert_eq!(
            redirect
                .body
                .expect("GET has a body")
                .matches("/%5Cfixture/?source=fixture")
                .count(),
            1
        );
    }
}
