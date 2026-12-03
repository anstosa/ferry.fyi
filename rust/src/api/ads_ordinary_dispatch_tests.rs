//! Exercise canonical ads registration selection and inert public handler wiring.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        ad_exposure_route::{AdExposure, AdExposureSupporter},
        ad_mutation_route::ForwardedAdMeasurementEvent,
    },
    contract::generated_backend_operations::BACKEND_HTTP_OPERATIONS,
    http::{
        application_auth::AuthDecision,
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Construct one normal ordinary API ingress head.
fn bound<'request>(method: &'request str, target: &'request str) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Resolve one request through the canonical ordinary index.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

/// Substitute inert opaque identities for every generated path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // replace every component while preserving literal suffixes
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Map each canonical identity to its actual typed handler family.
fn expected_family(operation_id: &str) -> AdsOrdinaryRouteFamily {
    match operation_id {
        AD_EXPOSURE => AdsOrdinaryRouteFamily::AdExposure,
        AD_MEASURE => AdsOrdinaryRouteFamily::AdMeasure,
        AD_CLICK => AdsOrdinaryRouteFamily::AdClick,
        ADMIN_CONFIGURATION => AdsOrdinaryRouteFamily::AdminConfiguration,
        ADMIN_GLOBAL => AdsOrdinaryRouteFamily::AdminGlobal,
        ADMIN_CAMPAIGNS => AdsOrdinaryRouteFamily::AdminCampaigns,
        ADMIN_CREATE_CAMPAIGN => AdsOrdinaryRouteFamily::AdminCreateCampaign,
        ADMIN_END_CAMPAIGN => AdsOrdinaryRouteFamily::AdminEndCampaign,
        ADMIN_INVENTORY => AdsOrdinaryRouteFamily::AdminInventory,
        ADMIN_CAMPAIGN_REPORT_CSV => AdsOrdinaryRouteFamily::AdminCampaignReportCsv,
        ADMIN_CAMPAIGN_REPORT => AdsOrdinaryRouteFamily::AdminCampaignReport,
        ADMIN_REPORT_SHARES => AdsOrdinaryRouteFamily::AdminReportShares,
        ADMIN_CREATE_REPORT_SHARE => AdsOrdinaryRouteFamily::AdminCreateReportShare,
        ADMIN_REVOKE_REPORT_SHARE => AdsOrdinaryRouteFamily::AdminRevokeReportShare,
        ADMIN_PLACEMENT => AdsOrdinaryRouteFamily::AdminPlacement,
        _ => panic!("unexpected ads operation {operation_id}"),
    }
}

/// Return whether one selected read retains the implicit HEAD branch.
fn is_head(route: &AdsOrdinaryRoute<'_>) -> Option<bool> {
    match route {
        AdsOrdinaryRoute::AdminConfiguration(route) => {
            Some(route.method() == AdminAdConfigurationReadMethod::Head)
        }
        AdsOrdinaryRoute::AdminCampaigns(route) => {
            Some(route.method() == AdminAdCampaignReadMethod::Head)
        }
        AdsOrdinaryRoute::AdminInventory(route) => {
            Some(route.method() == AdminAdInventoryReadMethod::Head)
        }
        AdsOrdinaryRoute::AdminCampaignReportCsv(route) => {
            Some(route.method() == AdminAdCampaignReadMethod::Head)
        }
        AdsOrdinaryRoute::AdminCampaignReport(route) => {
            Some(route.method() == AdminAdCampaignReadMethod::Head)
        }
        AdsOrdinaryRoute::AdminReportShares(route) => {
            Some(route.method() == AdminAdCampaignReadMethod::Head)
        }
        _ => None,
    }
}

/// Prove all fifteen registrations and twenty-one method variants select exact owners.
#[test]
fn selects_every_ads_registration() {
    let operations = BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| is_ads_operation(operation.id))
        .collect::<Vec<_>>();
    assert_eq!(operations.len(), 15);
    let mut variants = 0;
    // exercise every method from canonical generated metadata
    for operation in operations {
        let target = sample_path(operation.path);
        // preserve GET and explicit HEAD as separate transport variants
        for method in operation.methods {
            variants += 1;
            let ingress = bound(method, &target);
            let dispatch = dispatch_ads_ordinary(
                &resolve(&ingress),
                AdsOrdinaryDispatchInput::without_queries(),
            );
            let AdsOrdinaryDispatch::Route(route) = dispatch else {
                panic!("missing ads route for {method} {target}");
            };
            assert_eq!(route.operation().id, operation.id);
            assert_eq!(route.family(), expected_family(operation.id));
            let public = matches!(operation.id, AD_EXPOSURE | AD_MEASURE | AD_CLICK);
            // public mutations keep the dedicated limiter class
            assert_eq!(
                route.api_class(),
                if public {
                    ApiClass::AdMeasurement
                } else {
                    ApiClass::Authenticated
                }
            );
            // public mutations keep the narrow ads decoder
            assert_eq!(
                route.body_profile(),
                if public {
                    BodyProfile::AdsJson
                } else {
                    BodyProfile::CommonJson
                }
            );
            assert_eq!(
                route.limiter_policy().map(|policy| (
                    policy.identifier,
                    policy.environment_variable,
                    policy.default_limit,
                )),
                public.then_some(("ad-measurement", "API_AD_MEASUREMENT_LIMIT", 240))
            );
            // read registrations preserve explicit head selection
            if let Some(head) = is_head(&route) {
                assert_eq!(head, *method == "HEAD");
            }
        }
    }
    assert_eq!(variants, 21);
}

/// Preserve the two already-decoded admin query contracts without reparsing.
#[test]
fn retains_exact_admin_queries() {
    let ingress = bound("GET", "/api/admin/ads/campaigns?placementKey=schedule");
    let dispatch = dispatch_ads_ordinary(
        &resolve(&ingress),
        AdsOrdinaryDispatchInput {
            campaign_placement_filter: AdminAdCampaignPlacementFilter::String("schedule--3--7"),
            inventory_query: AdsOrdinaryDispatchInput::without_queries().inventory_query,
        },
    );
    let AdsOrdinaryDispatch::Route(AdsOrdinaryRoute::AdminCampaigns(route)) = dispatch else {
        panic!("missing campaign list route");
    };
    assert_eq!(
        route.placement_filter(),
        AdminAdCampaignPlacementFilter::String("schedule--3--7")
    );

    let ingress = bound(
        "GET",
        "/api/admin/ads/reports/inventory?startDate=2026-11-01",
    );
    let query = AdminAdInventoryQuery {
        end_date: AdminAdInventoryQueryValue::String("2026-11-07".into()),
        placement_key: AdminAdInventoryQueryValue::Strings(vec!["home".into(), "schedule".into()]),
        start_date: AdminAdInventoryQueryValue::String("2026-11-01".into()),
    };
    let dispatch = dispatch_ads_ordinary(
        &resolve(&ingress),
        AdsOrdinaryDispatchInput {
            campaign_placement_filter: AdminAdCampaignPlacementFilter::MissingOrOther,
            inventory_query: query.clone(),
        },
    );
    let AdsOrdinaryDispatch::Route(AdsOrdinaryRoute::AdminInventory(route)) = dispatch else {
        panic!("missing inventory route");
    };
    assert_eq!(route.query(), &query);
}

/// Decode route values once, including the campaign CSV literal suffix.
#[test]
fn retains_decoded_admin_parameters() {
    let ingress = bound("GET", "/api/admin/ads/reports/campaigns/caf%C3%A9.csv");
    let dispatch = dispatch_ads_ordinary(
        &resolve(&ingress),
        AdsOrdinaryDispatchInput::without_queries(),
    );
    let AdsOrdinaryDispatch::Route(AdsOrdinaryRoute::AdminCampaignReportCsv(route)) = dispatch
    else {
        panic!("missing csv route");
    };
    assert_eq!(route.campaign_id(), "café");

    let ingress = bound("PUT", "/api/admin/ads/placements/schedule%2D%2D3%2D%2D7");
    let dispatch = dispatch_ads_ordinary(
        &resolve(&ingress),
        AdsOrdinaryDispatchInput::without_queries(),
    );
    let AdsOrdinaryDispatch::Route(AdsOrdinaryRoute::AdminPlacement(route)) = dispatch else {
        panic!("missing placement route");
    };
    assert_eq!(route.placement_key(), "schedule--3--7");

    let ingress = bound("POST", "/api/admin/ads/shares/share%2Ffixture/revoke");
    let dispatch = dispatch_ads_ordinary(
        &resolve(&ingress),
        AdsOrdinaryDispatchInput::without_queries(),
    );
    let AdsOrdinaryDispatch::Route(AdsOrdinaryRoute::AdminRevokeReportShare(route)) = dispatch
    else {
        panic!("missing revoke route");
    };
    assert_eq!(route.share_id(), "share/fixture");
}

/// Return malformed components to the installed ordinary decoder boundary.
#[test]
fn malformed_parameter_is_a_nonterminal_handoff() {
    let ingress = bound("POST", "/api/admin/ads/campaigns/bad%2/end");
    assert!(matches!(
        dispatch_ads_ordinary(
            &resolve(&ingress),
            AdsOrdinaryDispatchInput::without_queries()
        ),
        AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

/// Keep unrelated endpoints and outer middleware outcomes outside this dispatcher.
#[test]
fn unrelated_and_outer_outcomes_are_nonterminal() {
    let ingress = bound("GET", "/api/features/me");
    assert!(matches!(
        dispatch_ads_ordinary(
            &resolve(&ingress),
            AdsOrdinaryDispatchInput::without_queries()
        ),
        AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::NotAdsOperation)
    ));

    let ingress = bound("OPTIONS", "/api/ads/exposures");
    assert!(matches!(
        dispatch_ads_ordinary(
            &resolve(&ingress),
            AdsOrdinaryDispatchInput::without_queries()
        ),
        AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::OrdinaryMiddleware)
    ));

    let ingress = bound("GET", "/api/not-registered");
    assert!(matches!(
        dispatch_ads_ordinary(
            &resolve(&ingress),
            AdsOrdinaryDispatchInput::without_queries()
        ),
        AdsOrdinaryDispatch::Handoff(AdsOrdinaryDispatchHandoff::OrdinaryMiddleware)
    ));
}

/// An already-decoded object with string fields used by public ads handlers.
struct FixtureJson<'a>(&'a [(&'a str, &'a str)]);

impl Json for FixtureJson<'_> {
    type Node = usize;

    /// Describe the root object and each fixture string.
    fn kind(&self, node: usize) -> Kind<'_> {
        // reserve zero for the root object
        if node == 0 {
            Kind::Object
        } else {
            Kind::String(self.0[node - 1].1)
        }
    }

    /// Return one present object field.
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

    /// No array elements are reachable.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

/// Inert public ads effects used to prove all three actual handler calls.
struct PublicEffects;

impl AdExposureEffects for PublicEffects {
    /// Anonymous requests never read supporter state.
    fn supporter<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        ready(Err(()))
    }

    /// Return one bodyless source-shaped exposure.
    fn issue<'effect>(
        &'effect self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<AdExposure, ()>> + Send + 'effect {
        assert_eq!(placement_key, "home");
        ready(Ok(AdExposure {
            creative: None,
            expires_at: None,
            token: None,
        }))
    }
}

impl AdMutationEffects for PublicEffects {
    /// Anonymous requests never read supporter state.
    fn supporter<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        ready(Err(()))
    }

    /// Accept one already-projected served event.
    fn claim<'effect>(
        &'effect self,
        token: &'effect str,
        event: ForwardedAdMeasurementEvent,
    ) -> impl Future<Output = Result<(), ()>> + Send + 'effect {
        assert_eq!(token, "adx_fixture");
        assert_eq!(event.admitted_as().as_str(), "served");
        ready(Ok(()))
    }

    /// Resolve one decoded click input to its source destination.
    fn resolve_click<'effect>(
        &'effect self,
        campaign: &'effect str,
        token: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'effect {
        assert_eq!(campaign, "campaign-fixture");
        assert_eq!(token, "adx_fixture");
        ready(Ok(Some("https://example.invalid/coffee".into())))
    }
}

/// Settle inert futures without selecting an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert route future must settle"),
    }
}

/// Execute all three public selections through their actual decoded-body wire owners.
#[test]
fn executes_actual_public_ads_wire_handlers() {
    let decision = AuthDecision::Anonymous;
    let origin = AdExposureOrigin {
        configured_origins: &[],
        origin: None,
        production: true,
        request_origin: "https://ferry.invalid",
    };
    let effects = PublicEffects;
    let cases = [
        (
            "/api/ads/exposures",
            FixtureJson(&[("placementKey", "home")]),
            AdsOrdinaryRouteFamily::AdExposure,
        ),
        (
            "/api/ads/measure",
            FixtureJson(&[("token", "adx_fixture"), ("event", "served")]),
            AdsOrdinaryRouteFamily::AdMeasure,
        ),
        (
            "/api/ads/click",
            FixtureJson(&[("token", "adx_fixture"), ("campaignId", "campaign-fixture")]),
            AdsOrdinaryRouteFamily::AdClick,
        ),
    ];
    // execute every public route after its simulated outer limiter admission
    for (target, json, expected) in cases {
        let ingress = bound("POST", target);
        let AdsOrdinaryDispatch::Route(route) = dispatch_ads_ordinary(
            &resolve(&ingress),
            AdsOrdinaryDispatchInput::without_queries(),
        ) else {
            panic!("missing public ads route");
        };
        assert_eq!(route.family(), expected);
        let response = match route {
            AdsOrdinaryRoute::AdExposure(route) => settle(route.execute(
                AdExposureAuth::Decision(&decision),
                origin,
                &json,
                Some(0),
                || READY,
                &effects,
            )),
            AdsOrdinaryRoute::AdMeasure(route) => settle(route.execute(
                AdExposureAuth::Decision(&decision),
                origin,
                &json,
                Some(0),
                || READY,
                &effects,
            )),
            AdsOrdinaryRoute::AdClick(route) => settle(route.execute(
                AdExposureAuth::Decision(&decision),
                origin,
                &json,
                Some(0),
                || READY,
                &effects,
            )),
            _ => panic!("unexpected public ads route"),
        }
        .expect("wire encoding");
        assert!(matches!(response.status, 200 | 204));
    }
}
