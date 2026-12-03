//! Exercise selected parser capabilities and byte budgets without decoding.

#![allow(dead_code)]
#![forbid(unsafe_code)]

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

mod api_policy;
mod body_policy;
mod cache;
mod early_policy;
mod ingress_body_handoff;
mod ingress_dispatch;
mod native_ingress_gate;
mod probes;

use api_policy::ApiClass;
use body_policy::{BodyMeta, BodyProfile, BodyRefusal, ContentCoding, DeclaredLength};
use cache::CachePolicy;
use ingress_body_handoff::{
    BodyErrorBoundary, BodyParserOwner, IngressBodyAdmission, IngressBodyPlan,
    RouteLocalRequirement, prepare_body,
};
use ingress_dispatch::{
    ApiErrorBoundary, IngressBody, IngressMount, IngressSelection, TransportPath,
};
use std::io::{self, BufRead};

/// Execute only the bounded cases emitted by the source-checking Node fixture.
fn main() {
    // keep one fixture matrix shared between source evidence and Rust effects
    for line in io::stdin().lock().lines() {
        let line = line.expect("fixture input");
        let fields: Vec<_> = line.split('\t').collect();
        let [id, kind, declared, media, charges] = fields.as_slice() else {
            panic!("bad ingress body fixture");
        };
        let selection = fixture_selection(kind);
        let mut trace = vec!["select"];
        let (plan, profile, limit, parser, boundary, requirement, outcome) = project_plan(
            prepare_body(&selection),
            declared,
            media,
            charges,
            &mut trace,
        );
        println!(
            "{id}\t{plan}\t{profile}\t{limit}\t{parser}\t{boundary}\t{requirement}\t{outcome}\t{}",
            trace.join(",")
        );
    }
}

/// Construct one already-verified ingress result without replaying routing.
fn fixture_selection(kind: &str) -> IngressSelection {
    let (mount, body, api_error_boundary) = match kind {
        "ads" => (
            IngressMount::OrdinaryApi(ApiClass::AdMeasurement),
            IngressBody::Verified(BodyProfile::AdsJson),
            ApiErrorBoundary::Ordinary,
        ),
        "ordinary" => (
            IngressMount::OrdinaryApi(ApiClass::Authenticated),
            IngressBody::Verified(BodyProfile::CommonJson),
            ApiErrorBoundary::Ordinary,
        ),
        "web" => (
            IngressMount::WebStaticFallback,
            IngressBody::Verified(BodyProfile::CommonJson),
            ApiErrorBoundary::None,
        ),
        "report" => (
            IngressMount::AdReport,
            IngressBody::AdReportJson,
            ApiErrorBoundary::None,
        ),
        "native" => (
            IngressMount::NativeAutomatic,
            IngressBody::Verified(BodyProfile::NativeCandidate),
            ApiErrorBoundary::None,
        ),
        "revenue" => (
            IngressMount::RevenueCatWebhook,
            IngressBody::Verified(BodyProfile::RevenueCatRaw),
            ApiErrorBoundary::None,
        ),
        "none" => (
            IngressMount::NativeAutomatic,
            IngressBody::None,
            ApiErrorBoundary::None,
        ),
        "forged" => (
            IngressMount::WebStaticFallback,
            IngressBody::Verified(BodyProfile::RevenueCatRaw),
            ApiErrorBoundary::None,
        ),
        _ => panic!("bad fixture selection"),
    };
    IngressSelection {
        cache: CachePolicy::RouteOwned,
        strict_transport_security: None,
        transport_path: TransportPath::NotApplied,
        mount,
        body,
        api_error_boundary,
    }
}

/// Project capability selection and immediate budget effects.
fn project_plan(
    plan: IngressBodyPlan,
    declared: &str,
    media: &str,
    charges: &str,
    trace: &mut Vec<&'static str>,
) -> (
    &'static str,
    &'static str,
    usize,
    &'static str,
    &'static str,
    &'static str,
    String,
) {
    // distinguish parser-free and fail-closed selections before admission
    match plan {
        IngressBodyPlan::NoParser => {
            trace.push("forward");
            ("none", "-", 0, "-", "-", "-", "no-parser".to_owned())
        }
        IngressBodyPlan::InconsistentSelection => {
            trace.push("reject");
            (
                "inconsistent",
                "-",
                0,
                "-",
                "-",
                "-",
                "inconsistent".to_owned(),
            )
        }
        IngressBodyPlan::RouteLocal(capability) => {
            trace.push("defer");
            (
                "route-local",
                profile_name(capability.profile()),
                capability.limit(),
                parser_name(capability.parser_owner()),
                boundary_name(capability.error_boundary()),
                requirement_name(capability.requirement()),
                "deferred".to_owned(),
            )
        }
        IngressBodyPlan::Immediate(capability) => {
            trace.push("admit");
            let profile = capability.profile();
            let limit = capability.limit();
            let parser = capability.parser_owner();
            let boundary = capability.error_boundary();
            let outcome = run_admission(
                capability.admit(fixture_meta(declared, media)),
                charges,
                trace,
            );
            (
                "immediate",
                profile_name(profile),
                limit,
                parser_name(parser),
                boundary_name(boundary),
                "-",
                outcome,
            )
        }
    }
}

/// Run streaming charges and finish before recording a forward.
fn run_admission(
    admission: IngressBodyAdmission,
    charges: &str,
    trace: &mut Vec<&'static str>,
) -> String {
    // admission determines whether any representation budget exists
    match admission {
        IngressBodyAdmission::Unselected { .. } => {
            trace.extend(["unselected", "forward"]);
            "unselected".to_owned()
        }
        IngressBodyAdmission::Refused(refusal) => {
            trace.push("refuse");
            refusal_name(refusal.reason).to_owned()
        }
        IngressBodyAdmission::Read(mut budget) => {
            // charge every declared decoded chunk before finish or forwarding
            for bytes in fixture_charges(charges) {
                // stop permanently on the first budget refusal
                if let Err(refusal) = budget.charge(bytes) {
                    trace.push("refuse");
                    return refusal_name(refusal.reason).to_owned();
                }
                trace.push("charge");
            }
            trace.push("finish");
            // only a successful complete representation reaches forwarding
            match budget.finish() {
                Ok(accepted) => {
                    trace.push("forward");
                    format!("accepted:{}", accepted.bytes)
                }
                Err(refusal) => {
                    trace.push("refuse");
                    refusal_name(refusal.reason).to_owned()
                }
            }
        }
    }
}

/// Build body metadata without reading or decoding bytes.
fn fixture_meta<'a>(declared: &str, media: &str) -> BodyMeta<'a> {
    BodyMeta {
        has_body: true,
        application_json: media == "json",
        charset: None,
        declared: match declared {
            "absent" => DeclaredLength::Absent,
            "too-large" => DeclaredLength::IntegerTooLarge,
            value => DeclaredLength::Decimal(value.parse().expect("declared length")),
        },
        coding: ContentCoding::Identity,
    }
}

/// Parse the bounded comma-separated decoded chunk sizes.
fn fixture_charges(charges: &str) -> impl Iterator<Item = usize> + '_ {
    charges
        .split(',')
        .filter(|value| *value != "-")
        .map(|value| value.parse().expect("charge"))
}

/// Name one parser profile for parity output.
fn profile_name(profile: BodyProfile) -> &'static str {
    // keep every existing profile explicit
    match profile {
        BodyProfile::AdReportJson => "ad-report-json",
        BodyProfile::AdsJson => "ads-json",
        BodyProfile::CommonJson => "common-json",
        BodyProfile::NativeCandidate => "native-json",
        BodyProfile::RevenueCatRaw => "revenuecat-raw",
    }
}

/// Name one refusal relevant to the bounded fixture matrix.
fn refusal_name(reason: BodyRefusal) -> &'static str {
    // unexpected refusal kinds indicate fixture or ordering drift
    match reason {
        BodyRefusal::PayloadTooLarge => "refused:payload-too-large",
        BodyRefusal::LengthMismatch => "refused:length-mismatch",
        _ => panic!("unexpected fixture refusal"),
    }
}

/// Name the selected middleware that owns reading representation bytes.
fn parser_name(owner: BodyParserOwner) -> &'static str {
    // parser ownership remains separate from downstream error-mode matching
    match owner {
        BodyParserOwner::Global => "global",
        BodyParserOwner::AdReportRoute => "ad-report-route",
        BodyParserOwner::NativeRoute => "native-route",
        BodyParserOwner::RevenueCatRoute => "revenuecat-route",
    }
}

/// Name the response boundary that owns a body refusal.
fn boundary_name(boundary: BodyErrorBoundary) -> &'static str {
    // keep route-local ownership visible even while admission is deferred
    match boundary {
        BodyErrorBoundary::OrdinaryApi => "ordinary-api",
        BodyErrorBoundary::NativeRoute => "native-route",
        BodyErrorBoundary::OuterDefault => "outer-default",
    }
}

/// Name the still-required route-local effect.
fn requirement_name(requirement: RouteLocalRequirement) -> &'static str {
    // these labels are capability requirements, not executed effects
    match requirement {
        RouteLocalRequirement::NativeTransportAndOrigin => "native-transport-origin",
        RouteLocalRequirement::RevenueCatRateLimit => "revenuecat-rate-limit",
    }
}

#[cfg(test)]
#[path = "ingress_body_handoff_tests.rs"]
mod tests;
