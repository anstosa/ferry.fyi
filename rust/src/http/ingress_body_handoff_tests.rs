//! Focused capability and budget invariants for ingress body handoff.

use crate::{
    api_policy::ApiClass,
    body_policy::{BodyMeta, BodyProfile, BodyRefusal, ContentCoding, DeclaredLength},
    cache::CachePolicy,
    ingress_body_handoff::{
        AcceptedIngressBody, BodyErrorBoundary, BodyParserOwner, IngressBodyAdmission,
        IngressBodyPlan, IngressBodyRefusal, RouteLocalRequirement, prepare_body,
    },
    ingress_dispatch::{
        ApiErrorBoundary, IngressBody, IngressMount, IngressSelection, TransportPath,
    },
};

/// Build one complete prior selection without replaying route matching.
fn selection(
    mount: IngressMount,
    body: IngressBody,
    api_error_boundary: ApiErrorBoundary,
) -> IngressSelection {
    IngressSelection {
        cache: CachePolicy::RouteOwned,
        strict_transport_security: None,
        transport_path: TransportPath::NotApplied,
        mount,
        body,
        api_error_boundary,
    }
}

/// Build one selected identity JSON representation.
fn json_meta(declared: DeclaredLength) -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared,
        coding: ContentCoding::Identity,
    }
}

// prove the private report parser receives a real four-kibibyte budget
#[test]
fn ad_report_uses_uniform_body_budget() {
    let selected = selection(
        IngressMount::AdReport,
        IngressBody::AdReportJson,
        ApiErrorBoundary::None,
    );
    let IngressBodyPlan::Immediate(capability) = prepare_body(&selected) else {
        panic!("missing immediate report parser");
    };
    assert_eq!(capability.profile(), BodyProfile::AdReportJson);
    assert_eq!(capability.limit(), 4096);
    let IngressBodyAdmission::Read(mut budget) =
        capability.admit(json_meta(DeclaredLength::Decimal(4096)))
    else {
        panic!("missing report byte budget");
    };
    assert_eq!(budget.charge(2048), Ok(()));
    assert_eq!(budget.charge(2048), Ok(()));
    assert_eq!(
        budget.finish(),
        Ok(AcceptedIngressBody {
            profile: BodyProfile::AdReportJson,
            parser_owner: BodyParserOwner::AdReportRoute,
            error_boundary: BodyErrorBoundary::OuterDefault,
            bytes: 4096,
        })
    );
}

// prove ordinary and web parser failures retain distinct terminal owners
#[test]
fn common_json_preserves_error_owner() {
    let ordinary = selection(
        IngressMount::OrdinaryApi(ApiClass::Authenticated),
        IngressBody::Verified(BodyProfile::CommonJson),
        ApiErrorBoundary::Ordinary,
    );
    let IngressBodyPlan::Immediate(ordinary) = prepare_body(&ordinary) else {
        panic!("missing ordinary parser");
    };
    let IngressBodyAdmission::Refused(refusal) =
        ordinary.admit(json_meta(DeclaredLength::IntegerTooLarge))
    else {
        panic!("ordinary oversize must refuse");
    };
    assert_eq!(refusal.parser_owner, BodyParserOwner::Global);
    assert_eq!(refusal.error_boundary, BodyErrorBoundary::OrdinaryApi);
    let web = selection(
        IngressMount::WebStaticFallback,
        IngressBody::Verified(BodyProfile::CommonJson),
        ApiErrorBoundary::None,
    );
    let IngressBodyPlan::Immediate(web) = prepare_body(&web) else {
        panic!("missing web parser");
    };
    let IngressBodyAdmission::Refused(refusal) =
        web.admit(json_meta(DeclaredLength::IntegerTooLarge))
    else {
        panic!("web oversize must refuse");
    };
    assert_eq!(refusal.parser_owner, BodyParserOwner::Global);
    assert_eq!(refusal.error_boundary, BodyErrorBoundary::OuterDefault);
}

// prove streaming overflow refuses before an accepted body can be released
#[test]
fn ad_budget_blocks_forwarding_after_overflow() {
    let selected = selection(
        IngressMount::OrdinaryApi(ApiClass::AdMeasurement),
        IngressBody::Verified(BodyProfile::AdsJson),
        ApiErrorBoundary::Ordinary,
    );
    let IngressBodyPlan::Immediate(capability) = prepare_body(&selected) else {
        panic!("missing ad parser");
    };
    let IngressBodyAdmission::Read(mut budget) =
        capability.admit(json_meta(DeclaredLength::Absent))
    else {
        panic!("missing ad byte budget");
    };
    assert_eq!(budget.charge(2048), Ok(()));
    assert_eq!(
        budget.charge(1),
        Err(IngressBodyRefusal {
            profile: BodyProfile::AdsJson,
            parser_owner: BodyParserOwner::Global,
            error_boundary: BodyErrorBoundary::OrdinaryApi,
            reason: BodyRefusal::PayloadTooLarge,
        })
    );
    assert_eq!(
        budget.finish(),
        Err(IngressBodyRefusal {
            profile: BodyProfile::AdsJson,
            parser_owner: BodyParserOwner::Global,
            error_boundary: BodyErrorBoundary::OrdinaryApi,
            reason: BodyRefusal::PayloadTooLarge,
        })
    );
}

// prove native and provider parsers remain behind their owning effects
#[test]
fn route_local_profiles_do_not_grant_immediate_admission() {
    let native = selection(
        IngressMount::NativeAutomatic,
        IngressBody::Verified(BodyProfile::NativeCandidate),
        ApiErrorBoundary::None,
    );
    let IngressBodyPlan::RouteLocal(native) = prepare_body(&native) else {
        panic!("native parser must remain guarded");
    };
    assert_eq!(
        native.requirement(),
        RouteLocalRequirement::NativeTransportAndOrigin
    );
    assert_eq!(native.parser_owner(), BodyParserOwner::NativeRoute);
    assert_eq!(native.error_boundary(), BodyErrorBoundary::NativeRoute);
    let revenue = selection(
        IngressMount::RevenueCatWebhook,
        IngressBody::Verified(BodyProfile::RevenueCatRaw),
        ApiErrorBoundary::None,
    );
    let IngressBodyPlan::RouteLocal(revenue) = prepare_body(&revenue) else {
        panic!("raw parser must remain guarded");
    };
    assert_eq!(
        revenue.requirement(),
        RouteLocalRequirement::RevenueCatRateLimit
    );
    assert_eq!(revenue.parser_owner(), BodyParserOwner::RevenueCatRoute);
    assert_eq!(revenue.error_boundary(), BodyErrorBoundary::OrdinaryApi);
}

// prove a forged mount and parser combination fails closed
#[test]
fn inconsistent_selection_grants_no_parser() {
    let forged = selection(
        IngressMount::WebStaticFallback,
        IngressBody::Verified(BodyProfile::RevenueCatRaw),
        ApiErrorBoundary::None,
    );
    assert_eq!(
        prepare_body(&forged),
        IngressBodyPlan::InconsistentSelection
    );
}
