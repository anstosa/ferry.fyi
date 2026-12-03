use std::borrow::Cow;

use super::{DecodeError, DecodeLimits, HtmlByteSource, decode};

const UNBOUNDED: DecodeLimits = DecodeLimits {
    received_bytes: usize::MAX,
    text_bytes: usize::MAX,
};

// require malformed input to use the standard replacement grouping
fn assert_repaired(bytes: &[u8], expected: &str) {
    let decoded = decode(bytes, HtmlByteSource::Wave2GoStdout, UNBOUNDED)
        .expect("malformed input repairs within generous limits");

    assert!(matches!(&decoded, Cow::Owned(_)));
    assert_eq!(decoded.as_ref(), expected);
    assert_eq!(decoded.as_ref(), String::from_utf8_lossy(bytes).as_ref());
}

// borrow valid input from the original byte storage for both ingress policies
#[test]
fn valid_input_is_borrowed_without_reallocation() {
    let wave_bytes = b"<p>vessel \xF0\x9F\x9A\xA2</p>";
    let wave = decode(wave_bytes, HtmlByteSource::Wave2GoStdout, UNBOUNDED)
        .expect("valid wave2go stdout decodes");

    assert!(matches!(&wave, Cow::Borrowed(_)));
    assert_eq!(wave.as_ref(), "<p>vessel \u{1f6a2}</p>");
    assert_eq!(wave.as_ptr(), wave_bytes.as_ptr());

    let fetch_bytes = b"\xEF\xBB\xBF<section>status</section>";
    let fetch = decode(fetch_bytes, HtmlByteSource::FetchBodyText, UNBOUNDED)
        .expect("valid fetch body decodes after its initial bom");

    assert!(matches!(&fetch, Cow::Borrowed(_)));
    assert_eq!(fetch.as_ref(), "<section>status</section>");
    assert_eq!(fetch.as_ptr(), fetch_bytes[3..].as_ptr());
}

// keep all wave boms and remove at most two contiguous leading fetch boms
#[test]
fn bom_policy_retains_wave_boms_and_matches_pinned_node_fetch() {
    let bytes = b"\xEF\xBB\xBF\xEF\xBB\xBF\xEF\xBB\xBFA\xEF\xBB\xBF";
    let wave = decode(bytes, HtmlByteSource::Wave2GoStdout, UNBOUNDED)
        .expect("wave2go bom bytes remain text");
    let fetch = decode(bytes, HtmlByteSource::FetchBodyText, UNBOUNDED)
        .expect("pinned node fetch strips two initial boms");

    assert_eq!(wave.as_ref(), "\u{feff}\u{feff}\u{feff}A\u{feff}");
    assert_eq!(fetch.as_ref(), "\u{feff}A\u{feff}");
    assert_eq!(wave.as_ptr(), bytes.as_ptr());
    assert_eq!(fetch.as_ptr(), bytes[6..].as_ptr());

    let after_invalid = b"\xFF\xEF\xBB\xBFA";
    let repaired = decode(after_invalid, HtmlByteSource::FetchBodyText, UNBOUNDED)
        .expect("noninitial bom remains after repair");

    assert!(matches!(&repaired, Cow::Owned(_)));
    assert_eq!(repaired.as_ref(), "\u{fffd}\u{feff}A");

    let separated = b"\xEF\xBB\xBF\xFF\xEF\xBB\xBFA";
    let repaired = decode(separated, HtmlByteSource::FetchBodyText, UNBOUNDED)
        .expect("invalid bytes stop leading bom removal");

    assert_eq!(repaired.as_ref(), "\u{fffd}\u{feff}A");
}

// preserve borrowed empty results while treating a fetch-only bom as removed
#[test]
fn empty_and_bom_only_inputs_follow_the_borrowing_contract() {
    let empty =
        decode(b"", HtmlByteSource::FetchBodyText, UNBOUNDED).expect("empty fetch body decodes");
    let fetch_bom = decode(b"\xEF\xBB\xBF", HtmlByteSource::FetchBodyText, UNBOUNDED)
        .expect("fetch-only bom decodes to empty text");
    let wave_bom = decode(b"\xEF\xBB\xBF", HtmlByteSource::Wave2GoStdout, UNBOUNDED)
        .expect("wave-only bom remains text");

    assert!(matches!(&empty, Cow::Borrowed("")));
    assert!(matches!(&fetch_bom, Cow::Borrowed("")));
    assert!(matches!(&wave_bom, Cow::Borrowed("\u{feff}")));
}

// enforce the received cap on original bytes before fetch bom removal
#[test]
fn received_limit_counts_the_unmodified_ingress_bytes() {
    let bytes = b"\xEF\xBB\xBFA";
    let rejected = decode(
        bytes,
        HtmlByteSource::FetchBodyText,
        DecodeLimits {
            received_bytes: 3,
            text_bytes: 1,
        },
    );
    let accepted = decode(
        bytes,
        HtmlByteSource::FetchBodyText,
        DecodeLimits {
            received_bytes: 4,
            text_bytes: 1,
        },
    )
    .expect("exact received and decoded limits pass");

    assert!(matches!(rejected, Err(DecodeError::ReceivedLimit)));
    assert_eq!(accepted.as_ref(), "A");
}

// enforce valid text limits after the two pinned node stages
#[test]
fn text_limit_counts_valid_utf8_after_fetch_bom_removal() {
    let bytes = b"\xEF\xBB\xBF\xEF\xBB\xBFA";
    let rejected = decode(
        bytes,
        HtmlByteSource::FetchBodyText,
        DecodeLimits {
            received_bytes: 7,
            text_bytes: 0,
        },
    );
    let accepted = decode(
        bytes,
        HtmlByteSource::FetchBodyText,
        DecodeLimits {
            received_bytes: 7,
            text_bytes: 1,
        },
    )
    .expect("one decoded ascii byte fits its exact text limit");

    assert!(matches!(rejected, Err(DecodeError::TextLimit)));
    assert_eq!(accepted.as_ref(), "A");
}

// enforce text limits after repair expansion without publishing partial text
#[test]
fn text_limit_counts_replacement_utf8_bytes_atomically() {
    let rejected = decode(
        b"\xFF",
        HtmlByteSource::Wave2GoStdout,
        DecodeLimits {
            received_bytes: 1,
            text_bytes: 2,
        },
    );
    let accepted = decode(
        b"\xFF",
        HtmlByteSource::Wave2GoStdout,
        DecodeLimits {
            received_bytes: 1,
            text_bytes: 3,
        },
    )
    .expect("one replacement fits its exact utf8 byte limit");

    assert!(matches!(rejected, Err(DecodeError::TextLimit)));
    assert!(matches!(&accepted, Cow::Owned(_)));
    assert_eq!(accepted.as_ref(), "\u{fffd}");
}

// accept every minimum and maximum scalar boundary without allocating
#[test]
fn valid_utf8_scalar_boundaries_remain_borrowed() {
    let bytes = [
        0x00, 0x7f, 0xc2, 0x80, 0xdf, 0xbf, 0xe0, 0xa0, 0x80, 0xed, 0x9f, 0xbf, 0xee, 0x80, 0x80,
        0xef, 0xbf, 0xbf, 0xf0, 0x90, 0x80, 0x80, 0xf4, 0x8f, 0xbf, 0xbf,
    ];
    let decoded = decode(&bytes, HtmlByteSource::Wave2GoStdout, UNBOUNDED)
        .expect("all valid scalar boundaries decode");

    assert!(matches!(&decoded, Cow::Borrowed(_)));
    assert_eq!(
        decoded.as_ref(),
        str::from_utf8(&bytes).expect("valid fixture")
    );
    assert_eq!(decoded.as_ptr(), bytes.as_ptr());
}

// reject overlong surrogate out-of-range and invalid-leading boundaries by standard groups
#[test]
fn invalid_utf8_boundaries_use_standard_replacement_groups() {
    assert_repaired(&[0x80], "\u{fffd}");
    assert_repaired(&[0xc0, 0xaf], "\u{fffd}\u{fffd}");
    assert_repaired(&[0xe0, 0x9f, 0x80], "\u{fffd}\u{fffd}\u{fffd}");
    assert_repaired(&[0xed, 0xa0, 0x80], "\u{fffd}\u{fffd}\u{fffd}");
    assert_repaired(
        &[0xf0, 0x8f, 0x80, 0x80],
        "\u{fffd}\u{fffd}\u{fffd}\u{fffd}",
    );
    assert_repaired(
        &[0xf4, 0x90, 0x80, 0x80],
        "\u{fffd}\u{fffd}\u{fffd}\u{fffd}",
    );
    assert_repaired(
        &[0xf5, 0x80, 0x80, 0x80],
        "\u{fffd}\u{fffd}\u{fffd}\u{fffd}",
    );
}

// preserve reconsumed ascii and collapse each truncated multibyte tail once
#[test]
fn malformed_sequence_grouping_matches_standard_utf8_lossy() {
    assert_repaired(&[0xe2, 0x82, b'A'], "\u{fffd}A");
    assert_repaired(&[0xe2, b'(', 0xa1], "\u{fffd}(\u{fffd}");
    assert_repaired(&[0xf0, 0x90, b'(', 0xbc], "\u{fffd}(\u{fffd}");
    assert_repaired(&[0xc2], "\u{fffd}");
    assert_repaired(&[0xe2, 0x82], "\u{fffd}");
    assert_repaired(&[0xf0, 0x90, 0x80], "\u{fffd}");
}

// match the standard decoder on one deterministic mixed stream under both policies
#[test]
fn deterministic_mixed_bytes_match_standard_lossy_decoding() {
    let bytes = [
        0xef, 0xbb, 0xbf, b'a', 0xc2, 0xa2, 0xe2, 0x82, b'Z', 0xed, 0xa0, 0x80, 0xef, 0xbb, 0xbf,
        0xf0, 0x90, 0x80,
    ];
    let wave = decode(&bytes, HtmlByteSource::Wave2GoStdout, UNBOUNDED)
        .expect("mixed wave2go bytes repair");
    let fetch = decode(&bytes, HtmlByteSource::FetchBodyText, UNBOUNDED)
        .expect("mixed fetch bytes repair after one bom");

    assert!(matches!(&wave, Cow::Owned(_)));
    assert!(matches!(&fetch, Cow::Owned(_)));
    assert_eq!(wave.as_ref(), String::from_utf8_lossy(&bytes).as_ref());
    assert_eq!(
        fetch.as_ref(),
        String::from_utf8_lossy(&bytes[3..]).as_ref()
    );
}
