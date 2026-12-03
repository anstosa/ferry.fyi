use std::fmt::Write as _;

use crate::{
    api::{
        admin_user_support::{
            AdminUserSupportCheckins, AdminUserSupportErrorBody, AdminUserSupportLeaderboard,
            AdminUserSupportLeaderboardProfile, AdminUserSupportResponseMetadata,
            AdminUserSupportSettings,
        },
        admin_users_list::{
            AdminUserListItem, AdminUsersListErrorBody, AdminUsersListResponseMetadata,
        },
    },
    http::buffered_response::ContentLengthPlan,
    jobs::alert_metadata_normalization::{AlertMetadataJsonObject, AlertMetadataJsonValue as Json},
};

use super::*;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// Construct the bounded typed directory projected by the actual source service.
fn directory() -> AdminUserList {
    AdminUserList {
        items: vec![
            AdminUserListItem {
                email: Some("person@example.invalid".into()),
                subject: "auth0|person".into(),
            },
            AdminUserListItem {
                email: None,
                subject: "auth0|private".into(),
            },
        ],
        page: 1.0,
        page_size: 25.0,
        total: 2.0,
    }
}

/// Construct the exact modeled support data without any source-only private fields.
fn support(empty: bool) -> AdminUserSupportProfile {
    // use explicit nulls for the no-record projection while omitting undefined identity email
    if empty {
        return AdminUserSupportProfile {
            email: None,
            leaderboard: AdminUserSupportLeaderboard {
                checkins: AdminUserSupportCheckins {
                    terminal: 0.0,
                    total: 0.0,
                    vessel: 0.0,
                },
                opted_out: None,
                profile: None,
                profile_exists: false,
                terminal_presence_count: 0.0,
            },
            settings: None,
            subject: "auth0|selected".into(),
        };
    }
    let unknown = Json::Object(AlertMetadataJsonObject::new(vec![
        ("z".into(), Json::Bool(true)),
        ("a".into(), Json::Number(2.0)),
    ]));
    let rule = Json::Object(AlertMetadataJsonObject::new(vec![
        ("id".into(), Json::String("rule-1".into())),
        ("unknown".into(), unknown),
        (
            "flags".into(),
            Json::Array(vec![Json::Bool(false), Json::Null]),
        ),
    ]));
    AdminUserSupportProfile {
        email: Some("matched@example.invalid".into()),
        leaderboard: AdminUserSupportLeaderboard {
            checkins: AdminUserSupportCheckins {
                terminal: 11.0,
                total: 20.0,
                vessel: 9.0,
            },
            opted_out: Some(true),
            profile: Some(AdminUserSupportLeaderboardProfile {
                automatic_checkins_enabled: true,
                display_name: "Fixture Rider".into(),
                notifications_enabled: false,
                opted_out: true,
                use_full_name: true,
                verbose_notifications_enabled: false,
            }),
            profile_exists: true,
            terminal_presence_count: 3.0,
        },
        settings: Some(AdminUserSupportSettings {
            alert_rules: Json::Array(vec![rule]),
            alert_subscriptions: Json::Object(AlertMetadataJsonObject::new(vec![(
                "7:3".into(),
                Json::Array(vec![Json::String("delays".into())]),
            )])),
            favorite_route_ids: vec!["7-3".into()],
            has_push_token: true,
            subscribed_terminal_ids: Json::Array(vec![Json::String("7".into())]),
            ticket_count: 2.0,
        }),
        subject: "auth0|selected".into(),
    }
}

/// Build the transport-neutral directory outcome already selected by the existing route.
fn directory_response(name: &str) -> AdminUsersListResponse {
    let (status, envelope) = match name {
        "directory" | "directory-head" => (
            200,
            AdminUsersListApiEnvelope::Route {
                wsf_status: STATUS,
                body: AdminUsersListResponseBody::Directory(Box::new(directory())),
            },
        ),
        "directory-invalid" => (
            400,
            AdminUsersListApiEnvelope::Route {
                wsf_status: STATUS,
                body: AdminUsersListResponseBody::Error(AdminUsersListErrorBody::InvalidPage),
            },
        ),
        "directory-failure" => (
            500,
            AdminUsersListApiEnvelope::ErrorHandler {
                body: AdminUsersListResponseBody::Error(AdminUsersListErrorBody::InternalError),
                wsf_status: STATUS,
            },
        ),
        _ => unreachable!(),
    };
    AdminUsersListResponse {
        envelope,
        metadata: AdminUsersListResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// Build the corresponding typed support route response.
fn support_response(name: &str) -> AdminUserSupportResponse {
    let (status, body) = match name {
        "support" | "support-empty" => (
            200,
            AdminUserSupportResponseBody::Profile(Box::new(support(name == "support-empty"))),
        ),
        "support-missing" => (
            404,
            AdminUserSupportResponseBody::Error(AdminUserSupportErrorBody::UserNotFound),
        ),
        _ => unreachable!(),
    };
    AdminUserSupportResponse {
        envelope: AdminUserSupportApiEnvelope::Route {
            wsf_status: STATUS,
            body,
        },
        metadata: AdminUserSupportResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// Render the exact bytes and finalized metadata for the actual Express comparison.
fn row(name: &str, response: &AdminUserReadWireResponse, method: HttpMethod) {
    let plan = response.plan_read(method, Freshness::default());
    let length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        _ => panic!("missing complete representation length"),
    };
    let mut bytes = String::new();
    // include only transmitted bytes, never the suppressed HEAD body
    for byte in plan.body.unwrap_or_default() {
        write!(&mut bytes, "{byte:02x}").unwrap();
    }
    println!(
        "{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{bytes}",
        plan.status,
        plan.etag.as_deref().unwrap_or("-"),
        response.cache_control,
        response.cdn_cache_control,
        response.surrogate_control,
        response.content_type,
        response.x_robots_tag.unwrap_or("-"),
    );
}

/// Compare the ordinary controller envelopes and nullable support fields in both profiles.
#[test]
fn emits_admin_user_read_wire() {
    println!("admin user wire begin");
    // verify both success shapes, optional fields, direct and shared errors, and implicit HEAD
    for name in [
        "directory",
        "directory-head",
        "directory-invalid",
        "directory-failure",
        "support",
        "support-empty",
        "support-missing",
    ] {
        // dispatch on this fixture's already-selected response family
        let response = if name.starts_with("directory") {
            encode_admin_user_directory(directory_response(name))
        } else {
            encode_admin_user_support(support_response(name))
        }
        .unwrap();
        // only the explicit directory HEAD fixture suppresses bytes
        let method = if name == "directory-head" {
            HttpMethod::Head
        } else {
            HttpMethod::Get
        };
        row(name, &response, method);
    }
    println!("admin user wire end");
}

use crate::api::admin_users_list::{AdminUsersListRequest, AdminUsersQueryValue};
use crate::http::{
    application_auth::{AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize},
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};
use std::{
    future::{Future, poll_fn, ready},
    pin::pin,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    task::{Context, Poll, Waker},
};

/// Supply only the ordinary verified fixture identity through the existing auth port.
struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Resolve the inert validator result for this test request.
    fn validate<'a>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'a>,
    ) -> impl Future<Output = Result<ValidatedJwt<'a>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|fixture-owner".into()),
            issued_at_seconds: Some(100.0),
            access_token: request.authorization,
        }))
    }

    /// The isolated fixture has no stored revocation.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Hold ordinary concurrent identity and directory reads under explicit fixture control.
struct PendingReads {
    identity_ready: AtomicBool,
    directory_ready: AtomicBool,
    identity_calls: AtomicUsize,
    directory_calls: AtomicUsize,
}

impl OwnerIdentityEffects for PendingReads {
    type Error = ();

    /// Freeze the owner verification cache clock for the fixture.
    fn now_ms(&self) -> u64 {
        1000
    }

    /// Model one in-flight successful owner identity observation shared by both reads.
    fn user_info<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<OwnerIdentity, ()>> + Send + 'a {
        self.identity_calls.fetch_add(1, SeqCst);
        poll_fn(move |_| {
            // retain the verification flight until released by the test
            if !self.identity_ready.load(SeqCst) {
                return Poll::Pending;
            }
            Poll::Ready(Ok(OwnerIdentity {
                email: Some("anstosa@gmail.com".into()),
                subject: "auth0|fixture-owner".into(),
            }))
        })
    }

    /// The normal user-info verification does not need the compatibility fallback.
    fn user_email<'a>(
        &'a self,
        _: &'a str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'a {
        ready(Err(()))
    }
}

impl AdminUsersListEffects for PendingReads {
    type ListError = ();

    /// Retain each legitimate authorized directory read until the fixture completes it.
    fn list_ferry_users<'a>(
        &'a self,
        request: AdminUsersListRequest<'a>,
    ) -> impl Future<Output = Result<AdminUserList, ()>> + Send + 'a {
        assert_eq!(request.page, 1.0);
        self.directory_calls.fetch_add(1, SeqCst);
        poll_fn(move |_| {
            // neither response may sample status until the selected read settles
            if self.directory_ready.load(SeqCst) {
                Poll::Ready(Ok(directory()))
            } else {
                Poll::Pending
            }
        })
    }
}

/// Ensure concurrent legitimate directory requests share owner verification and sample only at send.
#[test]
fn authorized_directory_reads_coalesce_verification_and_defer_status() {
    let mut proof = Proof;
    let mut proof_future = pin!(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer fixture"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/admin/users",
        },
        &mut proof,
    ));
    let mut context = Context::from_waker(Waker::noop());
    let Poll::Ready(Ok(AuthDecision::User(user))) = proof_future.as_mut().poll(&mut context) else {
        panic!("fixture must resolve its verified identity");
    };
    let effects = PendingReads {
        identity_ready: AtomicBool::new(false),
        directory_ready: AtomicBool::new(false),
        identity_calls: AtomicUsize::new(0),
        directory_calls: AtomicUsize::new(0),
    };
    let authorizer = OwnerAuthorizer::new();
    let query = AdminUsersListQuery {
        page: AdminUsersQueryValue::String("1".into()),
        query: AdminUsersQueryValue::Missing,
    };
    let samples = AtomicUsize::new(0);
    let status = || {
        samples.fetch_add(1, SeqCst);
        STATUS
    };
    let mut first = pin!(read_admin_user_directory_route(
        &authorizer,
        &user,
        &query,
        status,
        &effects
    ));
    let mut second = pin!(read_admin_user_directory_route(
        &authorizer,
        &user,
        &query,
        status,
        &effects
    ));
    assert!(first.as_mut().poll(&mut context).is_pending());
    assert!(second.as_mut().poll(&mut context).is_pending());
    assert_eq!(authorizer.pending_waiter_count(user.subject()), 1);
    assert_eq!(effects.identity_calls.load(SeqCst), 1);
    assert_eq!(effects.directory_calls.load(SeqCst), 0);
    effects.identity_ready.store(true, SeqCst);
    assert!(first.as_mut().poll(&mut context).is_pending());
    assert!(second.as_mut().poll(&mut context).is_pending());
    assert_eq!(authorizer.pending_waiter_count(user.subject()), 0);
    assert_eq!(effects.directory_calls.load(SeqCst), 2);
    assert_eq!(samples.load(SeqCst), 0);
    effects.directory_ready.store(true, SeqCst);
    let (Poll::Ready(Ok(a)), Poll::Ready(Ok(b))) = (
        first.as_mut().poll(&mut context),
        second.as_mut().poll(&mut context),
    ) else {
        panic!("released reads must settle");
    };
    assert_eq!(samples.load(SeqCst), 2);
    assert_eq!(a.representation(), b.representation());
}
