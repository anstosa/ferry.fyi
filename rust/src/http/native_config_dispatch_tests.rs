//! Join the exact config permit, access sequence, adapters and output validator.

use super::super::super::{
    body_policy::{
        BodyMeta, ContentCoding, DeclaredLength, native_checkin_policy::AutomaticCheckinNativeScope,
    },
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    native_configuration::{
        NativeConfigurationField, NativeConfigurationString, ParsedNativeConfigurationUrl,
    },
    native_ingress_gate::{
        NativeBodyFreePermit, NativeEndpoint, NativeIngressDecision, NativeIngressHead,
        NativeIngressPolicy, gate_native_ingress,
    },
    rate_limit::{LimitHit, NativeLimit},
};
use super::super::{
    NativeAuthenticationContext, NativeAuthenticationResult, NativePlatform, NativeRateKey,
    NativeRateObservation,
};
use super::*;
use std::{
    cell::{Cell, RefCell},
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

const BEARER: &str = "Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";
const CONTENT_HASH: &str = "dab45c3de35923bea63f9fb19e4b6cc919dfc3091f46f7aa46fbdbb4902fb3de";
const CANONICAL_REGION: &[u8] = br#"[{"latitudeE7":473000000,"longitudeE7":-1225000000,"radiusMillimeters":304800,"terminalId":"1"}]"#;
const CONTROLLER_SOURCE: &str =
    include_str!("../../../server/controllers/api/leaderboardAutomaticNative.ts");

#[derive(Clone, Copy)]
enum Scenario {
    Success,
    InvalidOutput,
    MissingTrustedOrigin,
    StatuslessFailure,
    MalformedFailure,
    TooLargeFailure,
    AccessUnavailable,
}

struct ConfigPorts<'a> {
    url_calls: &'a Cell<u64>,
    digest_calls: &'a Cell<u64>,
}

impl NativeConfigurationPorts for ConfigPorts<'_> {
    type DigestError = ();

    /// Parse only the exact inert trusted origin and native endpoint fixtures.
    fn parse_url(&self, input: &str) -> Option<ParsedNativeConfigurationUrl> {
        self.url_calls.set(self.url_calls.get() + 1);
        let path = input.strip_prefix("https://ferry.fyi")?;
        // WHATWG origins expose one canonical root pathname
        let pathname = match path {
            "" => "/",
            value => value,
        };
        Some(ParsedNativeConfigurationUrl {
            protocol: "https:".into(),
            origin: "https://ferry.fyi".into(),
            pathname: pathname.into(),
            search: String::new(),
            hash: String::new(),
            username: String::new(),
            password: String::new(),
        })
    }

    /// Supply one real reviewed SHA-256 known-answer vector without a fallback digest.
    fn sha256(&self, input: &[u8]) -> Result<[u8; 32], Self::DigestError> {
        self.digest_calls.set(self.digest_calls.get() + 1);
        assert_eq!(input, CANONICAL_REGION);
        Ok(decode_digest(CONTENT_HASH))
    }
}

struct Fixture<'a> {
    scenario: Scenario,
    trace: &'a RefCell<Vec<&'static str>>,
    handler_calls: &'a Cell<u64>,
}

impl NativeAccessEffects for Fixture<'_> {
    /// Record each reached limiter stage without external state.
    fn take_slot(&mut self, stage: NativeLimit, _: NativeRateKey<'_>) -> NativeRateObservation {
        let step = match stage {
            NativeLimit::IpBurst => "ip-burst",
            NativeLimit::IpDaily => "ip-daily",
            NativeLimit::EnrollmentBurst => "enrollment-burst",
            NativeLimit::EnrollmentDaily => "enrollment-daily",
        };
        self.trace.borrow_mut().push(step);
        NativeRateObservation {
            hit: LimitHit {
                limit: 2,
                used: 1,
                reset_at_ms: 10_000,
            },
            now_ms: 0,
            effective_window_ms: 10_000,
            key_digest_prefix: [0; 6],
        }
    }

    /// Authenticate only the generated config scope with inert verified context.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        _: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        assert_eq!(scope, AutomaticCheckinNativeScope::ConfigRead);
        self.trace.borrow_mut().push("verify");
        // preserve an access outage before any config handler invocation
        if matches!(self.scenario, Scenario::AccessUnavailable) {
            return ready(NativeAuthenticationResult::Unavailable);
        }
        ready(NativeAuthenticationResult::Authenticated(
            NativeAuthenticationContext {
                enrollment_id: "enrollment".into(),
                limiter_digest: "a".repeat(64),
                platform: Some(NativePlatform::Android),
                scopes: vec![scope],
                server_policy_generation: Some(7.0),
                subject: "subject".into(),
            },
        ))
    }
}

impl NativeConfigEffects for Fixture<'_> {
    /// Consume verified authorization once and return only the selected synthetic outcome.
    fn get_config(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<NativeConfigHandlerResponse, NativeConfigEffectFailure>> + Send
    {
        assert_eq!(authorization.operation(), NativeAccessOperation::Config);
        assert_eq!(authorization.generation(), 7);
        let context = authorization.into_context();
        assert_eq!(context.server_policy_generation, Some(7.0));
        self.handler_calls.set(self.handler_calls.get() + 1);
        self.trace.borrow_mut().push("handler");
        // preserve only the three exact error-handler classes
        match self.scenario {
            Scenario::StatuslessFailure => {
                return ready(Err(NativeConfigEffectFailure::Statusless));
            }
            Scenario::MalformedFailure => {
                return ready(Err(NativeConfigEffectFailure::MalformedPayload));
            }
            Scenario::TooLargeFailure => {
                return ready(Err(NativeConfigEffectFailure::PayloadTooLarge));
            }
            _ => {}
        }
        ready(Ok(NativeConfigHandlerResponse::Decoded(config_value(
            matches!(self.scenario, Scenario::InvalidOutput),
        ))))
    }
}

/// Construct one UTF-8 decoded string fixture.
const fn text(value: &'static str) -> NativeConfigurationValue<'static> {
    NativeConfigurationValue::String(NativeConfigurationString::Utf8(value))
}

/// Construct one numeric decoded fixture.
const fn numeric(value: f64) -> NativeConfigurationValue<'static> {
    NativeConfigurationValue::Number(value)
}

/// Construct one arena-backed exact object.
fn object(fields: Vec<NativeConfigurationField<'static>>) -> NativeConfigurationValue<'static> {
    NativeConfigurationValue::Object(Box::leak(fields.into_boxed_slice()))
}

/// Construct one arena-backed exact array.
fn array(values: Vec<NativeConfigurationValue<'static>>) -> NativeConfigurationValue<'static> {
    NativeConfigurationValue::Array(Box::leak(values.into_boxed_slice()))
}

/// Construct one named decoded field.
const fn field(
    key: &'static str,
    value: NativeConfigurationValue<'static>,
) -> NativeConfigurationField<'static> {
    NativeConfigurationField { key, value }
}

/// Build one complete config response, optionally corrupting only its schema.
fn config_value(invalid: bool) -> NativeConfigurationValue<'static> {
    // only the invalid-output scenario changes the exact schema literal
    let schema_version = match invalid {
        true => 2.0,
        false => 1.0,
    };
    let detectors = object(vec![
        field("terminalEnabled", NativeConfigurationValue::Boolean(true)),
        field("vesselEnabled", NativeConfigurationValue::Boolean(false)),
    ]);
    let parameters = object(vec![
        field("candidateRetentionMs", numeric(43_200_000.0)),
        field("fleetContextMaxAgeMs", numeric(120_000.0)),
        field("futureToleranceMs", numeric(30_000.0)),
        field("maxLocationAccuracyMillimeters", numeric(100_000.0)),
        field("maxPendingCandidates", numeric(24.0)),
    ]);
    let region = object(vec![
        field("configGeneration", numeric(7.0)),
        field("latitudeE7", numeric(473_000_000.0)),
        field("longitudeE7", numeric(-1_225_000_000.0)),
        field("radiusMillimeters", numeric(304_800.0)),
        field("terminalId", text("1")),
    ]);
    let urls = object(vec![
        field(
            "candidates",
            text("https://ferry.fyi/api/leaderboards/native/candidates"),
        ),
        field(
            "config",
            text("https://ferry.fyi/api/leaderboards/native/config"),
        ),
        field(
            "enrollment",
            text("https://ferry.fyi/api/leaderboards/native/enrollment"),
        ),
        field(
            "status",
            text("https://ferry.fyi/api/leaderboards/native/status"),
        ),
    ]);
    object(vec![
        field("configGeneration", numeric(7.0)),
        field("contentHash", text(CONTENT_HASH)),
        field("detectors", detectors),
        field("generatedAtMs", numeric(1_720_000_000_000.0)),
        field("parameters", parameters),
        field("regions", array(vec![region])),
        field("schemaVersion", numeric(schema_version)),
        field("serverPolicyGeneration", numeric(9.0)),
        field("serverTimeMs", numeric(1_720_000_001_000.0)),
        field("urls", urls),
    ])
}

/// Decode one reviewed test digest without adding runtime hash behavior.
fn decode_digest(value: &str) -> [u8; 32] {
    let mut output = [0_u8; 32];
    // decode each fixed hexadecimal pair for the test-only adapter result
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        output[index] = (nibble(pair[0]) << 4) | nibble(pair[1]);
    }
    output
}

/// Decode one lowercase hexadecimal nibble from the reviewed digest.
const fn nibble(value: u8) -> u8 {
    match value {
        b'0'..=b'9' => value - b'0',
        b'a'..=b'f' => value - b'a' + 10,
        _ => panic!("reviewed digest remains lowercase hexadecimal"),
    }
}

/// Exercise the real guarded route to obtain one exact body-free permit.
fn guarded_permit(endpoint: &str) -> NativeBodyFreePermit {
    let target = match endpoint {
        "config" => "/api/leaderboards/native/config",
        "status" => "/api/leaderboards/native/status",
        _ => panic!("fixture endpoint must be body-free"),
    };
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "GET",
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let NativeIngressDecision::Endpoint(NativeEndpoint::BodyFree(permit)) = gate_native_ingress(
        &ingress,
        NativeIngressHead {
            browser_origin: None,
            content_encoding: None,
            body: BodyMeta {
                has_body: false,
                application_json: false,
                charset: None,
                declared: DeclaredLength::Absent,
                coding: ContentCoding::Identity,
            },
        },
        NativeIngressPolicy {
            enforce_https: true,
            enforce_origin: true,
            normalized_origin: Some("https://ferry.fyi"),
        },
    ) else {
        panic!("guarded body-free permit expected");
    };
    permit
}

/// Complete one immediately ready fixture future without a runtime.
fn complete<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("fixture must complete immediately"),
    }
}

struct Observation {
    dispatch: Result<NativeConfigDispatchReport, WrongNativeConfigEndpoint>,
    trace: Vec<&'static str>,
    handler_calls: u64,
    url_calls: u64,
    digest_calls: u64,
}

/// Run one guarded config scenario with complete effect observation.
fn run(endpoint: &str, scenario: Scenario) -> Observation {
    let trace = RefCell::new(vec![]);
    let handler_calls = Cell::new(0);
    let url_calls = Cell::new(0);
    let digest_calls = Cell::new(0);
    let mut fixture = Fixture {
        scenario,
        trace: &trace,
        handler_calls: &handler_calls,
    };
    let ports = ConfigPorts {
        url_calls: &url_calls,
        digest_calls: &digest_calls,
    };
    let trusted_origin = match scenario {
        Scenario::MissingTrustedOrigin => None,
        _ => Some("https://ferry.fyi"),
    };
    let dispatch = complete(dispatch_native_config(
        guarded_permit(endpoint),
        IpPartition::from_trusted_text("192.0.2.22").unwrap(),
        Some(BEARER),
        trusted_origin,
        &ports,
        &mut fixture,
    ));
    Observation {
        dispatch,
        trace: trace.into_inner(),
        handler_calls: handler_calls.get(),
        url_calls: url_calls.get(),
        digest_calls: digest_calls.get(),
    }
}

/// Reject another body-free subtype before every access, adapter or handler effect.
#[test]
fn wrong_endpoint_has_no_effects() {
    let observed = run("status", Scenario::Success);
    assert!(matches!(observed.dispatch, Err(WrongNativeConfigEndpoint)));
    assert!(observed.trace.is_empty());
    assert_eq!(observed.handler_calls, 0);
    assert_eq!((observed.url_calls, observed.digest_calls), (0, 0));
}

/// Return only an owned validated config at 200 after all four access stages.
#[test]
fn exact_success_preserves_validated_config_and_rate_headers() {
    let observed = run("config", Scenario::Success);
    let report = observed.dispatch.unwrap();
    let (result, rate_headers) = report.into_parts();
    let report = NativeConfigDispatchReport::test_report(result, rate_headers);
    let (result, rate_headers) = report.into_parts();
    let success = result.unwrap();
    assert_eq!(success.status(), 200);
    assert_eq!(success.config.config_generation, 7);
    assert_eq!(success.config.server_policy_generation, 9);
    assert_eq!(success.config.regions[0].terminal_id, "1");
    assert_eq!(
        success.config.urls.config,
        "https://ferry.fyi/api/leaderboards/native/config"
    );
    assert_eq!(rate_headers.iter().flatten().count(), 4);
    assert_eq!(observed.handler_calls, 1);
    assert_eq!((observed.url_calls, observed.digest_calls), (5, 1));
    assert_eq!(
        observed.trace,
        [
            "ip-burst",
            "ip-daily",
            "verify",
            "enrollment-burst",
            "enrollment-daily",
            "handler"
        ]
    );
}

/// Treat invalid output and absent trusted configuration as authenticated 503s.
#[test]
fn invalid_output_and_missing_origin_use_verified_generation() {
    // both cases consume the handler exactly once but emit no raw service value
    for scenario in [Scenario::InvalidOutput, Scenario::MissingTrustedOrigin] {
        let observed = run("config", scenario);
        let report = observed.dispatch.unwrap();
        let (result, rate_headers) = report.into_parts();
        let refusal = result.err().unwrap();
        assert_eq!(refusal.status, 503);
        assert_eq!(refusal.code, NativeAccessCode::NativeInternalError);
        assert_eq!(refusal.server_policy_generation, Some(7));
        assert!(!refusal.bearer_challenge);
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        assert_eq!(observed.handler_calls, 1);
        assert_eq!((observed.url_calls, observed.digest_calls), (0, 0));
    }
}

/// Preserve statusless 500 and sanitized 400/413 handler failure classes.
#[test]
fn handler_failures_preserve_status_and_generation_policy() {
    // map only exact known classes without handler data or invented generations
    for (scenario, status, code, generation) in [
        (
            Scenario::StatuslessFailure,
            500,
            NativeAccessCode::NativeInternalError,
            Some(7),
        ),
        (
            Scenario::MalformedFailure,
            400,
            NativeAccessCode::NativeOutcome(AutomaticCheckinOutcome::MalformedPayload),
            None,
        ),
        (
            Scenario::TooLargeFailure,
            413,
            NativeAccessCode::NativeOutcome(AutomaticCheckinOutcome::PayloadTooLarge),
            None,
        ),
    ] {
        let observed = run("config", scenario);
        let report = observed.dispatch.unwrap();
        let (result, rate_headers) = report.into_parts();
        let refusal = result.err().unwrap();
        assert_eq!((refusal.status, refusal.code), (status, code));
        assert_eq!(refusal.server_policy_generation, generation);
        assert!(!refusal.bearer_challenge);
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        assert_eq!(observed.handler_calls, 1);
        assert_eq!((observed.url_calls, observed.digest_calls), (0, 0));
    }
}

/// Keep access outage distinct from handler failure and skip every later effect.
#[test]
fn access_outage_stops_before_config_handler() {
    let observed = run("config", Scenario::AccessUnavailable);
    let report = observed.dispatch.unwrap();
    let (result, rate_headers) = report.into_parts();
    let refusal = result.err().unwrap();
    assert_eq!(refusal.status, 503);
    assert_eq!(refusal.code, NativeAccessCode::NativeInternalError);
    assert_eq!(refusal.server_policy_generation, None);
    assert_eq!(rate_headers.iter().flatten().count(), 2);
    assert_eq!(observed.trace, ["ip-burst", "ip-daily", "verify"]);
    assert_eq!(observed.handler_calls, 0);
    assert_eq!((observed.url_calls, observed.digest_calls), (0, 0));
}

/// Bind config validation and handler errors to the current TypeScript controller.
#[test]
fn source_contract_keeps_config_validation_and_error_classes() {
    assert!(CONTROLLER_SOURCE.contains("const body = await dependencies.getConfig"));
    assert!(
        CONTROLLER_SOURCE.contains("? await parseAutomaticNativeConfigV1(body, trustedOrigin)")
    );
    assert!(CONTROLLER_SOURCE.contains("response.status(200).json(parsed)"));
    assert!(CONTROLLER_SOURCE.contains("response,\n        503,\n        \"internal_error\""));
    assert!(CONTROLLER_SOURCE.contains("if (status === 413)"));
    assert!(CONTROLLER_SOURCE.contains("if (status === 400)"));
    assert!(
        CONTROLLER_SOURCE
            .contains("sendNativeError(response, 500, \"internal_error\", generation)")
    );
}
