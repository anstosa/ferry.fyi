//! Execute only the public optional-auth measurement routes over native persistence.

use super::{Output, account_http, deployment_profile, public_ads_sql};
use ferry_application::{
    api::{
        ad_exposure_route::{
            AdExposure, AdExposureAuth, AdExposureEffects, AdExposureOrigin, AdExposureSupporter,
        },
        ad_mutation_route::{AdMutationEffects, ForwardedAdMeasurementEvent},
        ordinary_ads_application::OrdinaryPublicAdsPorts,
        ordinary_ads_terminal_application::execute_ordinary_public_ads_terminal,
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    },
    contract::{WsfStatus, generated_ads::AdMeasurementEvent},
    http::{
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    },
    js_json_text::{Json, Kind},
    persistence::{
        ad_exposure_claim::{ClaimEvent, claim_ad_exposure, resolve_ad_click},
        ad_exposure_issue::issue_ad_exposure,
        ad_serving_task_bridge::AdServingTaskBridge,
    },
};
use serde_json::Value;
use std::{ffi::OsStr, io};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Configuration {
    Disabled,
    Deployed,
    Development,
    Fixture,
}

impl Configuration {
    /// Select exactly one ads owner without combining live development and fixture authority.
    fn select(
        deployed: bool,
        local_authority: bool,
        development_integrations: bool,
        fixture_flag: Option<&OsStr>,
    ) -> io::Result<Self> {
        // deployment keeps its existing owner and cannot inherit a local integration selection
        if deployed {
            return if development_integrations {
                Err(io::Error::other(
                    "development ads cannot run in a deployment",
                ))
            } else {
                Ok(Self::Deployed)
            };
        }
        // live development requires the exact signed HTTPS account boundary without a fixture
        if development_integrations {
            return if local_authority && fixture_flag.is_none() {
                Ok(Self::Development)
            } else {
                Err(io::Error::other(
                    "development ads require signed local HTTPS without an ads fixture",
                ))
            };
        }
        match fixture_flag {
            None => Ok(Self::Disabled),
            Some(flag) if flag == "1" && local_authority => Ok(Self::Fixture),
            _ => Err(io::Error::other(
                "ads fixture requires the marked signed-auth TLS profile",
            )),
        }
    }
}

struct Effects<'a> {
    database: &'a public_ads_sql::Database,
    accounts: &'a account_http::Database,
}

impl AdExposureEffects for Effects<'_> {
    /// Read only a verified account's supporter summary without allocating billing identity.
    async fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> Result<AdExposureSupporter, ()> {
        self.accounts.ad_supporter(subject).await
    }

    /// Obtain one exposure from the exact concurrent serving and insert pipeline.
    async fn issue<'effect>(&'effect self, placement_key: &'effect str) -> Result<AdExposure, ()> {
        let mut owner = AdServingTaskBridge::new(self.database.clone());
        issue_ad_exposure(&mut owner, placement_key)
            .await
            .map_err(|_| ())
    }
}

impl AdMutationEffects for Effects<'_> {
    /// Fetch only the verified account's measured-ad choice.
    async fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> Result<AdExposureSupporter, ()> {
        self.accounts.ad_supporter(subject).await
    }

    /// Commit one allowed idempotent event and its respective hour/day totals.
    async fn claim<'effect>(
        &'effect self,
        token: &'effect str,
        event: ForwardedAdMeasurementEvent,
    ) -> Result<(), ()> {
        let claim = match event {
            ForwardedAdMeasurementEvent::String(AdMeasurementEvent::Opportunity) => {
                ClaimEvent::Opportunity
            }
            ForwardedAdMeasurementEvent::String(AdMeasurementEvent::Served) => ClaimEvent::Served,
            ForwardedAdMeasurementEvent::String(AdMeasurementEvent::Viewable) => {
                ClaimEvent::Viewable
            }
            _ => ClaimEvent::Other,
        };
        claim_ad_exposure(&mut self.database.clone(), token, claim, None)
            .await
            .map_err(|_| ())
    }

    /// Use the campaign's persisted HTTPS target even when a click measurement fails.
    async fn resolve_click<'effect>(
        &'effect self,
        campaign: &'effect str,
        token: &'effect str,
    ) -> Result<Option<String>, ()> {
        resolve_ad_click(&mut self.database.clone(), campaign, token)
            .await
            .map_err(|_| ())
    }
}

/// Borrow only the required HTTP identity and billing preferences for these public posts.
pub(super) struct Context<'a> {
    pub(super) auth: AdExposureAuth<'a, 'a>,
    pub(super) origin: AdExposureOrigin<'a>,
    pub(super) database: &'a public_ads_sql::Database,
    pub(super) accounts: &'a account_http::Database,
}

/// Deliver the source-owned wire result only through its sealed ordinary route owner.
pub(super) async fn write(
    request: BoundOrdinaryApplicationRequest<'_, Value>,
    environment: OrdinaryRuntimeEnvironment,
    context: Context<'_>,
    freshness: Freshness<'_>,
    mut status: impl FnMut() -> WsfStatus,
    output: &mut Output,
) -> Result<bool, ()> {
    let body = request.body().cloned().unwrap_or(Value::Null);
    let request = request.map_body(|_| &body);
    let effects = Effects {
        database: context.database,
        accounts: context.accounts,
    };
    execute_ordinary_public_ads_terminal(
        OrdinaryParsedDispatch::Admitted(request),
        environment,
        &View(&body),
        OrdinaryPublicAdsPorts {
            auth: context.auth,
            origin: context.origin,
            exposure_effects: &effects,
            mutation_effects: &effects,
            status: &mut status,
        },
        freshness,
        output,
    )
    .await
    .map(|retained| retained.is_none())
    .map_err(|_| ())
}

struct View<'a>(&'a Value);

impl<'a> Json for View<'a> {
    type Node = &'a Value;

    /// Project a borrowed node through the already-bounded decoded document.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        let _ = self.0;
        match node {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(value.as_f64().unwrap_or(f64::NAN)),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// Resolve only own JSON properties.
    fn field(&self, node: Self::Node, property: &str) -> Option<Self::Node> {
        node.as_object()?.get(property)
    }

    /// Inspect only dense JSON arrays for source string coercion.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        node.as_array().map(Vec::len)
    }

    /// Read one exact index without reinterpretation.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        node.as_array()?.get(index)
    }
}

/// Authenticate optional identity before opening only the selected ads owner.
pub(super) async fn write_selected(
    request: BoundOrdinaryApplicationRequest<'_, Value>,
    environment: OrdinaryRuntimeEnvironment,
    context: super::PrivateRouteContext<'_>,
    output: &mut Output,
) -> Result<bool, super::InvalidOutput> {
    use super::{header_text, request_query};
    use ferry_application::http::{
        api_policy::ChallengeHint,
        application_auth::{AuthFailure, AuthInput},
    };
    let state = context.state;
    let (Some(auth), Some(database), Some(accounts), Some(ads)) = (
        &state.feature_auth,
        &state.database,
        &state.accounts,
        &state.ads,
    ) else {
        return Ok(false);
    };
    let head = request.ingress().request();
    // the optional token may not authorize an unrelated operation or authority
    let Some(request_origin) =
        request_origin(context.secure, head.authority, state.development_host)
    else {
        return Ok(false);
    };
    let target = format!("{request_origin}{}", head.target);
    let query = head.target.split_once('?').map(|(_, query)| query);
    let query_token = request_query::parameter(query, "access_token");
    let decision = auth
        .authorize_ad_request(
            database,
            AuthInput {
                authorization: header_text(context.headers, "authorization"),
                dpop_proof: header_text(context.headers, "dpop"),
                query_access_token: match &query_token {
                    request_query::Parameter::Scalar(token) => Some(token),
                    _ => None,
                },
                body_access_token: None,
                form_encoded: false,
                method: head.method,
                request_url: &target,
            },
        )
        .await;
    let auth = match &decision {
        Ok(decision) => AdExposureAuth::Decision(decision),
        Err(AuthFailure::Validation(error) | AuthFailure::Revocation(error)) => {
            let hints = error.hints();
            if hints.status == Some(401.0) {
                AdExposureAuth::ValidationRejected {
                    www_authenticate: match hints.lowercase_challenge {
                        ChallengeHint::Text(value) => Some(value.to_owned()),
                        _ => None,
                    },
                }
            } else {
                AdExposureAuth::ValidationFailed
            }
        }
    };
    let origins = std::env::var("TRUSTED_API_ORIGINS").unwrap_or_default();
    let allowed: Vec<&str> = origins
        .split(',')
        .take(64)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect();
    write(
        request,
        environment,
        Context {
            auth,
            accounts,
            database: ads,
            origin: AdExposureOrigin {
                configured_origins: &allowed,
                origin: header_text(context.headers, "origin"),
                production: state.deployed || state.production_http,
                request_origin,
            },
        },
        context.freshness,
        || state.wsf_status(),
        output,
    )
    .await
    .map_err(|_| super::InvalidOutput)
}

/// Resolve only the configured browser authority to its fixed HTTPS proof origin.
fn request_origin(
    secure: bool,
    authority: Option<&str>,
    development_host: bool,
) -> Option<&'static str> {
    match (secure, development_host, authority) {
        (true, true, Some(super::CAMERA_DEVELOPMENT_HOST)) => {
            Some(super::CAMERA_DEVELOPMENT_ORIGIN)
        }
        (true, false, Some(deployment_profile::BASE_AUTHORITY)) => {
            Some(deployment_profile::BASE_ORIGIN)
        }
        _ => None,
    }
}

/// Install production, exact development, or disposable fixture ads without mixing owners.
pub(super) async fn configure(
    database: Option<&super::postgres::ReadinessDatabase>,
    deployed: bool,
    local_authority: bool,
    development_integrations: bool,
) -> std::io::Result<Option<public_ads_sql::Database>> {
    use std::env;
    match Configuration::select(
        deployed,
        local_authority,
        development_integrations,
        env::var_os("FERRY_LOCAL_ENABLE_ADS_FIXTURE").as_deref(),
    )? {
        Configuration::Disabled => Ok(None),
        Configuration::Deployed => {
            let database =
                database.ok_or_else(|| io::Error::other("production ads require PostgreSQL"))?;
            Ok(Some(public_ads_sql::Database::new(
                database,
                env::var("AD_MEASUREMENT_ENABLED").ok(),
            )))
        }
        Configuration::Development => {
            let database =
                database.ok_or_else(|| io::Error::other("development ads require PostgreSQL"))?;
            database.verify_development_database().await?;
            Ok(Some(public_ads_sql::Database::new(
                database,
                env::var("AD_MEASUREMENT_ENABLED").ok(),
            )))
        }
        Configuration::Fixture => {
            let database =
                database.ok_or_else(|| io::Error::other("ads fixture requires PostgreSQL"))?;
            database.verify_fixture().await?;
            Ok(Some(public_ads_sql::Database::new(
                database,
                Some("true".to_owned()),
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keep development ads behind one explicit signed owner and out of fixture mode.
    #[test]
    fn configuration_keeps_development_and_fixture_authority_separate() {
        let fixture = Some(OsStr::new("1"));
        assert_eq!(
            Configuration::select(false, true, false, None).unwrap(),
            Configuration::Disabled
        );
        assert_eq!(
            Configuration::select(true, true, false, None).unwrap(),
            Configuration::Deployed
        );
        assert_eq!(
            Configuration::select(false, true, true, None).unwrap(),
            Configuration::Development
        );
        assert_eq!(
            Configuration::select(false, true, false, fixture).unwrap(),
            Configuration::Fixture
        );
        assert!(Configuration::select(false, false, true, None).is_err());
        assert!(Configuration::select(false, true, true, fixture).is_err());
        assert!(Configuration::select(false, false, false, fixture).is_err());
        assert!(Configuration::select(true, true, true, None).is_err());
    }

    /// Bind each runtime mode to exactly its configured secure browser authority.
    #[test]
    fn request_origin_rejects_cross_mode_and_insecure_authorities() {
        assert_eq!(
            request_origin(true, Some(deployment_profile::BASE_AUTHORITY), false),
            Some(deployment_profile::BASE_ORIGIN)
        );
        assert_eq!(
            request_origin(true, Some(super::super::CAMERA_DEVELOPMENT_HOST), true),
            Some(super::super::CAMERA_DEVELOPMENT_ORIGIN)
        );
        assert_eq!(
            request_origin(true, Some(deployment_profile::BASE_AUTHORITY), true),
            None
        );
        assert_eq!(
            request_origin(true, Some(super::super::CAMERA_DEVELOPMENT_HOST), false),
            None
        );
        assert_eq!(
            request_origin(false, Some(deployment_profile::BASE_AUTHORITY), false),
            None
        );
        assert_eq!(request_origin(true, Some("evil.invalid"), true), None);
    }
}
