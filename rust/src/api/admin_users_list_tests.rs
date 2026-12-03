//! direct owner-authorized admin directory tests with inert providers

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/application_owner.rs"]
pub mod application_owner;

pub mod http {
    pub use crate::application_auth;
    pub use crate::application_owner;
}

#[path = "../contract/generated_admin.rs"]
pub mod generated_admin;

pub mod contract {
    pub use crate::generated_admin;
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

#[path = "admin_users_list_generated.rs"]
pub mod admin_users_list_generated;

pub mod admin_users_list;

use admin_users_list::{
    ADMIN_SCHEMA_SHA256, ADMIN_SOURCE_SHA256, AdminUserList, AdminUserListItem,
    AdminUsersListApiEnvelope, AdminUsersListEffects, AdminUsersListQuery, AdminUsersListRequest,
    AdminUsersListResponseBody, AdminUsersQueryValue, handle_get_admin_users,
    handle_get_admin_users_with_status,
};
use application_auth::{
    AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt,
};
use application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects};
use contract::WsfStatus;
use std::future::{Future, ready};
use std::pin::pin;
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

type ProviderResult<T> = Result<T, &'static str>;

// poll only intentionally ready fixture effects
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

struct ProofEffects {
    subject: String,
}

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    // mint one subject only through the real application auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = ProviderResult<ValidatedJwt<'request>>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        assert_eq!(request.method, "GET");
        assert_eq!(
            request.request_url,
            "https://fixture.invalid/api/admin/users"
        );
        ready(Ok(ValidatedJwt {
            access_token: Some("validated-token"),
            issued_at_seconds: Some(123.0),
            subject: Some(self.subject.clone()),
        }))
    }

    // retain the fixture as non-revoked
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = ProviderResult<bool>> + Send {
        assert_eq!(subject, self.subject);
        assert_eq!(issued_at_seconds, 123.0);
        ready(Ok(false))
    }
}

// obtain one unforgeable verified-user proof
fn verified_user(subject: &str) -> AuthorizedUser<'static> {
    let mut effects = ProofEffects {
        subject: subject.into(),
    };
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method: "GET",
        query_access_token: None,
        request_url: "https://fixture.invalid/api/admin/users",
    };
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("fixture authorization did not return a verified user"),
    }
}

// map one raw page fixture
fn page(value: &str) -> AdminUsersQueryValue {
    match value {
        "missing" => AdminUsersQueryValue::Missing,
        "empty" => AdminUsersQueryValue::String(String::new()),
        "2" => AdminUsersQueryValue::String("2".into()),
        "hex" => AdminUsersQueryValue::String("0x10".into()),
        "exponent" => AdminUsersQueryValue::String("1e2".into()),
        "huge" => AdminUsersQueryValue::String(format!("0x1{}", "0".repeat(40))),
        "excluded" => AdminUsersQueryValue::String("\u{85}1".into()),
        "array" => AdminUsersQueryValue::Strings(vec!["1".into(), "2".into()]),
        "negative" => AdminUsersQueryValue::String("-1".into()),
        "fraction" => AdminUsersQueryValue::String("1.5".into()),
        "infinity" => AdminUsersQueryValue::String("Infinity".into()),
        _ => panic!("unknown admin page fixture"),
    }
}

// map one raw search query fixture
fn search_query(value: &str) -> AdminUsersQueryValue {
    match value {
        "missing" => AdminUsersQueryValue::Missing,
        "empty" => AdminUsersQueryValue::String(String::new()),
        "person" => AdminUsersQueryValue::String("person".into()),
        "long" => AdminUsersQueryValue::String("a".repeat(101)),
        "emoji" => AdminUsersQueryValue::String("😀".repeat(51)),
        "object" => AdminUsersQueryValue::Other,
        _ => panic!("unknown admin search fixture"),
    }
}

// return one privacy-minimized directory fixture
fn directory(page: f64) -> AdminUserList {
    AdminUserList {
        items: vec![
            AdminUserListItem {
                email: Some("person@example.com".into()),
                subject: "auth0|person".into(),
            },
            AdminUserListItem {
                email: None,
                subject: "auth0|private".into(),
            },
        ],
        page,
        page_size: 25.0,
        total: 2.0,
    }
}

// return the exact binary64 projection of 0x1 followed by forty zeroes
fn huge_radix_page() -> f64 {
    2.0_f64.powi(160)
}

struct FixtureEffects {
    owner: &'static str,
    page_fixture: &'static str,
    provider: &'static str,
    subject: String,
    trace: Mutex<Vec<String>>,
}

impl FixtureEffects {
    /// return the exact identity and directory effect order
    fn trace(&self) -> String {
        self.trace
            .lock()
            .expect("admin directory trace poisoned")
            .join(",")
    }
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    // keep every fixture outside the positive-cache expiry edge
    fn now_ms(&self) -> u64 {
        1_000
    }

    // return an owner, mismatch, or retryable unavailable identity
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = ProviderResult<OwnerIdentity>> + Send + 'effect {
        assert_eq!(access_token, "validated-token");
        self.trace
            .lock()
            .expect("admin directory trace poisoned")
            .push("owner".into());
        ready(match self.owner {
            "owner" => Ok(OwnerIdentity {
                email: Some("ANSTOSA@GMAIL.COM".into()),
                subject: self.subject.clone(),
            }),
            "nonowner" => Ok(OwnerIdentity {
                email: Some("other@example.com".into()),
                subject: self.subject.clone(),
            }),
            "unavailable" => Err("userinfo"),
            _ => panic!("unknown owner fixture"),
        })
    }

    // expose only the unavailable fixture's compatibility fallback
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = ProviderResult<Option<String>>> + Send + 'effect {
        assert_eq!(subject, self.subject);
        self.trace
            .lock()
            .expect("admin directory trace poisoned")
            .push("email".into());
        ready(Err("management"))
    }
}

impl AdminUsersListEffects for FixtureEffects {
    type ListError = &'static str;

    // return one bounded directory page after the owner gate
    fn list_ferry_users<'effect>(
        &'effect self,
        request: AdminUsersListRequest<'effect>,
    ) -> impl Future<Output = ProviderResult<AdminUserList>> + Send + 'effect {
        let page_label = match self.page_fixture {
            "huge" => {
                assert_eq!(request.page.to_bits(), huge_radix_page().to_bits());
                "huge".into()
            }
            _ => request.page.to_string(),
        };
        self.trace
            .lock()
            .expect("admin directory trace poisoned")
            .push(format!(
                "list:{}:{}",
                page_label,
                request.query.unwrap_or("-")
            ));
        ready(match self.provider {
            "ok" => Ok(directory(request.page)),
            "error" => Err("directory"),
            "unused" => panic!("directory provider crossed an earlier guard"),
            _ => panic!("unknown directory provider fixture"),
        })
    }
}

#[test]
fn matches_current_admin_users_list_cases() {
    let wsf_status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise owner outcomes, JavaScript paging, privacy, and failures
    for row in include_str!("admin_users_list_cases.tsv").lines().skip(1) {
        let [
            label,
            owner,
            page_value,
            query_value,
            provider,
            status,
            x_robots_tag,
            trace,
            expected,
        ]: [&str; 9] = row
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("admin directory fixture column count");
        let subject = format!("auth0|{label}");
        let user = verified_user(&subject);
        let effects = FixtureEffects {
            owner,
            page_fixture: page_value,
            provider,
            subject,
            trace: Mutex::new(Vec::new()),
        };
        let response = settle(handle_get_admin_users_with_status(
            &OwnerAuthorizer::new(),
            &user,
            &AdminUsersListQuery {
                page: page(page_value),
                query: search_query(query_value),
            },
            || {
                // verify the complete source effect sequence at final status sampling
                assert_eq!(
                    effects.trace.lock().expect("trace").join(","),
                    trace,
                    "{label}"
                );
                wsf_status
            },
            &effects,
        ));
        assert_eq!(response.metadata.status.to_string(), status, "{label}");
        assert_eq!(response.metadata.cache_control, "no-store", "{label}");
        assert_eq!(response.metadata.cdn_cache_control, "no-store", "{label}");
        assert_eq!(response.metadata.surrogate_control, "no-store", "{label}");
        assert_eq!(
            response.metadata.content_type, "application/json; charset=utf-8",
            "{label}"
        );
        assert_eq!(
            response.metadata.x_robots_tag,
            (x_robots_tag != "-").then_some(x_robots_tag),
            "{label}"
        );
        match response.envelope {
            AdminUsersListApiEnvelope::Route { body, .. } => match body {
                AdminUsersListResponseBody::Directory(value) => {
                    let expected_page = match expected
                        .strip_prefix("directory:")
                        .expect("directory expectation")
                    {
                        "huge" => huge_radix_page(),
                        page => page.parse::<f64>().expect("directory page"),
                    };
                    assert_eq!(*value, directory(expected_page), "{label}");
                }
                AdminUsersListResponseBody::Error(error) => {
                    assert_eq!(error.value(), expected, "{label}");
                }
            },
            AdminUsersListApiEnvelope::ErrorHandler { body, .. } => match body {
                AdminUsersListResponseBody::Error(error) => {
                    assert_eq!(error.value(), expected, "{label}");
                    assert_eq!(expected, "internal_error", "{label}");
                }
                AdminUsersListResponseBody::Directory(_) => {
                    panic!("shared error exposed a directory")
                }
            },
        }
        assert_eq!(effects.trace(), trace, "{label}");
    }
    assert_eq!(ADMIN_SCHEMA_SHA256.len(), 64);
    assert_eq!(ADMIN_SOURCE_SHA256.len(), 64);
    assert_eq!(
        admin_users_list_generated::ADMIN_USERS_LIST_SCHEMA_SHA256.len(),
        64
    );
    assert_eq!(
        admin_users_list_generated::ADMIN_USERS_LIST_SOURCE_SHA256.len(),
        64
    );
}

#[test]
fn verified_owner_cache_still_precedes_query_validation() {
    let subject = "auth0|cache";
    let user = verified_user(subject);
    let effects = FixtureEffects {
        owner: "owner",
        page_fixture: "negative",
        provider: "unused",
        subject: subject.into(),
        trace: Mutex::new(Vec::new()),
    };
    let authorizer = OwnerAuthorizer::new();
    let query = AdminUsersListQuery {
        page: AdminUsersQueryValue::String("-1".into()),
        query: AdminUsersQueryValue::Missing,
    };
    let status = WsfStatus {
        core_ready: None,
        offline: false,
        warming: None,
    };
    assert_eq!(
        settle(handle_get_admin_users(
            &authorizer,
            &user,
            &query,
            status,
            &effects
        ))
        .metadata
        .status,
        400
    );
    assert_eq!(
        settle(handle_get_admin_users(
            &authorizer,
            &user,
            &query,
            status,
            &effects
        ))
        .metadata
        .status,
        400
    );
    assert_eq!(effects.trace(), "owner");
    assert_eq!(authorizer.pending_waiter_count(subject), 0);
}

// prove the directory route returns the one canonical generated response type
#[test]
fn admin_user_directory_is_canonical() {
    let compatibility: admin_users_list_generated::AdminUserList = directory(0.0);
    let canonical: generated_admin::AdminUserList = compatibility;
    assert_eq!(canonical.page, 0.0);
}
