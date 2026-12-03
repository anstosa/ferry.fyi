use super::*;
use crate::contract::generated_supporter::SupporterLifecycleState;
use crate::persistence::supporter_runtime_read::{
    AuthorityJson, AuthorityPolicy, POLICY_SQL, RuntimeEntitlement, RuntimeSubscription, ScopedRead,
};
use std::future::ready;
use std::task::{Context, Poll, Waker};

/// Poll fixture effects without a runtime.
fn run<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("fixture suspended"),
    }
}

#[derive(Default)]
struct Transport {
    calls: Vec<&'static str>,
    deny: bool,
    active: bool,
    profile: Option<BadgeProfile>,
    last: Option<LatestEntitlement>,
    profile_failure: bool,
}

impl SupporterRuntimeRead for Transport {
    type Error = &'static str;
    // compact summary customer read does not belong to this route
    fn customer<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<RuntimeCustomer>, Self::Error>> + Send {
        ready(Err("unexpected compact customer read"))
    }
    // policy read follows transaction and clock
    fn authority_policy(
        &mut self,
        sql: &'static str,
        id: &'static str,
    ) -> impl Future<Output = Result<Option<AuthorityPolicy>, Self::Error>> + Send {
        assert_eq!(sql, POLICY_SQL);
        assert_eq!(id, "supporter-runtime-v1");
        self.calls.push("policy");
        let policy = self.active.then(|| AuthorityPolicy {
            generation: 9007199254740995,
            authority_set: AuthorityJson::Array(vec![AuthorityJson::Object(vec![
                ("runtimeAuthorized".into(), AuthorityJson::Boolean(true)),
                (
                    "environment".into(),
                    AuthorityJson::String("production".into()),
                ),
                (
                    "providerProjectKey".into(),
                    AuthorityJson::String("test".into()),
                ),
            ])]),
        });
        ready(Ok(policy))
    }
    // source environment switch after policy read
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        self.calls.push("sandbox");
        Some("true".into())
    }
    // globally enabled sandbox never reads allowlist
    fn sandbox_allowlist<'a>(
        &'a mut self,
        _: &'static str,
        _: &'static str,
        _: &'a str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err("unexpected allowlist"))
    }
    // fixture policy is already a decoded array
    fn parse_serialized_authority(&mut self, _: &str) -> Option<AuthorityJson> {
        panic!("unexpected legacy parse")
    }
    // default projection time before policy read
    fn now_millis(&mut self) -> i64 {
        self.calls.push("clock");
        0
    }
    // return a canonical active entitlement
    fn entitlements(
        &mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeEntitlement>, Self::Error>> + Send {
        assert_eq!(
            query.values,
            ["production", "test", "id", "ferry_fyi_supporter"]
        );
        self.calls.push("entitlements");
        ready(Ok(vec![RuntimeEntitlement {
            access_state: crate::contract::generated_supporter::SupporterAccessState::Active,
            active_until_millis: Some(1000),
            lifecycle_state: SupporterLifecycleState::Active,
        }]))
    }
    // return no additional subscription sources
    fn subscriptions(
        &mut self,
        query: ScopedRead,
    ) -> impl Future<Output = Result<Vec<RuntimeSubscription>, Self::Error>> + Send {
        assert_eq!(query.values, ["production", "test", "id"]);
        self.calls.push("subscriptions");
        ready(Ok(vec![]))
    }
}

impl SupporterStatusRead for Transport {
    // simulate only the already-admitted customer transaction receipt
    fn admitted_customer<'a>(
        &'a mut self,
        subject: &'a str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<RuntimeCustomer, CustomerAdmissionError<Self::Error>>> + Send
    {
        assert_eq!(subject, "subject");
        assert_eq!(issued_at_seconds, 1.5);
        self.calls.push("admit");
        ready(if self.deny {
            Err(CustomerAdmissionError::Unauthorized)
        } else {
            Ok(RuntimeCustomer {
                id: "id".into(),
                ads_enabled: true,
                generation: 9007199254740993,
            })
        })
    }
    // read latest entitlement unconditionally after projection
    fn last_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        id: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send {
        assert_eq!(sql, LAST_ENTITLEMENT_SQL);
        assert_eq!(id, "id");
        self.calls.push("last");
        ready(Ok(self.last.take()))
    }
    // current authenticated profile only
    fn badge_profile<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send {
        assert_eq!(sql, STATUS_PROFILE_SQL);
        assert_eq!(subject, "subject");
        self.calls.push("profile");
        ready(if self.profile_failure {
            Err("profile")
        } else {
            Ok(self.profile.take())
        })
    }
    // exact source switch sample order
    fn checkout_switch(&mut self, name: &'static str) -> Option<String> {
        self.calls.push(name);
        match name {
            "SUPPORTER_ANDROID_CHECKOUT_ENABLED" => Some(" \u{FEFF}TrUE ".into()),
            "SUPPORTER_IOS_CHECKOUT_ENABLED" => Some("false".into()),
            "SUPPORTER_WEB_CHECKOUT_ENABLED" => None,
            _ => panic!("unexpected switch"),
        }
    }
}

#[test]
fn status_after_admitted_transaction_with_missing_authority() {
    let mut port = Transport {
        last: Some(LatestEntitlement {
            reconciled_at_millis: 100,
            verified_at_millis: 200,
        }),
        profile: Some(BadgeProfile {
            preference_set: true,
            visible: true,
        }),
        ..Default::default()
    };
    let result = run(supporter_status(&mut port, "subject", 1.5)).unwrap();
    assert_eq!(result.revision, "v1:9007199254740993:1");
    assert!(
        !result.active && result.supporter_badge_visible && result.ads_enabled && result.resolved
    );
    assert_eq!(
        result.last_reconciled_at.as_deref(),
        Some("1970-01-01T00:00:00.100Z")
    );
    assert_eq!(
        result.last_verified_at.as_deref(),
        Some("1970-01-01T00:00:00.200Z")
    );
    assert_eq!(
        result.checkout_availability,
        SupporterCheckoutAvailability {
            android: true,
            ios: false,
            web: false
        }
    );
    assert_eq!(
        port.calls,
        [
            "admit",
            "clock",
            "policy",
            "last",
            "profile",
            "SUPPORTER_ANDROID_CHECKOUT_ENABLED",
            "SUPPORTER_IOS_CHECKOUT_ENABLED",
            "SUPPORTER_WEB_CHECKOUT_ENABLED"
        ]
    );
}

#[test]
fn active_projection_defaults_badge_on_and_uses_current_authority_generation() {
    let mut port = Transport {
        active: true,
        profile: Some(BadgeProfile {
            preference_set: false,
            visible: false,
        }),
        ..Default::default()
    };
    let result = run(supporter_status(&mut port, "subject", 1.5)).unwrap();
    assert!(result.active && result.supporter_badge_visible);
    assert_eq!(result.revision, "v1:9007199254740993:9007199254740995");
    assert_eq!(
        result.active_until.as_deref(),
        Some("1970-01-01T00:00:01.000Z")
    );
    assert_eq!(
        &port.calls[..7],
        [
            "admit",
            "clock",
            "policy",
            "sandbox",
            "entitlements",
            "subscriptions",
            "last"
        ]
    );
}

#[test]
fn admission_and_profile_failures_short_circuit() {
    let mut port = Transport {
        deny: true,
        ..Default::default()
    };
    assert_eq!(
        run(supporter_status(&mut port, "subject", 1.5)),
        Err(SupporterStatusReadError::Admission(
            CustomerAdmissionError::Unauthorized
        ))
    );
    assert_eq!(port.calls, ["admit"]);
    let mut port = Transport {
        profile_failure: true,
        ..Default::default()
    };
    assert_eq!(
        run(supporter_status(&mut port, "subject", 1.5)),
        Err(SupporterStatusReadError::Profile("profile"))
    );
    assert_eq!(port.calls, ["admit", "clock", "policy", "last", "profile"]);
}

// emit the exact SQL and typed values for the installed source comparison
#[test]
fn installed_status_statements() {
    println!(
        "SUPPORTER_STATUS_SQL\tlast\t{LAST_ENTITLEMENT_SQL}\t00000000-0000-4000-8000-000000000007"
    );
    println!("SUPPORTER_STATUS_SQL\tprofile\t{STATUS_PROFILE_SQL}\tfixture-subject");
}
