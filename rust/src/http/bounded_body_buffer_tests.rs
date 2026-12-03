//! Exercise real selection, representation limits and terminal byte custody.

use super::super::{
    body_policy::{BodyMeta, BodyProfile, BodyRefusal, DeclaredLength},
    early_policy::PeerTransport,
    ingress_body_handoff::{
        BodyErrorBoundary, BodyParserOwner, IngressBodyAdmission, IngressBodyPlan, prepare_body,
    },
    ingress_dispatch::{IngressRequest, dispatch},
};
use super::*;

/// Construct a fresh body reader only through the real selected route.
fn buffer(path: &str, coding: ContentCoding, declared: u64) -> BoundedBodyBuffer {
    let selected = dispatch(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method: "POST",
        target: path,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let IngressBodyPlan::Immediate(capability) = prepare_body(&selected) else {
        panic!("fixture needs a directly admitted parser");
    };
    let IngressBodyAdmission::Read(budget) = capability.admit(BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(declared),
        coding,
    }) else {
        panic!("fixture metadata should be accepted");
    };
    BoundedBodyBuffer::new(budget)
}

/// Preserve exact whitespace and bytes with the selected ordinary boundary metadata.
#[test]
fn moves_exact_owned_representation_after_end_of_body() {
    let mut reader = buffer("/api/ads/exposure", ContentCoding::Identity, 6);
    assert_eq!(reader.coding(), ContentCoding::Identity);
    reader.append_representation(b"{ ").unwrap();
    reader.append_representation(b"}\r\n ").unwrap();
    let result = reader.finish().unwrap();
    assert_eq!(result.bytes(), b"{ }\r\n ");
    let (accepted, bytes) = result.into_parts();
    assert_eq!(accepted.profile, BodyProfile::AdsJson);
    assert_eq!(accepted.parser_owner, BodyParserOwner::Global);
    assert_eq!(accepted.error_boundary, BodyErrorBoundary::OrdinaryApi);
    assert_eq!(accepted.bytes, bytes.len());
}

/// Compressed input charges decompressed bytes, then loses its whole candidate on refusal.
#[test]
fn no_prefix_survives_a_oversized_representation() {
    let mut reader = buffer("/api/ads/exposure", ContentCoding::Gzip, 31);
    assert_eq!(reader.coding(), ContentCoding::Gzip);
    // reserve in chunks without exceeding the selected 2 KiB allocation target
    reader.append_representation(&[b' '; 1_500]).unwrap();
    reader.append_representation(&[b' '; 548]).unwrap();
    assert_eq!(reader.bytes.len(), 2_048);
    assert!(reader.bytes.capacity() <= 2_048);
    let refusal = reader.append_representation(b" ").unwrap_err();
    assert_eq!(refusal.reason, BodyRefusal::PayloadTooLarge);
    assert_eq!(refusal.error_boundary, BodyErrorBoundary::OrdinaryApi);
    assert_eq!(reader.bytes.capacity(), 0);
    assert_eq!(reader.append_representation(b"").unwrap_err(), refusal);
    assert!(matches!(reader.finish(), Err(error) if error == refusal));
}

/// A completed but mismatched framing length never yields an accepted representation.
#[test]
fn identity_length_mismatch_keeps_body_private() {
    let mut reader = buffer("/ad-reports/report-data", ContentCoding::Identity, 5);
    reader.append_representation(b"{ }").unwrap();
    let Err(refusal) = reader.finish() else {
        panic!("mismatched length must not release bytes");
    };
    assert_eq!(refusal.reason, BodyRefusal::LengthMismatch);
    assert_eq!(refusal.profile, BodyProfile::AdReportJson);
    assert_eq!(refusal.parser_owner, BodyParserOwner::AdReportRoute);
    assert_eq!(refusal.error_boundary, BodyErrorBoundary::OuterDefault);
}
