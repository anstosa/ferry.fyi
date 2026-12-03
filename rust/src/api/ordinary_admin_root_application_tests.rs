use std::{cell::Cell, convert::Infallible, future::Future, future::ready};

use super::*;
use crate::{
    api::{
        ordinary_admin_read_composition_application::tests as read,
        ordinary_nonadmin_root_application::{
            BoundOwnerAdminOrdinary, NonAdminOrdinaryIntake, execute_nonadmin_ordinary_root_intake,
        },
    },
    contract::generated_backend_operations::{BACKEND_HTTP_OPERATIONS, BackendRuntimeEnvironment},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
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

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because selector fixtures carry no representation.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("admin-root selector unexpectedly used a codec")
    }

    /// Reject codec completion because selector fixtures carry no representation.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("admin-root selector unexpectedly finished a codec")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because this root precedes request-local decoder construction.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("admin-root selector unexpectedly used a JSON decoder")
    }
}

/// Bind one canonical ingress head without physical transport work.
fn bound<'a>(
    method: &'a str,
    target: &'a str,
    environment: OrdinaryRuntimeEnvironment,
) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: environment == OrdinaryRuntimeEnvironment::Production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Admit one body-free parser fixture while retaining preflight-held outcomes.
fn parsed<'a>(
    method: &'a str,
    target: &'a str,
    environment: OrdinaryRuntimeEnvironment,
) -> OrdinaryParsedDispatch<'a, ()> {
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        bound(method, target, environment),
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("body-free admin-root fixture did not complete")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("body-free parser fallthrough failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &["https://ferry.fyi"],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.171").unwrap(),
                now_ms: 171,
                partition_digest: [1, 7, 1, 7, 1, 7],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admin-root admission sampled final status"),
        )
        .unwrap()
}

/// Substitute canonical generated parameters with inert path values.
fn concrete_path(template: &str) -> String {
    let mut output = String::new();
    let mut tail = template;
    // replace each canonical parameter while retaining any literal suffix
    while let Some((prefix, parameter)) = tail.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        output.push_str(prefix);
        output.push_str("fixture");
        tail = suffix;
    }
    output.push_str(tail);
    output
}

/// Map generated environment custody onto the source-only runtime selector.
fn environment(source: BackendRuntimeEnvironment) -> OrdinaryRuntimeEnvironment {
    match source {
        BackendRuntimeEnvironment::Development => OrdinaryRuntimeEnvironment::Development,
        BackendRuntimeEnvironment::Test => OrdinaryRuntimeEnvironment::Test,
        BackendRuntimeEnvironment::All | BackendRuntimeEnvironment::Production => {
            OrdinaryRuntimeEnvironment::Production
        }
    }
}

/// Complete ordinary intake and retain only its opaque owner-admin proof.
fn selected_admin<'request>(
    method: &'request str,
    target: &'request str,
    environment: OrdinaryRuntimeEnvironment,
    sink: &mut read::Sink,
) -> BoundOwnerAdminOrdinary<'request, ()> {
    let intake = execute_nonadmin_ordinary_root_intake(
        parsed(method, target, environment),
        environment,
        || panic!("selected admin route sampled intake status"),
        sink,
    )
    .unwrap();
    let NonAdminOrdinaryIntake::Admin(selected) = intake else {
        panic!("owner-admin route did not produce its bound intake proof")
    };
    selected
}

/// A normal leaf fallthrough retains the environment fixed by its original intake proof.
#[test]
fn normal_leaf_fallthrough_retains_intake_environment() {
    let mut sink = read::Sink::default();
    let selected = selected_admin(
        "GET",
        "/api/admin/content",
        OrdinaryRuntimeEnvironment::Production,
        &mut sink,
    );
    let (dispatch, environment) = selected.into_parts();
    let retained =
        retain_leaf_handoff_environment(Some(dispatch), environment).expect("normal leaf handoff");
    assert_eq!(
        retained.environment(),
        OrdinaryRuntimeEnvironment::Production
    );
    let OrdinaryParsedDispatch::Admitted(request) = retained.handoff() else {
        panic!("normal leaf handoff lost admitted dispatch")
    };
    assert_eq!(request.ingress().request().target, "/api/admin/content");
    assert!(sink.statuses.is_empty());
}

/// Every owner registration selects exactly one existing read, camera-read, or mutation group.
#[test]
fn selector_covers_exact_generated_admin_group_inventory() {
    let mut reads = 0;
    let mut camera_reads = 0;
    let mut mutations = 0;
    // exercise every declared method, including each implicit HEAD registration
    for operation in BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| operation.auth == "bearer-owner-admin")
    {
        let target = concrete_path(operation.path);
        let environment = environment(operation.environment);
        // each method must preserve the same generated operation identity
        for &method in operation.methods {
            let mut sink = read::Sink::default();
            let selected = selected_admin(method, &target, environment, &mut sink);
            let OrdinaryParsedDispatch::Admitted(request) = selected.dispatch() else {
                panic!(
                    "generated admin operation was not admitted: {}",
                    operation.id
                )
            };
            let resolution = request.resolution(selected.environment());
            let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(resolved)) =
                resolution.kind()
            else {
                panic!(
                    "generated admin operation did not resolve: {}",
                    operation.id
                )
            };
            assert_eq!(resolved.id, operation.id);
            match select_ordinary_admin_root_family(&selected) {
                Some(OrdinaryAdminRootFamily::Read) => reads += 1,
                Some(OrdinaryAdminRootFamily::CameraRead) => camera_reads += 1,
                Some(OrdinaryAdminRootFamily::Mutation) => mutations += 1,
                None => panic!("owner registration has no source group: {}", operation.id),
            }
            assert!(sink.statuses.is_empty());
            assert!(sink.bodies.is_empty());
        }
    }
    assert_eq!((reads, camera_reads, mutations), (38, 18, 46));
}

struct ReadBundle<'flag> {
    fail: bool,
    ran: &'flag Cell<bool>,
}

impl sealed::Bundle for ReadBundle<'_> {}

impl<'request, T, O> OrdinaryAdminRootBundle<'request, T, O> for ReadBundle<'_>
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdminRootFamily = OrdinaryAdminRootFamily::Read;
    type Completion = &'static str;
    type Error = &'static str;

    /// Record selected read execution and return the requested typed outcome.
    fn run_selected(
        self,
        _: OrdinaryAdminRootSelectionProof,
        _: OrdinaryParsedDispatch<'request, T>,
        _: OrdinaryRuntimeEnvironment,
        _: Freshness<'_>,
        _: &mut O,
    ) -> impl Future<Output = Result<Self::Completion, Self::Error>> {
        self.ran.set(true);
        // expose one typed terminal refusal without involving a response sink
        ready(if self.fail {
            Err("terminal")
        } else {
            Ok("read")
        })
    }
}

struct MutationBundle<'flag>(&'flag Cell<bool>);

impl sealed::Bundle for MutationBundle<'_> {}

impl<'request, T, O> OrdinaryAdminRootBundle<'request, T, O> for MutationBundle<'_>
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdminRootFamily = OrdinaryAdminRootFamily::Mutation;
    type Completion = &'static str;
    type Error = Infallible;

    /// Record selected mutation execution without changing its typed completion.
    fn run_selected(
        self,
        _: OrdinaryAdminRootSelectionProof,
        _: OrdinaryParsedDispatch<'request, T>,
        _: OrdinaryRuntimeEnvironment,
        _: Freshness<'_>,
        _: &mut O,
    ) -> impl Future<Output = Result<Self::Completion, Self::Error>> {
        self.0.set(true);
        ready(Ok("mutation"))
    }
}

struct CameraReadBundle<'flag>(&'flag Cell<bool>);

impl sealed::Bundle for CameraReadBundle<'_> {}

impl<'request, T, O> OrdinaryAdminRootBundle<'request, T, O> for CameraReadBundle<'_>
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdminRootFamily = OrdinaryAdminRootFamily::CameraRead;
    type Completion = &'static str;
    type Error = Infallible;

    /// Record selected camera-read execution without substituting another admin group.
    fn run_selected(
        self,
        _: OrdinaryAdminRootSelectionProof,
        _: OrdinaryParsedDispatch<'request, T>,
        _: OrdinaryRuntimeEnvironment,
        _: Freshness<'_>,
        _: &mut O,
    ) -> impl Future<Output = Result<Self::Completion, Self::Error>> {
        self.0.set(true);
        ready(Ok("camera-read"))
    }
}

/// Unrelated and held parser owners cannot construct an owner-admin execution proof.
#[test]
fn unrelated_and_held_routes_cannot_construct_admin_proof() {
    // cover a selected public owner and held owner-admin preflight
    for (method, target, environment) in [
        (
            "GET",
            "/api/vessels",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "OPTIONS",
            "/api/admin/content",
            OrdinaryRuntimeEnvironment::Production,
        ),
    ] {
        let mut sink = read::Sink::default();
        let intake = execute_nonadmin_ordinary_root_intake(
            parsed(method, target, environment),
            environment,
            || panic!("unselected route sampled intake status"),
            &mut sink,
        )
        .unwrap();
        assert!(!matches!(intake, NonAdminOrdinaryIntake::Admin(_)));
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}

/// A mismatched admin group retains the same bound proof and unopened factory.
#[test]
fn mismatched_admin_group_keeps_bound_proof_and_factory_unopened() {
    let opened = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = read::Sink::default();
    let selected = selected_admin(
        "GET",
        "/api/admin/camera-detection/ai",
        OrdinaryRuntimeEnvironment::Development,
        &mut sink,
    );
    let result = read::settle(execute_ordinary_admin_root_terminal(
        selected,
        async |_| {
            opened.set(true);
            Ok::<_, Infallible>(ReadBundle {
                fail: false,
                ran: &ran,
            })
        },
        Freshness::default(),
        &mut sink,
    ));
    let Ok(OrdinaryAdminRootOutcome::Other { selected, .. }) = result else {
        panic!("mismatched admin group consumed its bound proof")
    };
    assert_eq!(
        selected.environment(),
        OrdinaryRuntimeEnvironment::Development
    );
    let OrdinaryParsedDispatch::Admitted(request) = selected.dispatch() else {
        panic!("mismatched group lost admitted dispatch")
    };
    assert_eq!(
        request.ingress().request().target,
        "/api/admin/camera-detection/ai"
    );
    assert!(!opened.get());
    assert!(!ran.get());
    assert!(sink.statuses.is_empty());
}

/// A selected camera read opens and invokes exactly its existing typed group.
#[test]
fn selected_camera_read_invokes_matching_group_once() {
    let opened = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = read::Sink::default();
    let selected = selected_admin(
        "GET",
        "/api/admin/camera-detection/ai",
        OrdinaryRuntimeEnvironment::Development,
        &mut sink,
    );
    let result = read::settle(execute_ordinary_admin_root_terminal(
        selected,
        async |_| {
            opened.set(true);
            Ok::<_, Infallible>(CameraReadBundle(&ran))
        },
        Freshness::default(),
        &mut sink,
    ));
    assert!(matches!(
        result,
        Ok(OrdinaryAdminRootOutcome::Completed("camera-read"))
    ));
    assert!(opened.get());
    assert!(ran.get());
    assert!(sink.statuses.is_empty());
}

/// A selected read opens and invokes exactly one matching typed bundle.
#[test]
fn selected_read_invokes_matching_group_once() {
    let opened = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = read::Sink::default();
    let selected = selected_admin(
        "GET",
        "/api/admin/content",
        OrdinaryRuntimeEnvironment::Production,
        &mut sink,
    );
    let result = read::settle(execute_ordinary_admin_root_terminal(
        selected,
        async |_| {
            opened.set(true);
            Ok::<_, Infallible>(ReadBundle {
                fail: false,
                ran: &ran,
            })
        },
        Freshness::default(),
        &mut sink,
    ));
    assert!(matches!(
        result,
        Ok(OrdinaryAdminRootOutcome::Completed("read"))
    ));
    assert!(opened.get());
    assert!(ran.get());
    assert!(sink.statuses.is_empty());
}

/// A selected mutation cannot open a read bundle but invokes its mutation bundle once.
#[test]
fn selected_mutation_requires_matching_group() {
    let read_opened = Cell::new(false);
    let read_ran = Cell::new(false);
    let mut sink = read::Sink::default();
    let selected = selected_admin(
        "POST",
        "/api/admin/content/announcements",
        OrdinaryRuntimeEnvironment::Production,
        &mut sink,
    );
    let read_result = read::settle(execute_ordinary_admin_root_terminal(
        selected,
        async |_| {
            read_opened.set(true);
            Ok::<_, Infallible>(ReadBundle {
                fail: false,
                ran: &read_ran,
            })
        },
        Freshness::default(),
        &mut sink,
    ));
    assert!(matches!(
        read_result,
        Ok(OrdinaryAdminRootOutcome::Other { .. })
    ));
    assert!(!read_opened.get());
    assert!(!read_ran.get());

    let mutation_opened = Cell::new(false);
    let mutation_ran = Cell::new(false);
    let selected = selected_admin(
        "POST",
        "/api/admin/content/announcements",
        OrdinaryRuntimeEnvironment::Production,
        &mut sink,
    );
    let mutation_result = read::settle(execute_ordinary_admin_root_terminal(
        selected,
        async |_| {
            mutation_opened.set(true);
            Ok::<_, Infallible>(MutationBundle(&mutation_ran))
        },
        Freshness::default(),
        &mut sink,
    ));
    assert!(matches!(
        mutation_result,
        Ok(OrdinaryAdminRootOutcome::Completed("mutation"))
    ));
    assert!(mutation_opened.get());
    assert!(mutation_ran.get());
}

/// Intake and terminal failures retain their exact typed owner and admitted request.
#[test]
fn selected_failures_preserve_typed_custody() {
    let ran = Cell::new(false);
    let mut sink = read::Sink::default();
    let selected = selected_admin(
        "GET",
        "/api/admin/content",
        OrdinaryRuntimeEnvironment::Production,
        &mut sink,
    );
    let intake = read::settle(execute_ordinary_admin_root_terminal(
        selected,
        async |_| Err::<ReadBundle<'_>, _>("intake"),
        Freshness::default(),
        &mut sink,
    ));
    let Err(OrdinaryAdminRootError::Intake { selected, error }) = intake else {
        panic!("intake failure lost typed custody")
    };
    assert_eq!(error, "intake");
    assert_eq!(
        selected.environment(),
        OrdinaryRuntimeEnvironment::Production
    );
    let OrdinaryParsedDispatch::Admitted(request) = selected.dispatch() else {
        panic!("intake failure lost admitted request")
    };
    assert_eq!(request.ingress().request().target, "/api/admin/content");
    assert!(!ran.get());

    let selected = selected_admin(
        "GET",
        "/api/admin/content",
        OrdinaryRuntimeEnvironment::Production,
        &mut sink,
    );
    let terminal = read::settle(execute_ordinary_admin_root_terminal(
        selected,
        async |_| {
            Ok::<_, Infallible>(ReadBundle {
                fail: true,
                ran: &ran,
            })
        },
        Freshness::default(),
        &mut sink,
    ));
    assert!(matches!(
        terminal,
        Err(OrdinaryAdminRootError::Terminal("terminal"))
    ));
    assert!(ran.get());
    assert!(sink.statuses.is_empty());
}
