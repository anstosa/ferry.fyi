use std::{
    convert::Infallible,
    future::{Future, ready},
    pin::{Pin, pin},
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        ticket_lookup_ids::{TicketLookupUrl, TicketLookupUrlParser},
        ticket_lookup_service::{
            TicketCacheDiagnostic, TicketLookupService, TicketProviderFailure,
        },
        tickets::Ticket,
    },
    contract::WsfStatus,
    http::{
        application_auth::{AuthMode, ValidatedJwt},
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
    persistence::{
        admin_ticket_settings_sql::{
            AdminTicketSettingsCreateBind, AdminTicketSettingsSqlTransport,
            AdminTicketSettingsUpdateBind, TicketLookupControlRow,
        },
        keyed_find_or_create::KeyedReadScope,
        user_ticket_cache_sql::{UserTicketBind, UserTicketCacheSqlTransport, UserTicketSqlRow},
    },
};

const SUBJECT: &str = "auth0|ticket-terminal";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec input because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("ticket terminal unexpectedly decoded a body")
    }

    /// reject codec completion because identity bodies never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("ticket terminal unexpectedly completed a codec")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject common JSON parsing because ticket reads are bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("ticket terminal unexpectedly parsed JSON")
    }
}

/// admit one bodyless ordinary request through the actual shared policy owners.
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("identity body requested a codec") },
    ) else {
        panic!("ticket fixture body did not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("ticket fixture parser did not preserve bodyless input"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.203").unwrap(),
                now_ms: 2_203,
                partition_digest: [2, 0, 3, 2, 0, 3],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ticket fixture admission sampled overload status"),
        )
        .unwrap()
}

/// poll an inert future without installing a runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // ticket rejection settles within bounded internal authentication steps
    for _ in 0..16 {
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("ticket terminal fixture remained pending")
}

#[derive(Default)]
struct Sink {
    bodies: Vec<Option<Vec<u8>>>,
    statuses: Vec<u16>,
}

impl BufferedResponseSink for Sink {
    type Error = ();

    /// retain the selected response status.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        self.statuses.push(status);
        Ok(())
    }

    /// accept typed set-header ownership without a physical response.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept typed append-header ownership without a physical response.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept the route-owned Vary token without formatting it.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept typed removal ownership without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy only controlled fixture bytes for response assertions.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct NeverTicketEffects;

impl TicketLookupUrlParser for NeverTicketEffects {
    /// reject lookup parsing because revoked auth stops first.
    fn parse_ticket_lookup_url(&self, _: &str) -> Option<TicketLookupUrl> {
        panic!("revoked ticket attempted lookup parsing")
    }
}

impl TicketLookupEffects for NeverTicketEffects {
    type CacheTransport = Self;
    type SettingsTransport = Self;

    /// reject clocks because revoked auth cannot enter the lookup service.
    fn now_millis(&self) -> i64 {
        panic!("revoked ticket sampled lookup time")
    }

    /// reject cache construction because no lookup is admitted.
    fn cache_transport(&self) -> Self::CacheTransport {
        panic!("revoked ticket constructed cache transport")
    }

    /// reject settings construction because no lookup is admitted.
    fn settings_transport(&self) -> Self::SettingsTransport {
        panic!("revoked ticket constructed settings transport")
    }

    /// return an inert value that remains unreachable after revoked auth.
    fn fetch_ticket(
        &self,
        _: &str,
        _: &str,
    ) -> impl Future<Output = Result<Option<Ticket>, TicketProviderFailure>> + Send {
        ready(Err(TicketProviderFailure::Other))
    }

    /// reject diagnostics because no cache boundary is reached.
    fn cache_diagnostic(&self, _: TicketCacheDiagnostic) {
        panic!("revoked ticket emitted a cache diagnostic")
    }
}

impl UserTicketCacheSqlTransport for NeverTicketEffects {
    type Error = ();

    /// reject cache clocks because the transport is unreachable.
    fn now_millis(&mut self) -> i64 {
        panic!("revoked ticket sampled cache time")
    }

    /// return an inert failure from the unreachable cache reader.
    fn select<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<Option<UserTicketSqlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// return an inert failure from the unreachable cache writer.
    fn execute<'a>(
        &'a mut self,
        _: &'static str,
        _: &'a [UserTicketBind<'a>],
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a {
        ready(Err(()))
    }
}

impl AdminTicketSettingsSqlTransport for NeverTicketEffects {
    type Error = ();
    type Transaction = ();

    /// return an inert failure from the unreachable settings transaction.
    fn begin_control(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// return an inert failure from the unreachable settings reader.
    fn select_control<'a>(
        &'a mut self,
        _: KeyedReadScope<'a, ()>,
        _: &'static str,
        _: &'static str,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// reject singleton creation clocks because no transaction is admitted.
    fn sample_create_millis(&mut self) -> i64 {
        panic!("revoked ticket sampled settings creation time")
    }

    /// return an inert failure from the unreachable singleton creation.
    fn insert_control<'a>(
        &'a mut self,
        _: &'a mut (),
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsCreateBind,
    ) -> impl Future<Output = Result<Option<TicketLookupControlRow>, Self::Error>> + Send + 'a {
        ready(Err(()))
    }

    /// return an inert failure from the unreachable singleton commit.
    fn commit_control(&mut self, _: ()) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }

    /// reject update clocks because ticket reads do not mutate settings.
    fn sample_update_millis(&mut self) -> i64 {
        panic!("revoked ticket sampled settings update time")
    }

    /// return an inert failure from the unreachable settings update.
    fn update_control(
        &mut self,
        _: &'static str,
        _: &'static str,
        _: AdminTicketSettingsUpdateBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }
}

#[derive(Clone, Copy)]
struct NeverSpawner;

impl TicketTaskSpawner for NeverSpawner {
    /// reject task custody because revoked auth cannot start lookup work.
    fn spawn_ticket_task(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("revoked ticket spawned lookup work")
    }
}

struct RevokedAuth {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl AuthEffects for RevokedAuth {
    type Error = ();

    /// validate only the existing optional bearer path.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Optional);
        assert_eq!(input.authorization, Some("Bearer revoked"));
        self.trace.lock().unwrap().push("validate");
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.to_owned()),
            issued_at_seconds: Some(456.0),
            access_token: input.authorization,
        }))
    }

    /// preserve the existing revocation guard before lookup work.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 456.0);
        self.trace.lock().unwrap().push("revocation");
        ready(Ok(true))
    }
}

struct TicketStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl TicketReadRouteStatusPort for TicketStatus {
    /// append the exact final status sample after authentication settles.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status");
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// build the existing process-wide ticket owner without physical effects.
fn ticket_route() -> TicketReadRoute<NeverTicketEffects, NeverSpawner> {
    TicketReadRoute::new(Arc::new(TicketLookupService::new(
        NeverTicketEffects,
        NeverSpawner,
    )))
}

/// exact selection opens the request-local optional-auth factory and writes once.
#[test]
fn selected_ticket_read_writes_existing_private_response() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let route = ticket_route();
    let mut auth = RevokedAuth {
        trace: Arc::clone(&trace),
    };
    let mut status = TicketStatus {
        trace: Arc::clone(&trace),
    };
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_ticket_read_terminal(
        parsed("GET", "/api/tickets/fixture-ticket"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            Ok::<_, Infallible>(OrdinaryTicketReadTerminalPorts {
                route: &route,
                auth_input: AuthInput {
                    authorization: Some("Bearer revoked"),
                    dpop_proof: None,
                    query_access_token: None,
                    body_access_token: None,
                    form_encoded: false,
                    method: "GET",
                    request_url: "https://ferry.fyi/api/tickets/fixture-ticket",
                },
                auth: &mut auth,
                status: &mut status,
            })
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        outcome,
        OrdinaryTicketReadTerminalOutcome::Completed
    ));
    assert_eq!(
        &*trace.lock().unwrap(),
        &["validate", "revocation", "status"]
    );
    assert_eq!(sink.statuses, [401]);
    assert!(sink.bodies[0].as_ref().is_some_and(|body| {
        std::str::from_utf8(body)
            .unwrap()
            .contains("\"error\":\"unauthorized\"")
    }));
}

/// another route retains its unopened factory and original admitted request.
#[test]
fn unrelated_route_retains_dispatch_and_unopened_factory() {
    let called = std::cell::Cell::new(false);
    let route = ticket_route();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let mut auth = RevokedAuth {
        trace: Arc::clone(&trace),
    };
    let mut status = TicketStatus { trace };
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_ticket_read_terminal(
        parsed("GET", "/api/features"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            called.set(true);
            Ok::<_, Infallible>(OrdinaryTicketReadTerminalPorts {
                route: &route,
                auth_input: AuthInput {
                    authorization: None,
                    dpop_proof: None,
                    query_access_token: None,
                    body_access_token: None,
                    form_encoded: false,
                    method: "GET",
                    request_url: "https://ferry.fyi/api/features",
                },
                auth: &mut auth,
                status: &mut status,
            })
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    let OrdinaryTicketReadTerminalOutcome::Other {
        dispatch,
        make_ports: _,
    } = outcome
    else {
        panic!("unrelated route was consumed by the ticket terminal")
    };
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        panic!("unrelated route lost admitted custody")
    };
    assert_eq!(request.ingress().request().target, "/api/features");
    assert!(!called.get());
    assert!(sink.statuses.is_empty());
}

/// intake construction failure retains the exact admitted ticket request.
#[test]
fn intake_failure_retains_admitted_request_without_output() {
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_ticket_read_terminal::<
        (),
        NeverTicketEffects,
        NeverSpawner,
        RevokedAuth,
        TicketStatus,
        _,
        _,
        _,
    >(
        parsed("HEAD", "/api/tickets/fixture-ticket"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            Err::<
                OrdinaryTicketReadTerminalPorts<
                    '_,
                    '_,
                    NeverTicketEffects,
                    NeverSpawner,
                    RevokedAuth,
                    TicketStatus,
                >,
                _,
            >("input")
        },
        Freshness::default(),
        &mut sink,
    ));
    let Err(OrdinaryTicketReadTerminalError::Intake { dispatch, error }) = outcome else {
        panic!("ticket intake failure did not retain request custody")
    };
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        panic!("ticket intake failure lost admitted request")
    };
    assert_eq!(request.ingress().request().method, "HEAD");
    assert_eq!(error, "input");
    assert!(sink.statuses.is_empty());
}
