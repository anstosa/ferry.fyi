//! direct ad measurement and click tests with inert effects

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../contract/generated_ads.rs"]
pub mod generated_ads;

pub mod http {
    pub use crate::application_auth;
}

pub mod contract {
    pub use crate::generated_ads;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

pub mod ad_exposure_route;
pub mod ad_mutation_route;

use ad_exposure_route::{AdExposureAuth, AdExposureOrigin, AdExposureSupporter};
use ad_mutation_route::{
    AdClickInput, AdMeasureInput, AdMutationApiEnvelope, AdMutationEffects, AdMutationErrorBody,
    AdMutationEventInput, AdMutationResponseBody, AdMutationStringField,
    ForwardedAdMeasurementEvent, handle_post_ad_click, handle_post_ad_measure,
};
use application_auth::{AuthDecision, AuthEffects, AuthFailure, AuthInput, AuthMode, ValidatedJwt};
use contract::WsfStatus;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

/// poll only intentionally ready fixture futures
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

struct ProofEffects<'fixture> {
    state: &'fixture str,
}

impl AuthEffects for ProofEffects<'_> {
    type Error = &'static str;

    /// return the selected optional-verifier result
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Optional);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        assert_eq!(request.dpop_proof, None);
        assert_eq!(request.query_access_token, None);
        assert_eq!(request.body_access_token, None);
        assert!(!request.form_encoded);
        assert_eq!(request.method, "POST");
        assert!(
            request
                .request_url
                .starts_with("https://fixture.invalid/api/ads/")
        );
        // preserve one verifier rejection for the common error handler
        if self.state == "invalid" {
            return ready(Err("validation"));
        }
        let subject = (self.state != "subjectless").then(|| "auth0|supporter".into());
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(1_800_000_000.0),
            subject,
        }))
    }

    /// preserve the current optional-auth watermark result
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|supporter");
        assert_eq!(issued_at_seconds, 1_800_000_000.0);
        ready(Ok(self.state == "revoked"))
    }
}

struct FixtureEffects<'fixture> {
    effect: &'fixture str,
    supporter: &'fixture str,
    trace: Mutex<Vec<String>>,
}

impl AdMutationEffects for FixtureEffects<'_> {
    /// project one verified subject's supporter preference
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        assert_eq!(subject, "auth0|supporter");
        self.trace
            .lock()
            .expect("ad mutation trace poisoned")
            .push(format!("supporter:{subject}"));
        let result = match self.supporter {
            "enabled" => Ok(AdExposureSupporter {
                active: true,
                ads_enabled: true,
            }),
            "inactive" => Ok(AdExposureSupporter {
                active: false,
                ads_enabled: false,
            }),
            "suppress" => Ok(AdExposureSupporter {
                active: true,
                ads_enabled: false,
            }),
            "error" => Err(()),
            value => panic!("unused ad mutation supporter state reached: {value}"),
        };
        ready(result)
    }

    /// retain the raw event kind admitted through String(event)
    fn claim<'effect>(
        &'effect self,
        token: &'effect str,
        event: ForwardedAdMeasurementEvent,
    ) -> impl Future<Output = Result<(), ()>> + Send + 'effect {
        let kind = match event {
            ForwardedAdMeasurementEvent::String(_) => "string",
            ForwardedAdMeasurementEvent::Array(_) => "array",
            ForwardedAdMeasurementEvent::Other(_) => "other",
        };
        self.trace
            .lock()
            .expect("ad mutation trace poisoned")
            .push(format!(
                "claim:{token}:{kind}:{}",
                event.admitted_as().as_str()
            ));
        let result = match self.effect {
            "success" => Ok(()),
            "error" => Err(()),
            value => panic!("unused ad mutation claim state reached: {value}"),
        };
        ready(result)
    }

    /// return only the selected sanitized destination outcome
    fn resolve_click<'effect>(
        &'effect self,
        campaign_id: &'effect str,
        token: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'effect {
        self.trace
            .lock()
            .expect("ad mutation trace poisoned")
            .push(format!("resolve:{campaign_id}:{token}"));
        let result = match self.effect {
            "target" => Ok(Some("https://safe.invalid/destination".into())),
            "missing" => Ok(None),
            "error" => Err(()),
            value => panic!("unused ad mutation resolver state reached: {value}"),
        };
        ready(result)
    }
}

/// map one fixture into the exact measurement body projection
fn measure_input(kind: &str) -> AdMeasureInput<'static> {
    let valid = |event| AdMeasureInput::Object {
        event,
        token: AdMutationStringField::String("adx_fixture"),
    };
    match kind {
        "measure-opportunity" => valid(AdMutationEventInput::String("opportunity")),
        "measure-served" => valid(AdMutationEventInput::String("served")),
        "measure-viewable" => valid(AdMutationEventInput::String("viewable")),
        "measure-array-served" => valid(AdMutationEventInput::Array("served")),
        "measure-array-opportunity" => valid(AdMutationEventInput::Array("opportunity")),
        "measure-array-viewable" => valid(AdMutationEventInput::Array("viewable")),
        "measure-array-invalid" => valid(AdMutationEventInput::Array("served,viewable")),
        "measure-object-served" => valid(AdMutationEventInput::Other("served")),
        "measure-invalid-event" => valid(AdMutationEventInput::String("click")),
        "measure-number-event" => valid(AdMutationEventInput::Other("7")),
        "measure-throws" => valid(AdMutationEventInput::StringificationFailed),
        "measure-missing-token" => AdMeasureInput::Object {
            event: AdMutationEventInput::String("served"),
            token: AdMutationStringField::MissingOrOther,
        },
        "measure-number-token" => AdMeasureInput::Object {
            event: AdMutationEventInput::String("served"),
            token: AdMutationStringField::MissingOrOther,
        },
        "null" => AdMeasureInput::Other,
        value => panic!("unknown measurement body fixture: {value}"),
    }
}

/// map one fixture into the exact click body projection
fn click_input(kind: &str) -> AdClickInput<'static> {
    match kind {
        "click-valid" => AdClickInput::Object {
            campaign_id: AdMutationStringField::String("campaign-input"),
            token: AdMutationStringField::String("adx_fixture"),
        },
        "click-missing-campaign" => AdClickInput::Object {
            campaign_id: AdMutationStringField::MissingOrOther,
            token: AdMutationStringField::String("adx_fixture"),
        },
        "click-number-token" => AdClickInput::Object {
            campaign_id: AdMutationStringField::String("campaign-input"),
            token: AdMutationStringField::MissingOrOther,
        },
        "click-empty" => AdClickInput::Object {
            campaign_id: AdMutationStringField::String(""),
            token: AdMutationStringField::String(""),
        },
        value => panic!("unknown click body fixture: {value}"),
    }
}

/// pass one fixture through the actual optional application auth boundary
fn authorize_fixture(
    state: &str,
    route: &str,
) -> Result<AuthDecision<'static>, AuthFailure<&'static str>> {
    let authorization = (state != "anonymous").then_some("Bearer fixture");
    let request_url = match route {
        "measure" => "https://fixture.invalid/api/ads/measure",
        "click" => "https://fixture.invalid/api/ads/click",
        value => panic!("unknown ad mutation route: {value}"),
    };
    let input = AuthInput {
        authorization,
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "POST",
        query_access_token: None,
        request_url,
    };
    let mut effects = ProofEffects { state };
    settle(application_auth::authorize(
        AuthMode::Optional,
        input,
        &mut effects,
    ))
}

/// normalize the fixture's absent sentinel
fn optional(value: &str) -> Option<&str> {
    (value != "-").then_some(value)
}

/// assert one exact public body after envelope selection
fn assert_body(kind: &str, body: Option<AdMutationResponseBody>) {
    match (kind, body) {
        ("empty", None) => {}
        ("target", Some(AdMutationResponseBody::TargetUrl(target))) => {
            assert_eq!(target, "https://safe.invalid/destination");
        }
        ("internal-error", Some(AdMutationResponseBody::Error(error))) => {
            assert_eq!(error, AdMutationErrorBody::InternalError);
        }
        ("invalid-request", Some(AdMutationResponseBody::Error(error))) => {
            assert_eq!(error, AdMutationErrorBody::InvalidRequest);
        }
        ("origin-not-allowed", Some(AdMutationResponseBody::Error(error))) => {
            assert_eq!(error, AdMutationErrorBody::OriginNotAllowed);
        }
        ("resource-not-found", Some(AdMutationResponseBody::Error(error))) => {
            assert_eq!(error, AdMutationErrorBody::ResourceNotFound);
        }
        ("unauthorized", Some(AdMutationResponseBody::Error(error))) => {
            assert_eq!(error, AdMutationErrorBody::Unauthorized);
        }
        _ => panic!("ad mutation fixture body did not match Rust response"),
    }
}

#[test]
fn matches_current_ad_mutation_cases() {
    let wsf_status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise validation, raw event forwarding, suppression, and resolution
    for row in include_str!("ad_mutation_cases.tsv").lines().skip(1) {
        let fields = row.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 15);
        let auth = authorize_fixture(fields[2], fields[1]);
        let effects = FixtureEffects {
            effect: fields[6],
            supporter: fields[5],
            trace: Mutex::new(Vec::new()),
        };
        let origin = AdExposureOrigin {
            configured_origins: &[],
            origin: optional(fields[4]),
            production: true,
            request_origin: "http://127.0.0.1",
        };
        let response = match &auth {
            Ok(decision) => match fields[1] {
                "measure" => settle(handle_post_ad_measure(
                    AdExposureAuth::Decision(decision),
                    origin,
                    measure_input(fields[3]),
                    wsf_status,
                    &effects,
                )),
                "click" => settle(handle_post_ad_click(
                    AdExposureAuth::Decision(decision),
                    origin,
                    click_input(fields[3]),
                    wsf_status,
                    &effects,
                )),
                value => panic!("unknown ad mutation route: {value}"),
            },
            Err(AuthFailure::Validation(_)) => {
                let rejected = AdExposureAuth::ValidationRejected {
                    www_authenticate: Some("Bearer realm=\"fixture\"".into()),
                };
                match fields[1] {
                    "measure" => settle(handle_post_ad_measure(
                        rejected,
                        origin,
                        measure_input(fields[3]),
                        wsf_status,
                        &effects,
                    )),
                    "click" => settle(handle_post_ad_click(
                        rejected,
                        origin,
                        click_input(fields[3]),
                        wsf_status,
                        &effects,
                    )),
                    value => panic!("unknown ad mutation route: {value}"),
                }
            }
            Err(AuthFailure::Revocation(_)) => panic!("unused revocation failure fixture"),
        };
        assert_eq!(
            response.metadata.status.to_string(),
            fields[7],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(response.metadata.content_type, optional(fields[8]));
        assert_eq!(response.metadata.x_robots_tag, fields[9], "{}", fields[0]);
        assert_eq!(
            response.metadata.www_authenticate.as_deref(),
            optional(fields[13]),
            "{}",
            fields[0]
        );
        let actual_trace = effects
            .trace
            .into_inner()
            .expect("ad mutation trace poisoned")
            .join(",");
        assert_eq!(
            actual_trace,
            optional(fields[12]).unwrap_or_default(),
            "{}",
            fields[0]
        );
        // prove admitted arrays and objects remain non-string effect inputs
        if fields[14] != "-" {
            assert!(actual_trace.ends_with(fields[14]), "{}", fields[0]);
        }
        let body = match (fields[10], response.envelope) {
            ("no-body", AdMutationApiEnvelope::NoBody) => None,
            (
                "route",
                AdMutationApiEnvelope::Route {
                    body,
                    wsf_status: actual,
                },
            ) => {
                assert_eq!(actual, wsf_status);
                Some(body)
            }
            (
                "error-handler",
                AdMutationApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual,
                },
            ) => {
                assert_eq!(actual, wsf_status);
                Some(body)
            }
            _ => panic!("ad mutation fixture envelope did not match Rust response"),
        };
        assert_body(fields[11], body);
    }
}
