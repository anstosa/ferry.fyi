use super::*;
use crate::{
    api::{
        ticket_lookup_service::{TicketLookupService, TicketTaskSpawner},
        tickets::{PublicTicketLookupRequest, TicketLookupOutcome},
    },
    jobs::wsf_ticket_provider::{
        WsfTicketFixtureResponse, WsfTicketRequest, WsfTicketRequestKind, WsfTicketResponse,
        WsfTicketSpan, WsfTicketTransportError,
    },
    persistence::{
        admin_ticket_settings_sql::{
            AdminTicketSettingsCreateBind, AdminTicketSettingsUpdateBind,
            TICKET_LOOKUP_CONTROL_KEY, TicketLookupControlRow,
        },
        keyed_find_or_create::KeyedReadScope,
        user_ticket_cache_sql::{UserTicketBind, UserTicketSqlRow},
    },
};
use std::{
    collections::VecDeque,
    pin::{Pin, pin},
    sync::Arc,
    task::{Context, Poll, Waker},
};

#[derive(Clone, Copy)]
struct Repositories;
impl TicketLookupUrlParser for Repositories {
    /// the inert fixture uses bare lookup IDs only
    fn parse_ticket_lookup_url(&self, _: &str) -> Option<TicketLookupUrl> {
        None
    }
}

impl WsfTicketTransport for Fixtures {
    /// adapt scripted values to the actual transport boundary
    fn request(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketResponse, WsfTicketTransportError> {
        self.respond(request)
            .map_err(|_| WsfTicketTransportError::RequestFailed)
    }
}

/// defer fixture work until the returned future is polled
struct DeferredExecutor;

impl TicketLookupBlockingExecutor for DeferredExecutor {
    /// exercise ownership handoff only without creating a worker or provider process
    async fn execute<F>(&self, task: F) -> Result<Option<Ticket>, TicketProviderFailure>
    where
        F: FnOnce() -> Result<Option<Ticket>, TicketProviderFailure> + Send + 'static,
    {
        task()
    }
}

/// prove that creating the transport receipt never runs the blocking source directly
#[test]
fn transport_adapter_defers_work_and_reuses_the_same_session() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let projected = Arc::new(Mutex::new(Vec::new()));
    let effects = WsfTicketTransportLookupEffects::new(
        Repositories,
        Fixtures {
            requests: requests.clone(),
            responses: VecDeque::from([
                WsfTicketResponse {
                    status: 200,
                    headers: "set-cookie: session=fixture; Path=/\n".into(),
                    body: "landing".into(),
                },
                WsfTicketResponse {
                    status: 200,
                    headers: String::new(),
                    body: "fixture-ticket".into(),
                },
                WsfTicketResponse {
                    status: 200,
                    headers: String::new(),
                    body: "<title>Just a moment</title>".into(),
                },
            ]),
        },
        Projection {
            calls: projected.clone(),
        },
        DeferredExecutor,
    );
    let user_agent = String::from("FerryFYI/1.0");
    let first = effects.fetch_ticket("fixture-a", &user_agent);
    assert!(requests.lock().unwrap().is_empty());
    let mut first = pin!(first);
    let Poll::Ready(Ok(Some(ticket))) =
        first.as_mut().poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("deferred ticket result");
    };
    assert_eq!(ticket.id, "fixture-a");
    let mut second = pin!(effects.fetch_ticket("fixture-b", "FerryFYI/1.0"));
    assert_eq!(requests.lock().unwrap().len(), 2);
    let Poll::Ready(Err(TicketProviderFailure::Unavailable { message, status })) = second
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("terminal challenge refusal");
    };
    assert!(message.contains("anti-bot challenge"));
    assert_eq!(status, Some(200.0));
    assert_eq!(
        *requests.lock().unwrap(),
        [
            WsfTicketRequestKind::Landing,
            WsfTicketRequestKind::Ticket,
            WsfTicketRequestKind::Ticket
        ]
    );
    assert_eq!(*projected.lock().unwrap(), ["fixture-ticket"]);
}
impl TicketLookupRepositoryEffects for Repositories {
    type CacheTransport = Self;
    type SettingsTransport = Self;
    /// retain the source clock for the actual service cache
    fn now_millis(&self) -> i64 {
        123_500
    }
    /// return an inert account scope which must not be used by anonymous requests
    fn cache_transport(&self) -> Self {
        *self
    }
    /// return the held singleton settings authority
    fn settings_transport(&self) -> Self {
        *self
    }
    /// anonymous fixture never emits a private cache diagnostic
    fn cache_diagnostic(&self, _: TicketCacheDiagnostic) {
        panic!("unexpected account cache diagnostic")
    }
}
impl UserTicketCacheSqlTransport for Repositories {
    type Error = ();
    /// account fixture path is not opened
    fn now_millis(&mut self) -> i64 {
        123_500
    }
    /// reject unexpected account cache reads
    fn select<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }
    /// reject unexpected account cache writes
    fn execute<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        ready(Err(()))
    }
}
impl AdminTicketSettingsSqlTransport for Repositories {
    type Error = ();
    type Transaction = ();
    /// begin the exact inert settings transaction
    fn begin_control(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
    /// retain the existing minimal user-agent policy
    fn select_control<'a>(
        &'a mut self,
        _: KeyedReadScope<'a, ()>,
        _: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        assert_eq!(key, TICKET_LOOKUP_CONTROL_KEY);
        ready(Ok(Some(TicketLookupControlRow {
            key: key.into(),
            user_agent_profile: "identified-minimal".into(),
        })))
    }
    /// creation is unreachable for the existing settings row
    fn sample_create_millis(&mut self) -> i64 {
        panic!("unexpected settings creation")
    }
    /// refuse unexpected singleton inserts
    fn insert_control<'a>(
        &'a mut self,
        _: &'a mut (),
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }
    /// settle the source settings transaction
    fn commit_control(&mut self, _: ()) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Ok(()))
    }
    /// mutation is unreachable during lookup
    fn sample_update_millis(&mut self) -> i64 {
        panic!("unexpected settings update")
    }
    /// reject any mutation from the direct lookup path
    fn update_control(
        &mut self,
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsUpdateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }
}

struct Fixtures {
    responses: VecDeque<WsfTicketFixtureResponse>,
    requests: Arc<Mutex<Vec<WsfTicketRequestKind>>>,
}
impl WsfTicketFixtureSource for Fixtures {
    type Error = ();
    /// return inert fixture values and record only request classes
    fn respond(
        &mut self,
        request: WsfTicketRequest,
    ) -> Result<WsfTicketFixtureResponse, Self::Error> {
        self.requests.lock().unwrap().push(request.kind());
        assert_eq!(request.user_agent(), "FerryFYI/1.0");
        self.responses.pop_front().ok_or(())
    }
}
struct Projection {
    calls: Arc<Mutex<Vec<String>>>,
}
impl WsfTicketProjection for Projection {
    type Error = ();
    /// project the single inert successful fixture and reject challenge projection
    fn ticket_lookup_spans(
        &mut self,
        html: &str,
    ) -> Result<Option<Vec<WsfTicketSpan>>, Self::Error> {
        self.calls.lock().unwrap().push(html.into());
        assert_eq!(html, "fixture-ticket");
        Ok(Some(
            [
                ("Description", "Fixture ticket"),
                ("ExpirationDate", "July 30, 2026"),
                ("VisualId", "fixture-a"),
                ("ItemName", "Fixture pass"),
                ("Plu", "FIXTURE"),
                ("Price", "$1"),
                ("Status", "Valid"),
                ("TotalRemainingUses", "10"),
            ]
            .into_iter()
            .map(|(field, text)| WsfTicketSpan {
                data_text: Some(field.into()),
                text_content: text.into(),
            })
            .collect(),
        ))
    }
    /// return the held exact date fixture projection
    fn expiration_millis(&mut self, _: &str) -> Result<f64, Self::Error> {
        Ok(1_806_038_400_000.0)
    }
}

type Task = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
#[derive(Clone, Default)]
struct Spawner(Arc<Mutex<VecDeque<Task>>>);
impl TicketTaskSpawner for Spawner {
    /// retain the actual lookup service's owned task
    fn spawn_ticket_task(&self, task: Task) {
        self.0.lock().unwrap().push_back(task);
    }
}
impl Spawner {
    /// settle a single retained service task without a physical executor
    fn tick(&self) {
        let mut task = self.0.lock().unwrap().pop_front().expect("retained task");
        assert!(
            task.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_ready()
        );
    }
}

/// traverse the actual service, cache, settings and source provider without live effects
#[test]
fn actual_service_uses_one_fixture_session_and_refuses_challenge_terminally() {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let projected = Arc::new(Mutex::new(Vec::new()));
    let fixtures = Fixtures {
        requests: requests.clone(),
        responses: VecDeque::from([
            WsfTicketFixtureResponse {
                status: 200,
                headers: "set-cookie: session=fixture; Path=/\n".into(),
                body: "landing".into(),
            },
            WsfTicketFixtureResponse {
                status: 200,
                headers: String::new(),
                body: "fixture-ticket".into(),
            },
            WsfTicketFixtureResponse {
                status: 200,
                headers: String::new(),
                body: "<title>Just a moment</title>".into(),
            },
        ]),
    };
    let spawner = Spawner::default();
    let service = Arc::new(TicketLookupService::new(
        WsfTicketFixtureLookupEffects::new(
            Repositories,
            fixtures,
            Projection {
                calls: projected.clone(),
            },
        ),
        spawner.clone(),
    ));
    let lookup = |id: &str| PublicTicketLookupRequest {
        subject: None,
        ticket_id: id.into(),
    };
    let first = service.start(lookup("fixture-a"));
    spawner.tick();
    let mut first = pin!(first);
    let Poll::Ready(TicketLookupOutcome::Completed {
        ticket: Some(ticket),
        ..
    }) = first.as_mut().poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("successful actual source fixture")
    };
    assert_eq!(ticket.id, "fixture-a");
    let second = service.start(lookup("fixture-b"));
    spawner.tick();
    let mut second = pin!(second);
    let Poll::Ready(TicketLookupOutcome::Unavailable { message, status }) = second
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("terminal challenge refusal")
    };
    assert_eq!(status, Some(200.0));
    assert!(message.contains("anti-bot challenge"));
    assert_eq!(
        *requests.lock().unwrap(),
        [
            WsfTicketRequestKind::Landing,
            WsfTicketRequestKind::Ticket,
            WsfTicketRequestKind::Ticket
        ]
    );
    assert_eq!(*projected.lock().unwrap(), ["fixture-ticket"]);
}
