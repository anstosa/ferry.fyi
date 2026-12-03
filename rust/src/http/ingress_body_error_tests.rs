//! Check early response plans against the current ordinary/native/default topology.

use super::super::{
    api_policy::{ApiErrorCode, ErrorEnvelope},
    body_policy::{BodyProfile, BodyRefusal, native_checkin_policy::AutomaticCheckinOutcome},
    ingress_body_handoff::{BodyParserOwner, IngressBodyRefusal},
};
use super::*;

/// Construct one already classified parser refusal.
fn refusal(
    profile: BodyProfile,
    parser_owner: BodyParserOwner,
    error_boundary: BodyErrorBoundary,
    reason: BodyRefusal,
) -> IngressBodyRefusal {
    IngressBodyRefusal {
        profile,
        parser_owner,
        error_boundary,
        reason,
    }
}

/// The ordinary wrapper has not run, so OTA stays bare and regular API gets WSF.
#[test]
fn early_api_uses_original_request_and_unwrapped_ota() {
    let failure = BodyStreamFailure::InvalidEncoding(BodyErrorBoundary::OrdinaryApi);
    let ota = EarlyBodyError::Api(ApiError {
        status: 400,
        code: ApiErrorCode::InvalidRequest,
        envelope: ErrorEnvelope::Bare,
        www_authenticate: None,
    });
    assert_eq!(
        plan_early_body_error("POST", "/API/OTA/latest?q=yes", failure),
        ota
    );
    assert_eq!(
        plan_early_body_error("POST", "/api/user", failure),
        EarlyBodyError::Api(ApiError {
            status: 400,
            code: ApiErrorCode::InvalidRequest,
            envelope: ErrorEnvelope::WithWsfStatus,
            www_authenticate: None,
        }),
    );
}

/// A nested raw parser fails in the ordinary envelope, not the webhook response shape.
#[test]
fn webhook_parser_errors_use_outer_api() {
    assert_eq!(
        plan_early_body_refusal(
            "POST",
            "/api/supporter/revenuecat/webhook/production",
            refusal(
                BodyProfile::RevenueCatRaw,
                BodyParserOwner::RevenueCatRoute,
                BodyErrorBoundary::OrdinaryApi,
                BodyRefusal::PayloadTooLarge,
            )
        ),
        EarlyBodyError::Api(ApiError {
            status: 413,
            code: ApiErrorCode::PayloadTooLarge,
            envelope: ErrorEnvelope::WithWsfStatus,
            www_authenticate: None,
        }),
    );
}

/// The report router is outside /api and must not receive a fabricated JSON envelope.
#[test]
fn report_parser_errors_are_outer_default() {
    assert_eq!(
        plan_early_body_refusal(
            "POST",
            "/ad-reports/report-data",
            refusal(
                BodyProfile::AdReportJson,
                BodyParserOwner::AdReportRoute,
                BodyErrorBoundary::OuterDefault,
                BodyRefusal::UnsupportedCharset,
            )
        ),
        EarlyBodyError::OuterDefault { status: 415 },
    );
    assert_eq!(
        plan_early_body_error(
            "POST",
            "/ad-reports/report-data",
            BodyStreamFailure::DecoderUnavailable(BodyErrorBoundary::OuterDefault)
        ),
        EarlyBodyError::OuterDefault { status: 500 },
    );
}

/// A native owned error never falls through to the global error wrapper.
#[test]
fn native_candidate_errors_stay_native() {
    const NATIVE: &str = "/api/leaderboards/native/candidates";
    let failure = refusal(
        BodyProfile::NativeCandidate,
        BodyParserOwner::NativeRoute,
        BodyErrorBoundary::NativeRoute,
        BodyRefusal::LengthMismatch,
    );
    assert_eq!(
        plan_early_body_error("POST", NATIVE, BodyStreamFailure::LimitOrLength(failure)),
        EarlyBodyError::Native(NativeWireFailure::Candidate {
            status: 400,
            outcome: AutomaticCheckinOutcome::MalformedPayload,
        }),
    );
    assert_eq!(
        plan_early_body_error(
            "POST",
            NATIVE,
            BodyStreamFailure::InvalidEncoding(BodyErrorBoundary::NativeRoute)
        ),
        EarlyBodyError::InconsistentDecoderBoundary,
    );
}
