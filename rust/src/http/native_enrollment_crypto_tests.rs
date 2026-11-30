use std::{cell::RefCell, rc::Rc};

use super::*;

const ENROLLMENT_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticEnrollment.ts");
const NODE_ORACLE_SOURCE: &str = include_str!("native_enrollment_crypto_oracle.cjs");
const ASCII_PEPPER: &str = "0123456789abcdef0123456789abcdef";
const TOKEN: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopq";
const UNICODE_TOKEN: &str = "fixture-航路-😀";
const ENROLLMENT_ID: &str = "123e4567-e89b-12d3-a456-426614174000";
const TOKEN_ASCII_HEX: &str = "7b970f514ae9220c8149bd0808e166cd0586be010d01bb5503c282896bd2d6bd";
const TOKEN_UNICODE_HEX: &str = "347c9a985c42da3fc7b50add0a36310aac4d30051dfbcaae1059cb96ec3bf7b9";
const LIMITER_ASCII_HEX: &str = "ce790982b88db63f67deff491dc64844594ac20a7602eaea9b0b8464a513107b";
const LIMITER_UNICODE_PEPPER_HEX: &str =
    "7630a61c237f83e7b16910b652f83e9bef12713fefda032d36e162e32fe891cc";
const ORACLE_BEGIN: &str = "native enrollment crypto oracle begin";
const ORACLE_END: &str = "native enrollment crypto oracle end";

#[derive(Clone, Debug, Eq, PartialEq)]
struct HmacCall {
    key: Vec<u8>,
    segments: Vec<Vec<u8>>,
}

#[derive(Default)]
struct ApprovedFixtureHmac {
    calls: Rc<RefCell<Vec<HmacCall>>>,
}

impl ApprovedFixtureHmac {
    /// Share one inert call trace with the assertion owner.
    fn with_trace(calls: Rc<RefCell<Vec<HmacCall>>>) -> Self {
        Self { calls }
    }
}

impl NativeEnrollmentHmacSha256 for ApprovedFixtureHmac {
    type Error = ();

    /// Return only Node-approved fixture outputs for exact key and message bytes.
    fn hmac_sha256(
        &mut self,
        key: &[u8],
        message_segments: &[&[u8]],
    ) -> Result<[u8; 32], Self::Error> {
        self.calls.borrow_mut().push(HmacCall {
            key: key.to_vec(),
            segments: message_segments
                .iter()
                .map(|segment| segment.to_vec())
                .collect(),
        });
        let message: Vec<u8> = message_segments
            .iter()
            .flat_map(|segment| segment.iter().copied())
            .collect();
        let unicode_pepper = emoji_pepper();
        let expected = if key == ASCII_PEPPER.as_bytes() && message == TOKEN.as_bytes() {
            TOKEN_ASCII_HEX
        } else if key == ASCII_PEPPER.as_bytes() && message == UNICODE_TOKEN.as_bytes() {
            TOKEN_UNICODE_HEX
        } else if key == ASCII_PEPPER.as_bytes()
            && message == format!("leaderboard-automatic-limiter-v1:{ENROLLMENT_ID}").as_bytes()
        {
            LIMITER_ASCII_HEX
        } else if key == unicode_pepper.as_bytes()
            && message == format!("leaderboard-automatic-limiter-v1:{ENROLLMENT_ID}").as_bytes()
        {
            LIMITER_UNICODE_PEPPER_HEX
        } else {
            return Err(());
        };
        Ok(hex_bytes(expected))
    }
}

struct FailingHmac;

impl NativeEnrollmentHmacSha256 for FailingHmac {
    type Error = &'static str;

    /// Simulate a provider error whose details must never cross the adapter.
    fn hmac_sha256(
        &mut self,
        _key: &[u8],
        _message_segments: &[&[u8]],
    ) -> Result<[u8; 32], Self::Error> {
        Err("provider-secret-diagnostic")
    }
}

/// Construct the 16-scalar, 32-UTF-16-code-unit fixture pepper.
fn emoji_pepper() -> String {
    "😀".repeat(16)
}

/// Decode one approved lowercase SHA-256 fixture without implementing HMAC.
fn hex_bytes(value: &str) -> [u8; 32] {
    assert_eq!(value.len(), 64);
    let mut output = [0_u8; 32];
    // decode every approved fixture pair into one byte
    for (byte, pair) in output.iter_mut().zip(value.as_bytes().chunks_exact(2)) {
        *byte = (hex_nibble(pair[0]) << 4) | hex_nibble(pair[1]);
    }
    output
}

/// Decode one lowercase fixture nibble.
fn hex_nibble(value: u8) -> u8 {
    // accept only the lowercase format emitted by the exact Node oracle
    match value {
        b'0'..=b'9' => value - b'0',
        b'a'..=b'f' => value - b'a' + 10,
        _ => panic!("invalid approved fixture hex"),
    }
}

/// Render one fixed pepper-admission result without the pepper value.
fn pepper_token(label: &str, value: Option<&str>) -> String {
    // project configuration failures into the source's fixed public code and status
    match NativeEnrollmentPepper::parse(value) {
        Ok(_) => format!("pepper/{label}=ok"),
        Err(NativeEnrollmentCryptoFailure::ConfigurationUnavailable) => {
            format!("pepper/{label}=error:credential_configuration_unavailable:503")
        }
        Err(NativeEnrollmentCryptoFailure::Unavailable) => {
            panic!("pepper parsing cannot reach the HMAC provider")
        }
    }
}

/// Build every exact-source and Node-crypto differential observation.
fn oracle_vector_lines() -> Vec<String> {
    let emoji_pepper = emoji_pepper();
    let short_emoji_pepper = format!("{}a", "😀".repeat(15));
    let mut ascii_adapter =
        NativeEnrollmentCryptoAdapter::new(Some(ASCII_PEPPER), ApprovedFixtureHmac::default())
            .unwrap();
    let token_ascii = ascii_adapter.token_digest(TOKEN).unwrap();
    let token_unicode = ascii_adapter.token_digest(UNICODE_TOKEN).unwrap();
    let limiter_ascii = ascii_adapter
        .enrollment_limiter_digest(ENROLLMENT_ID)
        .unwrap();
    let mut unicode_adapter =
        NativeEnrollmentCryptoAdapter::new(Some(&emoji_pepper), ApprovedFixtureHmac::default())
            .unwrap();
    let limiter_unicode = unicode_adapter
        .enrollment_limiter_digest(ENROLLMENT_ID)
        .unwrap();
    vec![
        pepper_token("missing", None),
        pepper_token("ascii31", Some(&"a".repeat(31))),
        pepper_token("ascii32", Some(ASCII_PEPPER)),
        pepper_token("emoji15-plus-a", Some(&short_emoji_pepper)),
        pepper_token("emoji16", Some(&emoji_pepper)),
        format!("token/ascii={}", lower_hex(*token_ascii.as_bytes())),
        format!("token/unicode={}", lower_hex(*token_unicode.as_bytes())),
        format!("limiter/ascii={}", limiter_ascii.as_str()),
        format!("limiter/unicode-pepper={}", limiter_unicode.as_str()),
    ]
}

/// Match JavaScript UTF-16 pepper length rather than UTF-8 byte or scalar count.
#[test]
fn pepper_policy_counts_utf16_code_units_and_never_trims() {
    let emoji_pepper = emoji_pepper();
    assert!(NativeEnrollmentPepper::parse(Some(ASCII_PEPPER)).is_ok());
    assert!(NativeEnrollmentPepper::parse(Some(&emoji_pepper)).is_ok());
    assert!(NativeEnrollmentPepper::parse(Some(&"a".repeat(31))).is_err());
    assert!(NativeEnrollmentPepper::parse(Some(&format!("{}a", "😀".repeat(15)))).is_err());
    assert!(NativeEnrollmentPepper::parse(None).is_err());
    assert!(NativeEnrollmentPepper::parse(Some(&format!(" {}", "a".repeat(31)))).is_ok());
}

/// Pass the exact pepper and token UTF-8 bytes into the approved provider.
#[test]
fn token_digest_reuses_the_runtime_binary_digest_type() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut adapter = NativeEnrollmentCryptoAdapter::new(
        Some(ASCII_PEPPER),
        ApprovedFixtureHmac::with_trace(Rc::clone(&calls)),
    )
    .unwrap();
    let digest = adapter.token_digest(TOKEN).unwrap();
    assert_eq!(digest.as_bytes(), &hex_bytes(TOKEN_ASCII_HEX));
    assert_eq!(
        calls.borrow().as_slice(),
        [HmacCall {
            key: ASCII_PEPPER.as_bytes().to_vec(),
            segments: vec![TOKEN.as_bytes().to_vec()],
        }]
    );
}

/// Implement the admission limiter port with the exact two-segment domain input.
#[test]
fn limiter_digest_reuses_the_admission_port_and_owned_type() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut adapter = NativeEnrollmentCryptoAdapter::new(
        Some(ASCII_PEPPER),
        ApprovedFixtureHmac::with_trace(Rc::clone(&calls)),
    )
    .unwrap();
    let digest = NativeEnrollmentLimiterDigestPort::derive_enrollment_limiter_digest(
        &mut adapter,
        ENROLLMENT_ID,
    )
    .unwrap();
    assert_eq!(digest.as_str(), LIMITER_ASCII_HEX);
    assert_eq!(
        calls.borrow().as_slice(),
        [HmacCall {
            key: ASCII_PEPPER.as_bytes().to_vec(),
            segments: vec![
                ENROLLMENT_LIMITER_DOMAIN.to_vec(),
                ENROLLMENT_ID.as_bytes().to_vec(),
            ],
        }]
    );
}

/// Replace provider diagnostics with one fixed detail-free unavailable result.
#[test]
fn provider_failures_are_redacted() {
    let mut adapter = NativeEnrollmentCryptoAdapter::new(Some(ASCII_PEPPER), FailingHmac).unwrap();
    let failure = match adapter.token_digest(TOKEN) {
        Ok(_) => panic!("failing provider cannot produce a credential digest"),
        Err(failure) => failure,
    };
    assert_eq!(failure, NativeEnrollmentCryptoFailure::Unavailable);
    assert!(!format!("{failure:?}").contains("provider-secret-diagnostic"));
}

/// Keep exact source domains and Node Crypto evidence attached to the adapter.
#[test]
fn source_contract_remains_current() {
    assert!(ENROLLMENT_SOURCE.contains("pepper.length < 32"));
    assert!(ENROLLMENT_SOURCE.contains("createHmac(\"sha256\", pepper).update(token, \"utf8\")"));
    assert!(ENROLLMENT_SOURCE.contains("`leaderboard-automatic-limiter-v1:${enrollmentId}`"));
    assert!(NODE_ORACLE_SOURCE.contains("node:crypto"));
    assert!(NODE_ORACLE_SOURCE.contains("helpers.tokenDigest"));
    assert!(NODE_ORACLE_SOURCE.contains("helpers.enrollmentLimiterDigest"));
}

/// Emit deterministic fixtures only for the closed exact-source checker.
#[test]
fn closed_oracle_vectors() {
    let lines = oracle_vector_lines();
    assert_eq!(lines.len(), 9);
    // normal unit runs validate fixture construction without protocol output
    if std::env::var_os("NATIVE_ENROLLMENT_CRYPTO_EMIT_ORACLE").is_none() {
        return;
    }
    println!("\n{ORACLE_BEGIN}");
    // emit every source and Node-crypto observation
    for line in lines {
        println!("{line}");
    }
    println!("{ORACLE_END}");
}
