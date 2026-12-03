use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::generated_ads::{AdPlacement, AdSlotId},
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
    },
};

use super::*;

/// poll only intentionally ready fixture futures.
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

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one ordinary validated owner subject.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// retain the inert token as non-revoked.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain one verified-user proof through the actual auth boundary.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            body_access_token: None,
            dpop_proof: None,
            form_encoded: false,
            method: "PUT",
            query_access_token: None,
            request_url: "https://fixture.invalid/api/admin/ads/global",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// construct the canonical one-placement configuration.
fn configuration(enabled: bool) -> AdConfiguration {
    AdConfiguration {
        ads_enabled: enabled,
        placements: vec![AdPlacement {
            advertiser_name: "Island Coffee".into(),
            arrival_terminal_id: Some("7".into()),
            body: "Open early".into(),
            departure_terminal_id: Some("3".into()),
            enabled: true,
            headline: "Coffee nearby".into(),
            key: "schedule--3--7".into(),
            slot: AdSlotId::Schedule,
            target_url: "https://example.invalid/menu".into(),
        }],
    }
}

struct Effects {
    identity: &'static str,
    trace: Mutex<Vec<&'static str>>,
}

impl Effects {
    /// construct one ordinary owner fixture.
    fn owner() -> Self {
        Self {
            identity: "owner",
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the positive owner cache clock.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return the selected token-bound identity.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some(
                if self.identity == "owner" {
                    "ANSTOSA@gmail.com"
                } else {
                    "other@example.invalid"
                }
                .into(),
            ),
            subject: "auth0|owner".into(),
        }))
    }

    /// keep compatibility lookup unreachable for this fixture.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare the accepted fixture phrase and record the boundary.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("compare");
        provided == expected
    }
}

impl AdminAdConfigurationEffects for Effects {
    type ReadError = ();

    /// admit only the canonical fixture placement.
    fn is_safe_placement_key(&self, placement_key: &str) -> bool {
        self.trace.lock().unwrap().push("parse");
        placement_key == "schedule--3--7"
    }

    /// return the inert current configuration.
    fn get_admin_ads(
        &self,
    ) -> impl Future<Output = Result<AdConfiguration, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("get");
        ready(Ok(configuration(false)))
    }

    /// verify phrase removal before returning the updated global configuration.
    fn set_ads_enabled(
        &self,
        body: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>> + Send
    {
        assert!(!body.iter().any(|(key, _)| key == "confirmation"));
        self.trace.lock().unwrap().push("global");
        ready(Ok(configuration(true)))
    }

    /// verify route identity and phrase removal before returning the configuration.
    fn save_ad_placement<'effect>(
        &'effect self,
        placement_key: &'effect str,
        body: AdminAdConfigurationObject,
    ) -> impl Future<Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>>
    + Send
    + 'effect {
        assert_eq!(placement_key, "schedule--3--7");
        assert!(!body.iter().any(|(key, _)| key == "confirmation"));
        self.trace.lock().unwrap().push("placement");
        ready(Ok(configuration(true)))
    }
}

/// construct one exact typed confirmation body.
fn confirmed(target: &str, fields: AdminAdConfigurationObject) -> AdminTypedConfirmationBody {
    let mut fields = fields;
    fields.push((
        "action".into(),
        AdminConfirmationJsonValue::String("save-ad-settings".into()),
    ));
    fields.push((
        "target".into(),
        AdminConfirmationJsonValue::String(target.into()),
    ));
    fields.push((
        "confirmation".into(),
        AdminConfirmationJsonValue::String(format!("CONFIRM save-ad-settings {target}")),
    ));
    AdminTypedConfirmationBody::Object(fields)
}

/// return the stable fixture ferry status.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

#[test]
fn reads_and_samples_status_after_owner_configuration_effects() {
    let effects = Effects::owner();
    let mut calls = 0;
    let response = settle(handle_get_admin_ad_configuration(
        &OwnerAuthorizer::new(),
        &verified_user(),
        || {
            calls += 1;
            assert_eq!(*effects.trace.lock().unwrap(), ["owner", "get"]);
            status()
        },
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(calls, 1);
}

#[test]
fn confirms_global_and_placement_before_phrase_free_effects() {
    let global = Effects::owner();
    let mut calls = 0;
    let response = settle(handle_put_admin_ad_global(
        &OwnerAuthorizer::new(),
        &verified_user(),
        confirmed(
            "ads:global",
            vec![("adsEnabled".into(), AdminConfirmationJsonValue::Bool(true))],
        ),
        || {
            calls += 1;
            assert_eq!(
                *global.trace.lock().unwrap(),
                ["owner", "compare", "global"]
            );
            status()
        },
        &global,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(calls, 1);

    let placement = Effects::owner();
    let mut calls = 0;
    let response = settle(handle_put_admin_ad_placement(
        &OwnerAuthorizer::new(),
        &verified_user(),
        "schedule--3--7",
        confirmed("ad:schedule--3--7", Vec::new()),
        || {
            calls += 1;
            assert_eq!(
                *placement.trace.lock().unwrap(),
                ["owner", "parse", "compare", "placement"]
            );
            status()
        },
        &placement,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(calls, 1);
}

#[test]
fn rejects_non_owner_before_placement_parsing_or_mutation() {
    let mut effects = Effects::owner();
    effects.identity = "other";
    let response = settle(handle_put_admin_ad_placement(
        &OwnerAuthorizer::new(),
        &verified_user(),
        "schedule--3--7",
        confirmed("ad:schedule--3--7", Vec::new()),
        status,
        &effects,
    ));
    assert_eq!(response.metadata.status, 403);
    assert_eq!(*effects.trace.lock().unwrap(), ["owner"]);
}
