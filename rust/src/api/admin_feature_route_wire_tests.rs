use std::fmt::Write as _;

use crate::{
    api::admin_feature_policy::{AdminFeaturePolicyErrorBody, AdminFeaturePolicyState},
    http::buffered_response::ContentLengthPlan,
};

use super::*;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Build the same selected typed response used by the existing feature service.
fn response(name: &str) -> AdminFeaturePolicyResponse {
    let (status, envelope) = match name {
        "feature-read" | "feature-head" | "feature-update" => (
            200,
            AdminFeaturePolicyApiEnvelope::Route {
                body: AdminFeaturePolicyResponseBody::State(AdminFeaturePolicyState {
                    enabled: true,
                    kill_switch: false,
                    name: FeatureFlagName::Leaderboards,
                    subjects: vec!["auth0|fixture".into()],
                }),
                wsf_status: STATUS,
            },
        ),
        "feature-invalid" => (
            400,
            AdminFeaturePolicyApiEnvelope::Route {
                body: AdminFeaturePolicyResponseBody::Error(
                    AdminFeaturePolicyErrorBody::InvalidFeatureSettings,
                ),
                wsf_status: STATUS,
            },
        ),
        "feature-failure" => (
            500,
            AdminFeaturePolicyApiEnvelope::ErrorHandler {
                body: AdminFeaturePolicyResponseBody::Error(
                    AdminFeaturePolicyErrorBody::InternalError,
                ),
                wsf_status: STATUS,
            },
        ),
        _ => unreachable!(),
    };
    AdminFeaturePolicyResponse {
        envelope,
        metadata: AdminFeaturePolicyResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// Compare normal read/update bytes and shared errors with the socketless TypeScript sender.
#[test]
fn emits_admin_feature_wire() {
    println!("admin feature wire begin");
    // cover implicit HEAD and nonconditional PUT as well as ordinary GET
    for (name, method) in [
        ("feature-read", "GET"),
        ("feature-head", "HEAD"),
        ("feature-update", "PUT"),
        ("feature-invalid", "PUT"),
        ("feature-failure", "GET"),
    ] {
        let response = encode_admin_feature_response(response(name)).unwrap();
        let plan = response.plan(method, Freshness::default());
        let ContentLengthPlan::Set(length) = plan.content_length else {
            panic!("complete JSON representation must have a length");
        };
        let mut bytes = String::new();
        // render only bytes actually emitted by the buffered sender
        for byte in plan.body.unwrap_or_default() {
            write!(&mut bytes, "{byte:02x}").unwrap();
        }
        println!(
            "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{bytes}",
            plan.status,
            plan.etag.as_deref().unwrap_or("-"),
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
            response.metadata.content_type,
            response.metadata.x_robots_tag.unwrap_or("-"),
        );
    }
    println!("admin feature wire end");
}
