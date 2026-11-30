//! Build the renderer's outer request solely from trusted Rust-owned metadata.

use super::{
    document_cache::HostProfile,
    protocol::{SSR_RENDERER_MAX_FRAME_BYTES, maximum_render_input_bytes, validate_correlation_id},
    route_match::get_public_ssr_host_profile,
};

use super::protocol::generated_renderer_contract::PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS;

const JS_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

/// Report only the invalid envelope boundary, never a URL, template, or snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderEnvelopeError {
    Origin,
    Clock,
    RoutePath,
    Correlation,
    ByteLimit,
}

/// A serialized WHATWG origin admitted by the request's effective-origin adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderOrigin<'a> {
    value: &'a str,
    hostname: &'a str,
    host: HostProfile,
}

impl<'a> RenderOrigin<'a> {
    /// Admit only normalized HTTP(S) origins for supported SSR hosts.
    pub fn from_normalized(value: &'a str) -> Result<Self, RenderEnvelopeError> {
        let (authority, default_port) = if let Some(authority) = value.strip_prefix("https://") {
            (authority, 443)
        } else if let Some(authority) = value.strip_prefix("http://") {
            (authority, 80)
        } else {
            return Err(RenderEnvelopeError::Origin);
        };
        let name = if let Some((name, port)) = authority.split_once(':') {
            // serialized origins omit default ports and noncanonical digit spelling
            if port.is_empty()
                || (port.len() > 1 && port.starts_with('0'))
                || !port.bytes().all(|byte| byte.is_ascii_digit())
                || !port.parse::<u16>().is_ok_and(|port| port != default_port)
            {
                return Err(RenderEnvelopeError::Origin);
            }
            name
        } else {
            authority
        };
        // no path, userinfo, whitespace, or percent escapes belong in a serialized origin
        if !name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'.')
        }) {
            return Err(RenderEnvelopeError::Origin);
        }
        let host = get_public_ssr_host_profile(Some(name)).ok_or(RenderEnvelopeError::Origin)?;
        Ok(Self {
            value,
            hostname: name,
            host,
        })
    }

    /// Keep a warm cache lookup inside the same admitted host profile.
    pub fn host_profile(self) -> HostProfile {
        self.host
    }

    /// Compare transport fields with the prevalidated origin without reparsing it.
    pub fn matches_transport(self, serialized_origin: &str, hostname: &str) -> bool {
        self.value == serialized_origin && self.hostname == hostname
    }
}

/// Prepare JSON escaping once for the pinned template of the current release.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreparedRenderTemplate {
    quoted_json: Box<[u8]>,
}

impl PreparedRenderTemplate {
    /// Refuse a template that cannot fit in a renderer frame before allocating its copy.
    pub fn prepare(template: &str) -> Result<Self, RenderEnvelopeError> {
        let len = json_string_length(template);
        if len > SSR_RENDERER_MAX_FRAME_BYTES {
            return Err(RenderEnvelopeError::ByteLimit);
        }
        let mut quoted_json = Vec::with_capacity(len);
        push_json_string(&mut quoted_json, template);
        Ok(Self {
            quoted_json: quoted_json.into_boxed_slice(),
        })
    }
}

/// Immutable environment for one canonical snapshot attempt.
#[derive(Clone, Copy)]
pub struct RenderEnvironment<'a> {
    pub origin: RenderOrigin<'a>,
    pub rendered_at_ms: u64,
    pub template: &'a PreparedRenderTemplate,
}

/// Capture the exact renderer URL before the snapshot loader is called.
pub(super) struct CanonicalRenderTarget<'a> {
    environment: RenderEnvironment<'a>,
    pathname: &'a str,
    request_url: String,
    correlation_len: usize,
}

impl<'a> CanonicalRenderTarget<'a> {
    /// Bind one canonical path and normalized query to the admitted effective origin.
    pub(super) fn prepare(
        environment: RenderEnvironment<'a>,
        host: HostProfile,
        pathname: &'a str,
        normalized_query: &str,
        correlation: &str,
    ) -> Result<Self, RenderEnvelopeError> {
        validate_correlation_id(correlation).map_err(|_| RenderEnvelopeError::Correlation)?;
        if environment.origin.host != host {
            return Err(RenderEnvelopeError::Origin);
        }
        if environment.rendered_at_ms > JS_MAX_SAFE_INTEGER {
            return Err(RenderEnvelopeError::Clock);
        }
        if !canonical_path_is_safe(pathname) {
            return Err(RenderEnvelopeError::RoutePath);
        }
        let origin = environment.origin.value;
        let url_bytes = origin
            .len()
            .saturating_add(pathname.len())
            .saturating_add(normalized_query.len())
            .saturating_add(usize::from(!normalized_query.is_empty()));
        // reject an impossible URL/template pair before allocation or snapshot access
        if url_bytes.saturating_add(environment.template.quoted_json.len())
            > maximum_render_input_bytes(correlation.len())
        {
            return Err(RenderEnvelopeError::ByteLimit);
        }
        let mut request_url = String::with_capacity(url_bytes);
        request_url.push_str(origin);
        request_url.push_str(pathname);
        // the projected query already uses the canonical URLSearchParams representation
        if !normalized_query.is_empty() {
            request_url.push('?');
            request_url.push_str(normalized_query);
        }
        Ok(Self {
            environment,
            pathname,
            request_url,
            correlation_len: correlation.len(),
        })
    }

    /// The loader and renderer use this same canonical URL.
    pub(super) fn request_url(&self) -> &str {
        &self.request_url
    }

    /// Add exactly one already-validated snapshot and the release-owned outer fields.
    pub(super) fn serialize(&self, snapshot: &[u8]) -> Result<Vec<u8>, RenderEnvelopeError> {
        let now = self.environment.rendered_at_ms.to_string();
        let host = match self.environment.origin.host {
            HostProfile::FerryFyi => "ferry.fyi",
            HostProfile::HowManyBoatsToday => "howmanyboats.today",
        };
        let values = [
            self.request_url.as_str(),
            self.environment.origin.value,
            host,
            self.pathname,
        ];
        let count = PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS
            .iter()
            .map(|field| field.len())
            .chain(values.iter().map(|value| json_string_length(value)))
            .chain([
                now.len(),
                self.environment.template.quoted_json.len(),
                snapshot.len(),
            ])
            .fold(0usize, usize::saturating_add);
        if count > maximum_render_input_bytes(self.correlation_len) {
            return Err(RenderEnvelopeError::ByteLimit);
        }
        let mut output = Vec::with_capacity(count);
        output.extend_from_slice(PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS[0]);
        output.extend_from_slice(now.as_bytes());
        // serialize in the same order as the Node runtime hands data to the renderer
        for (field, value) in PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS[1..5]
            .iter()
            .zip(values)
        {
            output.extend_from_slice(field);
            push_json_string(&mut output, value);
        }
        output.extend_from_slice(PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS[5]);
        output.extend_from_slice(snapshot);
        output.extend_from_slice(PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS[6]);
        output.extend_from_slice(&self.environment.template.quoted_json);
        output.extend_from_slice(PUBLIC_SSR_RENDER_INPUT_JSON_FRAGMENTS[7]);
        debug_assert_eq!(output.len(), count);
        Ok(output)
    }
}

/// Only a bounded canonical path can be appended to the normalized origin.
fn canonical_path_is_safe(path: &str) -> bool {
    if !path.starts_with('/') || path.starts_with("//") {
        return false;
    }
    let mut bytes = path.bytes();
    // recognize retained percent-encoded URL bytes without interpreting them again
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            if !bytes.next().is_some_and(|byte| byte.is_ascii_hexdigit())
                || !bytes.next().is_some_and(|byte| byte.is_ascii_hexdigit())
            {
                return false;
            }
        } else if !(byte.is_ascii_alphanumeric() || b"-._~/:@!$&'()*+,;=[]".contains(&byte)) {
            return false;
        }
    }
    // a canonical path must not have a dot segment that WHATWG would resolve
    !path.split('/').any(|part| {
        [".", "..", "%2e", "%2e.", ".%2e", "%2e%2e"]
            .iter()
            .any(|candidate| part.eq_ignore_ascii_case(candidate))
    })
}

/// Count the exact JSON.stringify string representation before reserving the frame.
fn json_string_length(value: &str) -> usize {
    value.bytes().fold(2usize, |count, byte| {
        count.saturating_add(match byte {
            b'"' | b'\\' | b'\x08' | b'\x0c' | b'\n' | b'\r' | b'\t' => 2,
            0..=31 => 6,
            _ => 1,
        })
    })
}

/// Encode valid Rust Unicode as a canonical JSON string without touching normal spans.
fn push_json_string(output: &mut Vec<u8>, value: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = value.as_bytes();
    output.push(b'"');
    let mut start = 0;
    // write unchanged spans in batches; only ASCII controls, quotes, and backslashes differ
    for (index, &byte) in bytes.iter().enumerate() {
        let escaped = match byte {
            b'"' => b'"',
            b'\\' => b'\\',
            b'\x08' => b'b',
            b'\x0c' => b'f',
            b'\n' => b'n',
            b'\r' => b'r',
            b'\t' => b't',
            0..=31 => b'u',
            _ => continue,
        };
        output.extend_from_slice(&bytes[start..index]);
        output.extend_from_slice(&[b'\\', escaped]);
        if escaped == b'u' {
            output.extend_from_slice(&[
                b'0',
                b'0',
                HEX[(byte >> 4) as usize],
                HEX[(byte & 15) as usize],
            ]);
        }
        start = index + 1;
    }
    output.extend_from_slice(&bytes[start..]);
    output.push(b'"');
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Remember that the ingress supplies serialized origins, not arbitrary URLs.
    #[test]
    fn origins_are_reconciled_without_reparsing_user_urls() {
        assert!(RenderOrigin::from_normalized("https://ferry.fyi.").is_ok());
        assert!(RenderOrigin::from_normalized("http://localhost:4040").is_ok());
        for invalid in [
            "https://ferry.fyi/",
            "https://ferry.fyi:443",
            "https://ferry.fyi:0404",
            "https://ferry.fyi:65536",
            "https://fixture.invalid",
            "https://FERRY.FYI",
        ] {
            assert_eq!(
                RenderOrigin::from_normalized(invalid),
                Err(RenderEnvelopeError::Origin)
            );
        }
    }

    /// Require canonical path segments before borrowing an effective origin.
    #[test]
    fn rejects_paths_that_a_url_parser_would_change() {
        assert!(canonical_path_is_safe("/map%20fixture"));
        assert!(canonical_path_is_safe("/.well-known/path"));
        assert!(!canonical_path_is_safe("/path/%2E/child"));
        assert!(!canonical_path_is_safe("/path/../child"));
        assert!(!canonical_path_is_safe("/path/%XX"));
        assert!(!canonical_path_is_safe("/path?query"));
    }

    /// Account for renderer framing and preescaped template bytes before effects.
    #[test]
    fn refuses_a_template_that_cannot_fit_the_complete_request() {
        let source = "t".repeat(SSR_RENDERER_MAX_FRAME_BYTES - 2);
        let template = PreparedRenderTemplate::prepare(&source).unwrap();
        let result = CanonicalRenderTarget::prepare(
            RenderEnvironment {
                origin: RenderOrigin::from_normalized("https://ferry.fyi").unwrap(),
                rendered_at_ms: 17,
                template: &template,
            },
            HostProfile::FerryFyi,
            "/about",
            "",
            "render:1",
        );
        assert!(matches!(result, Err(RenderEnvelopeError::ByteLimit)));
    }
}
