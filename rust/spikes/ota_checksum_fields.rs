//! offline selection among declared checksums, not admission of a response

#[path = "ota_crc_body.rs"]
pub mod body;
pub use body::Checksum;

const PREFIX: &str = "x-amz-checksum-";
const MAX_DIGEST_WIRE_BYTES: usize = 128;

#[derive(Clone, Copy)]
enum Algorithm {
    Sha256,
    Sha1,
    Crc32,
    Crc32c,
    Crc64Nvme,
}

// try only the stock order witnessed for these five full-object digests
const RANKED_FIELDS: [(&str, Algorithm); 5] = [
    ("x-amz-checksum-sha256", Algorithm::Sha256),
    ("x-amz-checksum-sha1", Algorithm::Sha1),
    ("x-amz-checksum-crc32", Algorithm::Crc32),
    ("x-amz-checksum-crc32c", Algorithm::Crc32c),
    ("x-amz-checksum-crc64nvme", Algorithm::Crc64Nvme),
];

/// only the metadata needed by a later verification step
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Declared {
    Absent,
    Crc(Checksum),
    Sha1([u8; 20]),
    Sha256([u8; 32]),
}

/// unproved or malformed input never becomes absent or a weaker checksum
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hold {
    DuplicateField,
    MultipleDigests,
    UnsupportedAlgorithm,
    Md5Unreviewed,
    CompositeUnreviewed,
    TypeConflict,
    UnknownType,
    MissingDigest,
    InvalidDigest,
}

// decode the ordinary base64 alphabet without a url-safe alias
fn sextet(byte: u8) -> Option<u16> {
    match byte {
        b'A'..=b'Z' => Some(u16::from(byte - b'A')),
        b'a'..=b'z' => Some(u16::from(byte - b'a') + 26),
        b'0'..=b'9' => Some(u16::from(byte - b'0') + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

// decode only the canonical padded form for one exact checksum width
fn exact_digest<const N: usize>(value: &str) -> Result<[u8; N], Hold> {
    let raw = value.as_bytes();
    let symbols = (N * 8).div_ceil(6);
    // validate size and padding before reading any symbol
    if raw.len() != N.div_ceil(3) * 4 || raw[symbols..].iter().any(|&b| b != b'=') {
        return Err(Hold::InvalidDigest);
    }
    let mut bytes = [0; N];
    let mut pending = 0;
    let mut bits = 0;
    let mut written = 0;
    // consume the data symbols in order, leaving only the tail pad bits
    for &symbol in &raw[..symbols] {
        pending = (pending << 6) | sextet(symbol).ok_or(Hold::InvalidDigest)?;
        bits += 6;
        // canonical lengths yield at most one byte per symbol
        if bits >= 8 {
            bits -= 8;
            bytes[written] = (pending >> bits) as u8;
            written += 1;
            pending &= (1 << bits) - 1;
        }
    }
    // nonzero pad bits would create a second spelling of the same bytes
    if pending != 0 {
        return Err(Hold::InvalidDigest);
    }
    Ok(bytes)
}

// identify a syntactic part-count suffix without interpreting a composite digest
fn part_suffix(value: &str) -> bool {
    value.rsplit_once('-').is_some_and(|(_, count)| {
        count.len() <= 5
            && !count.starts_with('0')
            && count.bytes().all(|b| b.is_ascii_digit())
            && count
                .parse::<u16>()
                .is_ok_and(|n| (1..=10_000).contains(&n))
    })
}

// rule out unreviewed value shapes before decoding a full-object digest
fn check_full_shape(value: &str, full_type: bool) -> Result<(), Hold> {
    // keep each inspected checksum value small before inspecting a suffix
    if value.len() > MAX_DIGEST_WIRE_BYTES {
        return Err(Hold::InvalidDigest);
    }
    // a part count cannot be treated as an ordinary full-object digest
    if part_suffix(value) {
        return Err(if full_type {
            Hold::TypeConflict
        } else {
            Hold::CompositeUnreviewed
        });
    }
    Ok(())
}

impl Algorithm {
    // decode each reviewed field into its exact nominal wire width
    fn decode(self, value: &str) -> Result<Declared, Hold> {
        Ok(match self {
            Self::Sha256 => Declared::Sha256(exact_digest(value)?),
            Self::Sha1 => Declared::Sha1(exact_digest(value)?),
            Self::Crc32 => Declared::Crc(Checksum::Crc32(exact_digest(value)?)),
            Self::Crc32c => Declared::Crc(Checksum::Crc32c(exact_digest(value)?)),
            Self::Crc64Nvme => Declared::Crc(Checksum::Crc64Nvme(exact_digest(value)?)),
        })
    }
}

// keep both md5 spellings out until a production binding is reviewed
fn is_md5(name: &str) -> bool {
    name.eq_ignore_ascii_case("content-md5") || name.eq_ignore_ascii_case("x-amz-checksum-md5")
}

/// inspect separate field occurrences supplied by a trusted http parser;
/// validate all reviewed declarations, then return only the highest ranked
/// digest. unreviewed or composite metadata still holds the whole response
pub fn assess(headers: &[(&str, &str)]) -> Result<Declared, Hold> {
    let mut checksum_type = None;
    let mut ranked = [None; RANKED_FIELDS.len()];
    let mut unreviewed: Option<(&str, &str)> = None;
    // collect separate fields before interpreting precedence
    for &(name, value) in headers {
        // keep type separate from digest occurrences
        if name.eq_ignore_ascii_case("x-amz-checksum-type") {
            // never merge repeated type fields
            if checksum_type.replace(value).is_some() {
                return Err(Hold::DuplicateField);
            }
        } else if let Some(rank) = RANKED_FIELDS
            .iter()
            .position(|(known, _)| name.eq_ignore_ascii_case(known))
        {
            // never merge repeated digest fields
            if ranked[rank].replace(value).is_some() {
                return Err(Hold::DuplicateField);
            }
        } else if name
            .get(..PREFIX.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
            || name.eq_ignore_ascii_case("content-md5")
        {
            // preserve ambiguity for combinations outside the reviewed set
            if let Some((previous, _)) = unreviewed.replace((name, value)) {
                return Err(if name.eq_ignore_ascii_case(previous) {
                    Hold::DuplicateField
                } else {
                    Hold::MultipleDigests
                });
            }
        }
    }
    let full_type = match checksum_type {
        Some("COMPOSITE") => return Err(Hold::CompositeUnreviewed),
        Some("FULL_OBJECT") => true,
        None => false,
        Some(_) => return Err(Hold::UnknownType),
    };
    // an unreviewed field cannot be hidden behind a known one
    if let Some((name, value)) = unreviewed {
        // leave mixed algorithm choices unresolved
        if ranked.iter().any(Option::is_some) {
            return Err(Hold::MultipleDigests);
        }
        // distinguish either md5 spelling from unrelated algorithms
        if is_md5(name) {
            return Err(Hold::Md5Unreviewed);
        }
        check_full_shape(value, full_type)?;
        return Err(Hold::UnsupportedAlgorithm);
    }
    let mut chosen = None;
    // retain only the strongest digest while requiring every declaration to be canonical
    for ((_, algorithm), field) in RANKED_FIELDS.into_iter().zip(ranked) {
        // do not require all five fields to be present
        if let Some(value) = field {
            check_full_shape(value, full_type)?;
            let declared = algorithm.decode(value)?;
            chosen.get_or_insert(declared);
        }
    }
    match chosen {
        Some(declared) => Ok(declared),
        None if full_type => Err(Hold::MissingDigest),
        None => Ok(Declared::Absent),
    }
}

#[cfg(test)]
#[path = "ota_checksum_fields_tests.rs"]
mod tests;
