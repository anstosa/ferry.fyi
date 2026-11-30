use std::{
    fmt::Write as _,
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        ad_exposure_route::{AdCampaignCreative, AdExposureSupporter},
        ad_mutation_route::ForwardedAdMeasurementEvent,
    },
    http::{application_auth::AuthDecision, buffered_response::ContentLengthPlan},
};

use super::*;

/// An already-decoded ordinary object with only the strings used in source observations.
struct FixtureJson<'a>(&'a [(&'a str, &'a str)]);

impl Json for FixtureJson<'_> {
    type Node = usize;

    /// Describe the single object or one string value.
    fn kind(&self, node: usize) -> Kind<'_> {
        // index zero denotes the top-level object
        if node == 0 {
            Kind::Object
        } else {
            Kind::String(self.0[node - 1].1)
        }
    }

    /// Read one present own property.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        (node == 0)
            .then(|| self.0.iter().position(|(key, _)| *key == name))
            .flatten()
            .map(|index| index + 1)
    }

    /// This fixture contains no arrays.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// No array items are reachable.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

struct Effects {
    trace: Mutex<Vec<&'static str>>,
    outcome: &'static str,
}

impl Effects {
    /// Record the observable order of real route effects and final status sampling.
    fn mark(&self, event: &'static str) {
        self.trace.lock().unwrap().push(event);
    }

    /// Supply the same mutable-status observation as the socketless Node controller.
    fn status(&self) -> WsfStatus {
        self.mark("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

impl AdExposureEffects for Effects {
    /// Anonymous requests must not inspect a supporter.
    fn supporter<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'a {
        ready(Err(()))
    }

    /// Return the controlled source-shaped exposure or one private failure.
    fn issue<'a>(
        &'a self,
        placement_key: &'a str,
    ) -> impl Future<Output = Result<AdExposure, ()>> + Send + 'a {
        self.mark("issue");
        assert_eq!(placement_key, "home");
        // emit a deterministic service failure for the ordinary shared-error path
        let result = if self.outcome == "failure" {
            Err(())
        // measurement disabled has three explicit null fields
        } else if self.outcome == "empty" {
            Ok(AdExposure {
                creative: None,
                expires_at: None,
                token: None,
            })
        } else {
            Ok(AdExposure {
                creative: Some(AdCampaignCreative {
                    advertiser_name: "Ferry Coffee".into(),
                    body: "Sail \"awake\"\n".into(),
                    campaign_id: "campaign-fixture".into(),
                    headline: "Coffee aboard".into(),
                    placement_key: placement_key.into(),
                    target_url: "https://example.invalid/coffee".into(),
                }),
                expires_at: Some("2026-11-25T12:00:00.000Z".into()),
                token: Some("adx_fixture".into()),
            })
        };
        ready(result)
    }
}

impl AdMutationEffects for Effects {
    /// Assert the anonymous business path does not need supporter data.
    fn supporter<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'a {
        ready(Err(()))
    }

    /// Record one ordinary served-event claim.
    fn claim<'a>(
        &'a self,
        token: &'a str,
        event: ForwardedAdMeasurementEvent,
    ) -> impl Future<Output = Result<(), ()>> + Send + 'a {
        assert_eq!(token, "adx_fixture");
        assert_eq!(event.admitted_as().as_str(), "served");
        self.mark("claim");
        ready(Ok(()))
    }

    /// Return the selected fixture destination or an ordinary missing record.
    fn resolve_click<'a>(
        &'a self,
        campaign: &'a str,
        token: &'a str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'a {
        assert_eq!(campaign, "campaign-fixture");
        assert_eq!(token, "adx_fixture");
        self.mark("click");
        ready(Ok(
            (self.outcome != "missing").then(|| "https://example.invalid/coffee".into())
        ))
    }
}

/// Settle only inert fixture effects without a selected async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert route future must settle"),
    }
}

/// Render the exact transport decisions in the source fixture's protocol.
fn row(name: &str, response: &AdRouteWireResponse, effects: &Effects) {
    let plan = response.plan_post(Freshness::default());
    let length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Remove => "-".into(),
        ContentLengthPlan::Preserve => panic!("unexpected preserved length"),
    };
    let mut bytes = String::new();
    // capture the bytes actually sent rather than only parsed JSON
    for byte in plan.body.unwrap_or_default() {
        write!(&mut bytes, "{byte:02x}").unwrap();
    }
    let trace = effects.trace.lock().unwrap().join(",");
    println!(
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{bytes}\t{trace}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        response.cache_control,
        response.cdn_cache_control,
        response.surrogate_control,
        response.content_type.unwrap_or("-"),
        response.x_robots_tag,
    );
}

/// Exercise the actual decoded-body adapters and emit seven source-comparable observations.
#[test]
fn emits_ad_wire_observations() {
    let decision = AuthDecision::Anonymous;
    let origin = AdExposureOrigin {
        configured_origins: &[],
        origin: None,
        production: true,
        request_origin: "https://ferry.invalid",
    };
    let exposure = FixtureJson(&[("placementKey", "home")]);
    let invalid = FixtureJson(&[]);
    let measure = FixtureJson(&[("token", "adx_fixture"), ("event", "served")]);
    let click = FixtureJson(&[("token", "adx_fixture"), ("campaignId", "campaign-fixture")]);
    println!("ad wire begin");
    // compare valid, validation, failure, bodyless, and ordinary resource-miss sends
    for name in [
        "exposure", "empty", "invalid", "failure", "measure", "click", "missing",
    ] {
        let effects = Effects {
            trace: Mutex::new(vec![]),
            outcome: name,
        };
        let auth = AdExposureAuth::Decision(&decision);
        let status = || effects.status();
        let response = match name {
            "exposure" | "empty" | "failure" => settle(serve_ad_exposure_json_route(
                auth,
                origin,
                &exposure,
                Some(0),
                status,
                &effects,
            )),
            "invalid" => settle(serve_ad_exposure_json_route(
                auth,
                origin,
                &invalid,
                Some(0),
                status,
                &effects,
            )),
            "measure" => settle(serve_ad_measure_json_route(
                auth,
                origin,
                &measure,
                Some(0),
                status,
                &effects,
            )),
            "click" | "missing" => settle(serve_ad_click_json_route(
                auth,
                origin,
                &click,
                Some(0),
                status,
                &effects,
            )),
            _ => unreachable!(),
        }
        .unwrap();
        // bodyless success neither samples WSF status nor computes an entity tag
        if name == "measure" {
            assert!(response.representation().is_none());
            assert_eq!(effects.trace.lock().unwrap().as_slice(), ["claim"]);
            assert!(response.plan_post(Freshness::default()).etag.is_none());
        }
        row(name, &response, &effects);
    }
    println!("ad wire end");
}
