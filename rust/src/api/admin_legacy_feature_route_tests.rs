use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use crate::{
    api::{
        admin_feature_policy::AdminFeaturePolicyState,
        public_content_read::StartedPublicRead,
        public_features::{FeatureFlagReadRequest, FeatureFlagRow},
    },
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::OwnerIdentity,
        buffered_response::ContentLengthPlan,
        freshness::Freshness,
    },
};

use super::*;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Shut out all external operations while exercising the real verified-user constructor.
struct Proof;
impl AuthEffects for Proof {
    type Error = ();
    /// Supply one inert verified identity.
    fn validate<'a>(
        &mut self,
        _: AuthMode,
        _: AuthInput<'a>,
    ) -> impl Future<Output = Result<ValidatedJwt<'a>, ()>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|fixture-owner".into()),
            issued_at_seconds: Some(100.0),
            access_token: Some("fixture"),
        }))
    }
    /// The ordinary fixture has no revocation.
    fn revoked(&mut self, _: &str, _: f64) -> impl Future<Output = Result<bool, ()>> + Send {
        ready(Ok(false))
    }
}

/// Resolve only the intentionally ready fixture futures.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture"),
    }
}

/// The actual authorization boundary issues the request-local identity.
fn user() -> AuthorizedUser<'static> {
    let AuthDecision::User(user) = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/admin/features",
        },
        &mut Proof,
    ))
    .unwrap() else {
        panic!("verified fixture owner");
    };
    user
}

/// Inert existing owner and retained feature mutation observations.
struct Effects {
    trace: Arc<Mutex<Vec<&'static str>>>,
    fail_update: bool,
}

impl OwnerIdentityEffects for Effects {
    type Error = ();
    /// Freeze the ordinary owner-cache clock.
    fn now_ms(&self) -> u64 {
        1_000
    }
    /// Return only the selected already-admitted fixture subject.
    fn user_info<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<OwnerIdentity, ()>> + Send + 'a {
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("anstosa@gmail.com".into()),
            subject: "auth0|fixture-owner".into(),
        }))
    }
    /// The ordinary current token does not need fallback.
    fn user_email<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'a {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// No comparison is needed for the existing legacy route.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("unexpected confirmation")
    }
}

impl AdminFeaturePolicyEffects for Effects {
    type FeatureError = ();
    /// Legacy reads use the compact global read owner, not private allowlists.
    fn read_feature(
        &self,
        _: FeatureFlagName,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, ()>> + Send {
        ready(Err(()))
    }
    /// Retain exactly the parent-only update through the existing application port.
    fn update_feature(
        &self,
        feature: FeatureFlagName,
        update: AdminFeaturePolicyUpdate,
    ) -> impl Future<Output = Result<AdminFeaturePolicyState, ()>> + Send {
        assert_eq!(feature, FeatureFlagName::Leaderboards);
        assert_eq!(
            update,
            AdminFeaturePolicyUpdate::EnabledOnly { enabled: true }
        );
        self.trace.lock().unwrap().push("update");
        ready(
            (!self.fail_update)
                .then(|| AdminFeaturePolicyState {
                    enabled: true,
                    kill_switch: false,
                    name: feature,
                    subjects: vec!["subject-a".into()],
                })
                .ok_or(()),
        )
    }
}

/// One actual already-started global read receipt.
struct Read(Arc<Mutex<Vec<&'static str>>>);
impl StartedPublicRead for Read {
    type Output = FeatureFlagRow;
    type Error = ();
    /// Record settlement only after both starts.
    fn settle(self) -> impl Future<Output = Result<FeatureFlagRow, ()>> + Send {
        self.0.lock().unwrap().push("settle");
        ready(Ok(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        }))
    }
}
struct Reads(Arc<Mutex<Vec<&'static str>>>);
impl PublicFeatureReadEffects for Reads {
    type Error = ();
    type Read = Read;
    /// Record both current source global reads.
    fn start_public_flag(&mut self, _: FeatureFlagReadRequest) -> Read {
        self.0.lock().unwrap().push("start");
        Read(Arc::clone(&self.0))
    }
}

/// Ordinary JSON object with optional legacy boolean fields.
struct Input {
    enabled: Option<bool>,
    automatic: Option<bool>,
}
impl Json for Input {
    type Node = usize;
    /// The fixture has the exact shape of the decoded ordinary object.
    fn kind(&self, node: usize) -> Kind<'_> {
        match node {
            0 => Kind::Object,
            1 => Kind::Bool(self.enabled.unwrap()),
            2 => Kind::Bool(self.automatic.unwrap()),
            _ => unreachable!(),
        }
    }
    /// Expose only the actual present own properties.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        // child nodes are scalar and therefore have no object members
        if node != 0 {
            return None;
        }
        match name {
            "leaderboardsEnabled" => self.enabled.map(|_| 1),
            "automaticLeaderboardCheckinsEnabled" => self.automatic.map(|_| 2),
            _ => None,
        }
    }
    /// No arrays are present in this fixture.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }
    /// No array items are reachable.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

/// Execute the actual owner-first route and output source-comparable bytes.
#[test]
fn emits_legacy_feature_wire_observations() {
    use std::fmt::Write as _;
    println!("admin legacy feature wire begin");
    // capture normal read, head, update, missing input and ordinary write failure
    for (name, method) in [
        ("legacy-read", "GET"),
        ("legacy-head", "HEAD"),
        ("legacy-update", "PUT"),
        ("legacy-invalid", "PUT"),
        ("legacy-failure", "PUT"),
    ] {
        let trace = Arc::new(Mutex::new(vec![]));
        let effects = Effects {
            trace: Arc::clone(&trace),
            fail_update: name == "legacy-failure",
        };
        let mut reads = Reads(Arc::clone(&trace));
        let authorizer = OwnerAuthorizer::new();
        let user = user();
        let status = || {
            trace.lock().unwrap().push("status");
            STATUS
        };
        // select the existing GET-family or legacy PUT route without switching policy
        let response = if method == "PUT" {
            settle(update_admin_legacy_features(
                &authorizer,
                &user,
                &effects,
                &mut reads,
                &Input {
                    enabled: (name != "legacy-invalid").then_some(true),
                    automatic: Some(false),
                },
                Some(0),
                status,
            ))
        } else {
            settle(read_admin_legacy_features(
                &authorizer,
                &user,
                &effects,
                &mut reads,
                status,
            ))
        }
        .unwrap();
        let expected_trace: &[&str] = match name {
            "legacy-read" | "legacy-head" => {
                &["owner", "start", "start", "settle", "settle", "status"]
            }
            "legacy-update" => &[
                "owner", "update", "start", "start", "settle", "settle", "status",
            ],
            "legacy-invalid" => &["owner", "status"],
            "legacy-failure" => &["owner", "update", "status"],
            _ => unreachable!(),
        };
        assert_eq!(trace.lock().unwrap().as_slice(), expected_trace);
        let plan = response.plan(method, Freshness::default());
        let ContentLengthPlan::Set(length) = plan.content_length else {
            panic!("source JSON length");
        };
        let mut bytes = String::new();
        // compare only transferred bytes while HEAD retains the representation tag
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
            response.metadata.x_robots_tag.unwrap_or("-")
        );
    }
    println!("admin legacy feature wire end");
}
