use super::*;
use crate::{
    api::admin_content_policy::{
        AdminContentMutationFailure, AdminContentObject, AdminContentPolicyErrorBody, CrawlerAccess,
    },
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        buffered_response::ContentLengthPlan,
    },
};
use core::future::Future;
use std::{
    future::ready,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "auth0|owner";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("admin content fixture remained pending"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one verified owner identity.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: request.authorization,
        }))
    }

    /// keep the fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// authorize through the real application identity constructor.
fn owner_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("owner-token"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "PUT",
        request_url: "https://fixture.invalid/api/admin/content/settings",
    };
    match settle(authorize(AuthMode::Required, input, &mut AuthFixture)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture was not authorized")
        }
    }
}

/// build one exact owner-visible announcement.
fn announcement() -> AdminAnnouncement {
    AdminAnnouncement {
        body: "Body".into(),
        id: "00000000-0000-4000-8000-000000000001".into(),
        published: false,
        title: "Notice".into(),
    }
}

/// build one exact normalized crawler policy.
fn crawler_policy() -> CrawlerPolicy {
    CrawlerPolicy {
        ai_crawlers: CrawlerAccess::Disallow,
        disallow_paths: vec!["/account".into(), "/admin".into()],
    }
}

/// build one exact maintenance banner.
fn maintenance() -> MaintenanceBanner {
    MaintenanceBanner {
        enabled: true,
        message: "Brief notice".into(),
    }
}

/// build one complete combined settings response.
fn settings() -> SiteSettings {
    SiteSettings {
        crawler_policy: crawler_policy(),
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: false,
        maintenance: maintenance(),
    }
}

/// build the complete owner content response in source order.
fn content() -> AdminContent {
    AdminContent {
        announcements: vec![announcement()],
        crawler_policy: crawler_policy(),
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: false,
        maintenance: maintenance(),
    }
}

/// bind exact private metadata to one selected envelope.
fn response(
    status: u16,
    envelope: AdminContentPolicyApiEnvelope,
) -> AdminContentPolicyHttpResponse {
    AdminContentPolicyHttpResponse {
        envelope,
        metadata: AdminContentPolicyResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// select the exact source-shaped response for one differential row.
fn fixture_response(name: &str) -> AdminContentPolicyHttpResponse {
    let (status, body, shared_error) = match name {
        "get" | "head" => (
            200,
            AdminContentPolicyResponseBody::Content(content()),
            false,
        ),
        "announcement-create" => (
            201,
            AdminContentPolicyResponseBody::Announcement(announcement()),
            false,
        ),
        "announcement-update" => (
            200,
            AdminContentPolicyResponseBody::Announcement(announcement()),
            false,
        ),
        "maintenance" => (
            200,
            AdminContentPolicyResponseBody::Maintenance(maintenance()),
            false,
        ),
        "settings" => (
            200,
            AdminContentPolicyResponseBody::SiteSettings(settings()),
            false,
        ),
        "crawler" => (
            200,
            AdminContentPolicyResponseBody::CrawlerPolicy(crawler_policy()),
            false,
        ),
        "leaderboard" => (
            200,
            AdminContentPolicyResponseBody::LeaderboardDiscovery(LeaderboardDiscovery {
                indexing_enabled: false,
                sharing_enabled: true,
            }),
            false,
        ),
        "invalid" => (
            400,
            AdminContentPolicyResponseBody::Error(
                AdminContentPolicyErrorBody::InvalidTypedConfirmation,
            ),
            false,
        ),
        "failure" => (
            500,
            AdminContentPolicyResponseBody::Error(AdminContentPolicyErrorBody::InternalError),
            true,
        ),
        _ => panic!("unknown admin content fixture"),
    };
    // preserve shared-handler body-first ordering only for uncaught failures
    let envelope = if shared_error {
        AdminContentPolicyApiEnvelope::ErrorHandler {
            body,
            wsf_status: STATUS,
        }
    } else {
        AdminContentPolicyApiEnvelope::Route {
            body,
            wsf_status: STATUS,
        }
    };
    response(status, envelope)
}

/// hex-encode exact response bytes without an external dependency.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // preserve every response byte in transmission order.
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// project one buffered response into the differential protocol.
fn row(name: &str, method: &str, response: &AdminContentWireResponse) -> String {
    let plan = response.plan(method, Freshness::default());
    let content_length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => "-".into(),
    };
    [
        name.into(),
        plan.status.to_string(),
        response.metadata.cache_control.into(),
        response.metadata.cdn_cache_control.into(),
        response.metadata.surrogate_control.into(),
        response.metadata.content_type.into(),
        response.metadata.x_robots_tag.unwrap_or("-").into(),
        content_length,
        plan.etag.as_deref().unwrap_or("-").into(),
        plan.body.map_or_else(String::new, hex),
    ]
    .join("\t")
}

#[test]
fn actual_controller_rows_preserve_bytes_order_and_metadata() {
    println!("admin content route oracle begin");
    // emit each controller state in stable source order.
    for (name, method) in [
        ("get", "GET"),
        ("head", "HEAD"),
        ("announcement-create", "POST"),
        ("announcement-update", "PUT"),
        ("maintenance", "PUT"),
        ("settings", "PUT"),
        ("crawler", "PUT"),
        ("leaderboard", "PUT"),
        ("invalid", "PUT"),
        ("failure", "GET"),
    ] {
        let wire = encode_admin_content_response(fixture_response(name)).unwrap();
        println!("{}", row(name, method, &wire));
    }
    println!("admin content route oracle end");
}

struct FixtureEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for FixtureEffects {
    type Error = ();

    /// use one stable positive-cache clock.
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// resolve the token-bound owner identity before any mutation.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: SUBJECT.into(),
        }))
    }

    /// reject the unused compatibility lookup.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for FixtureEffects {
    /// compare the accepted phrase without an early byte return.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation");
        let mut difference = 0_u8;
        // retain fixed work for every accepted byte.
        for (left, right) in provided.iter().zip(expected) {
            difference |= left ^ right;
        }
        difference == 0
    }
}

impl AdminContentPolicyEffects for FixtureEffects {
    type ReadError = ();

    /// return complete inert content after owner authorization.
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("read");
        ready(Ok(content()))
    }

    /// return one inert created announcement.
    fn create_announcement(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send {
        ready(Ok(announcement()))
    }

    /// return one inert updated announcement.
    fn save_announcement<'effect>(
        &'effect self,
        _id: &'effect str,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect
    {
        ready(Ok(announcement()))
    }

    /// return one inert maintenance update.
    fn set_maintenance(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send {
        ready(Ok(maintenance()))
    }

    /// record and return one inert combined settings update.
    fn save_site_settings(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send {
        self.trace.lock().unwrap().push("mutation");
        ready(Ok(settings()))
    }

    /// return one inert crawler update.
    fn set_crawler_policy(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send {
        ready(Ok(crawler_policy()))
    }

    /// return one inert discovery update.
    fn set_leaderboard_discovery(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send
    {
        ready(Ok(LeaderboardDiscovery {
            indexing_enabled: false,
            sharing_enabled: true,
        }))
    }
}

/// build one exact accepted site-settings confirmation body.
fn confirmed_settings() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String("save-site-settings".into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String("CONFIRM save-site-settings site:settings".into()),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String("site:settings".into()),
        ),
        (
            "leaderboardIndexingEnabled".into(),
            AdminConfirmationJsonValue::Bool(true),
        ),
    ])
}

#[test]
fn route_composition_keeps_owner_confirmation_mutation_and_status_order() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = FixtureEffects {
        trace: Arc::clone(&trace),
    };
    let response = settle(update_admin_site_settings_route(
        &OwnerAuthorizer::new(),
        &owner_user(),
        confirmed_settings(),
        &effects,
        || {
            trace.lock().unwrap().push("status");
            STATUS
        },
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        *trace.lock().unwrap(),
        ["owner", "confirmation", "mutation", "status"]
    );
}

#[test]
fn head_suppresses_only_transmission_bytes() {
    let wire = encode_admin_content_response(fixture_response("get")).unwrap();
    let get = wire.plan("GET", Freshness::default());
    let head = wire.plan("HEAD", Freshness::default());
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);
}
