//! Exercise the body selection and representation-byte budget on safe fixtures.

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

pub mod body_policy;

use body_policy::{
    BodyAdmission, BodyMeta, BodyProfile, BodyRefusal, ContentCoding, DeclaredLength,
    NativeWireFailure, admit,
};

// output the independent budget result without reading from a socket
fn main() {
    // each record describes one exact synthetic body component case
    for line in include_str!("body_policy_cases.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [id, profile, framing, count, media, charset] = fields.as_slice() else {
            panic!("invalid body case");
        };
        let count = count.parse::<usize>().unwrap();
        let (profile, native_path) = match *profile {
            "ads" => (BodyProfile::AdsJson, None),
            "json" => (BodyProfile::CommonJson, None),
            "candidate" => (BodyProfile::NativeCandidate, Some("/candidates")),
            "candidate-alias" => (BodyProfile::NativeCandidate, Some("/CANDIDATES")),
            "raw" => (BodyProfile::RevenueCatRaw, None),
            _ => panic!("invalid profile"),
        };
        let coding = match *framing {
            "identity" | "chunked" | "absent" => ContentCoding::Identity,
            "gzip" | "gzip-declared" | "gzip-no-framing" => ContentCoding::Gzip,
            "deflate" => ContentCoding::Deflate,
            "br" => ContentCoding::Brotli,
            "zstd" => ContentCoding::Zstd,
            _ => panic!("invalid coding"),
        };
        let meta = BodyMeta {
            has_body: !matches!(*framing, "absent" | "gzip-no-framing"),
            application_json: *media == "json",
            charset: (*charset != "-")
                .then_some(*charset)
                .map(|value| value.trim_matches('"')),
            declared: match *framing {
                "identity" => DeclaredLength::Decimal(count as u64),
                // a single stored gzip block adds exactly 23 bytes to these fixtures
                "gzip-declared" => DeclaredLength::Decimal(count as u64 + 23),
                // all other fixture bodies use streaming framing
                _ => DeclaredLength::Absent,
            },
            coding,
        };
        let outcome = match admit(profile, meta) {
            Ok(BodyAdmission::Unselected) => "200\tunselected".to_string(),
            Ok(BodyAdmission::Read(mut budget)) => {
                assert_eq!(budget.coding(), coding);
                let result = budget
                    .charge(count / 2)
                    .and_then(|()| budget.charge(count - count / 2));
                // complete only after both representation chunks were charged
                match result.and_then(|()| budget.finish()) {
                    Ok(bytes) => format!("200\t{bytes}"),
                    Err(reason) => rejection(native_path, reason),
                }
            }
            Err(reason) => rejection(native_path, reason),
        };
        println!("{id}\t{outcome}");
    }
}

// distinguish component parser status from the native candidate response
fn rejection(native_path: Option<&str>, reason: BodyRefusal) -> String {
    // only selected native routes use these envelopes
    if let Some(path) = native_path {
        let parser = reason.component_status();
        return match reason.native_wire_failure("POST", path) {
            NativeWireFailure::Candidate { status, outcome } => {
                format!("{parser}\tcandidate:{status}:{}", outcome.as_str())
            }
            NativeWireFailure::Native { status, error } => {
                format!("{parser}\tnative:{status}:{error}")
            }
        };
    }
    format!("{}\trejected", reason.component_status())
}

#[cfg(test)]
mod tests {
    use super::*;

    // construct one baseline framing descriptor for the failure controls
    fn identity(declared: DeclaredLength) -> BodyMeta<'static> {
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared,
            coding: ContentCoding::Identity,
        }
    }

    // overflow leaves the writer unable to commit or resume the rejected body
    #[test]
    fn streaming_rejection_is_final() {
        let BodyAdmission::Read(mut budget) =
            admit(BodyProfile::AdsJson, identity(DeclaredLength::Absent)).unwrap()
        else {
            panic!("missing stream budget");
        };
        assert_eq!(budget.charge(2048), Ok(()));
        assert_eq!(budget.charge(usize::MAX), Err(BodyRefusal::PayloadTooLarge));
        assert_eq!(budget.charge(0), Err(BodyRefusal::PayloadTooLarge));
        assert_eq!(budget.finish(), Err(BodyRefusal::PayloadTooLarge));
    }

    // native rejects encoding before all body checks; other parsers do not
    #[test]
    fn native_encoding_precedes_body_policy() {
        let mut meta = identity(DeclaredLength::IntegerTooLarge);
        meta.coding = ContentCoding::Gzip;
        assert_eq!(
            admit(BodyProfile::NativeCandidate, meta),
            Err(BodyRefusal::NativeEncoding)
        );
        meta.coding = ContentCoding::Identity;
        assert_eq!(
            admit(BodyProfile::NativeCandidate, meta),
            Err(BodyRefusal::NativeDeclaredTooLarge)
        );
        meta.declared = DeclaredLength::Malformed;
        assert_eq!(
            admit(BodyProfile::NativeCandidate, meta),
            Err(BodyRefusal::NativeDeclaredMalformed)
        );
        meta.coding = ContentCoding::Unsupported;
        assert_eq!(
            admit(BodyProfile::CommonJson, meta),
            Err(BodyRefusal::UnsupportedEncoding)
        );
    }

    // an early end cannot return a partial representation as accepted
    #[test]
    fn identity_representation_must_match_declared_length() {
        let BodyAdmission::Read(mut budget) = admit(
            BodyProfile::RevenueCatRaw,
            identity(DeclaredLength::Decimal(99)),
        )
        .unwrap() else {
            panic!("missing stream budget");
        };
        assert_eq!(budget.charge(98), Ok(()));
        assert_eq!(budget.finish(), Err(BodyRefusal::LengthMismatch));
    }
}
