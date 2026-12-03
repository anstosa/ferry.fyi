use super::{Checksum, Declared, Hold, assess, body};
use std::collections::BTreeSet;
use std::io::Cursor;

const CHECK: &[u8] = b"123456789";
const CRC32: &str = "y/Q5Jg==";
const CRC32C: &str = "4waSgw==";
const CRC64_NVME: &str = "rosUhgp5mIg=";
const SHA1: &str = "98O8HYCOBHMq32eZZczDTKeuNEE=";
const SHA256: &str = "FeKw08M4keuw8e9gnsQZQgwg4yDOlMZfvIwzEkSOsiU=";

// require one exact held reason
fn held(headers: &[(&str, &str)]) -> Hold {
    // reject any accidental declaration on a held response
    match assess(headers) {
        Err(reason) => reason,
        Ok(declared) => panic!("response was declared instead of held: {declared:?}"),
    }
}

// advance one fixed ordering without omitting any permutation
fn next_permutation(order: &mut [usize; 5]) -> bool {
    // find the final increasing pair
    let Some(pivot) = (0..order.len() - 1).rfind(|&index| order[index] < order[index + 1]) else {
        return false;
    };
    // choose the smallest larger suffix item
    let successor = (pivot + 1..order.len())
        .rfind(|&index| order[pivot] < order[index])
        .expect("an increasing pair has a larger suffix item");
    order.swap(pivot, successor);
    order[pivot + 1..].reverse();
    true
}

// decode every supported canonical checksum into exact typed bytes
#[test]
fn accepts_exact_canonical_supported_digests() {
    let cases = [
        (
            "x-amz-checksum-crc32",
            CRC32,
            Declared::Crc(Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26])),
        ),
        (
            "x-amz-checksum-crc32c",
            CRC32C,
            Declared::Crc(Checksum::Crc32c([0xe3, 0x06, 0x92, 0x83])),
        ),
        (
            "x-amz-checksum-crc64nvme",
            CRC64_NVME,
            Declared::Crc(Checksum::Crc64Nvme([
                0xae, 0x8b, 0x14, 0x86, 0x0a, 0x79, 0x98, 0x88,
            ])),
        ),
        (
            "x-amz-checksum-sha1",
            SHA1,
            Declared::Sha1([
                0xf7, 0xc3, 0xbc, 0x1d, 0x80, 0x8e, 0x04, 0x73, 0x2a, 0xdf, 0x67, 0x99, 0x65, 0xcc,
                0xc3, 0x4c, 0xa7, 0xae, 0x34, 0x41,
            ]),
        ),
        (
            "x-amz-checksum-sha256",
            SHA256,
            Declared::Sha256([
                0x15, 0xe2, 0xb0, 0xd3, 0xc3, 0x38, 0x91, 0xeb, 0xb0, 0xf1, 0xef, 0x60, 0x9e, 0xc4,
                0x19, 0x42, 0x0c, 0x20, 0xe3, 0x20, 0xce, 0x94, 0xc6, 0x5f, 0xbc, 0x8c, 0x33, 0x12,
                0x44, 0x8e, 0xb2, 0x25,
            ]),
        ),
    ];

    // preserve algorithm tags and big endian wire bytes
    for (name, value, expected) in cases {
        assert_eq!(assess(&[(name, value)]), Ok(expected), "{name}");
    }
}

// accept both ordinary standard alphabet symbols without aliases
#[test]
fn accepts_standard_plus_and_slash_symbols() {
    assert_eq!(
        assess(&[("x-amz-checksum-crc32", "+///+w==")]),
        Ok(Declared::Crc(Checksum::Crc32([0xfb, 0xff, 0xff, 0xfb])))
    );
}

// treat header names as case insensitive while keeping value spelling exact
#[test]
fn accepts_full_object_fields_in_either_order() {
    let expected = Declared::Crc(Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26]));
    assert_eq!(
        assess(&[
            ("X-AmZ-ChEcKsUm-TyPe", "FULL_OBJECT"),
            ("X-AMZ-CHECKSUM-CRC32", CRC32),
        ]),
        Ok(expected)
    );
    assert_eq!(
        assess(&[
            ("x-amz-checksum-crc32", CRC32),
            ("x-amz-checksum-type", "FULL_OBJECT"),
        ]),
        Ok(expected)
    );
}

// carry an assessed crc into complete bounded body verification
#[test]
fn assessed_crc_admits_the_matching_complete_body() {
    let declared = assess(&[
        ("x-amz-checksum-type", "FULL_OBJECT"),
        ("x-amz-checksum-crc32", CRC32),
    ])
    .expect("canonical full object checksum should be declared");
    // require a crc declaration before calling the crc body verifier
    let expected = match declared {
        Declared::Crc(checksum) => checksum,
        _ => panic!("full object crc lost its declaration tag"),
    };
    let verified = body::read_verified(Cursor::new(CHECK), expected, CHECK.len())
        .expect("matching complete body should be admitted");
    assert_eq!(verified.as_bytes(), CHECK);
}

// carry only the higher-ranked crc into complete body verification
#[test]
fn ranked_crc_admits_matching_body_with_a_matching_lower_digest() {
    let declared = assess(&[
        ("x-amz-checksum-crc32c", CRC32C),
        ("x-amz-checksum-crc32", CRC32),
    ])
    .expect("ordinary crc declarations should select one checksum");
    assert_eq!(
        declared,
        Declared::Crc(Checksum::Crc32([0xcb, 0xf4, 0x39, 0x26]))
    );
    // require body admission under the selected crc32 declaration
    let Declared::Crc(expected) = declared else {
        panic!("selected crc lost its declaration tag");
    };
    let verified = body::read_verified(Cursor::new(CHECK), expected, CHECK.len())
        .expect("selected matching crc should admit the complete body");
    assert_eq!(verified.as_bytes(), CHECK);
}

// never fall through to a matching lower-ranked crc after selection
#[test]
fn ranked_crc_mismatch_holds_body_despite_a_matching_lower_digest() {
    let declared = assess(&[
        ("x-amz-checksum-crc32c", CRC32C),
        ("x-amz-checksum-crc32", "yvQ5Jg=="),
    ])
    .expect("ordinary crc declarations should select one checksum");
    assert_eq!(
        declared,
        Declared::Crc(Checksum::Crc32([0xca, 0xf4, 0x39, 0x26]))
    );
    // reject the body under the selected mismatched crc32 declaration
    let Declared::Crc(expected) = declared else {
        panic!("selected crc lost its declaration tag");
    };
    assert!(matches!(
        body::read_verified(Cursor::new(CHECK), expected, CHECK.len()),
        Err(body::Hold::ChecksumMismatch)
    ));
}

// reject noncanonical alphabet padding and whitespace spellings
#[test]
fn rejects_noncanonical_base64_spellings() {
    let values = [
        "y/Q5Jg=",
        "y/Q5Jg===",
        "y/Q5Jg",
        "y-Q5Jg==",
        "y_Q5Jg==",
        "y/=5Jg==",
        " y/Q5Jg==",
        "y/Q5Jg== ",
    ];

    // keep every alternate spelling out of the typed checksum path
    for value in values {
        assert_eq!(
            held(&[("x-amz-checksum-crc32", value)]),
            Hold::InvalidDigest,
            "{value:?}"
        );
    }
}

// reject nonzero base64 tail bits at both supported pad widths
#[test]
fn rejects_nonzero_base64_pad_bits() {
    let cases = [
        ("x-amz-checksum-crc32", "y/Q5Jh=="),
        ("x-amz-checksum-crc64nvme", "rosUhgp5mIh="),
        ("x-amz-checksum-sha1", "98O8HYCOBHMq32eZZczDTKeuNEF="),
        (
            "x-amz-checksum-sha256",
            "FeKw08M4keuw8e9gnsQZQgwg4yDOlMZfvIwzEkSOsiV=",
        ),
    ];

    // distinguish canonical encodings from equivalent alternate spellings
    for (name, value) in cases {
        assert_eq!(held(&[(name, value)]), Hold::InvalidDigest, "{name}");
    }
}

// enforce exact sha byte counts even when encoded lengths coincide
#[test]
fn rejects_sha_values_with_neighboring_decoded_lengths() {
    let cases = [
        ("x-amz-checksum-sha1", "AAAAAAAAAAAAAAAAAAAAAAAAAA=="),
        ("x-amz-checksum-sha1", "AAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        (
            "x-amz-checksum-sha256",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==",
        ),
        (
            "x-amz-checksum-sha256",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ),
    ];

    // reject one byte shorter and one byte longer for each sha width
    for (name, value) in cases {
        assert_eq!(held(&[(name, value)]), Hold::InvalidDigest, "{name}");
    }
}

// distinguish composite suffixes from malformed full object digests
#[test]
fn holds_valid_part_suffixes_and_rejects_invalid_counts() {
    // accept only the reviewed numeric bounds as composite syntax
    for suffix in ["-1", "-10000"] {
        let value = format!("{SHA256}{suffix}");
        assert_eq!(
            held(&[("x-amz-checksum-sha256", &value)]),
            Hold::CompositeUnreviewed
        );
        assert_eq!(
            held(&[
                ("x-amz-checksum-type", "FULL_OBJECT"),
                ("x-amz-checksum-sha256", &value),
            ]),
            Hold::TypeConflict
        );
    }

    // do not broaden the composite syntax with zeroes or excess parts
    for suffix in ["-0", "-01", "-10001"] {
        let value = format!("{SHA256}{suffix}");
        assert_eq!(
            held(&[("x-amz-checksum-sha256", &value)]),
            Hold::InvalidDigest
        );
    }
}

// keep explicit composite metadata outside full body admission
#[test]
fn holds_explicit_composite_metadata_with_or_without_a_digest() {
    assert_eq!(
        held(&[("x-amz-checksum-type", "COMPOSITE")]),
        Hold::CompositeUnreviewed
    );
    assert_eq!(
        held(&[
            ("x-amz-checksum-crc32", CRC32),
            ("x-amz-checksum-type", "COMPOSITE"),
        ]),
        Hold::CompositeUnreviewed
    );
}

// classify absent type only when no checksum declaration exists
#[test]
fn distinguishes_absence_from_missing_and_unknown_type() {
    assert_eq!(assess(&[]), Ok(Declared::Absent));
    assert_eq!(
        assess(&[("etag", "ignored"), ("x-amz-meta-checksum", "ignored")]),
        Ok(Declared::Absent)
    );
    assert_eq!(
        held(&[("x-amz-checksum-type", "FULL_OBJECT")]),
        Hold::MissingDigest
    );
    assert_eq!(
        held(&[("x-amz-checksum-type", "full_object")]),
        Hold::UnknownType
    );
    assert_eq!(
        held(&[("x-amz-checksum-type", " FULL_OBJECT")]),
        Hold::UnknownType
    );
}

// hold every unimplemented checksum namespace instead of weakening it to absent
#[test]
fn holds_unsupported_checksum_algorithms() {
    let names = [
        "x-amz-checksum-sha512",
        "x-amz-checksum-xxhash64",
        "x-amz-checksum-future",
    ];

    // require the same fail closed result with and without a full object type
    for name in names {
        assert_eq!(held(&[(name, "AA==")]), Hold::UnsupportedAlgorithm);
        assert_eq!(
            held(&[("x-amz-checksum-type", "FULL_OBJECT"), (name, "AA=="),]),
            Hold::UnsupportedAlgorithm
        );
    }
}

// keep both md5 field spellings outside the reviewed algorithm set
#[test]
fn holds_each_md5_header() {
    assert_eq!(
        held(&[("content-md5", "1B2M2Y8AsgTpgAmY7PhCfg==")]),
        Hold::Md5Unreviewed
    );
    assert_eq!(
        held(&[("X-Amz-Checksum-Md5", "1B2M2Y8AsgTpgAmY7PhCfg==",)]),
        Hold::Md5Unreviewed
    );
}

// reject repeated field occurrences before selecting a declaration
#[test]
fn holds_duplicate_checksum_and_type_fields() {
    assert_eq!(
        held(&[
            ("x-amz-checksum-crc32", CRC32),
            ("X-AMZ-CHECKSUM-CRC32", CRC32),
        ]),
        Hold::DuplicateField
    );
    assert_eq!(
        held(&[
            ("x-amz-checksum-type", "FULL_OBJECT"),
            ("X-AMZ-CHECKSUM-TYPE", "FULL_OBJECT"),
        ]),
        Hold::DuplicateField
    );
    assert_eq!(
        held(&[
            ("x-amz-checksum-sha512", "AA=="),
            ("X-AMZ-CHECKSUM-SHA512", "AA=="),
        ]),
        Hold::DuplicateField
    );
    assert_eq!(
        held(&[
            ("content-md5", "1B2M2Y8AsgTpgAmY7PhCfg=="),
            ("CONTENT-MD5", "1B2M2Y8AsgTpgAmY7PhCfg=="),
        ]),
        Hold::DuplicateField
    );
}

// select each adjacent reviewed pair using the installed stock order
#[test]
fn selects_reviewed_digests_by_rank_not_presentation_order() {
    let pairs = [
        (
            ("X-AmZ-ChEcKsUm-Sha256", SHA256),
            ("x-amz-checksum-sha1", SHA1),
        ),
        (
            ("x-amz-checksum-sha1", SHA1),
            ("x-amz-checksum-crc32", CRC32),
        ),
        (
            ("x-amz-checksum-crc32", CRC32),
            ("x-amz-checksum-crc32c", CRC32C),
        ),
        (
            ("x-amz-checksum-crc32c", CRC32C),
            ("x-amz-checksum-crc64nvme", CRC64_NVME),
        ),
    ];

    // prove every adjacent ordering with and without explicit full-object type
    for (higher, lower) in pairs {
        let expected = assess(&[higher]).expect("reviewed single declaration should be typed");
        assert_eq!(assess(&[higher, lower]), Ok(expected));
        assert_eq!(assess(&[lower, higher]), Ok(expected));
        assert_eq!(
            assess(&[("x-amz-checksum-type", "FULL_OBJECT"), lower, higher]),
            Ok(expected)
        );
    }
}

// select the strongest reviewed field across every nonempty ordered arrangement
#[test]
fn selects_reviewed_digest_across_all_subsets_and_orders() {
    let known = [
        ("x-amz-checksum-sha256", SHA256),
        ("x-amz-checksum-sha1", SHA1),
        ("x-amz-checksum-crc32", CRC32),
        ("x-amz-checksum-crc32c", CRC32C),
        ("x-amz-checksum-crc64nvme", CRC64_NVME),
    ];
    let mut order = [0, 1, 2, 3, 4];
    let mut arrangements = BTreeSet::new();
    let mut subsets = BTreeSet::new();

    // cover every prefix of every full permutation
    loop {
        // include every nonempty prefix length
        for length in 1..=order.len() {
            let arrangement = order[..length].to_vec();
            // avoid repeating the same shorter arrangement
            if !arrangements.insert(arrangement.clone()) {
                continue;
            }
            let headers = arrangement
                .iter()
                .map(|&index| known[index])
                .collect::<Vec<_>>();
            let strongest = *arrangement
                .iter()
                .min()
                .expect("each arrangement is nonempty");
            let expected =
                assess(&[known[strongest]]).expect("reviewed single declaration should be typed");
            assert_eq!(assess(&headers), Ok(expected), "{arrangement:?}");
            let mut subset = arrangement;
            subset.sort_unstable();
            subsets.insert(subset);
        }
        // stop after the descending permutation
        if !next_permutation(&mut order) {
            break;
        }
    }
    assert_eq!(subsets.len(), 31);
    assert_eq!(arrangements.len(), 325);
}

// validate every reviewed declaration before choosing a ranked result
#[test]
fn holds_malformed_reviewed_digest_above_or_below_a_valid_digest() {
    let cases = [
        [
            ("x-amz-checksum-sha256", SHA256),
            ("x-amz-checksum-crc64nvme", "not-base64"),
        ],
        [
            ("x-amz-checksum-sha256", "not-base64"),
            ("x-amz-checksum-crc64nvme", CRC64_NVME),
        ],
    ];

    // never mask malformed metadata through selection
    for headers in cases {
        assert_eq!(held(&headers), Hold::InvalidDigest);
    }
}

// hold composite syntax whether it ranks above or below an ordinary digest
#[test]
fn holds_ranked_composite_declaration_instead_of_selecting_another_digest() {
    let sha1_composite = format!("{SHA1}-2");
    let crc32_composite = format!("{CRC32}-2");
    let cases = [
        [
            ("x-amz-checksum-sha1", sha1_composite.as_str()),
            ("x-amz-checksum-crc32", CRC32),
        ],
        [
            ("x-amz-checksum-sha1", SHA1),
            ("x-amz-checksum-crc32", crc32_composite.as_str()),
        ],
    ];

    // keep both implicit and contradictory explicit composite forms held
    for headers in cases {
        assert_eq!(held(&headers), Hold::CompositeUnreviewed);
        let typed = [
            ("x-amz-checksum-type", "FULL_OBJECT"),
            headers[0],
            headers[1],
        ];
        assert_eq!(held(&typed), Hold::TypeConflict);
    }
}

// keep mixed or wholly unreviewed declaration sets outside ranked selection
#[test]
fn holds_multiple_digests_when_any_declaration_is_unreviewed() {
    let cases = [
        [
            ("content-md5", "1B2M2Y8AsgTpgAmY7PhCfg=="),
            ("x-amz-checksum-crc32", CRC32),
        ],
        [
            ("x-amz-checksum-crc32", CRC32),
            ("x-amz-checksum-sha512", "AA=="),
        ],
        [
            ("x-amz-checksum-sha512", "AA=="),
            ("x-amz-checksum-xxhash64", "AA=="),
        ],
        [
            ("content-md5", "1B2M2Y8AsgTpgAmY7PhCfg=="),
            ("x-amz-checksum-md5", "1B2M2Y8AsgTpgAmY7PhCfg=="),
        ],
    ];

    // never prioritize across an unreviewed declaration
    for headers in cases {
        assert_eq!(held(&headers), Hold::MultipleDigests);
    }
}
