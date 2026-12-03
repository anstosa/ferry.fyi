//! direct owner-authorized ad inventory tests with inert effects

#![forbid(unsafe_code)]

#[path = "../http/application_auth.rs"]
pub mod application_auth;
#[path = "../http/application_owner.rs"]
pub mod application_owner;
#[path = "../contract/generated_ads.rs"]
pub mod generated_ads;

pub mod http {
    pub use crate::application_auth;
    pub use crate::application_owner;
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

pub mod admin_ad_inventory_route;

use admin_ad_inventory_route::{
    ADMIN_AD_INVENTORY_SCHEMA_SHA256, ADMIN_AD_INVENTORY_SOURCE_SHA256, AdInventoryDailyMetrics,
    AdInventoryHourMetrics, AdInventoryPlacementBreakdown, AdInventoryPlacementSummary,
    AdInventoryReport, AdInventoryWeekdayMetrics, AdminAdInventoryEffectFailure,
    AdminAdInventoryEffects, AdminAdInventoryQuery, AdminAdInventoryQueryValue,
    AdminAdInventoryRequest, AdminAdInventoryResponseBody, handle_get_admin_ad_inventory,
    handle_get_admin_ad_inventory_with_status,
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

/// poll only intentionally ready fixture effects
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
    access_token: Option<&'static str>,
    subject: String,
}

impl AuthEffects for ProofEffects {
    type Error = &'static str;

    /// mint one verified admin subject through the actual auth boundary
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = ProviderResult<ValidatedJwt<'request>>> + Send {
        assert_eq!(mode, AuthMode::Required);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        assert!(matches!(request.method, "GET" | "HEAD"));
        assert!(
            request
                .request_url
                .starts_with("https://fixture.invalid/api/admin/ads/reports/inventory")
        );
        ready(Ok(ValidatedJwt {
            access_token: self.access_token,
            issued_at_seconds: Some(123.0),
            subject: Some(self.subject.clone()),
        }))
    }

    /// retain the fixture as non-revoked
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

/// obtain one unforgeable verified-user proof for the owner boundary
fn verified_user(subject: &str, owner: &str, method: &'static str) -> AuthorizedUser<'static> {
    let mut effects = ProofEffects {
        access_token: (owner != "compat").then_some("validated-token"),
        subject: subject.into(),
    };
    let input = AuthInput {
        authorization: Some("Bearer fixture"),
        body_access_token: None,
        dpop_proof: None,
        form_encoded: false,
        method,
        query_access_token: None,
        request_url: "https://fixture.invalid/api/admin/ads/reports/inventory",
    };
    match settle(application_auth::authorize(
        AuthMode::Required,
        input,
        &mut effects,
    )) {
        Ok(AuthDecision::User(user)) => user,
        _ => panic!("fixture auth did not produce an authorized user"),
    }
}

/// build one full compiler-generated inventory report fixture
fn inventory_report() -> AdInventoryReport {
    let mut hour_of_day = Vec::with_capacity(24);
    // preserve the service's fixed twenty-four hour buckets
    for hour in 0..24 {
        hour_of_day.push(AdInventoryHourMetrics {
            hour: f64::from(hour),
            opportunity_count: if hour == 8 { "30" } else { "0" }.into(),
        });
    }
    let mut weekday = Vec::with_capacity(7);
    // preserve the service's ISO weekday buckets
    for index in 0..7 {
        weekday.push(AdInventoryWeekdayMetrics {
            opportunity_count: if index == 3 { "30" } else { "0" }.into(),
            weekday: f64::from(index + 1),
        });
    }
    AdInventoryReport {
        daily: vec![
            AdInventoryDailyMetrics {
                business_date: "2026-08-20".into(),
                opportunity_count: "30".into(),
                placement_key: "schedule--3--7".into(),
            },
            AdInventoryDailyMetrics {
                business_date: "2026-08-20".into(),
                opportunity_count: "20".into(),
                placement_key: "home".into(),
            },
        ],
        end_date: "2026-08-20".into(),
        placements: vec![
            AdInventoryPlacementSummary {
                opportunity_count: "30".into(),
                placement_key: "schedule--3--7".into(),
            },
            AdInventoryPlacementSummary {
                opportunity_count: "20".into(),
                placement_key: "home".into(),
            },
        ],
        selected_placement: Some(AdInventoryPlacementBreakdown {
            hour_of_day,
            hourly_data_start_date: Some("2026-08-20".into()),
            opportunity_count: "30".into(),
            placement_key: "schedule--3--7".into(),
            weekday,
        }),
        start_date: "2026-08-01".into(),
        total_opportunity_count: "50".into(),
    }
}

/// map one fixture label to its exact Express query shape
fn query_value(name: &str, field: &str) -> AdminAdInventoryQueryValue {
    match (field, name) {
        (_, "missing") => AdminAdInventoryQueryValue::Missing,
        ("start", "start") => AdminAdInventoryQueryValue::String("2026-08-01".into()),
        ("start", "array") => {
            AdminAdInventoryQueryValue::Strings(vec!["2026-08-01".into(), "2026-08-02".into()])
        }
        ("end", "end") => AdminAdInventoryQueryValue::String("2026-08-20".into()),
        ("placement", "selected") => AdminAdInventoryQueryValue::String("schedule--3--7".into()),
        ("placement", "empty") => AdminAdInventoryQueryValue::String(String::new()),
        ("placement", "array") => {
            AdminAdInventoryQueryValue::Strings(vec!["schedule--3--7".into(), "home".into()])
        }
        _ => panic!("unknown admin ad inventory query fixture"),
    }
}

/// render one raw query value for cross-language effect traces
fn query_label(value: &AdminAdInventoryQueryValue) -> String {
    match value {
        AdminAdInventoryQueryValue::Missing => "missing".into(),
        AdminAdInventoryQueryValue::String(value) => format!("string:{value}"),
        AdminAdInventoryQueryValue::Strings(values) => {
            format!("strings:{}", values.join(","))
        }
        AdminAdInventoryQueryValue::Other => "other".into(),
    }
}

struct FixtureEffects {
    owner: &'static str,
    provider: &'static str,
    subject: String,
    trace: Mutex<Vec<String>>,
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = &'static str;

    /// keep every fixture away from positive-cache expiry
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return an owner, mismatch, or retryable unavailable user-info result
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = ProviderResult<OwnerIdentity>> + Send + 'effect {
        assert_eq!(access_token, "validated-token");
        self.trace
            .lock()
            .expect("admin ad inventory trace poisoned")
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
            value => panic!("unexpected inventory user-info fixture: {value}"),
        })
    }

    /// preserve compatibility owner lookup and unavailable final failure
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = ProviderResult<Option<String>>> + Send + 'effect {
        assert_eq!(subject, self.subject);
        self.trace
            .lock()
            .expect("admin ad inventory trace poisoned")
            .push("email".into());
        ready(match self.owner {
            "compat" => Ok(Some("ANSTOSA@GMAIL.COM".into())),
            "unavailable" => Err("management"),
            value => panic!("unexpected inventory email fixture: {value}"),
        })
    }
}

impl AdminAdInventoryEffects for FixtureEffects {
    /// record exact raw query shapes and return one inert report outcome
    fn get_inventory_report<'effect>(
        &'effect self,
        request: AdminAdInventoryRequest<'effect>,
    ) -> impl Future<Output = Result<AdInventoryReport, AdminAdInventoryEffectFailure>> + Send + 'effect
    {
        self.trace
            .lock()
            .expect("admin ad inventory trace poisoned")
            .push(format!(
                "inventory:{}|{}|{}",
                query_label(request.start_date),
                query_label(request.end_date),
                query_label(request.placement_key)
            ));
        ready(match self.provider {
            "report" => Ok(inventory_report()),
            "invalid-range" => Err(AdminAdInventoryEffectFailure::ErrorMessage(
                "Invalid report range".into(),
            )),
            "private" => Err(AdminAdInventoryEffectFailure::ErrorMessage(
                "private database detail".into(),
            )),
            "nonerror" => Err(AdminAdInventoryEffectFailure::NonError),
            value => panic!("unused admin ad inventory provider reached: {value}"),
        })
    }
}

/// normalize the fixture's absent sentinel
fn optional(value: &str) -> Option<&str> {
    (value != "-").then_some(value)
}

#[test]
fn matches_current_admin_ad_inventory_cases() {
    let wsf_status = WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    };
    // exercise owner admission, raw parameters, reports, and caught failures
    for row in include_str!("admin_ad_inventory_cases.tsv").lines().skip(1) {
        let fields = row.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 11);
        let subject = format!("auth0|{}", fields[0]);
        let user = verified_user(&subject, fields[2], fields[1]);
        let query = AdminAdInventoryQuery {
            start_date: query_value(fields[3], "start"),
            end_date: query_value(fields[4], "end"),
            placement_key: query_value(fields[5], "placement"),
        };
        let effects = FixtureEffects {
            owner: fields[2],
            provider: fields[6],
            subject,
            trace: Mutex::new(Vec::new()),
        };
        let authorizer = OwnerAuthorizer::new();
        assert_eq!(authorizer.pending_waiter_count(&effects.subject), 0);
        let response = settle(handle_get_admin_ad_inventory(
            &authorizer,
            &user,
            &query,
            wsf_status,
            &effects,
        ));
        assert_eq!(
            response.metadata.status.to_string(),
            fields[7],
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
        assert_eq!(response.metadata.x_robots_tag, optional(fields[8]));
        assert_eq!(
            response.emits_body(fields[1] == "HEAD"),
            fields[1] != "HEAD"
        );
        let trace = effects
            .trace
            .into_inner()
            .expect("admin ad inventory trace poisoned")
            .join(",");
        assert_eq!(trace, fields[9], "{}", fields[0]);
        assert_eq!(response.envelope.wsf_status, wsf_status);
        match (fields[10], response.envelope.body) {
            ("report", AdminAdInventoryResponseBody::Report(report)) => {
                assert_eq!(*report, inventory_report());
            }
            (expected, AdminAdInventoryResponseBody::Error(error)) => {
                assert_eq!(error.value(), expected);
            }
            _ => panic!("admin ad inventory fixture body did not match Rust response"),
        }
    }
}

#[test]
fn binds_existing_generated_ad_inventory_contract() {
    assert_eq!(ADMIN_AD_INVENTORY_SCHEMA_SHA256.len(), 64);
    assert_eq!(ADMIN_AD_INVENTORY_SOURCE_SHA256.len(), 64);
    assert_ne!(
        ADMIN_AD_INVENTORY_SCHEMA_SHA256,
        ADMIN_AD_INVENTORY_SOURCE_SHA256
    );
}

#[test]
fn samples_status_once_after_inventory_effects() {
    let subject = "auth0|lazy-status".to_string();
    let user = verified_user(&subject, "owner", "GET");
    let effects = FixtureEffects {
        owner: "owner",
        provider: "report",
        subject,
        trace: Mutex::new(Vec::new()),
    };
    let query = AdminAdInventoryQuery {
        end_date: query_value("end", "end"),
        placement_key: query_value("selected", "placement"),
        start_date: query_value("start", "start"),
    };
    let mut status_calls = 0;
    let response = settle(handle_get_admin_ad_inventory_with_status(
        &OwnerAuthorizer::new(),
        &user,
        &query,
        || {
            status_calls += 1;
            assert_eq!(
                *effects
                    .trace
                    .lock()
                    .expect("admin ad inventory trace poisoned"),
                [
                    "owner",
                    "inventory:string:2026-08-01|string:2026-08-20|string:schedule--3--7",
                ]
            );
            WsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            }
        },
        &effects,
    ));
    assert_eq!(response.metadata.status, 200);
    assert_eq!(status_calls, 1);
}
