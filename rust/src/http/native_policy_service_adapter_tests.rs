//! Join exact ingress access and the source-ordered policy transaction.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    native_access::{
        NativeAccessEffects, NativeAuthenticationContext, NativeAuthenticationResult,
        NativePlatform, NativeRateKey, NativeRateObservation, authorize_native_body_free,
        config::{
            NativeConfigEffectFailure, NativeConfigEffects, NativeConfigHandlerResponse,
            dispatch_native_config,
        },
        status::{NativeStatusEffects, dispatch_native_status},
    },
    native_config_service_output::read_native_config_service_output,
    native_config_service_reads::{
        NativeConfigClock, NativeConfigServiceReadEffects, NativeConfigServiceReadFailure,
        read_native_config_service_inputs,
    },
    native_config_task_receipt::{
        NativeConfigOwnedTask, NativeConfigTaskOwner, StartedNativeConfigReceipt,
        issue_native_config_read,
    },
    native_configuration::{
        AutomaticNativeEndpointUrls, NativeConfigurationPorts, ParsedNativeConfigurationUrl,
    },
    native_ingress_gate::{
        NativeBodyFreePermit, NativeEndpoint, NativeIngressDecision, NativeIngressHead,
        NativeIngressPolicy, gate_native_ingress,
    },
    native_policy_status::NativePolicyStatusHttpBody,
    native_terminal_config_loader::{
        DecodedStoredTerminalRegion, LoadedNativeTerminalConfig, NativeTerminalConfigInstant,
        NativeTerminalConfigLoadPolicy, StoredNativeTerminalConfigGeneration,
        StoredNativeTerminalConfigRow, StoredTerminalRegionJsonPort,
        load_current_native_terminal_config,
    },
    native_terminal_config_sql_adapter::{
        NativeTerminalConfigSqlAdapter, NativeTerminalConfigSqlDriver,
    },
    persistence::native_terminal_config_read_sql::{
        NativeTerminalConfigReadBind, NativeTerminalConfigReadPlan, NativeTerminalConfigReadScope,
    },
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupCandidateOrder,
        native_enrollment_expiry::EnrollmentExpiryUpdate,
        native_enrollment_revocation::{NativeEnrollmentHealth, NativePolicyGeneration},
        native_subject_policy_transaction::{
            NativeManagedPolicyDatabase, NativePolicyFlagFacts, NativePolicyProfileFacts,
        },
    },
    rate_limit::{IpPartition, LimitHit, NativeLimit},
};

const ID: &str = "fixture-enrollment";
const SUBJECT: &str = "fixture-subject";
const AUTH: &str = "Bearer abcdefghijklmnopqrstuvwxyzabcdefghijklmnopq";
const LOCKS: &[&str] = &[
    "begin",
    "parent",
    "automatic",
    "allow-parent",
    "allow-automatic",
    "profile",
    "enrollment",
];

#[derive(Clone, Copy)]
enum Scenario {
    Active,
    Expired,
    Observed,
    RevokedExpired,
    Missing,
    WrongSubject,
    UnknownCommit,
}

struct Fixture {
    scenario: Scenario,
    trace: Vec<&'static str>,
}

impl NativeManagedPolicyDatabase for Fixture {
    type Error = ();

    /// Start the inert attempt.
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.trace.push("begin");
        Ok(())
    }

    /// No status fixture injects a failed setup.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        panic!("unexpected failed begin")
    }

    /// Fail opaquely if this fixture cannot know whether the commit happened.
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("commit");
        (!matches!(self.scenario, Scenario::UnknownCommit))
            .then_some(())
            .ok_or(())
    }

    /// Only dispose the opaque failed commit and never replay it.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.trace.push("discard-commit");
        Ok(())
    }

    /// Record rollback of a missing or wrong identity.
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.push("rollback");
        Ok(())
    }

    /// The test's connection failure carries no confirmed rollback SQLSTATE.
    fn is_retryable_rollback(_: &Self::Error) -> bool {
        false
    }
}

impl NativeSubjectPolicyDatabase for Fixture {
    type Enrollment = NativePolicyEnrollmentRow;

    /// Use only the parent allowlist to admit the fixture.
    fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error> {
        self.trace.push("parent");
        Ok(NativePolicyFlagFacts {
            enabled: false,
            kill_switch: false,
        })
    }

    /// Return the exact locked policy generation, not the earlier access generation.
    fn lock_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error> {
        self.trace.push("automatic");
        Ok((
            NativePolicyFlagFacts {
                enabled: true,
                kill_switch: false,
            },
            LockedNativePolicyGeneration::Safe(NativePolicyGeneration::new(17).unwrap()),
        ))
    }

    /// Check subject identity on the first allowlist read.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-parent");
        Ok(true)
    }

    /// Read the second entry only after the first committed lock.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("allow-automatic");
        Ok(false)
    }

    /// Bootstrap may allow a subject that has no profile.
    fn lock_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error> {
        assert_eq!(subject, SUBJECT);
        self.trace.push("profile");
        Ok(None)
    }

    /// Project only the exact locked identity, including synthetic races.
    fn lock_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Option<NativePolicyEnrollmentRow>, Self::Error> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        assert_eq!(
            order,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending
        );
        self.trace.push("enrollment");
        // model only the state observed after the guarded request authenticated
        Ok(
            (!matches!(self.scenario, Scenario::Missing)).then(|| NativePolicyEnrollmentRow {
                subject: match self.scenario {
                    Scenario::WrongSubject => "other",
                    _ => SUBJECT,
                }
                .into(),
                enrollment_id: ID.into(),
                health_is_healthy: true,
                detector_enabled: true,
                revoked_at: matches!(self.scenario, Scenario::RevokedExpired).then(|| clock(999)),
                expiry_observed_at: matches!(self.scenario, Scenario::Observed)
                    .then(|| clock(1000)),
                token_expires_at: match self.scenario {
                    Scenario::Active => clock(1001),
                    _ => clock(1000),
                },
                scopes: vec![
                    AutomaticCheckinNativeScope::ConfigRead,
                    AutomaticCheckinNativeScope::StatusRead,
                ],
            }),
        )
    }

    /// Verify the exact expiry write target and both model event timestamps.
    fn mark_expiry(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        update: EnrollmentExpiryUpdate,
    ) -> Result<(), Self::Error> {
        assert_eq!((subject, enrollment_id), (SUBJECT, ID));
        assert_eq!(update.health_updated_at, clock(1000));
        assert_eq!(update.expiry_observed_at, update.health_updated_at);
        assert_eq!(update.health, NativeEnrollmentHealth::Disabled);
        assert!(!update.detector_enabled);
        self.trace.push("expiry");
        Ok(())
    }

    /// Advance the held generation before the same commit.
    fn advance_generation(&mut self, value: NativePolicyGeneration) -> Result<(), Self::Error> {
        assert_eq!(value.get(), 18);
        self.trace.push("advance");
        Ok(())
    }
}

impl NativeAccessEffects for Fixture {
    /// Let all four synthetic limiter stages complete without owning state.
    fn take_slot(&mut self, _: NativeLimit, _: NativeRateKey<'_>) -> NativeRateObservation {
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

    /// Supply the already verified identity and earlier authenticated generation.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        _: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        ready(NativeAuthenticationResult::Authenticated(
            NativeAuthenticationContext {
                enrollment_id: ID.into(),
                subject: SUBJECT.into(),
                limiter_digest: "a".repeat(64),
                platform: Some(NativePlatform::Ios),
                scopes: vec![scope],
                server_policy_generation: Some(7.0),
            },
        ))
    }
}

impl NativeStatusEffects for Fixture {
    type Output = CommittedNativeStatusResponse;

    /// Use the actual bounded status transaction behind the dispatcher.
    fn get_status(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativePolicyStatusHandlerFailure>> + Send {
        ready(read_authorized_native_status(
            self,
            authorization,
            clock(1000),
        ))
    }
}

/// Obtain a real scoped permit through the exact ingress boundary.
fn permit(suffix: &str) -> NativeBodyFreePermit {
    let path = format!("/api/leaderboards/native/{suffix}");
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "GET",
        target: &path,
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
        panic!("exact route permit required")
    };
    permit
}

/// Use the same synthetic trusted network partition for all requests.
fn ip() -> IpPartition {
    IpPartition::from_trusted_text("192.0.2.22").unwrap()
}

/// Supply an explicit representable status or database-clock time.
fn clock(value: i64) -> Time {
    Time::new(value).unwrap()
}

/// Run the inert fixture without a reactor or real I/O.
fn run<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let Poll::Ready(value) = future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("fixture uses no I/O")
    };
    value
}

/// Status observes expiry once and never replays it for a revoked row.
#[test]
fn status_between_auth_and_commit_preserves_expiry_races() {
    // expected effects are distinct for new expiry, repeat expiry and committed revocation
    for (scenario, generation, steps) in [
        (
            Scenario::Expired,
            18.0,
            &["expiry", "advance", "commit"][..],
        ),
        (Scenario::Observed, 17.0, &["commit"][..]),
        (Scenario::RevokedExpired, 17.0, &["commit"][..]),
    ] {
        let mut fixture = Fixture {
            scenario,
            trace: vec![],
        };
        let result = run(dispatch_native_status(
            permit("status"),
            ip(),
            Some(AUTH),
            &mut fixture,
        ))
        .unwrap();
        let (result, rate_headers) = result.into_parts();
        let response = result.unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        let NativePolicyStatusHttpBody::Status(status) = response.body else {
            panic!("committed status expected")
        };
        assert_eq!(status.server_policy_generation, generation);
        assert_eq!(status.credential_expiry_bucket.as_str(), "expired");
        assert!(!status.automatic_enabled && !status.rotate_recommended);
        assert_eq!(fixture.trace, [LOCKS, steps].concat());
    }
}

/// Missing or foreign rows and unknown commit map to an authenticated opaque error.
#[test]
fn errors_never_expose_provisional_policy_generation() {
    // active authentication must not turn a rejected transaction into status success
    for (scenario, steps) in [
        (Scenario::Missing, &["rollback"][..]),
        (Scenario::WrongSubject, &["rollback"][..]),
        (
            Scenario::UnknownCommit,
            &["expiry", "advance", "commit", "discard-commit"][..],
        ),
    ] {
        let mut fixture = Fixture {
            scenario,
            trace: vec![],
        };
        let result = run(dispatch_native_status(
            permit("status"),
            ip(),
            Some(AUTH),
            &mut fixture,
        ))
        .unwrap();
        let (result, rate_headers) = result.into_parts();
        let response = result.unwrap();
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        assert_eq!(response.status, 500);
        let NativePolicyStatusHttpBody::Failure(error) = response.body else {
            panic!("opaque status error expected")
        };
        assert_eq!(error.error(), "internal_error");
        assert_eq!(error.server_policy_generation, Some(7.0));
        assert_eq!(fixture.trace, [LOCKS, steps].concat());
    }
}

/// Config bootstrap has its own capability and can be enabled without a profile.
#[test]
fn bootstrap_uses_its_own_verified_scope_and_committed_policy() {
    let mut fixture = Fixture {
        scenario: Scenario::Active,
        trace: vec![],
    };
    let wrong = run(authorize_native_body_free(
        permit("status"),
        ip(),
        Some(AUTH),
        &mut fixture,
    ))
    .decision
    .unwrap();
    assert!(matches!(
        read_authorized_native_bootstrap_policy(&mut fixture, wrong, clock(1000)),
        Err(NativeBootstrapPolicyUnavailable)
    ));
    assert!(fixture.trace.is_empty());
    let authorized = run(authorize_native_body_free(
        permit("config"),
        ip(),
        Some(AUTH),
        &mut fixture,
    ))
    .decision
    .unwrap();
    let policy = read_authorized_native_bootstrap_policy(&mut fixture, authorized, clock(1000))
        .unwrap()
        .into_policy();
    assert!(policy.terminal_enabled);
    assert!(!policy.vessel_enabled());
    assert_eq!(policy.server_policy_generation.get(), 17);
    assert_eq!(fixture.trace, [LOCKS, &["commit"]].concat());
}

struct InlineConfigOwner;

impl NativeConfigTaskOwner for InlineConfigOwner {
    type Error = ();

    /// Settle a fixture operation immediately without creating an external worker.
    fn issue_native_config_task(&self, task: NativeConfigOwnedTask) -> Result<(), ()> {
        task();
        Ok(())
    }
}

/// Place a synthetic completed effect behind the same sealed receipt surface.
fn inline_receipt<T: Send + 'static>(
    result: Result<T, ()>,
) -> Result<StartedNativeConfigReceipt<T, ()>, ()> {
    issue_native_config_read(&InlineConfigOwner, move || result)
}

struct ReadPair {
    request: &'static str,
    trace: RefCell<Vec<&'static str>>,
}

impl NativeConfigServiceReadEffects for ReadPair {
    type ImmutableConfig = u64;
    type Error = ();

    /// Capture the single shared database clock read.
    fn read_database_now(
        &self,
    ) -> impl Future<Output = Result<NativeConfigClock, Self::Error>> + Send {
        self.trace.borrow_mut().push("clock");
        ready(
            (self.request != "clock-failure")
                .then(|| NativeConfigClock::from_epoch_ms(1000).unwrap())
                .ok_or(()),
        )
    }

    /// Record the independent immutable lookup at the same validated time.
    fn start_terminal_config(
        &self,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<Self::ImmutableConfig, Self::Error>, Self::Error> {
        assert_eq!(clock.time().get(), 1000);
        self.trace.borrow_mut().push("config");
        inline_receipt((self.request != "config-failure").then_some(11).ok_or(()))
    }

    /// Run the actual scoped bootstrap transaction in this isolated executor.
    fn start_bootstrap_policy(
        &self,
        authorization: AuthorizedNativeAccess,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<CommittedNativeBootstrapPolicy, Self::Error>, Self::Error>
    {
        assert_eq!(clock.time().get(), 1000);
        self.trace.borrow_mut().push("policy");
        let scenario = match self.request {
            "policy-failure" => Scenario::UnknownCommit,
            _ => Scenario::Active,
        };
        let mut database = Fixture {
            trace: vec![],
            scenario,
        };
        inline_receipt(
            read_authorized_native_bootstrap_policy(&mut database, authorization, clock.time())
                .map_err(|_| ()),
        )
    }
}

/// A config request always starts both approved sibling effects after one clock.
#[test]
fn config_join_binds_a_shared_clock_and_exact_capability() {
    // cover every startup branch without touching a real clock or store
    for (scenario, endpoint, expected, steps) in [
        (
            "wrong",
            "status",
            Some(NativeConfigServiceReadFailure::WrongOperation),
            &[][..],
        ),
        (
            "clock-failure",
            "config",
            Some(NativeConfigServiceReadFailure::DatabaseClock),
            &["clock"][..],
        ),
        (
            "config-failure",
            "config",
            Some(NativeConfigServiceReadFailure::TerminalConfig),
            &["clock", "config", "policy"][..],
        ),
        (
            "policy-failure",
            "config",
            Some(NativeConfigServiceReadFailure::BootstrapPolicy),
            &["clock", "config", "policy"][..],
        ),
        (
            "success",
            "config",
            None,
            &["clock", "config", "policy"][..],
        ),
    ] {
        let mut access = Fixture {
            trace: vec![],
            scenario: Scenario::Active,
        };
        let authorization = run(authorize_native_body_free(
            permit(endpoint),
            ip(),
            Some(AUTH),
            &mut access,
        ))
        .decision
        .unwrap();
        let pair = ReadPair {
            request: scenario,
            trace: RefCell::new(vec![]),
        };
        let outcome = run(read_native_config_service_inputs(&pair, authorization));
        match outcome {
            Ok(reads) => {
                assert_eq!(expected, None);
                assert_eq!(reads.server_clock.time().get(), 1000);
                assert_eq!(reads.config, 11);
                assert_eq!(
                    reads.policy.into_policy().server_policy_generation.get(),
                    17
                );
            }
            Err(error) => assert_eq!(expected, Some(error)),
        }
        assert_eq!(pair.trace.into_inner(), steps);
    }
}

const REGION_JSON: &str = r#"[{"latitudeE7":1,"longitudeE7":-2,"radiusMillimeters":300,"terminalId":"fixture-terminal"}]"#;
const GOOD_ORIGIN: &str = "https://fixture.invalid";
const OTHER_ORIGIN: &str = "https://other.invalid";

#[derive(Default)]
struct PublicationPorts {
    hashes: Cell<u8>,
}

impl NativeConfigurationPorts for PublicationPorts {
    type DigestError = ();

    /// Parse the fixture's two isolated origins and exact absolute paths.
    fn parse_url(&self, input: &str) -> Option<ParsedNativeConfigurationUrl> {
        let origin = [GOOD_ORIGIN, OTHER_ORIGIN]
            .into_iter()
            .find(|origin| input.starts_with(origin))?;
        let path = &input[origin.len()..];
        let pathname = match path {
            "" => "/",
            path => path,
        };
        Some(ParsedNativeConfigurationUrl {
            protocol: "https:".into(),
            origin: origin.into(),
            pathname: pathname.into(),
            search: String::new(),
            hash: String::new(),
            username: String::new(),
            password: String::new(),
        })
    }

    /// Count and validate only the normalized durable geometry hash input.
    fn sha256(&self, bytes: &[u8]) -> Result<[u8; 32], Self::DigestError> {
        assert_eq!(bytes, REGION_JSON.as_bytes());
        self.hashes.set(self.hashes.get() + 1);
        Ok([0x43; 32])
    }
}

impl StoredTerminalRegionJsonPort for PublicationPorts {
    type Error = ();

    /// Decode exactly the closed four-own-key test artifact.
    fn parse_stored_terminal_regions(
        &self,
        input: &str,
    ) -> Result<Vec<DecodedStoredTerminalRegion>, ()> {
        assert_eq!(input, REGION_JSON);
        Ok(vec![DecodedStoredTerminalRegion {
            latitude_e7: 1.0,
            longitude_e7: -2.0,
            radius_millimeters: 300.0,
            terminal_id: "fixture-terminal".into(),
        }])
    }
}

struct OnePublicationRow;

impl NativeTerminalConfigSqlDriver for OnePublicationRow {
    type Error = ();

    type Transaction = ();

    /// Return the exact current model row through the real prepared plan.
    fn current_rows(
        &mut self,
        plan: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, ()> {
        assert_eq!(plan.scope, NativeTerminalConfigReadScope::IndependentRead);
        assert_eq!(
            plan.bind,
            NativeTerminalConfigReadBind::ActivatedAtOrBeforeMilliseconds(1000)
        );
        Ok(vec![StoredNativeTerminalConfigRow {
            activated_at: NativeTerminalConfigInstant::new(1000).unwrap(),
            config_generation: StoredNativeTerminalConfigGeneration::Decimal("11".into()),
            content_hash: "43".repeat(32),
            generated_at: NativeTerminalConfigInstant::new(999).unwrap(),
            region_json: REGION_JSON.into(),
            retain_until: NativeTerminalConfigInstant::new(2000).unwrap(),
            schema_version: crate::native_checkin_policy::AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        }])
    }

    /// The current Config route must never try to use a historical query.
    fn historical_rows(
        &mut self,
        _: &mut (),
        _: NativeTerminalConfigReadPlan,
    ) -> Result<Vec<StoredNativeTerminalConfigRow>, ()> {
        panic!("current configuration has no receipt transaction")
    }
}

struct CompleteConfigFixture<'a> {
    access: Fixture,
    ports: &'a PublicationPorts,
    url_origin: Option<&'a str>,
}

impl NativeAccessEffects for CompleteConfigFixture<'_> {
    /// Reuse the admitted synthetic limiter and identity behavior.
    fn take_slot(&mut self, limit: NativeLimit, key: NativeRateKey<'_>) -> NativeRateObservation {
        self.access.take_slot(limit, key)
    }

    /// Delegate the supplied exact generated config scope.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        token: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send {
        self.access.authenticate(scope, token)
    }
}

impl NativeConfigServiceReadEffects for CompleteConfigFixture<'_> {
    type ImmutableConfig = LoadedNativeTerminalConfig;
    type Error = ();

    /// Sample the fixture's one database clock.
    fn read_database_now(&self) -> impl Future<Output = Result<NativeConfigClock, ()>> + Send {
        ready(Ok(NativeConfigClock::from_epoch_ms(1000).unwrap()))
    }

    /// Use the actual typed loader rather than fabricating a durable result.
    fn start_terminal_config(
        &self,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<LoadedNativeTerminalConfig, ()>, ()> {
        inline_receipt(
            load_current_native_terminal_config(
                &mut NativeTerminalConfigSqlAdapter::new(OnePublicationRow),
                NativeTerminalConfigInstant::new(clock.time().get()).unwrap(),
                NativeTerminalConfigLoadPolicy::new(100, 20, &["fixture-terminal"]).unwrap(),
                self.ports,
            )
            .map_err(|_| ()),
        )
    }

    /// Return the result of the same actual committed config policy transaction.
    fn start_bootstrap_policy(
        &self,
        authorization: AuthorizedNativeAccess,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<CommittedNativeBootstrapPolicy, ()>, ()> {
        let mut db = Fixture {
            scenario: Scenario::Active,
            trace: vec![],
        };
        inline_receipt(
            read_authorized_native_bootstrap_policy(&mut db, authorization, clock.time())
                .map_err(|_| ()),
        )
    }
}

impl NativeConfigEffects for CompleteConfigFixture<'_> {
    /// Bind the actual read/validation pipeline behind the route's permit.
    fn get_config(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<NativeConfigHandlerResponse, NativeConfigEffectFailure>> + Send
    {
        let output = run(read_native_config_service_output(
            self,
            authorization,
            || {
                let origin = self.url_origin?;
                let endpoint =
                    |path| Cow::Owned(format!("{origin}/api/leaderboards/native/{path}"));
                Some(AutomaticNativeEndpointUrls {
                    candidates: endpoint("candidates"),
                    config: endpoint("config"),
                    enrollment: endpoint("enrollment"),
                    status: endpoint("status"),
                })
            },
        ))
        .map(NativeConfigHandlerResponse::Durable);
        ready(output)
    }
}

/// Emit only a trusted configuration and never hash the sealed geometry a second time.
#[test]
fn durable_config_moves_validated_bytes_with_one_digest() {
    // distinguish invalid returned origin from a statusless source URL failure
    for (origin, expected_status) in [
        (Some(GOOD_ORIGIN), 200),
        (Some(OTHER_ORIGIN), 503),
        (None, 500),
    ] {
        let ports = PublicationPorts::default();
        let mut fixture = CompleteConfigFixture {
            access: Fixture {
                scenario: Scenario::Active,
                trace: vec![],
            },
            ports: &ports,
            url_origin: origin,
        };
        let report = run(dispatch_native_config(
            permit("config"),
            ip(),
            Some(AUTH),
            Some(GOOD_ORIGIN),
            &ports,
            &mut fixture,
        ))
        .unwrap();
        let (result, rate_headers) = report.into_parts();
        assert_eq!(rate_headers.iter().flatten().count(), 4);
        assert_eq!(ports.hashes.get(), 1);
        match result {
            Ok(success) => {
                assert_eq!(success.status(), expected_status);
                let config = success.config;
                assert_eq!((config.generated_at_ms, config.server_time_ms), (999, 1000));
                assert_eq!(
                    (config.config_generation, config.server_policy_generation),
                    (11, 17)
                );
                assert!(config.detectors.terminal_enabled);
                assert!(!config.detectors.vessel_enabled);
                assert_eq!(config.regions[0].terminal_id, "fixture-terminal");
                assert_eq!(config.content_hash, "43".repeat(32));
                assert_eq!(config.parameters.max_pending_candidates, 24);
            }
            Err(refusal) => {
                assert_eq!(refusal.status, expected_status);
                assert_eq!(refusal.server_policy_generation, Some(7));
            }
        }
    }
}
