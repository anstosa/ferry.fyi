use std::{
    future::{Future, ready},
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        ios_migration::{
            IosMigrationLinkResponseStatus, IosMigrationProfile, IosMigrationProviderIdentity,
            IosMigrationTokenProfile, IosMigrationVerificationOutcome,
        },
        ios_migration_route_wire::{IosMigrationAdmission, IosMigrationRoute},
        ordinary_account_mutation_composition_application::{
            OrdinaryAccountMutationCompositionOutcome, OrdinaryAccountMutationIntakeOutcome,
            execute_ordinary_account_mutation_composition_terminal,
        },
        supporter_status_route::SupporterStatusEffectOutcome,
    },
    contract::WsfStatus,
    http::{
        application_auth::{AuthDecision, AuthEffects, AuthMode, ValidatedJwt, authorize},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{
            BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink,
            tests::{Event, Sink},
        },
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

const SUBJECT: &str = "auth0|extended-account-terminal";
const ISSUED_AT_SECONDS: f64 = 1_777_777_777.0;
const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject body decoding because sidecars are supplied directly.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("extended account terminal unexpectedly decoded a body")
    }

    /// reject completion because fixtures never construct a decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("extended account terminal unexpectedly completed a decoder")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject parsing because typed input is supplied beside the dispatch.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("extended account terminal unexpectedly parsed JSON")
    }
}

/// build one dispatch through the installed ingress, body, origin, and quota owners.
fn parsed<'request>(
    method: &'request str,
    target: &'request str,
) -> OrdinaryParsedDispatch<'request, ()> {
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("fixture requested a decoder") },
    ) else {
        panic!("extended account fixture did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("extended account fixture lost parser fallthrough"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.222").unwrap(),
                now_ms: 1_000,
                partition_digest: [2; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("fixture admission sampled overload status"),
        )
        .unwrap()
}

/// poll only controlled fixture futures with a bounded allowance.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // allow the source graph to cross its bounded async owners
    for _ in 0..24 {
        // return the first complete controlled result
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("extended account fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// return one validated identity through the shared required-auth owner.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(ISSUED_AT_SECONDS),
            access_token: input.authorization,
        }))
    }

    /// keep the fixture identity above its revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        ready(Ok(false))
    }
}

/// obtain one opaque identity from the actual authentication boundary.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("Bearer extended-account-terminal"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/supporter/reconcile",
        },
        &mut RequiredAuth,
    ))
    .unwrap();
    // retain only the unforgeable shared-boundary user
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("required fixture did not return a user")
        }
    }
}

struct ReconcileEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl SupporterStatusEffects for ReconcileEffects {
    /// preserve the existing fail-closed fallback read after reconciliation.
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        self.trace.lock().unwrap().push("fallback");
        ready(SupporterStatusEffectOutcome::Unauthorized)
    }

    /// return one controlled reconciliation failure before fallback.
    fn reconcile<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, ISSUED_AT_SECONDS);
        self.trace.lock().unwrap().push("reconcile");
        ready(SupporterStatusEffectOutcome::Failed)
    }
}

struct ReconcileStatus {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl SupporterStatusRouteStatusPort for ReconcileStatus {
    /// record final status sampling after both supporter effects settle.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.lock().unwrap().push("status");
        READY
    }
}

struct FixtureJson;

impl Json for FixtureJson {
    type Node = usize;

    /// describe the sole fixture node as an empty object.
    fn kind(&self, _: usize) -> Kind<'_> {
        Kind::Object
    }

    /// expose no fields from the empty fixture object.
    fn field(&self, _: usize, _: &str) -> Option<usize> {
        None
    }

    /// expose no arrays from the object-only fixture.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// keep array lookup unreachable for the object-only fixture.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

impl IosMigrationRequestJson for FixtureJson {
    /// retain the exact empty own-key count.
    fn object_len(&self, _: usize) -> Option<usize> {
        Some(0)
    }
}

struct MigrationEffects {
    trace: Mutex<Vec<&'static str>>,
}

impl IosMigrationEffects for MigrationEffects {
    type Error = ();

    /// normalize only supplied fixture emails.
    fn normalize_email_en_us(&self, email: Option<&str>) -> Option<String> {
        email.map(|value| value.trim().to_lowercase())
    }

    /// return a controlled non-Google primary profile.
    fn profile<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationProfile, Self::Error>> + Send + 'effect {
        assert_eq!(subject, SUBJECT);
        self.trace.lock().unwrap().push("profile");
        ready(Ok(IosMigrationProfile {
            email: Some("RIDER@EXAMPLE.COM".into()),
            email_verified: true,
            identities: Vec::new(),
            subject: subject.into(),
        }))
    }

    /// keep secondary-token resolution inert in these fixtures.
    fn token_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<IosMigrationTokenProfile, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }

    /// keep verification delivery inert when primary policy rejects first.
    fn send_verification<'effect>(
        &'effect self,
        _: &'static str,
        _: &'effect str,
        _: &'static str,
    ) -> impl Future<Output = Result<IosMigrationVerificationOutcome, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// keep identity linking inert when the route is not selected.
    fn link_identity<'effect>(
        &'effect self,
        _: &'effect str,
        _: &'effect IosMigrationProviderIdentity,
    ) -> impl Future<Output = Result<IosMigrationLinkResponseStatus, Self::Error>> + Send + 'effect
    {
        ready(Err(()))
    }
}

struct RejectingSink;

impl BufferedResponseSink for RejectingSink {
    type Error = &'static str;

    /// reject the first selected status write.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        Err("output-blocked")
    }

    /// reject any unexpected header replacement.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Err("unexpected-set")
    }

    /// reject any unexpected header append.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Err("unexpected-append")
    }

    /// reject any unexpected Vary append.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Err("unexpected-vary")
    }

    /// reject any unexpected header removal.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Err("unexpected-remove")
    }

    /// reject any unexpected body completion.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        Err("unexpected-end")
    }
}

/// write one selected reconcile response through the installed private sender.
#[test]
fn reconcile_terminal_writes_selected_response_and_preserves_effect_order() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = ReconcileEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = ReconcileStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_supporter_reconcile_terminal(
        parsed("POST", "/api/supporter/reconcile"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinarySupporterReconcileTerminalPorts {
            user: &user,
            effects: &effects,
            status: &mut status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        &*trace.lock().unwrap(),
        &["reconcile", "fallback", "status"]
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(503)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
}

/// retain every owned link sidecar when a different exact account route is selected.
#[test]
fn ios_link_handoff_preserves_complete_sidecar_without_effects() {
    let user = authorized_user();
    let route = IosMigrationRoute::default();
    let json = FixtureJson;
    let effects = MigrationEffects {
        trace: Mutex::new(Vec::new()),
    };
    let mut sink = Sink::default();
    let handoff = settle(execute_ordinary_ios_migration_link_terminal(
        parsed("POST", "/api/supporter/reconcile"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryIosLinkTerminalPorts {
            execution: OrdinaryIosMigrationExecution {
                route: &route,
                user: &user,
                admission: IosMigrationAdmission {
                    trusted_partition: IpPartition::from_trusted_text("192.0.2.223").unwrap(),
                    now_ms: 2_223,
                },
            },
            input: IosMigrationLinkInput {
                json: &json,
                root: Some(0),
            },
            status: || READY,
            effects: &effects,
            nested_partition_digest: [7; 6],
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("unselected link route must retain custody");
    let OrdinaryParsedDispatch::Admitted(request) = handoff.dispatch else {
        panic!("link handoff lost admitted parser custody")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/supporter/reconcile"
    );
    assert_eq!(handoff.ports.input.root, Some(0));
    assert_eq!(handoff.ports.execution.admission.now_ms, 2_223);
    assert_eq!(handoff.ports.nested_partition_digest, [7; 6]);
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}

/// surface one output failure only after the selected migration graph settles once.
#[test]
fn ios_verification_terminal_surfaces_output_error_after_selected_effects() {
    let user = authorized_user();
    let route = IosMigrationRoute::default();
    let effects = MigrationEffects {
        trace: Mutex::new(Vec::new()),
    };
    let result = settle(execute_ordinary_ios_migration_verification_terminal(
        parsed("POST", "/api/ios-migration/verification-email"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryIosVerificationTerminalPorts {
            execution: OrdinaryIosMigrationExecution {
                route: &route,
                user: &user,
                admission: IosMigrationAdmission {
                    trusted_partition: IpPartition::from_trusted_text("192.0.2.224").unwrap(),
                    now_ms: 2_224,
                },
            },
            status: || READY,
            effects: &effects,
            nested_partition_digest: [8; 6],
        },
        Freshness::default(),
        &mut RejectingSink,
    ));
    // require the selected writer failure without imposing Debug on retained handoff custody
    let Err(error) = result else {
        panic!("selected output rejection did not surface")
    };
    assert!(matches!(
        error,
        OrdinaryTerminalError::Output("output-blocked")
    ));
    assert_eq!(&*effects.trace.lock().unwrap(), &["profile"]);
}

/// route one exact reconcile bundle through the sealed account composition.
#[test]
fn account_composition_writes_selected_reconcile_bundle_once() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = ReconcileEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = ReconcileStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let mut sink = Sink::default();
    let (user, effects, status) = (&user, &effects, &mut status);
    let outcome = settle(execute_ordinary_account_mutation_composition_terminal(
        parsed("POST", "/api/supporter/reconcile"),
        OrdinaryRuntimeEnvironment::Production,
        move |request| {
            assert_eq!(
                request.ingress().request().target,
                "/api/supporter/reconcile"
            );
            OrdinarySupporterReconcileTerminalPorts {
                user,
                effects,
                status,
            }
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        outcome,
        OrdinaryAccountMutationIntakeOutcome::Selected(
            OrdinaryAccountMutationCompositionOutcome::Completed(())
        )
    ));
    assert_eq!(
        &*trace.lock().unwrap(),
        &["reconcile", "fallback", "status"]
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(503)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
}

/// return a wrong typed bundle unchanged before any migration sidecar moves.
#[test]
fn account_composition_preserves_wrong_bundle_and_dispatch_custody() {
    let user = authorized_user();
    let route = IosMigrationRoute::default();
    let json = FixtureJson;
    let effects = MigrationEffects {
        trace: Mutex::new(Vec::new()),
    };
    let mut sink = Sink::default();
    let factory_calls = std::cell::Cell::new(0);
    let outcome = settle(execute_ordinary_account_mutation_composition_terminal(
        parsed("POST", "/api/supporter/reconcile"),
        OrdinaryRuntimeEnvironment::Production,
        |_| {
            factory_calls.set(factory_calls.get() + 1);
            OrdinaryIosLinkTerminalPorts {
                execution: OrdinaryIosMigrationExecution {
                    route: &route,
                    user: &user,
                    admission: IosMigrationAdmission {
                        trusted_partition: IpPartition::from_trusted_text("192.0.2.225").unwrap(),
                        now_ms: 2_225,
                    },
                },
                input: IosMigrationLinkInput {
                    json: &json,
                    root: Some(0),
                },
                status: || READY,
                effects: &effects,
                nested_partition_digest: [9; 6],
            }
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    let OrdinaryAccountMutationIntakeOutcome::Other {
        dispatch,
        make_bundle,
    } = outcome
    else {
        panic!("wrong link bundle was consumed by reconcile selection")
    };
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        panic!("wrong bundle handoff lost admitted parser custody")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/supporter/reconcile"
    );
    assert_eq!(factory_calls.get(), 0);
    let bundle = make_bundle(&request);
    assert_eq!(factory_calls.get(), 1);
    assert_eq!(bundle.input.root, Some(0));
    assert_eq!(bundle.execution.admission.now_ms, 2_225);
    assert_eq!(bundle.nested_partition_digest, [9; 6]);
    assert_eq!((bundle.status)(), READY);
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}

/// retain a held middleware dispatch and every reconcile owner without effects.
#[test]
fn account_composition_preserves_nonadmitted_parser_and_bundle_custody() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = ReconcileEffects {
        trace: Arc::clone(&trace),
    };
    let mut status = ReconcileStatus {
        trace: Arc::clone(&trace),
    };
    let user = authorized_user();
    let mut sink = Sink::default();
    let (user, effects, status) = (&user, &effects, &mut status);
    let outcome = settle(execute_ordinary_account_mutation_composition_terminal(
        parsed("OPTIONS", "/api/supporter/reconcile"),
        OrdinaryRuntimeEnvironment::Production,
        move |_| OrdinarySupporterReconcileTerminalPorts {
            user,
            effects,
            status,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    let OrdinaryAccountMutationIntakeOutcome::Other {
        dispatch,
        make_bundle: _,
    } = outcome
    else {
        panic!("nonadmitted parser outcome was consumed")
    };
    // OPTIONS without a complete preflight request cannot become an admitted mutation
    assert!(!matches!(dispatch, OrdinaryParsedDispatch::Admitted(_)));
    assert!(trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}
