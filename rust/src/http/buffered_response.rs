//! Finalize a fully prepared body without an intermediate framework response.

use std::borrow::Cow;

use super::freshness::{Freshness, ResponseEntity, is_cacheable_status, nonempty};

const EMPTY_ETAG: &str = "\"0-2jmj7l5rSw0yVb/vlWAYkK/YBwk\"";

#[derive(Clone, Copy, Debug)]
pub struct BufferedResponse<'body, 'request> {
    pub method: &'request str,
    pub status: u16,
    /// A defined empty body is distinct from no body passed to the sender.
    pub body: Option<&'body [u8]>,
    pub entity: ResponseEntity<'request>,
    pub freshness: Freshness<'request>,
    pub transfer_encoding_present: bool,
    pub generate_strong_etag: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentLengthPlan {
    Preserve,
    Set(usize),
    Remove,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BufferedPlan<'body, 'request> {
    pub status: u16,
    pub etag: Option<Cow<'request, str>>,
    pub content_length: ContentLengthPlan,
    pub strip_content_type: bool,
    pub strip_transfer_encoding: bool,
    pub body: Option<&'body [u8]>,
}

/// Generates the existing strong entity tag, revalidates, then finalizes body metadata.
pub fn plan_buffered<'body, 'request>(
    input: BufferedResponse<'body, 'request>,
    sha1: impl FnOnce(&[u8]) -> [u8; 20],
) -> BufferedPlan<'body, 'request> {
    // preserve a supplied tag instead of rehashing a serialized payload
    let etag = match input.body {
        Some(body) if input.generate_strong_etag && nonempty(input.entity.etag).is_none() => {
            Some(strong_entity_tag(body, sha1))
        }
        _ => input.entity.etag.map(Cow::Borrowed),
    };
    let current_entity = ResponseEntity {
        etag: etag.as_deref(),
        last_modified_ms: input.entity.last_modified_ms,
    };
    // buffered freshness is method-gated independently of file-sender preconditions
    let fresh = matches!(input.method, "GET" | "HEAD" | "QUERY")
        && is_cacheable_status(input.status)
        && input.freshness.matches(current_entity);
    let status = if fresh { 304 } else { input.status };
    let (content_length, strip_content_type, strip_transfer_encoding, body) = match status {
        204 | 304 => (ContentLengthPlan::Remove, true, true, None),
        205 => (ContentLengthPlan::Set(0), false, true, None),
        _ => (
            match input.body {
                Some(body) if !input.transfer_encoding_present => {
                    ContentLengthPlan::Set(body.len())
                }
                _ => ContentLengthPlan::Preserve,
            },
            false,
            false,
            // head keeps the representation length but does not write body bytes
            if input.method == "HEAD" {
                None
            } else {
                input.body
            },
        ),
    };
    BufferedPlan {
        status,
        etag,
        content_length,
        strip_content_type,
        strip_transfer_encoding,
        body,
    }
}

/// Prepare the strong tag once for a representation reused by the HTTP writer.
pub(super) fn strong_entity_tag(
    body: &[u8],
    sha1: impl FnOnce(&[u8]) -> [u8; 20],
) -> Cow<'static, str> {
    // the reference etagger uses a constant for empty representations
    if body.is_empty() {
        Cow::Borrowed(EMPTY_ETAG)
    } else {
        Cow::Owned(entity_tag(body.len(), sha1(body)))
    }
}

/// Builds the reference strong tag from the byte length and a supplied SHA-1 digest.
fn entity_tag(length: usize, digest: [u8; 20]) -> String {
    const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = [0; 27];
    // six complete groups never need base64 padding
    for (input, output) in digest.chunks_exact(3).zip(encoded.chunks_exact_mut(4)) {
        let [a, b, c] = [input[0], input[1], input[2]];
        output[0] = BASE64[usize::from(a >> 2)];
        output[1] = BASE64[usize::from((a & 3) << 4 | b >> 4)];
        output[2] = BASE64[usize::from((b & 15) << 2 | c >> 6)];
        output[3] = BASE64[usize::from(c & 63)];
    }
    // the final two bytes yield exactly three base64 digits without equals
    let [a, b] = [digest[18], digest[19]];
    encoded[24] = BASE64[usize::from(a >> 2)];
    encoded[25] = BASE64[usize::from((a & 3) << 4 | b >> 4)];
    encoded[26] = BASE64[usize::from((b & 15) << 2)];
    let encoded = std::str::from_utf8(&encoded).expect("fixed ASCII alphabet");
    format!("\"{length:x}-{encoded}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    // a caller-supplied tag avoids digest work even for a successful get
    #[test]
    fn retains_precomputed_tag_and_skips_body_for_head() {
        let body = b"abc";
        let input = BufferedResponse {
            method: "HEAD",
            status: 200,
            body: Some(body),
            entity: ResponseEntity {
                etag: Some("\"existing\""),
                last_modified_ms: None,
            },
            freshness: Freshness::default(),
            transfer_encoding_present: false,
            generate_strong_etag: true,
        };
        let plan = plan_buffered(input, |_| panic!("precomputed tag cannot be rehashed"));
        assert_eq!(plan.etag.as_deref(), Some("\"existing\""));
        assert_eq!(plan.content_length, ContentLengthPlan::Set(3));
        assert_eq!(plan.body, None);
    }
}
