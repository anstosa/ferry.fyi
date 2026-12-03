use std::{
    future::{Future, ready},
    marker::PhantomData,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_content_policy::{
            AdminAnnouncement, AdminContent, AdminContentMutationFailure, AdminContentObject,
            CrawlerAccess, CrawlerPolicy, LeaderboardDiscovery, MaintenanceBanner, SiteSettings,
        },
        admin_notification_policy::{
            AdminNotificationPreview, AdminNotificationPreviewInput, NotificationChannelDashboard,
            NotificationChannels, NotificationDashboard, NotificationPolicy,
            NotificationQueueState,
        },
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const SUBJECT: &str = "test-owner-content-notifications";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected content-notification terminal codec")
    }

    /// Reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected content-notification terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because every fixture request is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected content-notification terminal parser")
    }
}

/// Run actual bodyless parsing and ordinary policy admission without transport effects.
fn parsed(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("content-notification read did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("content-notification parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.49").unwrap(),
                now_ms: 1_000,
                partition_digest: [4, 9, 4, 9, 4, 9],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// Poll one deliberately ready application graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every held in-memory effect settles during the first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert content-notification terminal fixture remained pending"),
    }
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// Return one already-validated synthetic owner identity through required auth.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(100.0),
            access_token: input.authorization,
        }))
    }

    /// Keep the synthetic identity above the inert revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 100.0);
        ready(Ok(false))
    }
}

/// Obtain the opaque owner identity only through the existing required-auth boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("Bearer inert-content-notifications"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://ferry.fyi/api/admin/content",
    };
    // accept only the existing required-auth success variant
    match settle(authorize(AuthMode::Required, input, &mut RequiredAuth)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not produce an authorized owner")
        }
    }
}

struct Content;
struct Notifications;

struct Effects<K> {
    trace: Arc<Mutex<Vec<&'static str>>>,
    marker: PhantomData<K>,
}

impl<K> Effects<K> {
    /// Build one isolated typed read fixture over a shared trace.
    fn new(trace: &Arc<Mutex<Vec<&'static str>>>) -> Self {
        Self {
            trace: Arc::clone(trace),
            marker: PhantomData,
        }
    }
}

impl<K> OwnerIdentityEffects for Effects<K> {
    type Error = ();

    /// Freeze the owner cache clock for deterministic authorization.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the existing configured owner through the identity effect boundary.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "Bearer inert-content-notifications");
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: SUBJECT.into(),
        }))
    }

    /// Keep compatibility lookup unreachable after authoritative identity success.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        std::future::poll_fn(|_| panic!("authoritative identity reached compatibility lookup"))
    }
}

impl<K> AdminConfirmationComparison for Effects<K> {
    /// Reject confirmation use because this terminal executes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("read terminal reached confirmation comparison")
    }
}

impl AdminContentPolicyEffects for Effects<Content> {
    type ReadError = ();

    /// Return one inert complete owner content projection.
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("content");
        ready(Ok(AdminContent {
            announcements: Vec::new(),
            crawler_policy: CrawlerPolicy {
                ai_crawlers: CrawlerAccess::Allow,
                disallow_paths: Vec::new(),
            },
            leaderboard_indexing_enabled: true,
            leaderboard_sharing_enabled: true,
            maintenance: MaintenanceBanner {
                enabled: false,
                message: String::new(),
            },
        }))
    }

    /// Keep announcement creation unreachable from this read-only terminal.
    fn create_announcement(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep announcement updates unreachable from this read-only terminal.
    fn save_announcement<'effect>(
        &'effect self,
        _: &'effect str,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect
    {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep maintenance mutation unreachable from this read-only terminal.
    fn set_maintenance(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep site settings mutation unreachable from this read-only terminal.
    fn save_site_settings(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep crawler mutation unreachable from this read-only terminal.
    fn set_crawler_policy(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// Keep leaderboard discovery mutation unreachable from this read-only terminal.
    fn set_leaderboard_discovery(
        &self,
        _: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send
    {
        ready(Err(AdminContentMutationFailure::NonError))
    }
}

impl AdminNotificationPolicyEffects for Effects<Notifications> {
    type ServiceError = ();

    /// Return one bounded aggregate dashboard without message or recipient data.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("notifications");
        let channel = NotificationChannelDashboard {
            in_flight: 0.0,
            queue_state: NotificationQueueState::NotQueued,
            queued: 0.0,
            request_result: None,
        };
        ready(Ok(NotificationDashboard {
            channels: NotificationChannels { push: channel },
            in_flight: 0.0,
            policy: NotificationPolicy { paused: false },
            queue_state: NotificationQueueState::NotQueued,
            queued: 0.0,
            request_result: None,
        }))
    }

    /// Keep policy mutation unreachable from this read-only terminal.
    fn set_notifications_paused(
        &self,
        _: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// Keep preview effects unreachable from this dashboard-only terminal.
    fn preview_notification(
        &self,
        _: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

#[derive(Default)]
struct Sink {
    statuses: Vec<u16>,
    set: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// Retain final status selection without physical transmission.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.statuses.push(status);
        Ok(())
    }

    /// Retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// Accept typed append-header ownership without formatting a header.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept existing header removal without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Return one stable final WSF status for each selected read owner.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Execute one terminal fixture with separate content and notification effect identities.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    trace: &Arc<Mutex<Vec<&'static str>>>,
    sink: &mut Sink,
) -> Result<Option<OrdinaryParsedDispatch<'static, ()>>, OrdinaryTerminalError<()>> {
    let user = authorized_user();
    let authorizer = OwnerAuthorizer::new();
    let content = Effects::<Content>::new(trace);
    let notifications = Effects::<Notifications>::new(trace);
    settle(execute_ordinary_admin_content_notification_read_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminContentNotificationReadTerminalPorts {
            authorizer: &authorizer,
            user: &user,
            content_effects: &content,
            notification_effects: &notifications,
            status: &mut || status(),
        },
        Freshness::default(),
        sink,
    ))
}

/// Content GET selects only the existing owner content read and finalized writer.
#[test]
fn content_read_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Sink::default();
    let remaining = execute(parsed("GET", "/api/admin/content"), &trace, &mut sink).unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["owner", "content"]);
    assert_eq!(sink.statuses, [200]);
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
    assert_eq!(sink.bodies.len(), 1);
}

/// Notification GET selects only the aggregate dashboard owner and finalized writer.
#[test]
fn notification_dashboard_executes_exact_owner_and_writes() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut sink = Sink::default();
    let remaining = execute(parsed("GET", "/api/admin/notifications"), &trace, &mut sink).unwrap();

    assert!(remaining.is_none());
    assert_eq!(*trace.lock().unwrap(), ["owner", "notifications"]);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Mutations, unrelated business reads, and held preflight retain their original owners.
#[test]
fn unselected_and_preflight_dispatches_remain_intact() {
    // exercise decoder-owned mutation, unrelated read, and parser-held preflight boundaries
    for (method, target) in [
        ("PUT", "/api/admin/content/settings"),
        ("GET", "/api/admin/leaderboards"),
        ("OPTIONS", "/api/admin/notifications"),
    ] {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let mut sink = Sink::default();
        let remaining = execute(parsed(method, target), &trace, &mut sink)
            .unwrap()
            .expect("unselected content-notification dispatch disappeared");

        // the original admitted or preflight parser variant remains distinguishable
        match remaining {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert_eq!(request.ingress().request().target, target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => assert_eq!(method, "OPTIONS"),
            OrdinaryParsedDispatch::Terminal { .. }
            | OrdinaryParsedDispatch::InconsistentSelection(_) => {
                panic!("unselected content-notification dispatch changed ownership")
            }
        }
        assert!(trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}
