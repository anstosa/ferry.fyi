use std::{
    collections::VecDeque,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        ticket_lookup_ids::{TicketLookupUrl, TicketLookupUrlParser},
        ticket_lookup_service::{TicketCacheDiagnostic, TicketProviderFailure},
        ticket_read_route_wire::TicketReadMethod,
        tickets::Ticket,
    },
    http::{
        application_auth::{AuthMode, ValidatedJwt},
        freshness::Freshness,
    },
    persistence::{
        admin_ticket_settings_sql::{
            AdminTicketSettingsCreateBind, AdminTicketSettingsSqlTransport,
            AdminTicketSettingsUpdateBind, TICKET_LOOKUP_CONTROL_KEY, TicketLookupControlRow,
        },
        keyed_find_or_create::KeyedReadScope,
        user_ticket_cache_sql::{UserTicketBind, UserTicketCacheSqlTransport, UserTicketSqlRow},
    },
};

type Task = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// retain actual service tasks until the fixture polls them
#[derive(Clone, Default)]
struct ManualSpawner(Arc<Mutex<VecDeque<Task>>>);

impl TicketTaskSpawner for ManualSpawner {
    /// retain one owned service task
    fn spawn_ticket_task(&self, task: Task) {
        self.0.lock().expect("task queue").push_back(task);
    }
}

impl ManualSpawner {
    /// poll one retained service task outside the queue lock
    fn tick(&self) {
        let mut task = self
            .0
            .lock()
            .expect("task queue")
            .pop_front()
            .expect("retained ticket task");
        // pending owned work returns to the fixture scheduler
        if task
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
        {
            self.0.lock().expect("task queue").push_back(task);
        }
    }

    /// return the current retained task count
    fn len(&self) -> usize {
        self.0.lock().expect("task queue").len()
    }
}

/// retain safe service observations without any physical effect
#[derive(Default)]
struct LookupState {
    provider_calls: usize,
    delete_calls: usize,
    delete_failure: bool,
}

/// provide inert prepared ports to the actual lookup owner
#[derive(Clone, Default)]
struct LookupEffects(Arc<Mutex<LookupState>>);

impl TicketLookupUrlParser for LookupEffects {
    /// treat the synthetic fixture ID as a bare lookup key
    fn parse_ticket_lookup_url(&self, _input: &str) -> Option<TicketLookupUrl> {
        None
    }
}

impl TicketLookupEffects for LookupEffects {
    type CacheTransport = Self;
    type SettingsTransport = Self;

    /// return one fixed queued-start clock
    fn now_millis(&self) -> i64 {
        123_500
    }

    /// clone the inert account-cache port
    fn cache_transport(&self) -> Self::CacheTransport {
        self.clone()
    }

    /// clone the inert settings port
    fn settings_transport(&self) -> Self::SettingsTransport {
        self.clone()
    }

    /// return one ordinary synthetic provider ticket
    fn fetch_ticket(
        &self,
        lookup_id: &str,
        user_agent: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send {
        assert_eq!(lookup_id, "fixture-ticket");
        assert_eq!(user_agent, "FerryFYI/1.0");
        self.0.lock().expect("lookup state").provider_calls += 1;
        ready(Ok(Some(ticket())))
    }

    /// reject unreachable account-cache diagnostics
    fn cache_diagnostic(&self, _diagnostic: TicketCacheDiagnostic) {
        panic!("anonymous success cannot emit cache diagnostics");
    }
}

impl UserTicketCacheSqlTransport for LookupEffects {
    type Error = &'static str;

    /// return the same fixed source clock
    fn now_millis(&mut self) -> i64 {
        123_500
    }

    /// return no account row from the inert prepared read
    fn select<'a>(
        &'a mut self,
        _sql: &'static str,
        _binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        ready(Ok(None))
    }

    /// record an admitted scoped deletion without executing a database mutation
    fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        // the deletion fixture retains only the exact existing two bound values
        if sql == crate::persistence::user_ticket_cache_sql::USER_TICKET_DELETE_SQL {
            assert_eq!(binds[0], UserTicketBind::Text("auth0|fixture"));
            let mut state = self.0.lock().expect("lookup state");
            assert_eq!(
                binds[1],
                UserTicketBind::Text(if state.delete_failure {
                    "failed"
                } else {
                    "fixture-ticket"
                })
            );
            state.delete_calls += 1;
            return ready(if state.delete_failure {
                Err("private fixture failure")
            } else {
                Ok(())
            });
        }
        ready(Ok(()))
    }
}

impl AdminTicketSettingsSqlTransport for LookupEffects {
    type Error = &'static str;
    type Transaction = ();

    /// begin one inert settings read
    fn begin_control(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// return the installed minimal user-agent selection
    fn select_control<'a>(
        &'a mut self,
        _scope: KeyedReadScope<'a, ()>,
        _sql: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(key, TICKET_LOOKUP_CONTROL_KEY);
        ready(Ok(Some(TicketLookupControlRow {
            key: key.to_owned(),
            user_agent_profile: "identified-minimal".to_owned(),
        })))
    }

    /// reject unreachable singleton creation clocks
    fn sample_create_millis(&mut self) -> i64 {
        panic!("existing settings row cannot sample create time")
    }

    /// reject unreachable singleton creation
    fn insert_control<'a>(
        &'a mut self,
        _transaction: &'a mut (),
        _sql: &'static str,
        _key: &'static str,
        _bind: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err("unexpected settings insert"))
    }

    /// commit the inert settings read
    fn commit_control(
        &mut self,
        _transaction: (),
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }

    /// reject unreachable settings update clocks
    fn sample_update_millis(&mut self) -> i64 {
        panic!("lookup cannot sample settings update time")
    }

    /// reject unreachable settings mutation
    fn update_control(
        &mut self,
        _sql: &'static str,
        _key: &'static str,
        _bind: AdminTicketSettingsUpdateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err("unexpected settings update"))
    }
}

/// retain optional-auth and final-status call order
struct AuthEffectsFixture {
    events: Arc<Mutex<Vec<&'static str>>>,
    revoked: bool,
}

impl AuthEffects for AuthEffectsFixture {
    type Error = &'static str;

    /// validate only the explicit bearer fixture
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Optional);
        assert_eq!(input.authorization, Some("Bearer fixture"));
        self.events.lock().expect("auth events").push("validate");
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|fixture".to_owned()),
            issued_at_seconds: Some(12.0),
            access_token: Some("fixture-token"),
        }))
    }

    /// return the scripted application watermark result
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(issued_at_seconds, 12.0);
        self.events.lock().expect("auth events").push("revocation");
        ready(Ok(self.revoked))
    }
}

/// count final status samples in the shared event stream
struct StatusPort {
    calls: Arc<AtomicUsize>,
    events: Arc<Mutex<Vec<&'static str>>>,
}

impl TicketReadRouteStatusPort for StatusPort {
    /// sample the final WSF state
    fn wsf_status(&mut self) -> WsfStatus {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.events.lock().expect("status events").push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// construct one ordinary synthetic ticket
fn ticket() -> Ticket {
    Ticket {
        description: "fixture".to_owned(),
        expiration_date: None,
        id: "fixture-ticket".to_owned(),
        name: "Fixture ticket".to_owned(),
        plu: String::new(),
        price: "$0.00".to_owned(),
        status: "Valid".to_owned(),
        uses_remaining: 1.0,
        source_updated_at: None,
    }
}

/// build one transport-neutral optional-auth input
fn auth_input(authorization: Option<&str>) -> AuthInput<'_> {
    AuthInput {
        authorization,
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://fixture.invalid/api/tickets/fixture-ticket",
    }
}

/// poll one future once without a runtime
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let mut context = Context::from_waker(Waker::noop());
    future.poll(&mut context)
}

/// connect anonymous admission to retained service work before final status
#[test]
fn actual_lookup_service_finishes_before_final_status_and_wire() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let effects = LookupEffects::default();
    let spawner = ManualSpawner::default();
    let service = Arc::new(TicketLookupService::new(effects.clone(), spawner.clone()));
    let route = TicketReadRoute::new(service);
    let mut auth = AuthEffectsFixture {
        events: Arc::clone(&events),
        revoked: false,
    };
    let status_calls = Arc::new(AtomicUsize::new(0));
    let mut status = StatusPort {
        calls: Arc::clone(&status_calls),
        events: Arc::clone(&events),
    };
    let mut future = pin!(route.read("fixture-ticket", auth_input(None), &mut auth, &mut status,));

    assert!(poll_once(future.as_mut()).is_pending());
    assert_eq!(status_calls.load(Ordering::SeqCst), 0);
    assert_eq!(spawner.len(), 1);
    assert_eq!(effects.0.lock().expect("lookup state").provider_calls, 0);
    spawner.tick();
    let response = match poll_once(future.as_mut()) {
        Poll::Ready(Ok(response)) => response,
        Poll::Ready(Err(_)) => panic!("ordinary lookup route failed"),
        Poll::Pending => panic!("settled lookup route remained pending"),
    };
    assert_eq!(status_calls.load(Ordering::SeqCst), 1);
    assert_eq!(effects.0.lock().expect("lookup state").provider_calls, 1);
    assert_eq!(&*events.lock().expect("events"), &["status"]);
    assert_eq!(response.metadata().status, 200);
    assert!(
        std::str::from_utf8(response.representation())
            .expect("UTF-8 ticket wire")
            .ends_with("\"sourceUpdatedAt\":123.5}}")
    );
    assert!(
        response
            .plan_read(TicketReadMethod::Head, Freshness::default())
            .body
            .is_none()
    );
}

/// finalize revoked optional auth without entering the lookup service
#[test]
fn revoked_auth_samples_status_after_watermark_and_skips_lookup() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let effects = LookupEffects::default();
    let spawner = ManualSpawner::default();
    let service = Arc::new(TicketLookupService::new(effects.clone(), spawner.clone()));
    let route = TicketReadRoute::new(service);
    let mut auth = AuthEffectsFixture {
        events: Arc::clone(&events),
        revoked: true,
    };
    let status_calls = Arc::new(AtomicUsize::new(0));
    let mut status = StatusPort {
        calls: Arc::clone(&status_calls),
        events: Arc::clone(&events),
    };
    let mut future = pin!(route.read(
        "fixture-ticket",
        auth_input(Some("Bearer fixture")),
        &mut auth,
        &mut status,
    ));
    let response = match poll_once(future.as_mut()) {
        Poll::Ready(Ok(response)) => response,
        Poll::Ready(Err(_)) => panic!("revoked response failed"),
        Poll::Pending => panic!("inert auth remained pending"),
    };

    assert_eq!(status_calls.load(Ordering::SeqCst), 1);
    assert_eq!(spawner.len(), 0);
    assert_eq!(effects.0.lock().expect("lookup state").provider_calls, 0);
    assert_eq!(
        &*events.lock().expect("events"),
        &["validate", "revocation", "status"]
    );
    assert_eq!(response.metadata().status, 401);
    assert_eq!(
        std::str::from_utf8(response.representation()).expect("UTF-8 ticket wire"),
        r#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"error":"unauthorized"}}"#
    );
}

/// Compare the actual held owner's deletion response against the socketless TS controller.
#[test]
fn emits_connected_delete_wire_observations() {
    use crate::http::buffered_response::ContentLengthPlan;
    use std::fmt::Write as _;
    // exercise only ordinary success, absent identity, and one inert scoped driver failure
    for name in ["delete", "delete-anonymous", "delete-failure"] {
        let events = Arc::new(Mutex::new(Vec::new()));
        let effects = LookupEffects::default();
        effects.0.lock().expect("lookup state").delete_failure = name == "delete-failure";
        let spawner = ManualSpawner::default();
        let service = Arc::new(TicketLookupService::new(effects.clone(), spawner.clone()));
        let route = TicketReadRoute::new(service);
        let mut auth = AuthEffectsFixture {
            events: Arc::clone(&events),
            revoked: false,
        };
        let status_calls = Arc::new(AtomicUsize::new(0));
        let mut status = StatusPort {
            calls: Arc::clone(&status_calls),
            events,
        };
        let mut input = auth_input((name != "delete-anonymous").then_some("Bearer fixture"));
        input.method = "DELETE";
        // the failure fixture selects the same existing scoped delete operation
        let id = if name == "delete-failure" {
            "failed"
        } else {
            "fixture-ticket"
        };
        let mut future = pin!(route.delete(id, input, &mut auth, &mut status));
        let Poll::Ready(Ok(response)) = poll_once(future.as_mut()) else {
            panic!("inert scoped deletion should settle");
        };
        let plan = response.plan_delete(Freshness::default());
        let length = match plan.content_length {
            ContentLengthPlan::Set(length) => length.to_string(),
            ContentLengthPlan::Remove => "-".into(),
            ContentLengthPlan::Preserve => panic!("unexpected preserved length"),
        };
        let mut bytes = String::new();
        // capture transmitted bytes rather than the body's parsed structure
        for byte in plan.body.unwrap_or_default() {
            write!(&mut bytes, "{byte:02x}").unwrap();
        }
        let state = effects.0.lock().expect("lookup state");
        assert_eq!(spawner.len(), 0);
        assert_eq!(state.provider_calls, 0);
        let metadata = &response.metadata;
        println!(
            "TICKET_DELETE_ROUTE\t{name}\t{}\t{length}\t{}\t{}\t{}\t{}\t{}\t{}\t{bytes}\t{}\t{}",
            plan.status,
            plan.etag.as_deref().unwrap_or("-"),
            metadata.cache_control,
            metadata.cdn_cache_control,
            metadata.surrogate_control,
            metadata.content_type.unwrap_or("-"),
            metadata.x_robots_tag.unwrap_or("-"),
            state.delete_calls,
            status_calls.load(Ordering::SeqCst),
        );
    }
}
