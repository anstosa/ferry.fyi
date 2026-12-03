//! direct ad exposure route tests with verified optional identity and inert effects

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

use ad_exposure_route::{
    AD_SCHEMA_SHA256, AD_SOURCE_SHA256, AdCampaignCreative, AdExposure, AdExposureApiEnvelope,
    AdExposureAuth, AdExposureEffects, AdExposureErrorBody, AdExposureInput, AdExposureOrigin,
    AdExposurePlacementKey, AdExposureResponseBody, AdExposureSupporter, handle_post_ad_exposure,
    is_trusted_mutation_origin,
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

    /// return only the fixture's cryptographically validated claim outcome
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
        assert_eq!(request.request_url, "http://api.invalid/api/ads/exposures");
        // preserve the validator failure as an outer auth error
        if self.state == "invalid" {
            return ready(Err("validation"));
        }
        let subject = (self.state != "subjectless").then(|| "auth0|fixture".into());
        ready(Ok(ValidatedJwt {
            access_token: Some("Bearer fixture"),
            issued_at_seconds: Some(1_800_000_000.0),
            subject,
        }))
    }

    /// preserve revocation, storage-failure, and allowed outcomes
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(issued_at_seconds, 1_800_000_000.0);
        // keep the private revocation error outside the controller
        if self.state == "revocation-error" {
            return ready(Err("revocation"));
        }
        ready(Ok(self.state == "revoked"))
    }
}

struct FixtureEffects<'fixture> {
    issue: &'fixture str,
    supporter: &'fixture str,
    trace: Mutex<Vec<String>>,
}

impl AdExposureEffects for FixtureEffects<'_> {
    /// project the verified subject and selected supporter state
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect {
        assert_eq!(subject, "auth0|fixture");
        self.trace
            .lock()
            .expect("ad exposure trace poisoned")
            .push(format!("supporter:{subject}"));
        let outcome = match self.supporter {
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
            state => panic!("unused supporter fixture reached: {state}"),
        };
        ready(outcome)
    }

    /// issue the selected canonical exposure fixture
    fn issue<'effect>(
        &'effect self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<AdExposure, ()>> + Send + 'effect {
        self.trace
            .lock()
            .expect("ad exposure trace poisoned")
            .push(format!("issue:{placement_key}"));
        let outcome = match self.issue {
            "creative" => Ok(AdExposure {
                creative: Some(AdCampaignCreative {
                    advertiser_name: "Fixture advertiser".into(),
                    body: "Fixture body".into(),
                    campaign_id: "campaign-fixture".into(),
                    headline: "Fixture headline".into(),
                    placement_key: placement_key.into(),
                    target_url: "https://example.invalid/offer".into(),
                }),
                expires_at: Some("2026-11-24T00:01:00.000Z".into()),
                token: Some("adx_fixture".into()),
            }),
            "empty" => Ok(AdExposure {
                creative: None,
                expires_at: None,
                token: None,
            }),
            "error" => Err(()),
            state => panic!("unused exposure fixture reached: {state}"),
        };
        ready(outcome)
    }
}

/// map the fixture's exact JSON projection into the controller input
fn input(kind: &str) -> AdExposureInput<'static> {
    match kind {
        "object-empty" => AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::String(""),
        },
        "object-home" => AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::String("home"),
        },
        "object-schedule" => AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::String("schedule--3--7"),
        },
        "object-missing" | "object-number" => AdExposureInput::Object {
            placement_key: AdExposurePlacementKey::MissingOrOther,
        },
        "null" => AdExposureInput::Other,
        value => panic!("unknown ad exposure input fixture: {value}"),
    }
}

/// expose the already URL-normalized configured origin list used by the route
fn configured_origins(value: &str) -> Vec<&str> {
    match value {
        "-" => vec![],
        "https://configured.invalid/path" => vec!["https://configured.invalid"],
        raw => panic!("unknown configured origin fixture: {raw}"),
    }
}

/// convert one auth fixture through the actual application auth boundary
fn authorize_fixture(state: &str) -> Result<AuthDecision<'static>, AuthFailure<&'static str>> {
    let authorization = (state != "anonymous").then_some("Bearer fixture");
    let input = AuthInput {
        authorization,
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "POST",
        query_access_token: None,
        request_url: "http://api.invalid/api/ads/exposures",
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

/// assert the exact public body variant for one fixture
fn assert_body(kind: &str, body: AdExposureResponseBody) {
    match (kind, body) {
        ("creative", AdExposureResponseBody::Exposure(exposure)) => {
            let creative = exposure.creative.expect("expected fixture creative");
            assert_eq!(creative.campaign_id, "campaign-fixture");
            assert_eq!(exposure.token.as_deref(), Some("adx_fixture"));
            assert_eq!(
                exposure.expires_at.as_deref(),
                Some("2026-11-24T00:01:00.000Z")
            );
        }
        ("empty", AdExposureResponseBody::Exposure(exposure)) => {
            assert_eq!(exposure.creative, None);
            assert_eq!(exposure.expires_at, None);
            assert_eq!(exposure.token, None);
        }
        ("internal-error", AdExposureResponseBody::Error(error)) => {
            assert_eq!(error, AdExposureErrorBody::InternalError);
        }
        ("invalid-request", AdExposureResponseBody::Error(error)) => {
            assert_eq!(error, AdExposureErrorBody::InvalidRequest);
        }
        ("origin-not-allowed", AdExposureResponseBody::Error(error)) => {
            assert_eq!(error, AdExposureErrorBody::OriginNotAllowed);
        }
        ("unauthorized", AdExposureResponseBody::Error(error)) => {
            assert_eq!(error, AdExposureErrorBody::Unauthorized);
        }
        _ => panic!("ad exposure fixture body did not match Rust response"),
    }
}

#[test]
fn matches_current_ad_exposure_cases() {
    let status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise every source-oracle row through verified optional auth
    for row in include_str!("ad_exposure_cases.tsv").lines().skip(1) {
        let fields = row.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 15);
        let configured = configured_origins(fields[5]);
        let origin = AdExposureOrigin {
            configured_origins: &configured,
            origin: optional(fields[3]),
            production: fields[6] == "true",
            request_origin: fields[4],
        };
        let auth_result = authorize_fixture(fields[1]);
        let effects = FixtureEffects {
            issue: fields[8],
            supporter: fields[7],
            trace: Mutex::new(Vec::new()),
        };
        let response = match &auth_result {
            Ok(decision) => settle(handle_post_ad_exposure(
                AdExposureAuth::Decision(decision),
                origin,
                input(fields[2]),
                status,
                &effects,
            )),
            Err(AuthFailure::Validation(_)) => settle(handle_post_ad_exposure(
                AdExposureAuth::ValidationRejected {
                    www_authenticate: Some("Bearer realm=\"fixture\"".into()),
                },
                origin,
                input(fields[2]),
                status,
                &effects,
            )),
            Err(AuthFailure::Revocation(_)) => settle(handle_post_ad_exposure(
                AdExposureAuth::ValidationFailed,
                origin,
                input(fields[2]),
                status,
                &effects,
            )),
        };
        assert_eq!(
            response.metadata.status.to_string(),
            fields[9],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(response.metadata.x_robots_tag, fields[10], "{}", fields[0]);
        assert_eq!(
            response.metadata.www_authenticate.as_deref(),
            optional(fields[14]),
            "{}",
            fields[0]
        );
        let actual_trace = effects
            .trace
            .into_inner()
            .expect("ad exposure trace poisoned")
            .join(",");
        assert_eq!(
            actual_trace,
            optional(fields[13]).unwrap_or_default(),
            "{}",
            fields[0]
        );
        let body = match (fields[11], response.envelope) {
            ("route", AdExposureApiEnvelope::Route { body, wsf_status }) => {
                assert_eq!(wsf_status, status);
                body
            }
            ("error-handler", AdExposureApiEnvelope::ErrorHandler { body, wsf_status }) => {
                assert_eq!(wsf_status, status);
                body
            }
            _ => panic!("ad exposure fixture envelope did not match Rust response"),
        };
        assert_body(fields[12], body);
    }
}

#[test]
fn development_origin_parser_matches_current_url_edge_cases() {
    let base = AdExposureOrigin {
        configured_origins: &[],
        origin: None,
        production: false,
        request_origin: "http://api.invalid",
    };
    // retain the current URL parser's special-scheme and hostname behavior
    for trusted in [
        "HTTP://LOCALHOST:5173",
        "http://user@localhost:5173/path",
        "http:\\\\localhost",
        "http:localhost",
        "http://127.1",
        "http://2130706433",
        "http://0177.0.0.1",
        "http://0x7f000001",
        "http://%6cocalhost",
        "http://[0:0:0:0:0:0:0:1]",
        "https://[::1]:4173",
    ] {
        assert!(is_trusted_mutation_origin(AdExposureOrigin {
            origin: Some(trusted),
            ..base
        }));
    }
    // fail closed on non-web, non-loopback, and invalid-port origins
    for rejected in [
        "file://localhost",
        "http://127.0.0.2",
        "http://localhost.invalid",
        "http://localhost:99999",
    ] {
        assert!(!is_trusted_mutation_origin(AdExposureOrigin {
            origin: Some(rejected),
            ..base
        }));
    }
}

#[test]
fn binds_existing_generated_ad_contract() {
    assert_eq!(AD_SCHEMA_SHA256.len(), 64);
    assert_eq!(AD_SOURCE_SHA256.len(), 64);
    assert_ne!(AD_SCHEMA_SHA256, AD_SOURCE_SHA256);
}
