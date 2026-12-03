use std::borrow::Cow;

use super::*;

const PEPPER: &str = "0123456789abcdef0123456789abcdef";
const ORACLE_BEGIN: &str = "native candidate receipt identity oracle begin";
const ORACLE_END: &str = "native candidate receipt identity oracle end";

/// Carry one source golden vector without implementing cryptography in Rust.
struct Vector {
    name: &'static str,
    candidate: NativeCheckinCandidate<'static>,
    canonical_hex: &'static str,
    digest_hex: &'static str,
    candidate_key_hex: &'static str,
}

/// Convert one fixed lower-hex test value to provider bytes.
fn digest_bytes(value: &str) -> [u8; 32] {
    assert_eq!(value.len(), 64);
    let mut output = [0_u8; 32];
    // decode exactly two reviewed ASCII digits per output byte
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        let digit = |byte: u8| match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => panic!("invalid reviewed lower hex"),
        };
        output[index] = (digit(pair[0]) << 4) | digit(pair[1]);
    }
    output
}

/// Encode canonical bytes only for readable differential output.
fn lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // emit two lower-case digits for every canonical byte
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

/// Construct common validated fields for one source vector.
fn base(
    candidate_id: &'static str,
    captured_at_ms: f64,
    latitude_e7: f64,
    longitude_e7: f64,
    accuracy_millimeters: f64,
) -> NativeCandidateBase<'static> {
    NativeCandidateBase {
        accuracy_millimeters,
        candidate_id: Cow::Borrowed(candidate_id),
        captured_at_ms,
        latitude_e7,
        longitude_e7,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    }
}

/// Return the published vectors plus the exact escaping and negative-zero control.
fn vectors() -> Vec<Vector> {
    vec![
        Vector {
            name: "terminal-minimum",
            candidate: NativeCheckinCandidate::Terminal {
                base: base(
                    "AAAAAAAAAAAAAAAAAAAAAA",
                    0.0,
                    -900_000_000.0,
                    -1_800_000_000.0,
                    0.0,
                ),
                config_generation: 1.0,
                terminal_id: Cow::Borrowed("1"),
            },
            canonical_hex: "01000000087465726d696e616c00000016414141414141414141414141414141414141414141410000000000000000ca5b170094b62e000000000000000001310000000000000001",
            digest_hex: "c9373b5cd580e5d6aefcb7a8ab88798dd556289c33f97369a41e9eee394b186a",
            candidate_key_hex: "a883539970d57febd0ac14cb7a76df122eea34fc487569753962a08fc64d71cd",
        },
        Vector {
            name: "terminal-maximum-unicode",
            candidate: NativeCheckinCandidate::Terminal {
                base: base(
                    "_____________________w",
                    9_007_199_254_740_991.0,
                    900_000_000.0,
                    1_800_000_000.0,
                    4_294_967_295.0,
                ),
                config_generation: 9_007_199_254_740_991.0,
                terminal_id: Cow::Borrowed("⛴️-船"),
            },
            canonical_hex: "01000000087465726d696e616c000000165f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f5f77001fffffffffffff35a4e9006b49d200ffffffff0000000ae29bb4efb88f2de888b9001fffffffffffff",
            digest_hex: "faa5cf985c15127e82656c20926ab0a60ea68b075a51d5278c8dd8e422fc70ae",
            candidate_key_hex: "de0fcf2d71829825494f5d0cfd59513a09e6a62ca9de2a0487a10d8240a639be",
        },
        Vector {
            name: "vessel-ascii",
            candidate: NativeCheckinCandidate::Vessel {
                base: base(
                    "AAECAwQFBgcICQoLDA0ODw",
                    1_720_000_000_123.0,
                    473_000_001.0,
                    -1_225_000_001.0,
                    12_500.0,
                ),
                sailing_id: Cow::Borrowed("144:1720000000"),
                vessel_id: Cow::Borrowed("144"),
            },
            canonical_hex: "010000000676657373656c0000001641414543417751464267634943516f4c4441304f44770000019077fd307b1c316841b6fbfbbf000030d4000000033134340000000e3134343a31373230303030303030",
            digest_hex: "4b16cb37a1988b14bfb2acf57df908b316c117d7ee15a935d0db446b05ce1220",
            candidate_key_hex: "134ff8c71b8eb4fbc85399ede146c684fbe7edd73823d0ff01ae25e27d120e14",
        },
        Vector {
            name: "vessel-unicode",
            candidate: NativeCheckinCandidate::Vessel {
                base: base(
                    "EBESExQVFhcYGRobHB0eHw",
                    1_720_000_000_999.0,
                    0.0,
                    0.0,
                    250_000.0,
                ),
                sailing_id: Cow::Borrowed("航路-β:1720000000"),
                vessel_id: Cow::Borrowed("船-α"),
            },
            canonical_hex: "010000000676657373656c0000001645424553457851564668635947526f624842306548770000019077fd33e700000000000000000003d09000000006e888b92dceb100000014e888aae8b7af2dceb23a31373230303030303030",
            digest_hex: "9ce4966cbfae7b87479607fd458214a9c7d9cf0a2f421847a3e53a3117ed132f",
            candidate_key_hex: "c1fea91ffd109e22b6be2b931fb08bb236e963e6dbc80fde28ef43890b326d16",
        },
        Vector {
            name: "vessel-ascii-accuracy-low-bit",
            candidate: NativeCheckinCandidate::Vessel {
                base: base(
                    "AAECAwQFBgcICQoLDA0ODw",
                    1_720_000_000_123.0,
                    473_000_001.0,
                    -1_225_000_001.0,
                    12_501.0,
                ),
                sailing_id: Cow::Borrowed("144:1720000000"),
                vessel_id: Cow::Borrowed("144"),
            },
            canonical_hex: "010000000676657373656c0000001641414543417751464267634943516f4c4441304f44770000019077fd307b1c316841b6fbfbbf000030d5000000033134340000000e3134343a31373230303030303030",
            digest_hex: "f64eb34e3f737bf182c34dc6f4979e6e8c845281a7a685e2af1fde0aa0737d91",
            candidate_key_hex: "134ff8c71b8eb4fbc85399ede146c684fbe7edd73823d0ff01ae25e27d120e14",
        },
        Vector {
            name: "vessel-escapes-negative-zero",
            candidate: NativeCheckinCandidate::Vessel {
                base: base("abcdefghijklmnopqrstuA", -0.0, -0.0, -0.0, -0.0),
                sailing_id: Cow::Borrowed("s\\"),
                vessel_id: Cow::Borrowed("v\""),
            },
            canonical_hex: "010000000676657373656c000000166162636465666768696a6b6c6d6e6f70717273747541000000000000000000000000000000000000000000000002762200000002735c",
            digest_hex: "0a2ca79a90ee898036c86daf87aee2377215fcb5e2a53ab51762521a63e5f81f",
            candidate_key_hex: "d1de7faeb6f5f7018480a5ff90372b8e3068c4b20af346677903ee5cb03fff89",
        },
    ]
}

/// Return fixed reviewed digests only after observing exact provider inputs.
struct ExpectedProvider<'a> {
    candidate_id: &'a [u8],
    canonical: &'a [u8],
    candidate_key: [u8; 32],
    payload_digest: [u8; 32],
    calls: Vec<&'static str>,
}

impl CandidateReceiptIdentityProvider for ExpectedProvider<'_> {
    type Error = &'static str;

    /// Assert the dedicated pepper and candidate-id credential domain.
    fn hmac_sha256(&mut self, key: &[u8], message: &[u8]) -> Result<[u8; 32], Self::Error> {
        assert_eq!(key, PEPPER.as_bytes());
        assert_eq!(message, self.candidate_id);
        self.calls.push("hmac");
        Ok(self.candidate_key)
    }

    /// Assert the complete canonical semantic candidate byte stream.
    fn sha256(&mut self, message: &[u8]) -> Result<[u8; 32], Self::Error> {
        assert_eq!(message, self.canonical);
        self.calls.push("sha");
        Ok(self.payload_digest)
    }
}

/// Derive one vector through the injected provider and return its oracle token.
fn vector_token(vector: &Vector) -> String {
    let canonical = canonical_automatic_checkin_candidate_bytes_v1(&vector.candidate)
        .expect("source vector must remain valid");
    assert_eq!(
        lower_hex(&canonical),
        vector.canonical_hex,
        "{}",
        vector.name
    );
    let candidate_id = match &vector.candidate {
        NativeCheckinCandidate::Terminal { base, .. }
        | NativeCheckinCandidate::Vessel { base, .. } => base.candidate_id.as_bytes(),
    };
    let mut provider = ExpectedProvider {
        candidate_id,
        canonical: &canonical,
        candidate_key: digest_bytes(vector.candidate_key_hex),
        payload_digest: digest_bytes(vector.digest_hex),
        calls: Vec::new(),
    };
    let identity = derive_native_candidate_receipt_identity_v1(
        &vector.candidate,
        CandidateKeyPepper::from_utf8(PEPPER).expect("fixture pepper"),
        &mut provider,
    )
    .expect("source vector identity");
    assert_eq!(provider.calls, ["hmac", "sha"]);
    assert_eq!(identity.candidate_key.as_str(), vector.candidate_key_hex);
    assert_eq!(identity.payload_digest.as_str(), vector.digest_hex);
    format!(
        "{}|{}|{}|{}",
        vector.name,
        vector.canonical_hex,
        identity.payload_digest.as_str(),
        identity.candidate_key.as_str()
    )
}

#[test]
fn canonical_bytes_and_injected_crypto_match_source_vectors() {
    // exercise every published and boundary vector independently
    for vector in vectors() {
        vector_token(&vector);
    }
}

#[test]
fn pepper_boundary_counts_utf8_bytes_without_utf16_conversion() {
    assert!(CandidateKeyPepper::from_utf8("").is_err());
    assert!(CandidateKeyPepper::from_utf8(&"a".repeat(31)).is_err());
    assert!(CandidateKeyPepper::from_utf8(&"é".repeat(16)).is_ok());
    assert!(CandidateKeyPepper::from_bytes(&[0_u8; 32]).is_ok());
    assert!(CandidateKeyPepper::from_bytes(&[0_u8; 31]).is_err());
}

/// Panic if invalid input reaches either cryptographic boundary.
struct PanicProvider;

impl CandidateReceiptIdentityProvider for PanicProvider {
    type Error = ();

    /// Reject any unexpected HMAC call.
    fn hmac_sha256(&mut self, _key: &[u8], _message: &[u8]) -> Result<[u8; 32], Self::Error> {
        panic!("invalid candidate reached HMAC")
    }

    /// Reject any unexpected digest call.
    fn sha256(&mut self, _message: &[u8]) -> Result<[u8; 32], Self::Error> {
        panic!("invalid candidate reached SHA-256")
    }
}

#[test]
fn fabricated_public_candidate_is_rejected_before_crypto() {
    let mut invalid = vectors().remove(0).candidate;
    let NativeCheckinCandidate::Terminal { base, .. } = &mut invalid else {
        panic!("terminal fixture")
    };
    base.captured_at_ms = JAVASCRIPT_MAX_SAFE_INTEGER + 1.0;
    let result = derive_native_candidate_receipt_identity_v1(
        &invalid,
        CandidateKeyPepper::from_utf8(PEPPER).expect("fixture pepper"),
        &mut PanicProvider,
    );
    assert!(matches!(
        result,
        Err(CandidateReceiptIdentityError::InvalidCandidate)
    ));
}

/// Select one provider failure while recording effect order.
struct FailingProvider {
    fail_hmac: bool,
    calls: Vec<&'static str>,
}

impl CandidateReceiptIdentityProvider for FailingProvider {
    type Error = &'static str;

    /// Fail or complete the first provider stage.
    fn hmac_sha256(&mut self, _key: &[u8], _message: &[u8]) -> Result<[u8; 32], Self::Error> {
        self.calls.push("hmac");
        // stop before payload hashing when key derivation fails
        if self.fail_hmac {
            return Err("hmac");
        }
        Ok([0_u8; 32])
    }

    /// Fail only after successful candidate-key derivation.
    fn sha256(&mut self, _message: &[u8]) -> Result<[u8; 32], Self::Error> {
        self.calls.push("sha");
        Err("sha")
    }
}

#[test]
fn provider_failures_retain_stage_and_order() {
    let candidate = vectors().remove(2).candidate;
    let pepper = CandidateKeyPepper::from_utf8(PEPPER).expect("fixture pepper");
    let mut hmac_failure = FailingProvider {
        fail_hmac: true,
        calls: Vec::new(),
    };
    assert!(matches!(
        derive_native_candidate_receipt_identity_v1(&candidate, pepper, &mut hmac_failure),
        Err(CandidateReceiptIdentityError::CandidateKeyProvider("hmac"))
    ));
    assert_eq!(hmac_failure.calls, ["hmac"]);

    let mut digest_failure = FailingProvider {
        fail_hmac: false,
        calls: Vec::new(),
    };
    assert!(matches!(
        derive_native_candidate_receipt_identity_v1(&candidate, pepper, &mut digest_failure),
        Err(CandidateReceiptIdentityError::PayloadDigestProvider("sha"))
    ));
    assert_eq!(digest_failure.calls, ["hmac", "sha"]);
}

#[test]
fn closed_oracle_vectors() {
    let protocol = vectors()
        .iter()
        .map(vector_token)
        .collect::<Vec<_>>()
        .join("\n");
    // print only under the narrow checker-controlled differential run
    if std::env::var_os("NATIVE_CANDIDATE_RECEIPT_IDENTITY_EMIT_ORACLE").is_some() {
        println!("{ORACLE_BEGIN}\n{protocol}\n{ORACLE_END}");
    }
}

#[test]
fn source_contracts_remain_bound() {
    const CONTRACT: &str = include_str!("../../../shared/lib/leaderboardAutomaticContracts.ts");
    const RECEIPT: &str =
        include_str!("../../../server/services/leaderboardAutomaticCandidateReceipts.ts");
    const FIXTURE: &str =
        include_str!("../../../shared/fixtures/leaderboard-automatic-payload-digest-v1.json");
    const ORACLE: &str = include_str!("native_candidate_receipt_identity_oracle.cjs");
    assert!(CONTRACT.contains("canonicalAutomaticCheckinCandidateBytesV1"));
    assert!(CONTRACT.contains("appendString(bytes, parsed.kind);"));
    assert!(
        CONTRACT
            .contains("return sha256Hex(canonicalAutomaticCheckinCandidateBytesV1(candidate));")
    );
    assert!(RECEIPT.contains("createHmac(\"sha256\", pepper).update(candidateId, \"utf8\")"));
    assert!(RECEIPT.contains("AUTOMATIC_RECEIPT_MINIMUM_PEPPER_BYTES = 32"));
    assert!(FIXTURE.contains(
        "\"integerLayout\": \"u8 schema, u64 captured/config, i32 coordinates, u32 accuracy\""
    ));
    assert!(ORACLE.contains("createHmac, webcrypto"));
}
