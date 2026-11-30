use std::{
    fmt::Write as _,
    future::{Future, ready},
    net::Ipv4Addr,
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::ios_migration::{
        AUTH0_DATABASE_CONNECTION, IosMigrationLinkResponseStatus, IosMigrationProfile,
        IosMigrationProviderIdentity, IosMigrationTokenProfile, IosMigrationVerificationOutcome,
    },
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        buffered_response::ContentLengthPlan,
    },
};

use super::*;

/// minimal decoded object view for link request projection.
struct FixtureJson<'a>(&'a [(&'a str, &'a str)]);

impl Json for FixtureJson<'_> {
    type Node = usize;

    /// describe the root object and each string value.
    fn kind(&self, node: usize) -> Kind<'_> {
        // zero is the object root
        if node == 0 {
            Kind::Object
        } else {
            Kind::String(self.0[node - 1].1)
        }
    }

    /// resolve one own string field.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        (node == 0)
            .then(|| self.0.iter().position(|(key, _)| *key == name))
            .flatten()
            .map(|index| index + 1)
    }

    /// this fixture contains no arrays.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// no array items are reachable.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

impl IosMigrationRequestJson for FixtureJson<'_> {
    /// return the exact fixture own-key count.
    fn object_len(&self, node: usize) -> Option<usize> {
        (node == 0).then_some(self.0.len())
    }
}

struct ProofEffects;

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint the verified primary user through the real required-auth boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some("google-oauth2|google-user".into()),
            issued_at_seconds: Some(100.0),
            access_token: request.authorization,
        }))
    }

    /// keep the controlled token non-revoked.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// produce one unforgeable verified-user value.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer primary-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/ios-migration/status",
        },
        &mut ProofEffects,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("fixture did not produce a verified user");
    };
    user
}

/// one controlled migration effects owner with an observable trace.
struct FixtureEffects {
    outcome: &'static str,
    trace: Mutex<Vec<String>>,
}

impl FixtureEffects {
    /// record final WSF sampling after route effects.
    fn status(&self) -> WsfStatus {
        self.trace.lock().unwrap().push("status".into());
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

impl IosMigrationEffects for FixtureEffects {
    type Error = &'static str;

    /// reproduce the admitted fixture's English email normalization.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        let normalized = email?.trim().to_lowercase();
        (!normalized.is_empty()).then_some(normalized)
    }

    /// return the controlled primary or database profile.
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .unwrap()
            .push(format!("profile:{subject}"));
        let result = match subject {
            "google-oauth2|google-user" if self.outcome == "profile-failure" => {
                Err("private profile failure")
            }
            "google-oauth2|google-user" => Ok(IosMigrationProfile {
                email: Some("RIDER@EXAMPLE.COM".into()),
                email_verified: true,
                identities: vec![identity("google-oauth2", "google-oauth2", "google-user")],
                subject: subject.into(),
            }),
            "auth0|database-user" => Ok(IosMigrationProfile {
                email: Some("rider@example.com".into()),
                email_verified: true,
                identities: vec![identity(
                    "auth0",
                    AUTH0_DATABASE_CONNECTION,
                    "database-user",
                )],
                subject: subject.into(),
            }),
            _ => Err("unknown fixture subject"),
        };
        ready(result)
    }

    /// return the inert secondary token profile.
    fn token_profile<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "secondary-token");
        self.trace.lock().unwrap().push("token-profile".into());
        ready(Ok(IosMigrationTokenProfile {
            email: Some("rider@example.com".into()),
            email_verified: true,
            subject: "auth0|database-user".into(),
        }))
    }

    /// record one successful verification request.
    fn send_verification<'effect>(
        &'effect self,
        _: &'static str,
        email: &'effect str,
        _: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        assert_eq!(email, "rider@example.com");
        self.trace.lock().unwrap().push("verification".into());
        ready(Ok(IosMigrationVerificationOutcome::Sent))
    }

    /// record one successful link request.
    fn link_identity<'effect>(
        &'effect self,
        _: &'effect str,
        secondary: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        assert_eq!(secondary.user_id, "database-user");
        self.trace.lock().unwrap().push("link".into());
        ready(Ok(IosMigrationLinkResponseStatus::Linked))
    }
}

/// construct one provider identity.
fn identity(provider: &str, connection: &str, user_id: &str) -> IosMigrationProviderIdentity {
    IosMigrationProviderIdentity {
        connection: connection.into(),
        provider: provider.into(),
        user_id: user_id.into(),
    }
}

/// poll only fixture futures that are intentionally ready.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert migration future must settle"),
    }
}

/// preserve absent metadata fields in the source comparison protocol.
fn optional(value: Option<&str>) -> &str {
    value.unwrap_or("-")
}

/// print one exact finalized response row.
fn emit(
    name: &str,
    response: &IosMigrationWireResponse,
    method: Option<IosMigrationReadMethod>,
    effects: &FixtureEffects,
) {
    let plan = match method {
        Some(method) => response.plan_read(method, Freshness::default()),
        None => response.plan_post(Freshness::default()),
    };
    let length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Remove => "-".into(),
        ContentLengthPlan::Preserve => panic!("unexpected migration content length"),
    };
    let mut body = String::new();
    // retain every transmitted byte
    for byte in plan.body.unwrap_or_default() {
        write!(&mut body, "{byte:02x}").unwrap();
    }
    let headers = response
        .rate_limit
        .map(|limit| limit.draft8_headers([0x12, 0xca, 0x17, 0xb4, 0x9a, 0xf2]));
    let trace = effects.trace.lock().unwrap().join(",");
    println!(
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{body}\t{}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        response.cache_control,
        response.cdn_cache_control,
        response.surrogate_control,
        response.content_type,
        optional(response.x_robots_tag),
        headers.as_ref().map_or("-", |headers| &headers.rate_limit),
        headers.as_ref().map_or("-", |headers| &headers.policy),
        headers
            .as_ref()
            .and_then(|headers| headers.retry_after)
            .map_or_else(|| "-".into(), |value| value.to_string()),
        trace,
    );
}

/// emit source-comparable status, verification, link, validation, and failure cases.
#[test]
fn emits_ios_migration_wire_observations() {
    let user = verified_user();
    let route = IosMigrationRoute::default();
    let admission = IosMigrationAdmission {
        trusted_partition: IpPartition::V4(Ipv4Addr::LOCALHOST),
        now_ms: 0,
    };
    let link_json = FixtureJson(&[("secondaryAccessToken", "secondary-token")]);
    let invalid_json = FixtureJson(&[]);
    println!("ios migration wire begin");

    let status = FixtureEffects {
        outcome: "status",
        trace: Mutex::new(Vec::new()),
    };
    let response = settle(route.status(&user, || status.status(), &status)).unwrap();
    emit(
        "status",
        &response,
        Some(IosMigrationReadMethod::Get),
        &status,
    );

    let head = FixtureEffects {
        outcome: "status-head",
        trace: Mutex::new(Vec::new()),
    };
    let response = settle(route.status(&user, || head.status(), &head)).unwrap();
    emit(
        "status-head",
        &response,
        Some(IosMigrationReadMethod::Head),
        &head,
    );

    let verification = FixtureEffects {
        outcome: "verification",
        trace: Mutex::new(Vec::new()),
    };
    let response =
        settle(route.verification(&user, admission, || verification.status(), &verification))
            .unwrap();
    emit("verification", &response, None, &verification);

    let link = FixtureEffects {
        outcome: "link",
        trace: Mutex::new(Vec::new()),
    };
    let response = settle(route.link(
        &user,
        admission,
        &link_json,
        Some(0),
        || link.status(),
        &link,
    ))
    .unwrap();
    emit("link", &response, None, &link);

    let invalid = FixtureEffects {
        outcome: "invalid-link",
        trace: Mutex::new(Vec::new()),
    };
    let response = settle(route.link(
        &user,
        admission,
        &invalid_json,
        Some(0),
        || invalid.status(),
        &invalid,
    ))
    .unwrap();
    emit("invalid-link", &response, None, &invalid);

    let failure = FixtureEffects {
        outcome: "profile-failure",
        trace: Mutex::new(Vec::new()),
    };
    let response = settle(route.status(&user, || failure.status(), &failure)).unwrap();
    emit(
        "profile-failure",
        &response,
        Some(IosMigrationReadMethod::Get),
        &failure,
    );
    println!("ios migration wire end");
}
