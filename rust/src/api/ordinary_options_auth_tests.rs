use super::*;
use crate::{
    api::{
        authenticated_enrollment_revoke_route::AuthenticatedEnrollmentAdmission,
        ordinary_leaderboard_options::select_leaderboard_options,
        ordinary_nonadmin_root_application::NonAdminOrdinaryIntake,
        ordinary_options_child::settle_ordinary_options_child,
        owner_admin_options::select_owner_admin_options,
    },
    http::{
        api_policy::ChallengeHint,
        application_auth::ValidatedJwt,
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::tests::{Event, Sink},
        camera_diagnostic_rate::{CameraDiagnosticRateLimits, CameraDiagnosticRatePath},
        coordinated_readiness::ReadinessCoordinator,
        early_policy::PeerTransport,
        framed_request_body::BodyOutputReadiness,
        http_ingress_root_application::{
            HttpIngressResponseContext, HttpIngressRootOutcome, execute_http_ingress_root,
        },
        http_ingress_root_execution::{
            HttpIngressPreparation, HttpIngressPrepared, OrdinaryCompletionPolicy,
            OrdinaryHttpBodyPreparation, OrdinaryHttpRequestMetadata, complete_bound_http_ordinary,
            prepare_bound_http_ordinary,
        },
        http_security::HttpSecurityPolicy,
        ingress_dispatch::IngressRequest,
        oauth_token_policy::select_token,
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure},
        rate_limit::IpPartition,
    },
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    fmt::Write,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
    time::Instant,
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Do not decode any frame in a bodyless fixture.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("bodyless")
    }

    /// Do not finish a decoder in a bodyless fixture.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("bodyless")
    }
}

struct NoJson;

impl OrdinaryCommonJsonDecoder for NoJson {
    type Decoded = ();

    /// The complete parser fallthrough has no bytes to decode.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("bodyless")
    }
}

/// Select OPTIONS auth through the actual root, global parser and outer quota.
fn pick<'request>(
    target: &'request str,
    origin: Option<&'request str>,
    requested_method: Option<&'request str>,
    sink: &mut Sink,
) -> NonAdminOrdinaryIntake<'request, ()> {
    pick_in_environment(
        target,
        origin,
        requested_method,
        OrdinaryRuntimeEnvironment::Production,
        sink,
    )
}

/// Select OPTIONS auth with an explicit trusted runtime environment.
fn pick_in_environment<'request>(
    target: &'request str,
    origin: Option<&'request str>,
    requested_method: Option<&'request str>,
    environment: OrdinaryRuntimeEnvironment,
    sink: &mut Sink,
) -> NonAdminOrdinaryIntake<'request, ()> {
    let outcome = execute_http_ingress_root(
        IngressRequest {
            production: environment == OrdinaryRuntimeEnvironment::Production,
            transport: PeerTransport::Direct { tls: true },
            method: "OPTIONS",
            target,
            authority: Some("ferry.fyi"),
            hostname: Some("ferry.fyi"),
        },
        HttpIngressResponseContext::default(),
        &HttpSecurityPolicy::default(),
        &ReadinessCoordinator::new(),
        Instant::now(),
        sink,
    )
    .unwrap();
    let HttpIngressRootOutcome::Selected(selected) = outcome else {
        panic!("ordinary root")
    };
    let limits = OrdinaryApiRateLimits::default();
    let prepared = prepare_bound_http_ordinary(
        selected,
        |_| OrdinaryHttpRequestMetadata {
            body: BodyMeta {
                has_body: false,
                application_json: false,
                charset: None,
                declared: DeclaredLength::Absent,
                coding: ContentCoding::Identity,
            },
            policy: OrdinaryCompletionPolicy {
                origin: OrdinaryApiOriginInput {
                    origin_header: origin,
                    requested_method,
                    requested_headers: None,
                    trusted_origins: &[],
                },
                rate: OrdinaryApiRateInput {
                    partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
                    now_ms: 1000,
                    partition_digest: [0; 6],
                },
                limits: &limits,
                environment,
            },
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("bodyless options opened codec") },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: OrdinaryHttpBodyPreparation::Complete(representation),
        ..
    }) = prepared
    else {
        panic!("ordinary parser")
    };
    complete_bound_http_ordinary(representation, drained(), &mut NoJson, status, sink).unwrap()
}

/// Provide the trusted fixture's writable response proof.
fn drained() -> DrainedBodyOutput {
    BodyOutputReadiness::Drained.drained().unwrap()
}

/// Read the fixture's stable mutable-status sample.
fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

#[derive(Debug)]
struct Failure {
    status: Option<u16>,
    challenge: Option<Cow<'static, str>>,
}

#[derive(Clone, Copy)]
enum Scenario {
    Missing,
    Host,
    Malformed,
    Subjectless,
    Revoked,
    RevocationFailed,
    Valid,
    OptionalSkip,
    OptionalSuppressed,
}

struct Effects {
    mode: AuthMode,
    scenario: Scenario,
    events: Vec<&'static str>,
}

#[derive(Clone, Copy)]
enum OwnerOutcome {
    Owner,
    FallbackOwner,
    Denied,
    Unavailable,
}

struct OwnerEffects {
    outcome: OwnerOutcome,
    trace: RefCell<Vec<&'static str>>,
}

impl OwnerEffects {
    /// Construct one deterministic owner provider result.
    fn new(outcome: OwnerOutcome) -> Self {
        Self {
            outcome,
            trace: RefCell::new(Vec::new()),
        }
    }

    /// Return the exact provider call sequence.
    fn trace(&self) -> String {
        self.trace.borrow().join(",")
    }
}

impl OwnerIdentityEffects for OwnerEffects {
    type Error = ();

    /// Keep the positive-cache clock fixed for deterministic requests.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Resolve the verified application token through one inert user-info result.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "fixture-verified");
        self.trace.borrow_mut().push("userinfo");
        ready(match self.outcome {
            OwnerOutcome::Owner => Ok(OwnerIdentity {
                email: Some("anstosa@gmail.com".into()),
                subject: "valid".into(),
            }),
            OwnerOutcome::Denied => Ok(OwnerIdentity {
                email: Some("other@example.com".into()),
                subject: "valid".into(),
            }),
            OwnerOutcome::FallbackOwner | OwnerOutcome::Unavailable => Err(()),
        })
    }

    /// Fail only the compatibility lookup used after both user-info attempts.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "valid");
        self.trace.borrow_mut().push("email");
        ready(match self.outcome {
            OwnerOutcome::FallbackOwner => Ok(Some("anstosa@gmail.com".into())),
            OwnerOutcome::Unavailable => Err(()),
            _ => panic!("successful user-info reached owner email fallback"),
        })
    }
}

impl AuthEffects for Effects {
    type Error = Failure;

    /// Use real token-selection policy for missing credentials and inert claims for other paths.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Failure>> + Send {
        assert_eq!(mode, self.mode);
        assert_eq!(input.method, "OPTIONS");
        self.events.push("validate");
        // exercise the existing token selector rather than fabricating the missing challenge
        let result = match self.scenario {
            Scenario::Missing => {
                let Err(failure) = select_token(&input) else {
                    panic!("missing token fixture")
                };
                Err(Failure {
                    status: Some(failure.status()),
                    challenge: Some(failure.challenge()),
                })
            }
            Scenario::Host => Err(Failure {
                status: Some(400),
                challenge: Some(Cow::Borrowed("unused challenge")),
            }),
            Scenario::Malformed => {
                let Ok(selected) = select_token(&input) else {
                    panic!("valid header syntax with invalid JWT bytes")
                };
                Err(Failure {
                    status: Some(401),
                    challenge: selected
                        .challenge_context()
                        .challenge(Some(("invalid_token", "Invalid JWT"))),
                })
            }
            Scenario::Subjectless
            | Scenario::OptionalSuppressed
            | Scenario::Revoked
            | Scenario::RevocationFailed
            | Scenario::Valid => Ok(ValidatedJwt {
                subject: (!matches!(
                    self.scenario,
                    Scenario::Subjectless | Scenario::OptionalSuppressed
                ))
                .then(|| "valid".into()),
                issued_at_seconds: matches!(self.scenario, Scenario::Valid)
                    .then_some(1_799_999_999.0),
                access_token: Some("fixture-verified"),
            }),
            Scenario::OptionalSkip => panic!("optional headerless validation"),
        };
        ready(result)
    }

    /// Observe a watermark call once and only for a verified subject.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Failure>> + Send {
        assert_eq!(subject, "valid");
        assert_eq!(
            issued_at_seconds,
            if matches!(self.scenario, Scenario::Valid) {
                1_799_999_999.0
            } else {
                0.0
            },
        );
        self.events.push("revoked");
        ready(match self.scenario {
            Scenario::Revoked => Ok(true),
            Scenario::RevocationFailed => Err(Failure {
                status: None,
                challenge: None,
            }),
            Scenario::Valid => Ok(false),
            _ => panic!("invalid revocation fixture"),
        })
    }
}

/// Preserve only status and challenge from the fake auth error object.
fn error_hints(error: &Failure) -> ErrorHints<'_> {
    ErrorHints {
        status: error.status.map(f64::from),
        status_code: None,
        canonical_challenge: ChallengeHint::Nullish,
        lowercase_challenge: error
            .challenge
            .as_deref()
            .map_or(ChallengeHint::Nullish, ChallengeHint::Text),
    }
}

/// Build transport metadata and test that an external method cannot replace the sealed OPTIONS.
fn input<'request>(url: &'request str, scenario: Scenario) -> AuthInput<'request> {
    AuthInput {
        authorization: match scenario {
            Scenario::Missing | Scenario::Host | Scenario::OptionalSkip => None,
            _ => Some("Bearer fixture-token"),
        },
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: url,
    }
}

/// Poll a deterministic fixture without launching an executor or a listener.
fn settle<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert effects unexpectedly pending"),
    }
}

/// Complete the shared auth owner and retain one exact post-auth child.
fn options_child(
    target: &'static str,
    url: &'static str,
    mount: OrdinaryOptionsAuthMount,
    scenario: Scenario,
    sink: &mut Sink,
) -> BoundOrdinaryOptionsChild<'static, ()> {
    options_child_in_environment(
        target,
        url,
        mount,
        scenario,
        OrdinaryRuntimeEnvironment::Production,
        sink,
    )
}

/// Complete shared auth while retaining an explicit trusted runtime environment.
fn options_child_in_environment(
    target: &'static str,
    url: &'static str,
    mount: OrdinaryOptionsAuthMount,
    scenario: Scenario,
    environment: OrdinaryRuntimeEnvironment,
    sink: &mut Sink,
) -> BoundOrdinaryOptionsChild<'static, ()> {
    let NonAdminOrdinaryIntake::OptionsAuth(selected) =
        pick_in_environment(target, None, None, environment, sink)
    else {
        panic!("missing options auth owner for {target}")
    };
    assert_eq!(selected.mount(), mount);
    let mut effects = Effects {
        mode: mount.mode(),
        scenario,
        events: Vec::new(),
    };
    let child = settle(selected.execute(
        drained(),
        |_| input(url, scenario),
        &mut effects,
        |_| panic!("child fixture auth error"),
        || panic!("successful auth sampled status"),
        sink,
    ))
    .unwrap()
    .expect("successful auth child");
    assert_eq!(effects.events, effect_trace(scenario));
    child
}

/// Pass one authenticated admin child into the separate owner selector.
fn owner_admin_child(
    target: &'static str,
    url: &'static str,
    sink: &mut Sink,
) -> crate::api::owner_admin_options::BoundOwnerAdminOptions<'static, ()> {
    let child = options_child(
        target,
        url,
        OrdinaryOptionsAuthMount::Admin,
        Scenario::Valid,
        sink,
    );
    match select_owner_admin_options(child) {
        Ok(selected) => selected,
        Err(_) => panic!("admin owner selector rejected {target}"),
    }
}

/// Read the last effective staged value after any route-local overrides.
fn header(events: &[Event], name: BufferedHeaderName) -> Option<&str> {
    events.iter().rev().find_map(|event| match event {
        Event::Set(found, value) | Event::Append(found, value) if *found == name => {
            Some(value.as_str())
        }
        _ => None,
    })
}

/// Resolve one installed or explicitly inert Express fixture observation.
fn oracle(id: &str) -> Vec<&'static str> {
    let fields: Vec<_> = include_str!("../http/ordinary_options_auth_node_oracle.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(name, _)| name == id))
        .unwrap_or_else(|| panic!("missing options auth case {id}"))
        .split('\t')
        .collect();
    assert_eq!(fields.len(), 27, "{id}");
    fields
}

/// Compare the actual Rust terminal with the complete stable Express wire projection.
fn assert_wire(id: &str, events: &[Event]) {
    use BufferedHeaderName as Name;
    let fields = oracle(id);
    let status: u16 = fields[1].parse().unwrap();
    assert_eq!(
        events
            .iter()
            .filter_map(|event| match event {
                Event::Status(status) => Some(*status),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status],
        "{id}"
    );
    let bytes = match events.last() {
        Some(Event::End(None)) => "-".into(),
        Some(Event::End(Some(body))) => {
            let mut hex = String::new();
            // retain the byte order and never reserialize the JSON envelope
            for byte in body {
                write!(&mut hex, "{byte:02x}").unwrap();
            }
            hex
        }
        _ => panic!("missing terminal for {id}"),
    };
    assert_eq!(bytes, fields[2], "{id}");
    let vary = events.iter().find_map(|event| match event {
        Event::Vary(value) => Some(value.as_str()),
        _ => None,
    });
    assert_eq!(vary.unwrap_or("-"), fields[8], "{id}");
    // compare final typed fields, including security staged by the same root sink
    for (column, name) in [
        (3, Name::CacheControl),
        (4, Name::CdnCacheControl),
        (5, Name::SurrogateControl),
        (6, Name::XRobotsTag),
        (7, Name::AccessControlAllowOrigin),
        (9, Name::AccessControlAllowMethods),
        (10, Name::AccessControlAllowHeaders),
        (11, Name::ContentType),
        (12, Name::ContentLength),
        (13, Name::Etag),
        (14, Name::WwwAuthenticate),
        (15, Name::RateLimit),
        (16, Name::RateLimitPolicy),
        (17, Name::RetryAfter),
        (18, Name::PermissionsPolicy),
        (19, Name::ReferrerPolicy),
        (20, Name::ContentSecurityPolicy),
        (21, Name::XFrameOptions),
        (22, Name::StrictTransportSecurity),
        (23, Name::XContentTypeOptions),
    ] {
        assert_eq!(
            header(events, name).unwrap_or("-"),
            fields[column],
            "{id} {name:?}"
        );
    }
}

/// Resolve one installed post-auth child observation.
fn child_oracle(id: &str) -> Vec<&'static str> {
    let fields: Vec<_> = include_str!("../http/ordinary_options_child_node_oracle.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(name, _)| name == id))
        .unwrap_or_else(|| panic!("missing options child case {id}"))
        .split('\t')
        .collect();
    assert_eq!(fields.len(), 25, "{id}");
    fields
}

/// Compare one Rust child response with the stable installed Express wire projection.
fn assert_child_wire(id: &str, events: &[Event]) {
    let fields = child_oracle(id);
    assert_options_wire_fields(id, &fields, events);
}

/// Resolve one installed administrator owner observation.
fn admin_oracle(id: &str) -> Vec<&'static str> {
    let fields: Vec<_> = include_str!("../http/admin_options_owner_node_oracle.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(name, _)| name == id))
        .unwrap_or_else(|| panic!("missing admin options owner case {id}"))
        .split('\t')
        .collect();
    assert_eq!(fields.len(), 25, "{id}");
    fields
}

/// Compare one Rust owner response with the stable installed Express wire projection.
fn assert_admin_wire(id: &str, events: &[Event]) {
    let fields = admin_oracle(id);
    assert_options_wire_fields(id, &fields, events);
}

/// Compare the shared 25-column automatic OPTIONS wire projection.
fn assert_options_wire_fields(id: &str, fields: &[&str], events: &[Event]) {
    use BufferedHeaderName as Name;
    let status: u16 = fields[1].parse().unwrap();
    assert_eq!(
        events
            .iter()
            .filter_map(|event| match event {
                Event::Status(status) => Some(*status),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status],
        "{id}"
    );
    let bytes = match events.last() {
        Some(Event::End(None)) => "-".into(),
        Some(Event::End(Some(body))) => {
            let mut hex = String::new();
            // retain the exact terminal byte order
            for byte in body {
                write!(&mut hex, "{byte:02x}").unwrap();
            }
            hex
        }
        _ => panic!("missing child terminal for {id}"),
    };
    assert_eq!(bytes, fields[3], "{id}");
    let vary = events.iter().find_map(|event| match event {
        Event::Vary(value) => Some(value.as_str()),
        _ => None,
    });
    assert_eq!(vary.unwrap_or("-"), fields[15], "{id}");
    // compare every typed wire field while identities remain auth-fixture-specific
    for (column, name) in [
        (2, Name::Allow),
        (4, Name::ContentType),
        (5, Name::ContentLength),
        (6, Name::Etag),
        (7, Name::CacheControl),
        (8, Name::CdnCacheControl),
        (9, Name::SurrogateControl),
        (10, Name::XRobotsTag),
        (11, Name::RateLimit),
        (12, Name::RateLimitPolicy),
        (13, Name::RetryAfter),
        (14, Name::AccessControlAllowOrigin),
        (16, Name::PermissionsPolicy),
        (17, Name::ReferrerPolicy),
        (18, Name::ContentSecurityPolicy),
        (19, Name::XFrameOptions),
        (20, Name::StrictTransportSecurity),
        (21, Name::XContentTypeOptions),
    ] {
        assert_eq!(
            header(events, name).unwrap_or("-"),
            fields[column],
            "{id} {name:?}"
        );
    }
    assert!(!fields[24].contains("method-effect:"), "{id}");
}

/// The selected mount is based on the parsed head rather than the auth projection.
#[test]
fn ordinary_options_auth_selects_six_middleware_mounts() {
    use OrdinaryOptionsAuthMount as Mount;
    // case and descendant aliases preserve the exact middleware mount
    for (target, mount, mode) in [
        ("/API/USER/missing?hint=2", Mount::User, AuthMode::Required),
        ("/api/supporter/", Mount::Supporter, AuthMode::Required),
        ("/api/admin", Mount::Admin, AuthMode::Required),
        (
            "/api/ios-migration/anything",
            Mount::IosMigration,
            AuthMode::Required,
        ),
        ("/api/ads", Mount::Ads, AuthMode::Optional),
        ("/api/tickets/unknown", Mount::Tickets, AuthMode::Optional),
    ] {
        let mut sink = Sink::default();
        let NonAdminOrdinaryIntake::OptionsAuth(selected) = pick(target, None, None, &mut sink)
        else {
            panic!("auth mount {target}")
        };
        assert_eq!(selected.mount(), mount);
        assert_eq!(selected.mount().mode(), mode);
        assert_eq!(selected.request().ingress().request().target, target);
        assert!(
            !sink
                .events
                .iter()
                .any(|event| matches!(event, Event::Status(_) | Event::End(_)))
        );
    }
    // actual trusted cors can finish before a protected mount or any auth port
    let mut cors = Sink::default();
    assert!(matches!(
        pick(
            "/api/admin",
            Some("https://ferry.fyi"),
            Some("GET"),
            &mut cors
        ),
        NonAdminOrdinaryIntake::Written
    ));
    assert_wire("installed-admin-trusted-cors-first", &cors.events);
}

/// Derive the shared auth port trace for the inert scenario.
fn effect_trace(scenario: Scenario) -> &'static [&'static str] {
    match scenario {
        Scenario::Revoked | Scenario::RevocationFailed | Scenario::Valid => {
            &["validate", "revoked"]
        }
        Scenario::OptionalSkip => &[],
        _ => &["validate"],
    }
}

/// Auth errors keep the correct envelope order, challenge and preceding minute fields.
#[test]
fn ordinary_options_auth_refuses_without_child_effects() {
    // compare installed verifier errors and injected direct refusals separately
    for (id, target, scenario) in [
        (
            "installed-admin-missing-token",
            "/api/admin",
            Scenario::Missing,
        ),
        (
            "installed-user-missing-token",
            "/api/user",
            Scenario::Missing,
        ),
        (
            "installed-ios-invalid-host",
            "/api/ios-migration",
            Scenario::Host,
        ),
        (
            "installed-supporter-malformed-token",
            "/api/supporter",
            Scenario::Malformed,
        ),
        (
            "injected-admin-subject-missing",
            "/api/admin",
            Scenario::Subjectless,
        ),
        ("injected-user-revoked", "/api/user", Scenario::Revoked),
        (
            "injected-supporter-revocation-internal",
            "/api/supporter",
            Scenario::RevocationFailed,
        ),
        (
            "injected-ads-revoked-optional",
            "/api/ads",
            Scenario::Revoked,
        ),
    ] {
        let url = format!("https://ferry.fyi{target}");
        let mut sink = Sink::default();
        let NonAdminOrdinaryIntake::OptionsAuth(selected) = pick(target, None, None, &mut sink)
        else {
            panic!("selected auth")
        };
        let mut effects = Effects {
            mode: selected.mount().mode(),
            scenario,
            events: Vec::new(),
        };
        let samples = Cell::new(0);
        let result = settle(selected.execute(
            drained(),
            |_| input(&url, scenario),
            &mut effects,
            error_hints,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(effects.events, effect_trace(scenario), "{id}");
        assert_eq!(samples.get(), 1, "{id}");
        assert_wire(id, &sink.events);
    }
}

/// Optional absence and a verified administrator remain distinct child handoffs.
#[test]
fn ordinary_options_auth_preserves_child_and_owner_boundaries() {
    use BufferedHeaderName as Name;
    use OrdinaryOptionsAuthMount as Mount;
    // compare markers as next owners, not pretend terminal responses
    for (id, target, mount, scenario, marker) in [
        (
            "installed-ads-optional-no-authorization",
            "/api/ads",
            Mount::Ads,
            Scenario::OptionalSkip,
            "ads-child",
        ),
        (
            "installed-tickets-optional-no-authorization",
            "/api/tickets",
            Mount::Tickets,
            Scenario::OptionalSkip,
            "tickets-child",
        ),
        (
            "installed-ads-optional-malformed-token",
            "/api/ads",
            Mount::Ads,
            Scenario::OptionalSuppressed,
            "ads-child",
        ),
        (
            "installed-tickets-optional-invalid-host-token",
            "/api/tickets",
            Mount::Tickets,
            Scenario::OptionalSuppressed,
            "tickets-child",
        ),
        (
            "injected-ios-valid-child-marker",
            "/api/ios-migration",
            Mount::IosMigration,
            Scenario::Valid,
            "ios-child",
        ),
        (
            "injected-user-valid-child-marker",
            "/api/user",
            Mount::User,
            Scenario::Valid,
            "user-child",
        ),
        (
            "injected-supporter-valid-child-marker",
            "/api/supporter",
            Mount::Supporter,
            Scenario::Valid,
            "supporter-child",
        ),
        (
            "injected-admin-valid-owner-marker",
            "/api/admin",
            Mount::Admin,
            Scenario::Valid,
            "owner-boundary",
        ),
        (
            "injected-ads-valid-optional-marker",
            "/api/ads",
            Mount::Ads,
            Scenario::Valid,
            "ads-child",
        ),
        (
            "injected-tickets-subject-missing-optional-marker",
            "/api/tickets",
            Mount::Tickets,
            Scenario::Subjectless,
            "tickets-child",
        ),
    ] {
        let url = format!("https://ferry.fyi{target}");
        let mut sink = Sink::default();
        let NonAdminOrdinaryIntake::OptionsAuth(selected) = pick(target, None, None, &mut sink)
        else {
            panic!("selected child")
        };
        let mut effects = Effects {
            mode: mount.mode(),
            scenario,
            events: Vec::new(),
        };
        let child = settle(selected.execute(
            drained(),
            |_| input(&url, scenario),
            &mut effects,
            |_| panic!("no auth error"),
            || panic!("handoff must not sample status"),
            &mut sink,
        ))
        .unwrap()
        .expect("next child");
        let (selected_mount, request, user) = child.into_parts();
        let fields = oracle(id);
        assert_eq!(fields[1], "299");
        assert!(fields[26].ends_with(&format!("marker:{marker}")), "{id}");
        assert_eq!(selected_mount, mount);
        assert_eq!(request.ingress().request().target, target);
        assert_eq!(effects.events, effect_trace(scenario), "{id}");
        // the retained request supplies the earlier quota only to its actual next owner
        let rate = request.rate_headers.as_ref();
        assert_eq!(
            rate.map_or("-", |value| value.rate_limit.as_str()),
            fields[15],
            "{id}"
        );
        assert_eq!(
            rate.map_or("-", |value| value.policy.as_str()),
            fields[16],
            "{id}"
        );
        assert_eq!(
            user.as_ref().map_or("-", AuthorizedUser::subject),
            fields[24],
            "{id}"
        );
        assert_eq!(
            user.as_ref().map(|user| user.issued_at_seconds()),
            fields[25].parse().ok(),
            "{id}"
        );
        assert_eq!(
            header(&sink.events, Name::CacheControl),
            (mount == Mount::Admin).then_some("no-store"),
        );
        assert!(
            !sink
                .events
                .iter()
                .any(|event| matches!(event, Event::Status(_) | Event::End(_)))
        );
    }
}

/// Reject a substituted auth target before effects while retaining admin privacy.
#[test]
fn ordinary_options_auth_rejects_cross_target_projection() {
    let mut sink = Sink::default();
    let NonAdminOrdinaryIntake::OptionsAuth(selected) =
        pick("/api/admin/users?token=first", None, None, &mut sink)
    else {
        panic!("selected admin options")
    };
    let mut effects = Effects {
        mode: AuthMode::Required,
        scenario: Scenario::Valid,
        events: Vec::new(),
    };
    let result = settle(selected.execute(
        drained(),
        |_| {
            input(
                "https://ferry.fyi/api/admin/users?token=second",
                Scenario::Valid,
            )
        },
        &mut effects,
        |_| panic!("no validator error"),
        || panic!("no auth response"),
        &mut sink,
    ));
    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Route(
            OrdinaryOptionsAuthInputMismatch
        ))
    ));
    assert!(effects.events.is_empty());
    assert_eq!(
        header(&sink.events, BufferedHeaderName::CacheControl),
        Some("no-store")
    );
    assert!(
        !sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Status(_) | Event::End(_)))
    );
}

/// Five authenticated child routers answer only their installed automatic registrations.
#[test]
fn ordinary_options_children_write_registered_allow_without_method_effects() {
    use OrdinaryOptionsAuthMount as Mount;
    // exercise every installed successful child observation at the real child seam
    for (id, target, url, mount, scenario) in [
        (
            "ads-exposures-anonymous",
            "/api/ads/exposures",
            "https://ferry.fyi/api/ads/exposures",
            Mount::Ads,
            Scenario::OptionalSkip,
        ),
        (
            "ads-measure-anonymous",
            "/api/ads/measure",
            "https://ferry.fyi/api/ads/measure",
            Mount::Ads,
            Scenario::OptionalSkip,
        ),
        (
            "ads-click-verified",
            "/api/ads/click",
            "https://ferry.fyi/api/ads/click",
            Mount::Ads,
            Scenario::Valid,
        ),
        (
            "supporter-root",
            "/api/supporter",
            "https://ferry.fyi/api/supporter",
            Mount::Supporter,
            Scenario::Valid,
        ),
        (
            "supporter-reconcile",
            "/api/supporter/reconcile",
            "https://ferry.fyi/api/supporter/reconcile",
            Mount::Supporter,
            Scenario::Valid,
        ),
        (
            "supporter-preferences",
            "/api/supporter/preferences",
            "https://ferry.fyi/api/supporter/preferences",
            Mount::Supporter,
            Scenario::Valid,
        ),
        (
            "supporter-management",
            "/api/supporter/management",
            "https://ferry.fyi/api/supporter/management",
            Mount::Supporter,
            Scenario::Valid,
        ),
        (
            "user-root",
            "/api/user",
            "https://ferry.fyi/api/user",
            Mount::User,
            Scenario::Valid,
        ),
        (
            "user-root-trailing-slash",
            "/api/user/",
            "https://ferry.fyi/api/user/",
            Mount::User,
            Scenario::Valid,
        ),
        (
            "user-root-double-slash",
            "/api/user//",
            "https://ferry.fyi/api/user//",
            Mount::User,
            Scenario::Valid,
        ),
        (
            "ios-status-lowercase",
            "/api/ios-migration/status",
            "https://ferry.fyi/api/ios-migration/status",
            Mount::IosMigration,
            Scenario::Valid,
        ),
        (
            "ios-verification-email",
            "/api/ios-migration/verification-email",
            "https://ferry.fyi/api/ios-migration/verification-email",
            Mount::IosMigration,
            Scenario::Valid,
        ),
        (
            "ios-link",
            "/api/ios-migration/link",
            "https://ferry.fyi/api/ios-migration/link",
            Mount::IosMigration,
            Scenario::Valid,
        ),
        (
            "ios-status-uppercase-early-cache",
            "/API/IOS-MIGRATION/STATUS",
            "https://ferry.fyi/API/IOS-MIGRATION/STATUS",
            Mount::IosMigration,
            Scenario::Valid,
        ),
        (
            "tickets-single-param-anonymous",
            "/api/tickets/fixture-ticket",
            "https://ferry.fyi/api/tickets/fixture-ticket",
            Mount::Tickets,
            Scenario::OptionalSkip,
        ),
        (
            "tickets-encoded-slash-verified",
            "/api/tickets/%2F",
            "https://ferry.fyi/api/tickets/%2F",
            Mount::Tickets,
            Scenario::Valid,
        ),
    ] {
        let mut sink = Sink::default();
        let child = options_child(target, url, mount, scenario, &mut sink);
        let result = settle_ordinary_options_child(
            child,
            drained(),
            || panic!("registered child sampled mutable status"),
            &mut sink,
        )
        .unwrap();
        assert!(result.is_none());
        assert_child_wire(id, &sink.events);
    }
}

/// Unregistered descendants retain the wrapped API miss after successful auth.
#[test]
fn ordinary_options_children_wrap_unregistered_descendants() {
    use OrdinaryOptionsAuthMount as Mount;
    for (id, target, url, mount, scenario) in [
        (
            "ads-unknown",
            "/api/ads/unknown",
            "https://ferry.fyi/api/ads/unknown",
            Mount::Ads,
            Scenario::OptionalSkip,
        ),
        (
            "supporter-mismatch",
            "/api/supporter/management/extra",
            "https://ferry.fyi/api/supporter/management/extra",
            Mount::Supporter,
            Scenario::Valid,
        ),
        (
            "tickets-descendant",
            "/api/tickets/fixture/extra",
            "https://ferry.fyi/api/tickets/fixture/extra",
            Mount::Tickets,
            Scenario::OptionalSkip,
        ),
        (
            "user-absent-descendant",
            "/api/user/missing",
            "https://ferry.fyi/api/user/missing",
            Mount::User,
            Scenario::Valid,
        ),
    ] {
        let mut sink = Sink::default();
        let child = options_child(target, url, mount, scenario, &mut sink);
        let samples = Cell::new(0);
        let result = settle_ordinary_options_child(
            child,
            drained(),
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        )
        .unwrap();
        assert!(result.is_none());
        assert_eq!(samples.get(), 1, "{target}");
        assert_child_wire(id, &sink.events);
    }
}

/// Ticket path decoding fails before automatic method discovery or a child handler.
#[test]
fn ordinary_ticket_options_reject_invalid_percent_parameters_before_allow() {
    for (id, target, url) in [
        (
            "tickets-malformed-percent",
            "/api/tickets/%ZZ",
            "https://ferry.fyi/api/tickets/%ZZ",
        ),
        (
            "tickets-malformed-utf8",
            "/api/tickets/%FF",
            "https://ferry.fyi/api/tickets/%FF",
        ),
    ] {
        let mut sink = Sink::default();
        let child = options_child(
            target,
            url,
            OrdinaryOptionsAuthMount::Tickets,
            Scenario::OptionalSkip,
            &mut sink,
        );
        let samples = Cell::new(0);
        let result = settle_ordinary_options_child(
            child,
            drained(),
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        )
        .unwrap();
        assert!(result.is_none());
        assert_eq!(samples.get(), 1, "{target}");
        assert_child_wire(id, &sink.events);
    }
}

/// Admin keeps its existing owner boundary after shared authentication.
#[test]
fn ordinary_admin_options_child_remains_unwritten() {
    let mut sink = Sink::default();
    let child = options_child(
        "/api/admin/content",
        "https://ferry.fyi/api/admin/content",
        OrdinaryOptionsAuthMount::Admin,
        Scenario::Valid,
        &mut sink,
    );
    let before = sink.events.len();
    let retained = settle_ordinary_options_child(
        child,
        drained(),
        || panic!("admin owner gate sampled mutable status"),
        &mut sink,
    )
    .unwrap();
    assert!(retained.is_some());
    assert_eq!(sink.events.len(), before);
    assert!(
        !sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Status(_) | Event::End(_)))
    );
}

/// Owner denial and provider failure settle before any administrator child router.
#[test]
fn ordinary_admin_options_owner_refusals_preserve_provider_order() {
    // exercise both authoritative mismatch and bounded provider failure
    for (id, outcome, expected_trace) in [
        ("owner-foreign-mismatch", OwnerOutcome::Denied, "userinfo"),
        (
            "owner-unavailable",
            OwnerOutcome::Unavailable,
            "userinfo,userinfo,email",
        ),
    ] {
        let mut sink = Sink::default();
        let selected = owner_admin_child(
            "/api/admin/features",
            "https://ferry.fyi/api/admin/features",
            &mut sink,
        );
        let effects = OwnerEffects::new(outcome);
        let samples = Cell::new(0);
        let result = settle(selected.settle(
            drained(),
            &OwnerAuthorizer::new(),
            &effects,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(effects.trace(), expected_trace);
        assert_eq!(samples.get(), 1);
        assert_admin_wire(id, &sink.events);
    }
}

/// A positive owner decision is cached while distinct canonical routers still settle.
#[test]
fn ordinary_admin_options_reuses_owner_cache_across_registered_routes() {
    let authorizer = OwnerAuthorizer::new();
    let effects = OwnerEffects::new(OwnerOutcome::Owner);
    // later aliases must use the same subject cache without another provider call
    for (id, target, url, expected_samples) in [
        (
            "owner-success-features-exact",
            "/api/admin/features",
            "https://ferry.fyi/api/admin/features",
            0,
        ),
        (
            "owner-cache-features-one-slash",
            "/api/admin/features/",
            "https://ferry.fyi/api/admin/features/",
            0,
        ),
        (
            "owner-cache-features-double-slash",
            "/api/admin/features//",
            "https://ferry.fyi/api/admin/features//",
            1,
        ),
    ] {
        let mut sink = Sink::default();
        let selected = owner_admin_child(target, url, &mut sink);
        let samples = Cell::new(0);
        let result = settle(selected.settle(
            drained(),
            &authorizer,
            &effects,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(samples.get(), expected_samples, "{id}");
        assert_admin_wire(id, &sink.events);
    }
    assert_eq!(effects.trace(), "userinfo");
}

/// Owner verification precedes both unknown routes and malformed registered parameters.
#[test]
fn ordinary_admin_options_wraps_owned_route_failures() {
    // use a fresh authorizer per case so each route proves its own owner check
    for (id, target, url) in [
        (
            "admin-unknown",
            "/api/admin/not-a-router",
            "https://ferry.fyi/api/admin/not-a-router",
        ),
        (
            "users-malformed-param",
            "/api/admin/users/%ZZ",
            "https://ferry.fyi/api/admin/users/%ZZ",
        ),
    ] {
        let mut sink = Sink::default();
        let selected = owner_admin_child(target, url, &mut sink);
        let effects = OwnerEffects::new(OwnerOutcome::Owner);
        let samples = Cell::new(0);
        let result = settle(selected.settle(
            drained(),
            &OwnerAuthorizer::new(),
            &effects,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(effects.trace(), "userinfo", "{target}");
        assert_eq!(samples.get(), 1, "{target}");
        assert_admin_wire(id, &sink.events);
    }
}

/// Every production administrator child exposes only its installed automatic methods.
#[test]
fn ordinary_admin_options_match_installed_owner_router_wires() {
    // cover the fallback owner path and every production child-router family
    for (id, target, url, outcome, expected_trace) in [
        (
            "owner-fallback-features-leaderboards",
            "/api/admin/features/leaderboards",
            "https://ferry.fyi/api/admin/features/leaderboards",
            OwnerOutcome::FallbackOwner,
            "userinfo,userinfo,email",
        ),
        (
            "users-dynamic-delete",
            "/api/admin/users/fixture-subject",
            "https://ferry.fyi/api/admin/users/fixture-subject",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "ads-campaigns-get-post",
            "/api/admin/ads/campaigns",
            "https://ferry.fyi/api/admin/ads/campaigns",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "ads-global-put",
            "/api/admin/ads/global",
            "https://ferry.fyi/api/admin/ads/global",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "leaderboards-checkin-delete",
            "/api/admin/leaderboards/checkins/fixture",
            "https://ferry.fyi/api/admin/leaderboards/checkins/fixture",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "operations-root",
            "/api/admin/operations",
            "https://ferry.fyi/api/admin/operations",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "openai-cameras-root",
            "/api/admin/openai-cameras",
            "https://ferry.fyi/api/admin/openai-cameras",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "notifications-pause",
            "/api/admin/notifications/pause",
            "https://ferry.fyi/api/admin/notifications/pause",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "content-maintenance",
            "/api/admin/content/maintenance",
            "https://ferry.fyi/api/admin/content/maintenance",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "tickets-settings",
            "/api/admin/tickets/settings",
            "https://ferry.fyi/api/admin/tickets/settings",
            OwnerOutcome::Owner,
            "userinfo",
        ),
        (
            "terminal-locations-put",
            "/api/admin/terminal-locations/123",
            "https://ferry.fyi/api/admin/terminal-locations/123",
            OwnerOutcome::Owner,
            "userinfo",
        ),
    ] {
        let mut sink = Sink::default();
        let selected = owner_admin_child(target, url, &mut sink);
        let effects = OwnerEffects::new(outcome);
        let result = settle(selected.settle(
            drained(),
            &OwnerAuthorizer::new(),
            &effects,
            || panic!("registered owner route sampled status"),
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(effects.trace(), expected_trace, "{id}");
        assert_admin_wire(id, &sink.events);
    }
}

/// Development camera OPTIONS retain owner proof for their separate limiter stage.
#[test]
fn ordinary_admin_options_retains_verified_development_camera_owner() {
    let target = "/api/admin/camera-detection/ai";
    let mut sink = Sink::default();
    let child = options_child_in_environment(
        target,
        "https://ferry.fyi/api/admin/camera-detection/ai",
        OrdinaryOptionsAuthMount::Admin,
        Scenario::Valid,
        OrdinaryRuntimeEnvironment::Development,
        &mut sink,
    );
    let selected = match select_owner_admin_options(child) {
        Ok(selected) => selected,
        Err(_) => panic!("development admin owner selector"),
    };
    let effects = OwnerEffects::new(OwnerOutcome::Owner);
    let before = sink.events.len();
    let retained = settle(selected.settle(
        drained(),
        &OwnerAuthorizer::new(),
        &effects,
        || panic!("held development owner sampled status"),
        &mut sink,
    ))
    .unwrap()
    .expect("verified development camera continuation");
    let (request, user, environment) = retained.into_parts();
    assert_eq!(request.ingress().request().target, target);
    assert_eq!(user.subject(), "valid");
    assert_eq!(environment, OrdinaryRuntimeEnvironment::Development);
    assert_eq!(effects.trace(), "userinfo");
    assert_eq!(sink.events.len(), before + 1);
    assert_eq!(
        header(&sink.events, BufferedHeaderName::CacheControl),
        Some("no-store")
    );
    assert!(
        !sink
            .events
            .iter()
            .any(|event| matches!(event, Event::Status(_) | Event::End(_)))
    );
}

struct LeaderboardAdmission {
    parent: Option<Result<bool, Failure>>,
    trace: Vec<&'static str>,
}

impl AuthenticatedEnrollmentAdmission for LeaderboardAdmission {
    type Error = Failure;

    /// Capture the exact authenticated parent gate without endpoint effects.
    fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect {
        assert_eq!(subject, "valid");
        self.trace.push("leaderboards");
        ready(self.parent.take().expect("leaderboard gate sampled twice"))
    }

    /// Reject an unexpected automatic child gate in these parent-only fixtures.
    async fn automatic_checkins_enabled<'effect>(
        &'effect mut self,
        _subject: &'effect str,
    ) -> Result<bool, Self::Error> {
        panic!("parent-only leaderboard fixture reached automatic gate")
    }
}

/// Resolve one installed late OPTIONS route observation.
fn late_options_oracle(id: &str) -> Vec<&'static str> {
    let fields: Vec<_> = include_str!("../http/ordinary_options_late_routes_node_oracle.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(name, _)| name == id))
        .unwrap_or_else(|| panic!("missing late options case {id}"))
        .split('\t')
        .collect();
    assert_eq!(fields.len(), 27, "{id}");
    fields
}

/// Compare the Rust late-route response with the installed Express projection.
fn assert_late_options_wire(id: &str, events: &[Event]) {
    use BufferedHeaderName as Name;
    let fields = late_options_oracle(id);
    let status: u16 = fields[1].parse().unwrap();
    assert_eq!(
        events
            .iter()
            .filter_map(|event| match event {
                Event::Status(status) => Some(*status),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status],
        "{id}"
    );
    let bytes = match events.last() {
        Some(Event::End(None)) => "-".into(),
        Some(Event::End(Some(body))) => {
            let mut hex = String::new();
            // retain the installed byte order without JSON reserialization
            for byte in body {
                write!(&mut hex, "{byte:02x}").unwrap();
            }
            hex
        }
        _ => panic!("missing late options terminal for {id}"),
    };
    assert_eq!(bytes, fields[3], "{id}");
    let vary = events.iter().find_map(|event| match event {
        Event::Vary(value) => Some(value.as_str()),
        _ => None,
    });
    assert_eq!(vary.unwrap_or("-"), fields[15], "{id}");
    // compare every typed wire field while fixture identities remain environment-specific
    for (column, name) in [
        (2, Name::Allow),
        (4, Name::ContentType),
        (5, Name::ContentLength),
        (6, Name::Etag),
        (7, Name::CacheControl),
        (8, Name::CdnCacheControl),
        (9, Name::SurrogateControl),
        (10, Name::XRobotsTag),
        (11, Name::RateLimit),
        (12, Name::RateLimitPolicy),
        (13, Name::RetryAfter),
        (14, Name::AccessControlAllowOrigin),
        (16, Name::AccessControlAllowMethods),
        (17, Name::AccessControlAllowHeaders),
        (18, Name::PermissionsPolicy),
        (19, Name::ReferrerPolicy),
        (20, Name::ContentSecurityPolicy),
        (21, Name::XFrameOptions),
        (22, Name::StrictTransportSecurity),
        (23, Name::XContentTypeOptions),
    ] {
        assert_eq!(
            header(events, name).unwrap_or("-"),
            fields[column],
            "{id} {name:?}"
        );
    }
    assert!(!fields[26].contains("method-effect:"), "{id}");
}

/// Retain the private leaderboard child through auth and its independent selector.
fn leaderboard_options(
    target: &'static str,
    url: &'static str,
    sink: &mut Sink,
) -> crate::api::ordinary_leaderboard_options::BoundLeaderboardOptions<'static, ()> {
    let child = options_child(
        target,
        url,
        OrdinaryOptionsAuthMount::Leaderboards,
        Scenario::Valid,
        sink,
    );
    let before = sink.events.len();
    let child = settle_ordinary_options_child(
        child,
        drained(),
        || panic!("leaderboard child sampled status before its gate"),
        sink,
    )
    .unwrap()
    .expect("leaderboard child retained");
    assert_eq!(sink.events.len(), before);
    match select_leaderboard_options(child) {
        Ok(selected) => selected,
        Err(_) => panic!("leaderboard selector rejected {target}"),
    }
}

/// Features and public leaderboard preflights finish before private auth or gates.
#[test]
fn ordinary_late_options_preserve_public_and_cors_precedence() {
    // compare the exact feature response plus every installed wildcard CORS shortcut
    for (id, target, origin, requested_method) in [
        ("features-me-no-origin", "/api/features/me", None, None),
        (
            "features-me-slash-post-preflight",
            "/api/features/me/",
            Some("https://cross-site.invalid"),
            Some("POST"),
        ),
        (
            "features-me-unknown-delete-preflight",
            "/api/features/me/unknown",
            Some("https://cross-site.invalid"),
            Some("DELETE"),
        ),
        (
            "features-me-unknown-no-origin",
            "/api/features/me/unknown",
            None,
            None,
        ),
        (
            "public-terminal-preflight",
            "/api/leaderboards/terminals/123",
            Some("https://cross-site.invalid"),
            Some("GET"),
        ),
        (
            "public-vessel-malformed-preflight",
            "/api/leaderboards/vessels/%ZZ",
            Some("https://cross-site.invalid"),
            Some("GET"),
        ),
        (
            "automatic-disable-preflight",
            "/api/leaderboards/automatic/disable",
            Some("https://cross-site.invalid"),
            Some("POST"),
        ),
        (
            "automatic-malformed-preflight",
            "/api/leaderboards/automatic/enrollments/%ZZ/health",
            Some("https://cross-site.invalid"),
            Some("PUT"),
        ),
        (
            "public-terminal-enabled-no-origin",
            "/api/leaderboards/terminals/123",
            None,
            None,
        ),
        (
            "public-terminal-disabled-no-origin",
            "/api/leaderboards/terminals/123",
            None,
            None,
        ),
        (
            "automatic-disable-originless-cors",
            "/api/leaderboards/automatic/disable",
            None,
            None,
        ),
    ] {
        let mut sink = Sink::default();
        assert!(matches!(
            pick(target, origin, requested_method, &mut sink),
            NonAdminOrdinaryIntake::Written
        ));
        assert_late_options_wire(id, &sink.events);
    }
}

/// Missing application identity stops before private cache and subject admission.
#[test]
fn ordinary_leaderboard_options_reject_missing_auth_before_gate() {
    let target = "/api/leaderboards/account";
    let mut sink = Sink::default();
    let NonAdminOrdinaryIntake::OptionsAuth(selected) = pick(target, None, None, &mut sink) else {
        panic!("missing leaderboard auth owner")
    };
    assert_eq!(selected.mount(), OrdinaryOptionsAuthMount::Leaderboards);
    let mut effects = Effects {
        mode: AuthMode::Required,
        scenario: Scenario::Missing,
        events: Vec::new(),
    };
    let samples = Cell::new(0);
    let result = settle(selected.execute(
        drained(),
        |_| {
            input(
                "https://ferry.fyi/api/leaderboards/account",
                Scenario::Missing,
            )
        },
        &mut effects,
        error_hints,
        || {
            samples.set(samples.get() + 1);
            status()
        },
        &mut sink,
    ))
    .unwrap();
    assert!(result.is_none());
    assert_eq!(effects.events, ["validate"]);
    assert_eq!(samples.get(), 1);
    assert_late_options_wire("account-missing-jwt", &sink.events);
}

/// Private leaderboard OPTIONS run only the parent gates before route settlement.
#[test]
fn ordinary_leaderboard_options_match_installed_gate_and_router_wires() {
    // cover enabled methods, gate precedence, malformed parameters and generic misses
    for (id, target, url, parent, expected_samples) in [
        (
            "account-enabled",
            "/api/leaderboards/account",
            "https://ferry.fyi/api/leaderboards/account",
            Ok(true),
            0,
        ),
        (
            "preferences-enabled",
            "/api/leaderboards/preferences",
            "https://ferry.fyi/api/leaderboards/preferences",
            Ok(true),
            0,
        ),
        (
            "preferences-lookalike-enabled",
            "/api/leaderboards/preferences-lookalike",
            "https://ferry.fyi/api/leaderboards/preferences-lookalike",
            Ok(true),
            1,
        ),
        (
            "checkin-status-enabled",
            "/api/leaderboards/checkins/terminals/123/status",
            "https://ferry.fyi/api/leaderboards/checkins/terminals/123/status",
            Ok(true),
            0,
        ),
        (
            "checkin-malformed-after-gate",
            "/api/leaderboards/checkins/terminals/%ZZ/status",
            "https://ferry.fyi/api/leaderboards/checkins/terminals/%ZZ/status",
            Ok(true),
            1,
        ),
        (
            "checkin-miss-enabled",
            "/api/leaderboards/checkins/unknown",
            "https://ferry.fyi/api/leaderboards/checkins/unknown",
            Ok(true),
            1,
        ),
        (
            "account-parent-disabled",
            "/api/leaderboards/account",
            "https://ferry.fyi/api/leaderboards/account",
            Ok(false),
            1,
        ),
        (
            "account-parent-gate-throw",
            "/api/leaderboards/account",
            "https://ferry.fyi/api/leaderboards/account",
            Err(Failure {
                status: None,
                challenge: None,
            }),
            1,
        ),
        (
            "checkins-terminals-post-enabled",
            "/api/leaderboards/checkins/terminals",
            "https://ferry.fyi/api/leaderboards/checkins/terminals",
            Ok(true),
            0,
        ),
        (
            "checkins-vessels-post-enabled",
            "/api/leaderboards/checkins/vessels",
            "https://ferry.fyi/api/leaderboards/checkins/vessels",
            Ok(true),
            0,
        ),
        (
            "checkin-malformed-parent-disabled",
            "/api/leaderboards/checkins/terminals/%ZZ/status",
            "https://ferry.fyi/api/leaderboards/checkins/terminals/%ZZ/status",
            Ok(false),
            1,
        ),
    ] {
        let mut sink = Sink::default();
        let selected = leaderboard_options(target, url, &mut sink);
        let mut admission = LeaderboardAdmission {
            parent: Some(parent),
            trace: Vec::new(),
        };
        let samples = Cell::new(0);
        let result = settle(selected.settle(
            drained(),
            &mut admission,
            error_hints,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(admission.trace, ["leaderboards"], "{id}");
        assert_eq!(samples.get(), expected_samples, "{id}");
        assert_late_options_wire(id, &sink.events);
    }
}

/// Resolve one installed environment-specific OPTIONS observation.
fn environment_options_oracle(id: &str) -> Vec<&'static str> {
    let fields: Vec<_> = include_str!("../http/ordinary_options_environment_node_oracle.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(name, _)| name == id))
        .unwrap_or_else(|| panic!("missing environment options case {id}"))
        .split('\t')
        .collect();
    assert_eq!(fields.len(), 30, "{id}");
    fields
}

/// Project replacement and append operations as one Node-compatible header value.
fn combined_header(events: &[Event], name: BufferedHeaderName) -> String {
    let mut values = Vec::new();
    // replay only operations targeting this exact typed header
    for event in events {
        match event {
            Event::Set(found, value) if *found == name => {
                values.clear();
                values.push(value.as_str());
            }
            Event::Append(found, value) if *found == name => values.push(value.as_str()),
            Event::Remove(found) if *found == name => values.clear(),
            _ => {}
        }
    }
    if values.is_empty() {
        "-".into()
    } else {
        values.join(",")
    }
}

/// Return the trusted runtime label used by the independent fixture.
const fn environment_name(environment: OrdinaryRuntimeEnvironment) -> &'static str {
    match environment {
        OrdinaryRuntimeEnvironment::Production => "production",
        OrdinaryRuntimeEnvironment::Development => "development",
        OrdinaryRuntimeEnvironment::Test => "test",
        OrdinaryRuntimeEnvironment::Other => "other",
    }
}

/// Compare one Rust environment route with the complete installed wire projection.
fn assert_environment_options_wire(
    id: &str,
    environment: OrdinaryRuntimeEnvironment,
    events: &[Event],
) {
    use BufferedHeaderName as Name;
    let fields = environment_options_oracle(id);
    let status: u16 = fields[1].parse().unwrap();
    assert_eq!(
        events
            .iter()
            .filter_map(|event| match event {
                Event::Status(status) => Some(*status),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status],
        "{id}"
    );
    let bytes = match events.last() {
        Some(Event::End(None)) => "-".into(),
        Some(Event::End(Some(body))) => {
            let mut hex = String::new();
            // retain raw refusal and envelope byte order
            for byte in body {
                write!(&mut hex, "{byte:02x}").unwrap();
            }
            hex
        }
        _ => panic!("missing environment options terminal for {id}"),
    };
    assert_eq!(bytes, fields[3], "{id}");
    let vary = events.iter().find_map(|event| match event {
        Event::Vary(value) => Some(value.as_str()),
        _ => None,
    });
    assert_eq!(vary.unwrap_or("-"), fields[16], "{id}");
    // preserve repeated limiter fields in their source append order
    for (column, name) in [
        (2, Name::Allow),
        (4, Name::ContentType),
        (5, Name::ContentLength),
        (6, Name::Etag),
        (7, Name::CacheControl),
        (8, Name::CdnCacheControl),
        (9, Name::SurrogateControl),
        (10, Name::XRobotsTag),
        (11, Name::WwwAuthenticate),
        (12, Name::RateLimit),
        (13, Name::RateLimitPolicy),
        (14, Name::RetryAfter),
        (15, Name::AccessControlAllowOrigin),
        (17, Name::AccessControlAllowMethods),
        (18, Name::AccessControlAllowHeaders),
        (19, Name::PermissionsPolicy),
        (20, Name::ReferrerPolicy),
        (21, Name::ContentSecurityPolicy),
        (22, Name::XFrameOptions),
        (23, Name::StrictTransportSecurity),
        (24, Name::XContentTypeOptions),
        (29, Name::ContentSecurityPolicyReportOnly),
    ] {
        assert_eq!(
            combined_header(events, name),
            fields[column],
            "{id} {name:?}"
        );
    }
    assert_eq!(fields[27], environment_name(environment), "{id}");
    assert!(!fields[28].contains("method-effect:"), "{id}");
}

/// Build the exact trusted camera limiter input used by the installed fixture.
fn camera_rate_input() -> OrdinaryApiRateInput {
    OrdinaryApiRateInput {
        partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
        now_ms: 1_000,
        partition_digest: [0x5a, 0xc5, 0xf1, 0x93, 0xcf, 0x05],
    }
}

/// Retain one development camera request after application and owner authorization.
fn verified_development_camera(
    target: &'static str,
    url: &'static str,
    sink: &mut Sink,
) -> crate::api::owner_admin_options::VerifiedOwnerAdminOptions<'static, ()> {
    let child = options_child_in_environment(
        target,
        url,
        OrdinaryOptionsAuthMount::Admin,
        Scenario::Valid,
        OrdinaryRuntimeEnvironment::Development,
        sink,
    );
    let selected = match select_owner_admin_options(child) {
        Ok(selected) => selected,
        Err(_) => panic!("development camera owner selector rejected {target}"),
    };
    let effects = OwnerEffects::new(OwnerOutcome::Owner);
    let retained = settle(selected.settle(
        drained(),
        &OwnerAuthorizer::new(),
        &effects,
        || panic!("verified camera carrier sampled status"),
        sink,
    ))
    .unwrap()
    .expect("verified camera carrier");
    assert_eq!(effects.trace(), "userinfo");
    retained
}

/// Public debug and inactive environment routes settle without auth or owner effects.
#[test]
fn ordinary_environment_options_preserve_public_and_inactive_precedence() {
    // compare public development routes and every wrong-environment fallback
    for (id, target, environment) in [
        (
            "dev-debug-camera-guard",
            "/api/debug/camera-detection/camera-detection-areas.json",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            "dev-debug-camera-malformed",
            "/api/debug/camera-detection/%ZZ",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            "dev-debug-alert",
            "/api/debug/alert",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            "dev-debug-alert-slash",
            "/api/debug/alert/",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            "dev-debug-alert-lookalike",
            "/api/debug/alerting",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            "prod-debug-inactive",
            "/api/debug/camera-detection/camera-detection-areas.json",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "test-debug-inactive",
            "/api/debug/alert",
            OrdinaryRuntimeEnvironment::Test,
        ),
    ] {
        let mut sink = Sink::default();
        assert!(matches!(
            pick_in_environment(target, None, None, environment, &mut sink),
            NonAdminOrdinaryIntake::Written
        ));
        assert_environment_options_wire(id, environment, &sink.events);
    }
}

/// Inactive administrator registrations still require application and owner authorization.
#[test]
fn ordinary_inactive_admin_options_fail_after_owner() {
    // wrong-environment admin children settle only after both identity boundaries
    for (id, target, url, environment) in [
        (
            "prod-confirmed-action-inactive",
            "/api/admin/__test/confirmed-safe-action",
            "https://ferry.fyi/api/admin/__test/confirmed-safe-action",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "dev-confirmed-action-inactive",
            "/api/admin/__test/confirmed-safe-action",
            "https://ferry.fyi/api/admin/__test/confirmed-safe-action",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            "prod-camera-inactive",
            "/api/admin/camera-detection/ai",
            "https://ferry.fyi/api/admin/camera-detection/ai",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "test-camera-inactive",
            "/api/admin/camera-detection/ai",
            "https://ferry.fyi/api/admin/camera-detection/ai",
            OrdinaryRuntimeEnvironment::Test,
        ),
    ] {
        let mut sink = Sink::default();
        let child = options_child_in_environment(
            target,
            url,
            OrdinaryOptionsAuthMount::Admin,
            Scenario::Valid,
            environment,
            &mut sink,
        );
        let selected = match select_owner_admin_options(child) {
            Ok(selected) => selected,
            Err(_) => panic!("inactive admin owner selector"),
        };
        let effects = OwnerEffects::new(OwnerOutcome::Owner);
        let samples = Cell::new(0);
        let result = settle(selected.settle(
            drained(),
            &OwnerAuthorizer::new(),
            &effects,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(effects.trace(), "userinfo", "{id}");
        assert_eq!(samples.get(), 1, "{id}");
        assert_environment_options_wire(id, environment, &sink.events);
    }
}

/// Test-only admin confirmation OPTIONS settle after owner verification, not method effects.
#[test]
fn ordinary_test_admin_options_match_confirmed_action_wires() {
    // exercise the exact registration, optional slash and child miss
    for (id, target, url, expected_samples) in [
        (
            "test-confirmed-action",
            "/api/admin/__test/confirmed-safe-action",
            "https://ferry.fyi/api/admin/__test/confirmed-safe-action",
            0,
        ),
        (
            "test-confirmed-action-slash",
            "/api/admin/__test/confirmed-safe-action/",
            "https://ferry.fyi/api/admin/__test/confirmed-safe-action/",
            0,
        ),
        (
            "test-confirmed-action-lookalike",
            "/api/admin/__test/confirmed-safe-action/extra",
            "https://ferry.fyi/api/admin/__test/confirmed-safe-action/extra",
            1,
        ),
    ] {
        let mut sink = Sink::default();
        let child = options_child_in_environment(
            target,
            url,
            OrdinaryOptionsAuthMount::Admin,
            Scenario::Valid,
            OrdinaryRuntimeEnvironment::Test,
            &mut sink,
        );
        let selected = match select_owner_admin_options(child) {
            Ok(selected) => selected,
            Err(_) => panic!("test admin owner selector"),
        };
        let effects = OwnerEffects::new(OwnerOutcome::Owner);
        let samples = Cell::new(0);
        let result = settle(selected.settle(
            drained(),
            &OwnerAuthorizer::new(),
            &effects,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ))
        .unwrap();
        assert!(result.is_none());
        assert_eq!(effects.trace(), "userinfo", "{id}");
        assert_eq!(samples.get(), expected_samples, "{id}");
        assert_environment_options_wire(id, OrdinaryRuntimeEnvironment::Test, &sink.events);
    }
}

/// Development camera OPTIONS keep limiter order before route matching and fallbacks.
#[test]
fn ordinary_development_camera_options_match_shared_rate_wires() {
    let limits = CameraDiagnosticRateLimits::default();
    // share one process limiter in the independent fixture's exact request order
    for (id, target, url, expected_samples) in [
        (
            "dev-camera-ai",
            "/api/admin/camera-detection/ai",
            "https://ferry.fyi/api/admin/camera-detection/ai",
            0,
        ),
        (
            "dev-camera-debugger",
            "/api/admin/camera-detection/camera-detection-areas.json",
            "https://ferry.fyi/api/admin/camera-detection/camera-detection-areas.json",
            0,
        ),
        (
            "dev-camera-capture-runs",
            "/api/admin/camera-detection/capture-runs",
            "https://ferry.fyi/api/admin/camera-detection/capture-runs",
            0,
        ),
        (
            "dev-camera-ai-malformed",
            "/api/admin/camera-detection/ai/runs/%ZZ",
            "https://ferry.fyi/api/admin/camera-detection/ai/runs/%ZZ",
            1,
        ),
        (
            "dev-camera-lookalike",
            "/api/admin/camera-detection/unknown",
            "https://ferry.fyi/api/admin/camera-detection/unknown",
            1,
        ),
    ] {
        let mut sink = Sink::default();
        let selected = verified_development_camera(target, url, &mut sink);
        let samples = Cell::new(0);
        let result = selected
            .settle_camera(
                drained(),
                &limits,
                camera_rate_input(),
                || {
                    samples.set(samples.get() + 1);
                    status()
                },
                &mut sink,
            )
            .unwrap();
        assert!(result.is_none());
        assert_eq!(samples.get(), expected_samples, "{id}");
        assert_environment_options_wire(id, OrdinaryRuntimeEnvironment::Development, &sink.events);
    }
}

/// Auth and owner refusals stop before either development camera limiter.
#[test]
fn ordinary_development_camera_options_refuse_before_rate() {
    let target = "/api/admin/camera-detection/ai";
    // missing application identity never reaches owner or camera accounting
    let mut auth_sink = Sink::default();
    let NonAdminOrdinaryIntake::OptionsAuth(selected) = pick_in_environment(
        target,
        None,
        None,
        OrdinaryRuntimeEnvironment::Development,
        &mut auth_sink,
    ) else {
        panic!("development camera auth owner")
    };
    let mut auth = Effects {
        mode: AuthMode::Required,
        scenario: Scenario::Missing,
        events: Vec::new(),
    };
    let result = settle(selected.execute(
        drained(),
        |_| {
            input(
                "https://ferry.fyi/api/admin/camera-detection/ai",
                Scenario::Missing,
            )
        },
        &mut auth,
        error_hints,
        status,
        &mut auth_sink,
    ))
    .unwrap();
    assert!(result.is_none());
    assert_eq!(auth.events, ["validate"]);
    assert_environment_options_wire(
        "dev-camera-auth-denied",
        OrdinaryRuntimeEnvironment::Development,
        &auth_sink.events,
    );

    // a verified foreign identity stops at the owner boundary without camera headers
    let mut owner_sink = Sink::default();
    let child = options_child_in_environment(
        target,
        "https://ferry.fyi/api/admin/camera-detection/ai",
        OrdinaryOptionsAuthMount::Admin,
        Scenario::Valid,
        OrdinaryRuntimeEnvironment::Development,
        &mut owner_sink,
    );
    let selected = match select_owner_admin_options(child) {
        Ok(selected) => selected,
        Err(_) => panic!("development camera owner selector"),
    };
    let owner = OwnerEffects::new(OwnerOutcome::Denied);
    let result = settle(selected.settle(
        drained(),
        &OwnerAuthorizer::new(),
        &owner,
        status,
        &mut owner_sink,
    ))
    .unwrap();
    assert!(result.is_none());
    assert_eq!(owner.trace(), "userinfo");
    assert_environment_options_wire(
        "dev-camera-owner-denied",
        OrdinaryRuntimeEnvironment::Development,
        &owner_sink.events,
    );
}

/// Camera limiters preserve repeat counts and exact raw refusal ownership.
#[test]
fn ordinary_development_camera_options_enforce_bounded_rates() {
    let target = "/api/admin/camera-detection/ai";
    let url = "https://ferry.fyi/api/admin/camera-detection/ai";
    let pair_limits = CameraDiagnosticRateLimits::default();
    // two requests share one limiter and consume consecutive AI credits
    for id in ["dev-ai-rate-pair-first", "dev-ai-rate-pair-second"] {
        let mut sink = Sink::default();
        let selected = verified_development_camera(target, url, &mut sink);
        assert!(
            selected
                .settle_camera(
                    drained(),
                    &pair_limits,
                    camera_rate_input(),
                    || panic!("admitted AI pair sampled status"),
                    &mut sink,
                )
                .unwrap()
                .is_none()
        );
        assert_environment_options_wire(id, OrdinaryRuntimeEnvironment::Development, &sink.events);
    }

    let ai_limits = CameraDiagnosticRateLimits::default();
    // consume the full independent AI minute before the selected raw refusal
    for _ in 0..120 {
        assert!(
            ai_limits
                .admit(
                    CameraDiagnosticRatePath::OwnerAi,
                    camera_rate_input().partition,
                    1_000,
                    [0x5a, 0xc5, 0xf1, 0x93, 0xcf, 0x05],
                )
                .admitted
        );
    }
    let mut ai_sink = Sink::default();
    let selected = verified_development_camera(target, url, &mut ai_sink);
    assert!(
        selected
            .settle_camera(
                drained(),
                &ai_limits,
                camera_rate_input(),
                || panic!("raw AI rate refusal sampled status"),
                &mut ai_sink,
            )
            .unwrap()
            .is_none()
    );
    assert_environment_options_wire(
        "dev-ai-rate-exhausted",
        OrdinaryRuntimeEnvironment::Development,
        &ai_sink.events,
    );

    let debugger_limits = CameraDiagnosticRateLimits::default();
    // consume sixty traversals so the next AI credit precedes a debugger refusal
    for _ in 0..60 {
        assert!(
            debugger_limits
                .admit(
                    CameraDiagnosticRatePath::OwnerDebugger,
                    camera_rate_input().partition,
                    1_000,
                    [0x5a, 0xc5, 0xf1, 0x93, 0xcf, 0x05],
                )
                .admitted
        );
    }
    let mut debugger_sink = Sink::default();
    let selected = verified_development_camera(
        "/api/admin/camera-detection/camera-detection-areas.json",
        "https://ferry.fyi/api/admin/camera-detection/camera-detection-areas.json",
        &mut debugger_sink,
    );
    assert!(
        selected
            .settle_camera(
                drained(),
                &debugger_limits,
                camera_rate_input(),
                || panic!("raw debugger rate refusal sampled status"),
                &mut debugger_sink,
            )
            .unwrap()
            .is_none()
    );
    assert_environment_options_wire(
        "dev-debugger-rate-exhausted",
        OrdinaryRuntimeEnvironment::Development,
        &debugger_sink.events,
    );
}
